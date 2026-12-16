# Rede USB no OvsbK — pesquisa de protocolo (RNDIS + CDC-NCM)

> **Data:** 2026-12-13 · **Frente:** Fase 11, rede no PC real (tethering USB)
> · **Casa:** `~/workspace/ovsbk-orra/` · **Status: pesquisa +
> implementação RNDIS (parte B, 2026-12-13) — o driver RNDIS
> (`drivers/rndis.rs`) implementa a §1 inteira; o CDC-NCM (§2)
> continua só pesquisa (2ª etapa). Nada commitado.**
>
> **Documentos irmãos:** `docs/rede-pc-real.md` (§2.5 — levantamento
> prévio, esqueleto do driver e pontos de plug no xHCI) e
> `docs/hardware-real-gaps.md` (§4 Rede, §5 MMIO).
>
> **Alvo:** POCO F3 em tethering USB (Android 13, MIUI/HyperOS),
> esperado **RNDIS**, segundo candidato **CDC-NCM**. Host: OvsbK
> (kernel Rust `#![no_std]`, sem libc, polling puro, sem IRQ, sem
> threads de rede; xHCI já existe; pilha TCP/IP própria em
> `kernel/src/kernel/net.rs` com o contrato
> `ready()/mac()/send_frame()/poll_rx()` + `net::rx_frame`).

## 0. Resumo curto

O protocolo está todo mapeado abaixo com valores exatos, verificados
no código-fonte do Linux (lado host **e** lado gadget — o gadget é o
que o Android roda no celular) e na especificação [MS-RNDIS]. Não há
nenhuma incógnita de protocolo restante para o primeiro corte: o
RNDIS precisa de 3 mensagens de controle em sequência
(`INITIALIZE` → `QUERY` do MAC → `SET` do packet filter) e de um
embrulho de 44 bytes por quadro; o NCM precisa de `GET_NTB_PARAMETERS`
+ 2–3 `SET`s e de NTBs com 1 quadro cada no primeiro corte.

**O achado de desenho mais importante desta pesquisa:** o
`bulk_transfer` atual do `xhci.rs` é **síncrono e bloqueante** (espera
o Transfer Event com teto de ~30 s). Ele serve para o TX e para o
controle, mas **não pode ser usado para o RX da rede** — um bulk IN
sem dados pendentes travaria o kernel inteiro até o timeout. O RX
precisa de uma variante assíncrona nova no `xhci.rs` (enfileirar o
TRB, checar a conclusão no `poll_rx`, re-enfileirar). Isso é o único
pré-requisito de transporte que não estava no levantamento anterior.
Detalhes na §5.3.

**Ordem de implementação recomendada:** RNDIS primeiro (é o esperado
no POCO F3), NCM depois, no mesmo esqueleto de transporte. A decisão
entre os dois é feita na enumeração, pelas classes das interfaces
(§4) — o driver lê os dois.

---

## 1. RNDIS — sequência de init passo a passo

Referência de comportamento: `generic_rndis_bind()` em
`drivers/net/usb/rndis_host.c` (host) + `rndis_msg_parser()` /
`rndis_init_response()` / `gen_ndis_query_resp()` em
`drivers/usb/gadget/function/rndis.c` (gadget — o lado do Android).
A especificação [MS-RNDIS] v20140501 define os formatos; onde ela é
incompleta ou errada, o Linux é a verdade de campo (ver §1.7).

### 1.1. Canal de controle: como as mensagens viajam

Todas as mensagens de controle RNDIS vão por **transferência de
controle no EP0**, com as requisições de classe CDC:

| Requisição | `bmRequestType` | `bRequest` | `wValue` | `wIndex` | `wLength` | Dados |
|---|---|---|---|---|---|---|
| `SEND_ENCAPSULATED_COMMAND` (0x00) | `0x21` (OUT, class, interface) | `0x00` | `0x0000` | nº da interface de controle | `msg_len` | a mensagem RNDIS |
| `GET_ENCAPSULATED_RESPONSE` (0x01) | `0xA1` (IN, class, interface) | `0x01` | `0x0000` | nº da interface de controle | `1025` | a resposta RNDIS |

No `xhci.rs` isso é **um** `ctrl_transfer(slot, setup, data_pa, len,
dir_in)` por requisição, com `setup` = os 8 bytes
`[bmRequestType, bRequest, wValue_lo, wValue_hi, wIndex_lo,
wIndex_hi, wLength_lo, wLength_hi]` (o `ctrl_transfer` já monta
Setup + Data + Status TRBs; ver §5.3).

**O RPC (`rndis_command`, `rndis_host.c`):** cada comando é um
par SEND + polling de GET:

1. Atribui um `request_id` sequencial (`xid`, começa em **1**, nunca
   **0**; incrementa a cada comando; `HALT` e `RESET` não recebem
   `request_id` — ficam com 0).
2. Envia a mensagem com `SEND_ENCAPSULATED_COMMAND`.
3. Faz até **10 tentativas** de `GET_ENCAPSULATED_RESPONSE`, com
   **40 ms** entre elas; cada tentativa tem timeout de controle de
   **5 s** (`RNDIS_CONTROL_TIMEOUT_MS = 5000`).
4. Aceita a resposta quando `msg_type == (msg_type_enviado |
   0x80000000)` **e** `request_id == xid` **e** `status ==
   RNDIS_STATUS_SUCCESS (0x00000000)`. Qualquer outro status →
   erro (`-EL3RST` no Linux).
5. Durante o polling podem chegar mensagens não solicitadas, que o
   Linux trata no mesmo loop:
   - `RNDIS_MSG_INDICATE (0x00000007)` → indicação de estado
     (ex.: `MEDIA_CONNECT`/`MEDIA_DISCONNECT`, ver §1.6);
   - `RNDIS_MSG_KEEPALIVE (0x00000008)` vindo do dispositivo →
     responder na hora com `KEEPALIVE_C` por
     `SEND_ENCAPSULATED_COMMAND` (ver §1.6).
   - Qualquer outro tipo → ignorar e continuar o polling.
6. Se a resposta não vier nas 10 tentativas → timeout.

**Detalhe que decide o RX do controle no OvsbK:** se não há resposta
pronta, o dispositivo responde ao `GET_ENCAPSULATED_RESPONSE` com
**STALL** no EP0. O Linux trata `retval < 8` como "provavelmente
protocol stall, ignorar" e tenta de novo. No OvsbK, um STALL no
`ctrl_transfer` **não é erro fatal** — é "sem resposta ainda",
esperar e repetir o GET. Ponto a validar no teste: o próximo SETUP
limpa o stall do EP0 sozinho (comportamento padrão de control pipe);
se não limpar, será preciso um Reset Endpoint, primitiva que o
`xhci.rs` **não tem hoje** (ver §5.3 e §7).

**Notificação `RESPONSE_AVAILABLE`:** o dispositivo avisa que há
resposta pendente pelo endpoint **interrupt IN** com uma notificação
CDC de 8 bytes: `bmRequestType = 0xA1`, `bNotificationType = 0x01`,
`wValue = 0`, `wIndex = nº da interface de controle`, `wLength = 0`.
O Linux **ignora** essa notificação (`rndis_status` só loga) e
simplesmente faz o polling do GET — o primeiro corte do OvsbK pode
fazer exatamente o mesmo: configurar o endpoint interrupt no
`Configure Endpoint`, mas nunca enfileirar leitura nele. Alguns
dispositivos só respondem no controle depois de um poll no status
(quirk `RNDIS_DRIVER_DATA_POLL_STATUS`, só para o 2Wire HomePortal)
— o gadget Android **não** precisa disso.

Buffer de controle: `CONTROL_BUFFER_SIZE = 1025` bytes (a spec exige
mínimo de 1024 para respostas). O OvsbK precisa de um buffer estático
próprio de 1025 B (o `CTRL_BUF` do `xhci.rs` tem só 256 B por slot —
não serve para o pior caso; na prática as respostas que o driver usa
têm ≤ 30 B, mas o buffer de 1025 B é o correto).

### 1.2. Passo 0 — pré-condições (antes de qualquer mensagem RNDIS)

1. O celular foi enumerado e o `enumerate_port` marcou o slot como
   rede USB (§4): interface de comunicação RNDIS + interface de
   dados classe `0x0A`, com `bulk_out_ep` / `bulk_in_ep` /
   `int_ep_addr` guardados.
2. `Configure Endpoint` para os **3 endpoints** (bulk OUT, bulk IN,
   interrupt IN) — modelo: `storage_init` (`xhci.rs:1758`).
3. `SET_CONFIGURATION` já foi feito na enumeração (o `enumerate_port`
   faz; a função RNDIS está na configuração ativa).

### 1.3. Passo 1 — `INITIALIZE` (negocia versão e tamanho)

**Envio — `RNDIS_MSG_INIT` (24 bytes, todos `u32` little-endian):**

| Offset | Campo | Valor a enviar | Notas |
|---|---|---|---|
| 0 | `MessageType` | `0x00000002` | `RNDIS_MSG_INIT` |
| 4 | `MessageLength` | `24` (`0x18`) | tamanho total desta mensagem |
| 8 | `RequestID` | `1` (primeiro `xid`) | sequencial, nunca 0 |
| 12 | `MajorVersion` | `1` | RNDIS 1.0 |
| 16 | `MinorVersion` | `0` | RNDIS 1.0 |
| 20 | `MaxTransferSize` | `16384` (`0x4000`) | máximo que o host aceita receber num único transfer; é o tamanho do buffer RX que o host oferece. A spec diz que SHOULD ser `0x4000`. O Linux oferece o `rx_urb_size` dele; o OvsbK oferece o tamanho do seu buffer RX (recomendado: 16384). |

**Resposta — `RNDIS_MSG_INIT_C` (52 bytes):**

| Offset | Campo | Valor esperado (gadget Android/Linux) |
|---|---|---|
| 0 | `MessageType` | `0x80000002` |
| 4 | `MessageLength` | `52` |
| 8 | `RequestID` | eco do enviado |
| 12 | `Status` | `0x00000000` (`RNDIS_STATUS_SUCCESS`) |
| 16 | `MajorVersion` | `1` |
| 20 | `MinorVersion` | `0` |
| 24 | `DeviceFlags` | `0x00000001` (`RNDIS_DF_CONNECTIONLESS`) |
| 28 | `Medium` | `0x00000000` (`RNDIS_MEDIUM_802_3`) |
| 32 | `MaxPacketsPerTransfer` | `1` (gadget Linux; o host tem que aceitar ≥ 1) |
| 36 | `MaxTransferSize` | `1580` no gadget Linux (`mtu 1500 + 14 eth + 44 rndis + 22`); outro gadget visto na prática respondeu `1558` (`1500 + 14 + 44`). **É o máximo que o host pode enviar num único bulk OUT** — um quadro Ethernet (≤ 1514 B) + 44 B de cabeçalho = ≤ 1558 B sempre cabe. |
| 40 | `PacketAlignmentFactor` | `0` no gadget Linux (alinhamento 2^0 = 1); outro gadget respondeu `3` (alinhamento 8 B). O host deve alinhar pacotes concatenados no RX por `1 << n` (o Linux ignora no RX e só observa no log; no TX ele manda 1 pacote por transfer, então o alinhamento não pesa). |
| 44 | `AFListOffset` | `0` |
| 48 | `AFListSize` | `0` |

**Validação do Linux após o INIT** (`generic_rndis_bind`): se o
`MaxTransferSize` do dispositivo for menor que `hard_mtu` (MTU +
44), mas maior que 44, ele reduz o MTU; se for ≤ 44, falha. Para o
OvsbK: se o valor vier < 1558, falhar o init (o quadro Ethernet
cheio não caberia num transfer).

**Versão:** o Linux **não verifica** a versão respondida — aceita
o que vier. O host sempre oferece 1.0 e o gadget Android responde
1.0. Não há negociação de versão 1.1/2.0 no tethering Android.

### 1.4. Passo 2 — `QUERY`: ler o MAC (e o meio físico, opcional)

**Envio — `RNDIS_MSG_QUERY` (28 bytes + payload de entrada):**

| Offset | Campo | Valor |
|---|---|---|
| 0 | `MessageType` | `0x00000004` (`RNDIS_MSG_QUERY`) |
| 4 | `MessageLength` | `28 + in_len` |
| 8 | `RequestID` | próximo `xid` |
| 12 | `OID` | o OID consultado (abaixo) |
| 16 | `InformationBufferLength` (`len`) | `in_len` |
| 20 | `InformationBufferOffset` (`offset`) | `20` (o payload começa no byte 28 = 8 + 20) |
| 24 | `DeviceVcHandle` (`handle`) | `0` |

**Resposta — `RNDIS_MSG_QUERY_C` (24 bytes + payload):**

| Offset | Campo | Valor |
|---|---|---|
| 0 | `MessageType` | `0x80000004` |
| 4 | `MessageLength` | `24 + len` |
| 8 | `RequestID` | eco |
| 12 | `Status` | `0x00000000` |
| 16 | `InformationBufferLength` (`len`) | tamanho do payload |
| 20 | `InformationBufferOffset` (`offset`) | `16` no gadget (payload no byte 24 = 8 + 16) |

O payload da resposta está em `8 + offset` a partir do início da
mensagem. O Linux valida: `offset` e `len` dentro do buffer e, quando
o tamanho esperado é conhecido, `len == esperado` (senão erro).

**OIDs que o Linux consulta no bind (ordem exata):**

| # | OID | Valor | `in_len` enviado | Resposta esperada | Obrigatório? |
|---|---|---|---|---|---|
| 1 | `RNDIS_OID_GEN_PHYSICAL_MEDIUM` | `0x00010202` | `4` | `u32`: `0` = unspecified (o gadget responde 0); `1` = wireless LAN | **Não** — se falhar, o Linux assume `UNSPECIFIED` e segue. O bind do Linux ainda rejeita se o meio for wireless e a flag exigir não-wireless (não é o caso do tethering). |
| 2 | `RNDIS_OID_802_3_PERMANENT_ADDRESS` | `0x01010101` | **`48`** | **6 bytes = o MAC** | **Sim** — se falhar, o bind falha. |

**O `in_len = 48` do MAC não é erro de digitação.** O Linux envia
48 bytes de payload de entrada junto com o QUERY do endereço
permanente (comentário no código: requisito não documentado que a
Microsoft adicionou para o ActiveSync — o payload de entrada tem
que ter pelo menos o tamanho da resposta esperada). O gadget ignora
o conteúdo (só valida que `BufLength`/`BufOffset` não estourem
`RNDIS_MAX_TOTAL_SIZE` = 1558). Para o OvsbK: enviar o QUERY com
`msg_len = 28 + 48 = 76`, `len = 48`, `offset = 20`, e 48 bytes
zerados depois do byte 28. A resposta traz `len = 6` e o MAC nos
6 bytes do payload. **É esse MAC que alimenta `netdev::mac()` e o
`CFG.mac`.**

**Outros OIDs úteis (o gadget Android os suporta — ver lista de
suporte na §1.5; o Linux não os consulta no bind, mas o OvsbK pode
consultar no diagnóstico):**

| OID | Valor | Resposta |
|---|---|---|
| `RNDIS_OID_GEN_SUPPORTED_LIST` | `0x00010101` | lista de `u32` com todos os OIDs suportados |
| `RNDIS_OID_GEN_MAXIMUM_FRAME_SIZE` | `0x00010106` | `u32` = MTU do gadget (1500) |
| `RNDIS_OID_GEN_LINK_SPEED` | `0x00010107` | `u32` em unidades de 100 bps (o gadget responde `params->speed`; 0 se desconectado) |
| `RNDIS_OID_GEN_MEDIA_CONNECT_STATUS` | `0x00010114` | `u32`: `0` = conectado, `1` = desconectado |
| `RNDIS_OID_GEN_MAXIMUM_TOTAL_SIZE` | `0x00010111` | `u32` = 1558 (`RNDIS_MAX_TOTAL_SIZE`) |
| `RNDIS_OID_GEN_VENDOR_ID` | `0x0001010C` | `u32` vendor ID do gadget |
| `RNDIS_OID_GEN_VENDOR_DESCRIPTION` | `0x0001010D` | string |
| `RNDIS_OID_GEN_CURRENT_PACKET_FILTER` | `0x0001010E` | `u32` = filtro atual (leitura do que foi setado) |
| `RNDIS_OID_802_3_CURRENT_ADDRESS` | `0x01010102` | 6 bytes = MAC atual (igual ao permanente no gadget) |

**OIDs que o gadget NÃO suporta** (respondem
`RNDIS_STATUS_NOT_SUPPORTED = 0xC00000BB`): qualquer OID fora da
lista da §1.5 — em particular `OID_GEN_MAXIMUM_SEND_PACKETS`,
OIDs 802.11 e os de power management (`OID_PNP_*`, só compilados
com `RNDIS_PM`, que não é o padrão). Não consultar OIDs de
estatística no caminho normal.

### 1.5. O que o gadget Android aceita/recusa (lado do celular)

Verificado em `drivers/usb/gadget/function/rndis.c` — é o mesmo
código que roda no kernel Android (o gadget RNDIS do Android é o
`f_rndis` + `rndis.c` do Linux; a única parte específica do Android
é a configuração via ConfigFS e o `rndis0` + DHCP/NAT em userspace).

**Lista de OIDs suportados (`oid_supported_list`):**
`GEN_SUPPORTED_LIST`, `GEN_HARDWARE_STATUS`,
`GEN_MEDIA_SUPPORTED`, `GEN_MEDIA_IN_USE`,
`GEN_MAXIMUM_FRAME_SIZE`, `GEN_LINK_SPEED`,
`GEN_TRANSMIT_BLOCK_SIZE`, `GEN_RECEIVE_BLOCK_SIZE`,
`GEN_VENDOR_ID`, `GEN_VENDOR_DESCRIPTION`,
`GEN_VENDOR_DRIVER_VERSION`, `GEN_CURRENT_PACKET_FILTER`,
`GEN_MAXIMUM_TOTAL_SIZE`, `GEN_MEDIA_CONNECT_STATUS`,
`GEN_PHYSICAL_MEDIUM`, `GEN_XMIT_OK`, `GEN_RCV_OK`,
`GEN_XMIT_ERROR`, `GEN_RCV_ERROR`, `GEN_RCV_NO_BUFFER`,
`802_3_PERMANENT_ADDRESS`, `802_3_CURRENT_ADDRESS`,
`802_3_MULTICAST_LIST`, `802_3_MAC_OPTIONS`,
`802_3_MAXIMUM_LIST_SIZE`, `802_3_RCV_ERROR_ALIGNMENT`,
`802_3_XMIT_ONE_COLLISION`, `802_3_XMIT_MORE_COLLISIONS`.
(Opcionais de estatística detalhada só com `RNDIS_OPTIONAL_STATS`,
desligado por padrão.)

**Respostas do gadget, ponto a ponto:**

- `INITIALIZE` → `INIT_C` com `MaxPacketsPerTransfer = 1`,
  `MaxTransferSize = mtu + 14 + 44 + 22` (= 1580 p/ MTU 1500),
  `PacketAlignmentFactor = 0`, `DeviceFlags = CONNECTIONLESS`,
  `Medium = 802.3`. O gadget **não valida** o `MaxTransferSize`
  oferecido pelo host.
- `QUERY` → resposta com `InformationBufferOffset = 16`; OID
  desconhecido → `Status = NOT_SUPPORTED`, `len = 0`.
- `SET` → aceita `OID_GEN_CURRENT_PACKET_FILTER` (guarda o filtro
  e, quando ele fica diferente de zero, o estado vai para
  `RNDIS_DATA_INITIALIZED` — é o SET que **liga o recebimento**)
  e `OID_802_3_MULTICAST_LIST`; qualquer outro OID de SET →
  `NOT_SUPPORTED`.
- `KEEPALIVE` do host → `KEEPALIVE_C` com `SUCCESS` (o gadget
  **nunca inicia** KEEPALIVE sozinho; só responde).
- `RESET` → `RESET_C` com `Status = SUCCESS`,
  `AddressingReset = 1`, e drena a fila de respostas.
- `HALT` → sem resposta; estado volta a `UNINITIALIZED`, carrier
  off.
- O gadget sinaliza conexão/desconexão do meio com
  `RNDIS_MSG_INDICATE` (`MEDIA_CONNECT 0x4001000B` /
  `MEDIA_DISCONNECT 0x4001000C`) quando o tethering sobe/desce
  (`rndis_signal_connect/disconnect`).
- **Versão:** RNDIS **1.0** apenas, nos dois lados.
- **KEEPALIVE do host não é exigido** pelo gadget. O Windows manda
  a cada 5 s; o Linux nunca manda (só responde ao do dispositivo);
  o Android funciona com os dois. Primeiro corte do OvsbK: **não
  enviar KEEPALIVE** (ver §1.6).
- **MTU do gadget:** 1500 (`params->dev->mtu` — o `rndis0` do
  Android tem MTU 1500).

### 1.6. Passo 3 — `SET` do packet filter (liga o recebimento)

**Envio — `RNDIS_MSG_SET` (28 bytes + 4 bytes de payload = 32):**

| Offset | Campo | Valor |
|---|---|---|
| 0 | `MessageType` | `0x00000005` (`RNDIS_MSG_SET`) |
| 4 | `MessageLength` | `32` (`4 + 28`) |
| 8 | `RequestID` | próximo `xid` |
| 12 | `OID` | `0x0001010E` (`RNDIS_OID_GEN_CURRENT_PACKET_FILTER`) |
| 16 | `InformationBufferLength` (`len`) | `4` |
| 20 | `InformationBufferOffset` (`offset`) | `20` (payload no byte 28) |
| 24 | `DeviceVcHandle` | `0` |
| 28 | payload | `u32` LE com o filtro |

**Filtro (`RNDIS_DEFAULT_FILTER`, o do Linux) = `0x0000002D`:**

| Bit | Nome | Valor |
|---|---|---|
| 0 | `RNDIS_PACKET_TYPE_DIRECTED` | `0x00000001` |
| 2 | `RNDIS_PACKET_TYPE_ALL_MULTICAST` | `0x00000004` |
| 3 | `RNDIS_PACKET_TYPE_BROADCAST` | `0x00000008` |
| 5 | `RNDIS_PACKET_TYPE_PROMISCUOUS` | `0x00000020` |

(DIRECTED + BROADCAST são os que o DHCP/ARP/IP precisam;
ALL_MULTICAST + PROMISCUOUS o Linux inclui por padrão. Um filtro
**zero desliga o recebimento** — o gadget só entrega pacotes
depois de um SET com filtro ≠ 0.)

**Resposta — `RNDIS_MSG_SET_C` (16 bytes):** `MessageType =
0x80000005`, `MessageLength = 16`, `RequestID` (eco), `Status =
0x00000000`.

Depois deste SET com sucesso, `READY = true` e o DHCP (`dhcp_run`)
pode rodar por cima. **Ordem completa do init:**

```
Configure Endpoint (bulk OUT + bulk IN + int IN)
  → INITIALIZE (1.0, MaxTransferSize = 16384)
  → QUERY OID_GEN_PHYSICAL_MEDIUM (opcional, tolerar falha)
  → QUERY OID_802_3_PERMANENT_ADDRESS (in_len 48) → MAC
  → SET OID_GEN_CURRENT_PACKET_FILTER = 0x2D
  → READY
```

**Mensagens que o primeiro corte NÃO precisa enviar:**
`KEEPALIVE` (o gadget não exige; só responder se ele mandar um —
ver abaixo), `RESET` (só em recuperação de erro), `HALT` (só ao
desligar/desconectar; sem resposta esperada).

**Mensagens que podem chegar sem serem pedidas (via
`GET_ENCAPSULATED_RESPONSE` durante o polling do RPC):**

| `msg_type` | O que fazer |
|---|---|
| `RNDIS_MSG_INDICATE (0x00000007)` | Ler `Status` (offset 12): `0x4001000B` = media connect → link up; `0x4001000C` = media disconnect → link down. Qualquer outro status → ignorar (só logar). Formato: `MessageType, MessageLength, Status, StatusBufferLength, StatusBufferOffset` (+ 8 bytes de campos de diagnóstico que o Linux ignora). |
| `RNDIS_MSG_KEEPALIVE (0x00000008)` | Responder com `KEEPALIVE_C` por `SEND_ENCAPSULATED_COMMAND`: `MessageType = 0x80000008`, `MessageLength = 16`, `RequestID` = o mesmo que veio, `Status = 0`. O Linux faz isso dentro do loop de polling do `rndis_command`. |

### 1.7. [MS-RNDIS] vs o que o Linux realmente faz

A especificação [MS-RNDIS] v20140501 define os formatos das
mensagens e os OIDs — e é a fonte dos números desta seção. Mas ela
é **incompleta** (o próprio cabeçalho do `rndis_host.c` avisa):

- **Power management** depende de informação espalhada por outras
  documentações, incompleta ou incorreta até lá.
- **Requisitos não documentados**, como o payload de 48 bytes no
  QUERY do MAC (§1.4) e a necessidade de "lixo" em algumas
  mensagens control-OUT (só para ActiveSync, não para o gadget
  Android).
- **O fluxo `RESPONSE_AVAILABLE`** não é explicado de forma
  utilizável na spec — o comportamento real (polling do GET, STALL
  quando não há resposta) vem do código do Linux.
- A spec diz que o `MaxTransferSize` do host SHOULD ser `0x4000`;
  o Linux oferece menos (o `rx_urb_size` dele) e funciona — o
  valor exato não é fiscalizado pelo gadget.
- Um exemplo capturado na prática (uTasker) mostra um
  `INIT_CMPLT` com `MaxTransferSize = 0x616` (1558) e
  `PacketAlignmentFactor = 3`, e observa que o documento da
  Microsoft erra um `MessageLength` (sugere 30 bytes onde o
  correto são 52). **Os valores desta pesquisa seguem o código do
  Linux (host + gadget), não o texto da spec, sempre que os dois
  divergem.**

### 1.8. Dados — `RNDIS_PACKET_MSG` (44 bytes) e o batch no bulk IN

**Formato de cada pacote (todos `u32` LE; offsets a partir do byte 0
da mensagem):**

| Offset | Campo | TX (host → celular) | RX (celular → host) |
|---|---|---|---|
| 0 | `MessageType` | `0x00000001` (`RNDIS_MSG_PACKET`) | tem que ser `0x00000001`, senão descartar o resto do transfer |
| 4 | `MessageLength` | `44 + data_len` (+ pad p/ alinhamento, se houver) | tamanho total desta mensagem dentro do transfer |
| 8 | `DataOffset` | `36` (`44 − 8`) | lido da mensagem |
| 12 | `DataLength` | tamanho do quadro Ethernet | tamanho do quadro Ethernet |
| 16 | `OOBDataOffset` | `0` | ignorar (o Linux só valida os campos de dados) |
| 20 | `OOBDataLength` | `0` | ignorar |
| 24 | `NumOOBDataElements` | `0` | ignorar |
| 28 | `PerPacketInfoOffset` | `0` | ignorar |
| 32 | `PerPacketInfoLength` | `0` | ignorar |
| 36 | `VcHandle` | `0` | ignorar |
| 40 | `Reserved` | `0` | ignorar |

**Regra de ouro dos offsets:** `DataOffset` é medido **a partir do
byte 8** (depois de `MessageType` + `MessageLength`), não do byte 0.
O quadro Ethernet começa em `8 + DataOffset` (= byte 44 quando
`DataOffset = 36`) e tem `DataLength` bytes. O Linux valida no RX
(`rndis_rx_fixup`):
`msg_type == PACKET`, `len_do_transfer >= msg_len`,
`data_offset + data_len + 8 <= msg_len`, sem overflow de `u32`.

**TX (`rndis_tx_fixup`):** 1 quadro Ethernet por transfer (o Linux
não agrega no TX). Cabeçalho zerado, `msg_type = 1`,
`msg_len = 44 + len`, `data_offset = 36`, `data_len = len`, resto 0.
**Sem ZLP** (comentário no código: "host must not write zlps") —
o dispositivo sabe o fim do transfer pelo `msg_len`; se o transfer
tiver tamanho múltiplo exato do MPS (512), não se envia ZLP.

**RX — vários pacotes concatenados num mesmo bulk IN
(`rndis_rx_fixup`):** o dispositivo pode empilhar vários
`RNDIS_PACKET_MSG` num único transfer (até `MaxTransferSize`). O
desembrulhamento é um loop:

```
p = início do buffer; restante = bytes recebidos
enquanto restante > 0:
    ler msg_type, msg_len, data_offset, data_len (LE)
    validar (tabela acima); se inválido: contar erro e parar
    quadro = bytes [p + 8 + data_offset, + data_len)
    entregar quadro a net::rx_frame(ptr, len)
    se data_len cobre o resto do buffer (último pacote): parar
    senão: p += msg_len; restante -= msg_len; repetir
```

Detalhes do Linux que valem copiar como regra: o gadget responde
`MaxPacketsPerTransfer = 1`, então na prática o POCO F3 manda 1
pacote por transfer — mas o loop tem que existir, porque outro
dispositivo RNDIS (ou o mesmo, sob carga) pode agregar; o Linux
conta `rx_frame_errors` e descarta o transfer inteiro se o primeiro
pacote for inválido. O `poll_rx` tem que desembrulhar **todos** os
pacotes do transfer antes de re-enfileirar o próximo bulk IN.

**Tamanhos:** quadro Ethernet ≤ 1514 B + 44 B = ≤ 1558 B por
pacote; transfer RX de até `MaxTransferSize` oferecido (16384).
Buffer RX recomendado: **16 KiB** (cobre agregação com folga; é o
mínimo que o Linux usa quando o dispositivo pede agregação, e é o
`CDC_NCM_NTB_DEF_SIZE_RX` do NCM — um só tamanho serve aos dois
protocolos).

---

## 2. CDC-NCM — NTB + controle

Referência: `drivers/net/usb/cdc_ncm.c` + `cdc_ncm.h` (host) e
`include/uapi/linux/usb/cdc.h` (estruturas e códigos). A
especificação é a USB CDC NCM 1.0 (`NCM10`, USB-IF); os formatos
abaixo foram verificados no código do Linux, que espelha a spec.

### 2.1. Descritores e endpoints (o que a enumeração precisa achar)

- Interface de **comunicação**: classe `0x02`, subclasse `0x0D`
  (NCM), protocolo `0x00`. Altsetting 0 (a única do NCM — não há
  altsetting MBIM aqui; MBIM é outro protocolo, fora de escopo).
- Interface de **dados**: classe `0x0A` (CDC Data), com **2
  altsettings**: alt **0 sem endpoints** (idle) e alt **1 com
  bulk OUT + bulk IN**.
- Descritores funcionais CDC na interface de comunicação (tipo
  `0x24`, lidos do `extra` da interface):
  - **Header** (subtipo `0x00`, 5 B): `bcdCDC`.
  - **Union** (subtipo `0x06`, 5 B): `bMasterInterface0` (a de
    comunicação), `bSlaveInterface0` (a de dados). Se não houver
    Union, usar o IAD (2 interfaces, a de dados é
    `controle + 1`).
  - **Ethernet** (subtipo `0x0F`, 13 B): `iMACAddress` (índice da
    string com o MAC), `bmEthernetStatistics` (LE32),
    `wMaxSegmentSize` (LE16 — o MTU máximo do dispositivo),
    `wNumberMCFilters`, `bNumberPowerFilters`.
  - **NCM** (subtipo `0x1A`, 6 B): `bcdNcmVersion` (LE16),
    `bmNetworkCapabilities` (bits na §2.2).
- IAD (tipo `0x0B`, 8 B): `bFirstInterface`, `bInterfaceCount = 2`,
  `bFunctionClass = 0x02`, `bFunctionSubClass = 0x0D`,
  `bFunctionProtocol = 0x00`.
- Endpoint interrupt IN na interface de comunicação (notificações,
  §2.5) + bulk OUT/IN na interface de dados (alt 1).

**O MAC no NCM não vem de QUERY — vem de string USB.** O
`usbnet_get_ethernet_addr` lê a string cujo índice é
`iMACAddress` (GET_DESCRIPTOR de string via EP0) e decodifica
**12 caracteres hex ASCII** → 6 bytes. Ex.: string `"001A2B3C4D5E"`
→ MAC `00:1A:2B:3C:4D:5E`. Se a string não tiver 12 caracteres
hex, falha.

### 2.2. Mensagens de controle CDC (todas no EP0, `wIndex` = nº da interface de controle)

| Requisição | Código | `bmRequestType` | `wValue` | Dados |
|---|---|---|---|---|
| `GET_NTB_PARAMETERS` | `0x80` | `0xA1` (IN) | `0` | **28 bytes** de volta (`usb_cdc_ncm_ntb_parameters`, §2.3) — **obrigatório**; se falhar, o bind falha |
| `SET_NTB_FORMAT` | `0x84` | `0x21` (OUT) | `0` = 16-bit, `1` = 32-bit | nenhum |
| `SET_NTB_INPUT_SIZE` | `0x86` | `0x21` (OUT) | `0` | **4 bytes** LE = `dwNtbInMaxSize` escolhido |
| `GET_MAX_DATAGRAM_SIZE` | `0x87` | `0xA1` (IN) | `0` | 2 bytes LE de volta |
| `SET_MAX_DATAGRAM_SIZE` | `0x88` | `0x21` (OUT) | `0` | 2 bytes LE |
| `GET_CRC_MODE` | `0x89` | `0xA1` (IN) | `0` | 1 byte de volta |
| `SET_CRC_MODE` | `0x8A` | `0x21` (OUT) | `0` = CRC não anexado, `1` = CRC anexado | nenhum |
| `SET_ETHERNET_PACKET_FILTER` | `0x43` | `0x21` (OUT) | filtro (§2.5) | nenhum |
| `GET_NET_ADDRESS` / `SET_NET_ADDRESS` | `0x81` / `0x82` | `0xA1` / `0x21` | `0` | 6 bytes (só se `NCAP_NET_ADDRESS`) |

Bits de `bmNetworkCapabilities` (descritor funcional NCM):
`ETH_FILTER = 0x01`, `NET_ADDRESS = 0x02`, `ENCAP_COMMAND = 0x04`,
`MAX_DATAGRAM_SIZE = 0x08`, `CRC_MODE = 0x10`, `NTB_INPUT_SIZE = 0x20`.
Cada `SET_*` opcional só é enviado se o bit correspondente estiver
ligado (o Linux ignora o erro se o `SET` falhar — só o
`GET_NTB_PARAMETERS` é fatal).

### 2.3. `GET_NTB_PARAMETERS` — a estrutura de 28 bytes

Todos os campos little-endian, na ordem:

| Offset | Campo | Tamanho | Significado |
|---|---|---|---|
| 0 | `wLength` | u16 | `28` |
| 2 | `bmNtbFormatsSupported` | u16 | bit 0 = NTB16, bit 1 = NTB32 |
| 4 | `dwNtbInMaxSize` | u32 | maior NTB que o dispositivo manda (RX do host) |
| 8 | `wNdpInDivisor` | u16 | divisor de alinhamento dos datagramas no RX |
| 10 | `wNdpInPayloadRemainder` | u16 | resto do alinhamento no RX |
| 12 | `wNdpInAlignment` | u16 | alinhamento do NDP no RX |
| 14 | `wPadding1` | u16 | reservado |
| 16 | `dwNtbOutMaxSize` | u32 | maior NTB que o dispositivo aceita (TX do host); `0` = sem limite declarado (o Linux usa 65536) |
| 20 | `wNdpOutDivisor` | u16 | divisor de alinhamento dos datagramas no TX |
| 22 | `wNdpOutPayloadRemainder` | u16 | resto do alinhamento no TX |
| 24 | `wNdpOutAlignment` | u16 | alinhamento do NDP no TX |
| 26 | `wNtbOutMaxDatagrams` | u16 | máx. de datagramas por NTB de saída; `0` = sem limite (o Linux usa 40) |

**Regras de sanidade do Linux** (`cdc_ncm_fix_modulus`, copiar
como regra): divisor e alinhamento têm que ser potência de 2, ≥ 4
e < `tx_max`; resto tem que ser < divisor; fora disso, usar os
padrões (divisor 4, alinhamento 4, resto 0). E o resto do TX é
reajustado: `tx_remainder = (wNdpOutPayloadRemainder − 14) &
(tx_modulus − 1)` (o −14 é o cabeçalho Ethernet).

### 2.4. Sequência de init NCM (ordem exata do `cdc_ncm_bind_common`)

1. Parsear os descritores funcionais da interface de comunicação
   (Union → interface de dados; Ethernet + NCM obrigatórios).
2. `SetInterface(dados, alt 1)` e depois `SetInterface(dados,
   alt 0)` — o "toggle" força um reset da interface de dados em
   firmwares que não resetam direito. (Ver §5.3: o `xhci.rs` não
   tem `set_interface` — é um pré-requisito novo, pequeno.)
   Pausa de **10–20 ms** (o Linux dorme; no OvsbK, um deadline).
3. `cdc_ncm_init` (**com a interface de dados em alt 0** — a spec
   exige que `SET_NTB_FORMAT` só seja enviado com alt 0):
   a. `GET_NTB_PARAMETERS` → guarda os 28 bytes (fatal se falhar).
   b. Se `bmNetworkCapabilities & CRC_MODE`: `SET_CRC_MODE` com
      `wValue = 0` (`CRC_NOT_APPENDED` — sem CRC nos datagramas).
   c. Formato: **16-bit por padrão** (`is_ndp16 = 1`). Se o
      dispositivo suporta NTB32 **e** o driver preferir 32-bit,
      `SET_NTB_FORMAT` com `wValue = 1`; senão, enviar
      `SET_NTB_FORMAT` com `wValue = 0` explicitamente quando os
      dois formatos são suportados. Se o `SET_NTB_FORMAT` falhar,
      cair para 16-bit.
   d. Inicializar: `rx_max = dwNtbInMaxSize`,
      `tx_max = dwNtbOutMaxSize`, `tx_remainder/divisor/alinhamento`
      dos campos OUT, `tx_max_datagrams` (0 ou > 40 → 40).
4. `SetInterface(dados, alt 1)` — agora a interface de dados tem
   os endpoints bulk ativos.
5. Coletar endpoints (bulk IN/OUT da dados alt 1; interrupt IN da
   comunicação). Sem bulk IN ou OUT → falha.
6. Ler o MAC da string `iMACAddress` do descritor Ethernet.
7. `cdc_ncm_setup`:
   a. `rx_max = min(16384, dwNtbInMaxSize)`,
      `tx_max = min(16384, dwNtbOutMaxSize)` — o Linux é
      conservador no início (16384 = `CDC_NCM_NTB_DEF_SIZE_*`).
      Se `rx_max` mudar, avisar o dispositivo com
      `SET_NTB_INPUT_SIZE` (4 bytes LE). Se `tx_max` for múltiplo
      exato do MPS do bulk OUT e diferente do anunciado, somar 1
      (evita o ZLP — ver §2.6).
   b. Sanear divisor/alinhamento/resto (§2.3).
   c. `SET_MAX_DATAGRAM_SIZE` (só se `NCAP_MAX_DATAGRAM_SIZE`):
      ler o atual com GET, e se for diferente do escolhido
      (padrão: `min(wMaxSegmentSize do descritor Ethernet, 8192)`,
      mínimo 1514), escrever o novo. O MTU efetivo é
      `max_datagram_size − 14`.
8. `READY = true`. O DHCP roda por cima igual ao RNDIS.

**Valores padrão do Linux (usar os mesmos):** NTB TX/RX inicial
16384, máximo 65536, mínimo 2048; `MaxDatagramSize` padrão 8192,
mínimo 1514; até 40 datagramas por NTB; timer de coalescing de TX
400 µs (o primeiro corte do OvsbK **não precisa** do timer —
ver §2.6).

### 2.5. Notificações NCM (interrupt IN, interface de comunicação)

| Notificação | Código | `wValue` / dados |
|---|---|---|
| `NETWORK_CONNECTION` | `0x00` | `wValue`: `0` = link down, `1` = link up. O Linux só reage se o estado mudar. |
| `CONNECTION_SPEED_CHANGE` | `0x2A` | 8 bytes após o cabeçalho de 8 B: `DLBitRate` (LE32) + `ULBitRate` (LE32), em bps. Pode vir **dividida em dois transfers de 8 bytes** (o Linux junta com um flag `EVENT_STS_SPLIT`). |
| `RESPONSE_AVAILABLE` (`0x01`) | — | **não é usada pelo NCM**. |

`SET_ETHERNET_PACKET_FILTER` (0x43, só se `NCAP_ETH_FILTER`):
`wValue` = `DIRECTED (0x04) | BROADCAST (0x08)` + `PROMISCUOUS
(0x01)` se promíscuo + `ALL_MULTICAST (0x02)` se multicast.
**Atenção: os bits do filtro CDC são diferentes dos do RNDIS**
(RNDIS: DIRECTED=0x01, ALL_MCAST=0x04, BROADCAST=0x08,
PROMISC=0x20; CDC: PROMISC=0x01, ALL_MCAST=0x02, DIRECTED=0x04,
BROADCAST=0x08, MCAST filtrado=0x10). Não trocar as tabelas.

### 2.6. NTB — montar (TX) e desembrulhar (RX)

#### NTH16 (12 bytes) / NTH32 (16 bytes) — cabeçalho do NTB

| Offset | NTH16 | NTH32 |
|---|---|---|
| 0 | `dwSignature` = `0x484D434E` (`"NCMH"`) | `dwSignature` = `0x686D636E` (`"ncmh"`) |
| 4 | `wHeaderLength` = `12` | `wHeaderLength` = `16` |
| 6 | `wSequence` (incrementa a cada NTB enviado; o RX só loga falha de sequência, não descarta) | igual |
| 8 | `wBlockLength` (LE16 — tamanho total do NTB) | `dwBlockLength` (LE32, offset 8) |
| 10 | `wNdpIndex` (LE16 — offset do primeiro NDP a partir do início do NTB; ≥ 12) | `dwNdpIndex` (LE32, offset 12; ≥ 16) |

#### NDP16 (8 B + DPEs) / NDP32 (16 B + DPEs) — tabela de datagramas

| Campo | NDP16 | NDP32 |
|---|---|---|
| `dwSignature` | `0x304D434E` (`"NCM0"`, sem CRC) ou `0x314D434E` (`"NCM1"`, com CRC) | `0x306D636E` (`"ncm0"`) ou `0x316D636E` (`"ncm1"`) |
| `wLength` | LE16 — tamanho total do NDP (cabeçalho + todos os DPEs **incluindo o terminador nulo**); mínimo `0x10` (16) | LE16 — mínimo `0x20` (32) |
| `wNextNdpIndex` | LE16 — offset do próximo NDP, `0` se último | `dwNextNdpIndex` LE32 (offset 8) |
| (NDP32) | — | `wReserved6` (offset 4), `dwReserved12` (offset 12) |
| DPE | `wDatagramIndex` (LE16) + `wDatagramLength` (LE16), 4 B cada | `dwDatagramIndex` (LE32) + `dwDatagramLength` (LE32), 8 B cada |

A lista de DPEs termina com uma entrada **nula** (`index = 0,
length = 0`); tudo depois da primeira entrada nula é ignorado
(NCM §3.7 — o Linux para o loop nela). Pode haver **vários NDPs**
encadeados por `wNextNdpIndex` (o Linux segue até 50 NDPs).

#### TX — NTB de saída com 1 quadro Ethernet (primeiro corte)

O Linux agrega vários quadros e usa timer; o primeiro corte do
OvsbK manda **1 quadro por NTB, imediatamente**, que é correto e
mais simples (o dispositivo aceita NTBs de 1 datagrama — é o caso
degenerado do protocolo):

```
offset 0:  NTH16: sign "NCMH", header_len 12, seq++, block_len (preencher no fim), ndp_index = ?
offset 12: quadro Ethernet (len bytes)
           pad com zeros até o próximo múltiplo de wNdpOutDivisor com resto wNdpOutPayloadRemainder
           (alinhar a cauda: align = ALIGN(len_atual, divisor) - len_atual + resto)
offset X:  NDP16: sign "NCM0", wLength = 16, wNextNdpIndex = 0,
                  dpe[0] = { index = 12, length = len_do_quadro },
                  dpe[1] = { index = 0, length = 0 }   (terminador)
wNdpIndex do NTH = X
wBlockLength do NTH = X + 16
```

Detalhes do Linux que valem como regra: o NDP vai **depois** dos
datagramas (não antes); o offset do NDP é alinhado por
`wNdpOutAlignment` (mínimo 4); se o tamanho final do NTB for
múltiplo exato do MPS do bulk OUT (512), **adicionar 1 byte de
pad** (força short packet — sem isso o dispositivo fica esperando
o resto do transfer); o Linux ainda preenche o NTB com zeros até
`tx_max` quando o conteúdo passa de `min_tx_pkt` — o primeiro
corte **não precisa** desse preenchimento (só o pad de 1 byte
quando `len % 512 == 0`).
Tamanho total do NTB de 1 quadro: `12 + 1514 + pad + 16` ≤ ~1550 B
— cabe no buffer TX de 2 KiB com folga; o `tx_max` negociado
(16384) só limita o máximo.

#### RX — desembrulhar os datagramas de um NTB de entrada

Regras de validação do Linux (`cdc_ncm_rx_verify_nth16/ndp16`,
`cdc_ncm_rx_fixup`):

1. NTB tem que ter pelo menos `sizeof(NTH) + sizeof(NDP)`.
2. Assinatura do NTH tem que ser `"NCMH"` (ou `"ncmh"` p/ 32-bit);
   `wBlockLength ≤ rx_max` (senão descartar o NTB inteiro).
3. `wNdpIndex` aponta o primeiro NDP (≥ 12 p/ NTH16, ≥ 16 p/
   NTH32).
4. NDP: `wLength ≥ 0x10` (16-bit) ou `≥ 0x20` (32-bit); nº de
   datagramas = `(wLength − sizeof(NDP)) / sizeof(DPE) − 1` (o −1
   é o terminador nulo); assinatura tem que ser `"NCM0"` (o Linux
   só aceita NOCRC — com `SET_CRC_MODE` desligado, o dispositivo
   não manda CRC; um NDP `"NCM1"` é tratado como erro de NDP).
5. Para cada DPE: se `index == 0` ou `length == 0` → fim da lista
   (se for o primeiro, NTB vazio → erro); validar
   `offset + len ≤ len_do_NTB`, `len ≤ rx_max`, `len ≥ 14`
   (ETH_HLEN); copiar os `len` bytes a partir de `offset` e
   entregar a `net::rx_frame`.
6. Seguir `wNextNdpIndex` se ≠ 0 (cadeia de NDPs).
7. Um NTB pode trazer **vários** datagramas — o loop entrega
   todos antes de re-enfileirar o próximo bulk IN.

---

## 3. Android em tethering — o que o POCO F3 faz na prática

### 3.1. RNDIS é o padrão; NCM é a exceção (Pixel 6+)

O Android usa **RNDIS por padrão na imensa maioria dos aparelhos
não-Pixel** — é o que o Linux atende com `rndis_host`. A exceção
conhecida é o **Pixel 6 e mais novos**, que migraram o tethering
para **CDC-NCM** (o padrão aberto; o Android 12+ abriu essa porta
para outros fabricantes). O POCO F3 é de 2021, firmware de
fabricante (MIUI/HyperOS) — o esperado é **RNDIS**, mas CDC-NCM
não está descartado até ver o aparelho (ver §3.3). CDC-ECM **não**
é o que o Android apresenta para tethering.

Evidência indireta (não é prova do aparelho dele): aparelhos
Xiaomi em tethering aparecem para o host como dispositivo
"Mi/Redmi series (RNDIS)" (USB ID `2717:ff80` na base usb-ids, em
relato de fórum), e guias de OpenWrt/Linux tratam o tethering
Android como RNDIS com `rndis_host` + DHCP em `192.168.42.x`.

### 3.2. DHCP, faixa de IP e comportamento do servidor

Verificado no código AOSP (`Tethering/src/android/net/ip/IpServer.java`):

- O tethering USB (RNDIS) usa o prefixo **`192.168.42.0/24`**
  (`USB_NEAR_IFACE_ADDR = "192.168.42.129"` — o endereço do
  próprio celular na rede USB, ou seja, o **gateway**; o cliente
  recebe outro endereço da mesma /24). O servidor DHCP do celular
  entrega IP + máscara /24 + gateway (opção 3) + DNS (opção 6).
- O tethering NCM usa a lista `NCM_PREFIXES` =
  `192.168.42.0/24`, `192.168.51.0/24`, `192.168.52.0/24`,
  `192.168.53.0/24` (o primeiro é o 42; os outros são fallback
  caso o 42 conflite com a rede upstream).
- Lease DHCP: **`3600` segundos** (`DHCP_LEASE_TIME_SECS`).
- O hotspot Wi-Fi, desde o Android 9, usa prefixo **aleatório**
  a cada ativação — isso **não** vale para o tethering USB, que
  mantém o 42 fixo como primeira escolha.
- Um `DHCPDECLINE` do cliente pode fazer o servidor trocar de
  prefixo (`changePrefixOnDecline`) — o cliente DHCP do OvsbK
  não deve enviar DECLINE sem motivo.

**O que vale para o OvsbK:** nada de endereço fixo — o `dhcp_run`
existente já faz DISCOVER/OFFER/REQUEST/ACK e usa o que o celular
entregar. Confirmar no teste (R4) que o gateway usado veio da
opção 3 do DHCP do celular (tipicamente `192.168.42.129`), **não**
do fallback `10.0.2.2` do slirp (`net.rs:1468`). E atenção à
ressalva conhecida: o `dhcp_run` só tenta **uma vez por boot**
(`dhcp_tried`) — se o tethering for ligado depois do boot, não há
retry até rebootar (documentado em `rede-pc-real.md` §6; o
tethering tem que estar ligado antes do `nettest`).

### 3.3. Como confirmar no aparelho (R1) se é RNDIS ou NCM

No Gentoo, com o POCO F3 espetado numa porta USB 3.0 (azul) e o
tethering USB ligado:

```bash
lsusb -v          # ver as interfaces do celular (classes abaixo)
dmesg | grep -i -E "rndis|cdc_ncm|usb0"   # o driver que o Linux amarrou
ip addr show      # a interface (usb0 / enx...) e o IP 192.168.42.x
```

- `dmesg` diz direto: `rndis_host ... register 'rndis_host'`
  vs `cdc_ncm ...`.
- No `lsusb -v`, RNDIS aparece como interface de comunicação
  `E0/01/03`, `EF/04/01` ou `02/02/FF` + interface de dados
  classe `0x0A`; NCM aparece como `02/0D/00` + `0x0A`.
- **Ligar o tethering re-enumera o celular**: com o tethering
  desligado ele aparece como MTP/ADB (outra função USB); ao
  ligar, o gadget troca de função e o dispositivo re-enumera. O
  driver tem que lidar com o celular **aparecendo depois do
  boot** (hotplug por Port Status Change já existe) e com o slot
  mudando — nada de assumir slot fixo.

---

## 4. Tabela de decisão RNDIS vs NCM na enumeração

O `enumerate_port` (`xhci.rs:2047`) já varre os descritores de
interface (tipo 4) e de endpoint (tipo 5) do descritor de
configuração completo. A detecção de rede USB entra nesse loop,
com um estado de "interface atual" (o mesmo padrão do `cur_ms` /
`cur_hid_proto` que já existe lá). Classes USB:
`USB_CLASS_COMM = 0x02`, `USB_CLASS_CDC_DATA = 0x0A`,
`USB_CLASS_WIRELESS_CONTROLLER = 0xE0`, `USB_CLASS_MISC = 0xEF`.

| | RNDIS | CDC-NCM |
|---|---|---|
| Interface de comunicação (classe/subclasse/protocolo) | **um dos três**: `E0/01/03` (Wireless — Samsung, Xiaomi e outros), `EF/04/01` (Misc — funções compostas), `02/02/FF` (COMM/ACM/vendor — o gadget Linux `f_rndis` e o AOSP padrão) | `02/0D/00` (COMM/NCM, protocolo 0) |
| Interface de dados | classe `0x0A`, subclasse `0x00`, protocolo `0x00` | classe `0x0A`, subclasse `0x00`, protocolo `0x00` (alt 0 sem endpoints; alt 1 com bulk) |
| Como achar a interface de dados | Union (subtipo `0x06`) se presente e válida; senão, a próxima interface `0x0A` depois da de comunicação (o Linux tem o quirk Android: Union apontando para interfaces inexistentes → hard-wire controle = 0, dados = 1) | Union (`bSlaveInterface0`); sem Union, IAD com 2 interfaces (dados = controle + 1) |
| Endpoints | bulk OUT + bulk IN (dados) + interrupt IN (comunicação, notificação `RESPONSE_AVAILABLE`) | bulk OUT + bulk IN (dados, **alt 1**) + interrupt IN (comunicação, `NETWORK_CONNECTION` / `SPEED_CHANGE`) |
| Descritores funcionais | Header + Call Mgmt + ACM (`bmCapabilities` tem que ser `0` — se for ≠ 0, não é RNDIS de verdade, é ACM) + Union | Header + Union + Ethernet (`iMACAddress`) + NCM (`bmNetworkCapabilities`) |
| MAC | `QUERY OID_802_3_PERMANENT_ADDRESS` (0x01010101) | string USB `iMACAddress` (12 hex) |
| Detecção no Linux | `is_rndis / is_wireless_rndis / is_activesync / is_novatel_rndis` em `cdc_ether.c` + tabela `products[]` em `rndis_host.c` | `USB_INTERFACE_INFO(USB_CLASS_COMM, USB_CDC_SUBCLASS_NCM, USB_CDC_PROTO_NONE)` em `cdc_ncm.c` |
| Armadilha | `02/02/FF` também casa com ACM vendor — o Linux descarta se houver descritor ACM com `bmCapabilities ≠ 0`. `EF/04/01` também é o triple do MBIM — a decisão entre RNDIS e MBIM/NCM se resolve pela subclasse da função (NCM = `0x0D` na interface COMM, não no IAD) | A interface de dados tem **2 altsettings** — os endpoints bulk só existem no alt 1; ler os endpoints do alt 0 não acha nada |

**Ordem de teste no scan (recomendada):** primeiro NCM
(`02/0D/00` é inequívoco), depois os três triples RNDIS. Um
dispositivo só apresenta uma das duas funções em tethering — não
há ambiguidade real depois que o triple é lido; a ordem só
importa para não classificar errado um `02/02/FF` que seja ACM
de verdade.

**O que guardar no `UsbDev` (mesmo padrão dos campos
`mass_storage` / `bulk_*_ep` que já existem):**
`usbnet: bool`, `usbnet_proto: u8` (0 = nenhum, 1 = RNDIS,
2 = NCM), `comm_iface: u8`, `data_iface: u8`,
`bulk_out_ep` / `bulk_in_ep` / `bulk_out_mps` / `bulk_in_mps`
(já existem — reutilizar), `int_ep_addr` / `int_ep_mps` /
`int_ep_interval` (já existem — reutilizar), e para o NCM:
`ncm_alt_data: u8` (= 1), `ncm_is_ndp16: bool`,
`ncm_rx_max/tx_max`, `ncm_max_datagram_size`. O `UsbDevInfo`
público (`dev_snapshot`) ganha `usbnet` + `usbnet_proto` para o
diagnóstico.

---

## 5. Desenho do driver para o OvsbK

Verificado em 2026-12-13 contra o código atual do repo (os números
de linha de `rede-pc-real.md` estavam defasados — os corretos estão
abaixo).

### 5.1. Arquivos

| Arquivo | O quê | Linhas (est.) |
|---|---|---|
| `kernel/src/drivers/xhci.rs` (editar) | detecção na enumeração + wrappers públicos de controle/bulk + bulk IN assíncrono + `set_interface` + Configure Endpoint p/ rede | ~275 (ver §5.3) |
| `kernel/src/drivers/rndis.rs` (novo) | protocolo RNDIS: consts, structs, RPC de controle, init, TX/RX | ~550 |
| `kernel/src/drivers/cdc_ncm.rs` (novo, 2ª etapa) | protocolo NCM: consts, structs, init NTB, TX/RX | ~580 |
| `kernel/src/kernel/netdev.rs` (novo) | fachada fina: tenta os drivers em ordem, expõe o contrato da §2 de `rede-pc-real.md` | ~130 |
| `kernel/src/drivers/mod.rs` (editar) | `pub mod rndis;` (+ `pub mod cdc_ncm;` na 2ª etapa) | 2 |
| `kernel/src/kernel/main.rs` (editar) | 1 linha de init por driver, ao lado de `virtio_net::init()` (`main.rs:328`), opcional (boot segue se falhar) | 2–3 |
| `kernel/src/kernel/net.rs` (editar) | trocar 4 chamadas `virtio_net::` por `netdev::` + `ensure_configured` (pontos: `net.rs:516`, `:577`, `:598`, `:749`, `:1424`, `:1471`, `:1495`) | ~10 |

**Total primeiro corte (RNDIS + netdev + plugs no xhci): ~950–1050
linhas Rust.** Com o NCM: **+~580 linhas**. Nada na pilha
(`net.rs`, DHCP, DNS, TLS, `nettest`/`dnstest`) muda — o driver
implementa só o contrato da §2 de `rede-pc-real.md`.

Buffers estáticos (VA == PA, como os demais do kernel — nada de
alocador DMA separado):
- `RNDIS_CTRL_BUF`: 1025 B (controle RNDIS/NCM) — 1 por slot de rede.
  **Não criado na parte A** — entra na parte B junto com o driver
  (o RPC precisa dele; o transporte não).
- `NET_RX_BUF`: **16 KiB** (bulk IN; cobre o `MaxTransferSize`
  oferecido de 16384 e agregação RNDIS/NTB). **Feito na parte A.**
- `NET_TX_BUF`: **2 KiB** (1 quadro 1514 B + 44 B RNDIS ou +
  ~40 B de NTB; folga p/ o pad de alinhamento). **Feito na parte A.**
- O `BULK_BUF` de 4 KiB (`xhci.rs:311`) é do BOT e **não** pode ser
  dividido — o driver de rede precisa dos buffers próprios acima.

### 5.2. Funções (esqueleto — o mesmo de `rede-pc-real.md` §2.5.3, com os detalhes desta pesquisa)

```rust
// kernel/src/drivers/rndis.rs  (cdc_ncm.rs análogo; o transporte
// ctrl/bulk é compartilhado via wrappers no xhci.rs)

pub fn init() -> i32;          // 0 = OK, -1 = sem celular/falha (boot segue)
pub fn ready() -> bool;        // init OK (+ link, ver §5.4)
pub fn mac() -> [u8; 6];       // QUERY OID_802_3_PERMANENT_ADDRESS
pub fn send_frame(frame: &[u8]) -> i32;  // embrulha (44 B) e bulk OUT
pub fn poll_rx();              // drena bulk IN assíncrono -> desembrulha -> net::rx_frame

// Internas (RNDIS):
//   rndis_command(msg, len) -> Result<resp_len>   // o RPC da §1.1:
//       SEND_ENCAPSULATED_COMMAND + até 10x GET_ENCAPSULATED_RESPONSE
//       (40 ms entre tentativas; trata INDICATE e KEEPALIVE no loop)
//   rndis_query(oid, in_len) -> Result<&[u8]>     // monta QUERY, valida offset/len
//   rndis_set_filter(filter: u32) -> Result<()>   // monta SET 32 B
//   rndis_tx(frame) -> usize                      // monta RNDIS_PACKET_MSG (44 B)
//   rndis_rx(buf, len)                            // loop de desembrulhar (§1.8)
// Internas (NCM):
//   ncm_get_ntb_parameters() / ncm_set_ntb_format() / ncm_set_ntb_input_size()
//   ncm_set_crc_mode() / ncm_set_max_datagram_size() / ncm_set_filter()
//   ncm_tx(frame) -> usize                        // monta NTB de 1 quadro (§2.6)
//   ncm_rx(buf, len)                              // verifica NTH/NDP e entrega datagramas
```

**`init()` (RNDIS), ordem exata:**

1. Achar o slot marcado como rede USB RNDIS na enumeração; sem
   ele, `-1`.
2. `Configure Endpoint` p/ bulk OUT + bulk IN + interrupt IN.
3. `INITIALIZE` (1.0, `MaxTransferSize = 16384`) → validar
   `INIT_C` (`status == 0`, `MaxTransferSize` do dispositivo
   ≥ 1558).
4. `QUERY OID_GEN_PHYSICAL_MEDIUM` (tolerar falha).
5. `QUERY OID_802_3_PERMANENT_ADDRESS` (`in_len = 48`) → guardar
   o MAC (6 B). Sem ele, `-1`.
6. `SET OID_GEN_CURRENT_PACKET_FILTER = 0x2D`.
7. Enfileirar o primeiro bulk IN assíncrono (RX). `READY = true`.

**`init()` (NCM), ordem exata:** §2.4 passos 2–8 (toggle de
altsetting, `GET_NTB_PARAMETERS`, `SET_CRC_MODE` se suportado,
`SET_NTB_FORMAT` 16-bit, `SetInterface(dados, 1)`, MAC da string,
`SET_NTB_INPUT_SIZE` + `SET_MAX_DATAGRAM_SIZE` se suportados).

**`send_frame(frame)`:** monta o embrulho no `NET_TX_BUF`
(RNDIS: 44 B + quadro; NCM: NTB de 1 quadro), chama o bulk OUT
**síncrono** (`bulk_transfer` serve — o dispositivo sempre aceita
o OUT; o timeout de ~30 s só dispara se o celular travar, e aí
o correto é erro, não silêncio). Devolve 0 ou -1. Não bloquear o
`poll_rx` — o TX é chamado pelo `net_poll` com o `XhciGuard`
segurado, como o BOT faz.

**`poll_rx()`:** **nunca** chamar o `bulk_transfer` síncrono no
IN (ver §5.3). Lógica: se não há bulk IN em voo, enfileirar um no
`NET_RX_BUF` (16 KiB); se há um em voo e ele completou, processar
os bytes (desembrulhar todos os pacotes/NTBs → `net::rx_frame`
um por um) e re-enfileirar imediatamente. Chamado por
`net::net_poll()` dentro dos loops de espera das syscalls, como
o `virtio_net::poll_rx()` hoje — polling puro, sem IRQ.

### 5.3. Onde pluga no `xhci.rs` (verificado no código atual)

| O que o driver precisa | Estado atual no `xhci.rs` | O que falta |
|---|---|---|
| Controle EP0 (mensagens RNDIS/NCM) | `fn ctrl_transfer(slot, setup: [u8; 8], data_pa, len, dir_in) -> Result<usize, i32>` (:1240) — **privada**, síncrona, timeout 5M spins → `Err(-110)`. O `setup` já é o pacote de 8 bytes (IDT), ou seja, o SETUP do `SEND/GET_ENCAPSULATED_COMMAND` e dos `SET/GET_NTB_*` cabe direto. | **Feito na parte A (2026-12-13):** wrapper `pub(crate) fn usb_control(slot, setup, data_pa, len, dir_in)` — mesma lógica, só adquire o `XhciGuard` sozinho. |
| Bulk OUT (TX) | `fn bulk_transfer(slot, ep_addr, buf_pa, len)` (:1445) — **privada**, síncrona (espera o Transfer Event; teto 50M polls ≈ 30 s). | **Feito na parte A:** wrapper `pub(crate) fn usb_bulk_out(slot, ep_addr, buf_pa, len)` com teto curto (~3 s, 5M polls) via `bulk_transfer_timeout(..., max_polls)` — o `bulk_transfer` virou um wrapper com o teto antigo (50M) e o BOT não mudou. Serve para o TX (OUT sempre completa rápido quando o dispositivo está vivo). |
| Bulk IN (RX) | O mesmo `bulk_transfer` — mas **bloqueia** esperando dados que podem nunca chegar (o dispositivo dá NAK até ter dados; o TRB fica pendente). Um `poll_rx` que chamasse isso travaria o kernel até o timeout de ~30 s **a cada chamada sem tráfego**. | **Feito na parte A — com uma divergência do desenho:** `pub(crate) fn usb_bulk_in_enqueue(slot, ep_addr, buf_pa, len) -> Result<u64, i32>` (escreve o Normal TRB com IOC no anel bulk IN do slot + doorbell, sem esperar; devolve a PA do TRB; -16 EBUSY se já houver um em voo) e `pub(crate) fn usb_bulk_in_poll(slot) -> Option<Result<usize, i32>>` (drena o event ring; `Some(Ok(n))` com short packet descontado, `Some(Err)` se o TRB errou, `None` se ainda está em voo). **Divergência:** a conclusão NÃO é checada via `LAST_XFER_PA` como o desenho previa — um evento posterior (ex.: do BOT) sobrescreveria o `LAST_XFER` e a conclusão se perderia. O `handle_transfer_event` registra a conclusão do TRB assíncrono num estado por slot (`BULK_IN_ASYNC_PA/LEN/DONE/CODE/RESID`) e retorna sem tocar no `LAST_XFER`, então o waiter síncrono nem vê o evento da rede. |
| Interrupt IN (notificação) | `fn queue_int_in(si)` (:1390) — **privada**, e **presa ao HID**: retorna sem fazer nada se `!DEVICES[si].hid`, usa `DCI 3` fixo (EP1 IN) e o `INT_BUF` do slot (64 B). | Primeiro corte: **não usar** (o RPC faz polling direto do GET; a notificação é ignorada como o Linux faz). Depois, generalizar para `queue_int_in_ep(si, ep_addr)` (DCI via `ep_dci(ep_addr)`, que já é genérico) para tratar `RESPONSE_AVAILABLE` / `NETWORK_CONNECTION` / `SPEED_CHANGE`. O `Configure Endpoint` já tem que incluir o endpoint interrupt desde o primeiro corte (o dispositivo o anuncia; o Linux exige que ele exista). |
| Descobrir o celular na enumeração | `fn enumerate_port(port)` (:2047) — lê o descritor de configuração completo e varre as interfaces com estado `cur_hid_proto` / `cur_ms` (loop ~:2182), lendo `ctrl_byte`/`ctrl_u16` do `CTRL_BUF`. `SET_CONFIGURATION` depois do scan. | **Feito na parte A (2026-12-13):** o loop reconhece a interface de comunicação RNDIS (triples da §4) ou NCM (`02/0D/00`, registrado como TODO — sem driver ainda) e a de dados (`0x0A`); guarda `usbnet`/`usbnet_proto`/`comm_iface`/`data_iface` + endpoints no `UsbDev` (os campos `bulk_*` e `int_ep_*` já existem, reutilizados) e no `UsbDevInfo` p/ o diagnóstico. **Atenção:** o scan lê descritores funcionais CDC (`0x24`) que ficam no `extra` da interface — para o NCM é preciso parsear Union + Ethernet + NCM ali (subtipos `0x06`, `0x0F`, `0x1A`); para o RNDIS basta o triple da interface. O descritor de configuração do RNDIS tem ~75 B e o do NCM ~120 B — cabem no `CTRL_BUF` (256 B); confirmar no teste com o aparelho real. |
| `SetInterface` (só NCM) | **Não existe** em `xhci.rs` (grep não acha `set_interface`). | **Feito já na parte A (não esperado):** `pub(crate) fn usb_set_interface(slot, iface, alt)` (~10 linhas): `ctrl_transfer` com setup `[0x01, 0x0B, alt_lo, alt_hi, iface_lo, iface_hi, 0, 0]` (`SET_INTERFACE`, sem data stage). Usada para o toggle alt 1 → 0 → 1 da interface de dados NCM (parte B, 2ª etapa). |
| Configure Endpoint p/ rede | `fn storage_init(slot)` (:1758) é o modelo: monta o input context (Add slot + endpoints bulk) e emite `Configure Endpoint`. `ep_dci(ep_addr)` já mapeia endereço → DCI. | **Feito na parte A:** `fn usbnet_configure_endpoints(slot) -> bool` (~45 linhas, com o guard segurado, chamado do `enumerate_port`): contexto com bulk OUT + bulk IN + interrupt IN (se anunciado; DCI via `ep_dci`). |
| Trava de acesso ao HC | `XhciGuard` (usado por `dev_snapshot`, BOT etc.) | O driver de rede passa pela mesma trava — serializa com o pendrive. |
| `poll()` do xHCI | `pub fn poll()` (:675) drena o event ring | O `poll_rx` da rede chama `xhci::poll()` (ou `poll_events_locked` com o guard) e depois checa o bulk IN assíncrono. |
| Slots | `MAX_SLOTS = 4` (:152) | Teclado + mouse + pendrive + celular = exatamente 4. Sem hub. Nada muda — só registrar no teste quantos slots estavam ocupados. |

**Limites do `ctrl_transfer` que o driver tem que respeitar:**
o `data_pa` tem que ser um buffer estático do kernel (VA == PA) —
é o `RNDIS_CTRL_BUF` de 1025 B (§5.1), não um buffer da stack.
O timeout é por contagem de spins (5M), não por relógio — durante
o init, `now_ms()` pode não andar (comentário no código); o RPC
do RNDIS tem que usar **contagem de tentativas** (10× GET com
40 ms de intervalo — o intervalo pode ser por spins ou por
deadline do PIT, conforme o que estiver disponível no ponto do
boot onde o `init()` roda) e não um deadline absoluto.

### 5.4. Primeiro corte vs depois

**Primeiro corte (RNDIS + fachada + plugs) — IMPLEMENTADO na parte
B (2026-12-13), exceto o que está marcado:**
- Detecção RNDIS (3 triples) + NCM marcado como "detectado mas
  sem driver" (logar e seguir — o `init` do RNDIS devolve -1 e a
  `netdev` tenta o próximo driver).
- Init RNDIS completo (§1.3–§1.6). `QUERY` só do meio físico
  (opcional) e do MAC. `SET` só do packet filter.
- TX: 1 quadro por transfer. RX: loop de desembrulhar com todas
  as validações do Linux.
- Ignorar `RESPONSE_AVAILABLE` (polling direto do GET, como o
  Linux). Não enviar `KEEPALIVE` (só responder ao do dispositivo
  dentro do RPC — implementado). `INDICATE` só logado (o `ready()`
  é "init OK" — o link é considerado up após o SET do filtro,
  como o Linux faz no bind).
- `HALT` só se houver um caminho de desligar/desconectar (se não
  houver, omitir — o gadget tolera sumir sem HALT).
- Sem `RESET`, sem agregação no TX. Re-tentativa de init: só o
  hotplug mínimo (re-init quando o slot de rede aparece/muda,
  com throttle de 2 s) — ver `rndis.rs`/`netdev.rs`.
- Critério de pronto: DHCP pega IP `192.168.42.x` + gateway do
  celular pingável + DNS resolvendo (R4 de `rede-pc-real.md`,
  passo a passo em `docs/rede-teste-pc-real.md`).

**Depois (2ª etapa e refinamentos):**
- Driver NCM completo (§2) no mesmo esqueleto de transporte.
- `KEEPALIVE` do host a cada 5 s (opcional — o gadget não exige;
  só se algum aparelho se mostrar exigente) + resposta a
  `KEEPALIVE` do dispositivo dentro do RPC (já previsto no
  primeiro corte, por ser 10 linhas).
- `INDICATE` (media connect/disconnect) → `ready()` passa a
  refletir o link; `QUERY MEDIA_CONNECT_STATUS` / `LINK_SPEED`
  no diagnóstico.
- `RESET` em recuperação de erro (ex.: STALL persistente no
  controle) + re-init.
- Hotplug: o celular aparece/some com o tethering (re-enumeração)
  → re-rodar o `init` quando um slot de rede novo aparece e
  invalidar o `READY` quando ele some. **Mínimo implementado na
  parte B (2026-12-13):** `rndis::ready()` invalida se o slot
  sumiu/mudou e tenta o init quando um slot aparece (throttle de
  2 s); a `netdev` tenta o RNDIS em `ready()`/`poll_rx()` quando
  nenhum backend está ativo; o DHCP só consome a tentativa com
  link (`ensure_configured`). Falta (refinamento): resetar o IP
  configurado quando o link cai (hoje o IP velho fica até o
  reboot) e `RESET` em recuperação de erro.
- TX NCM com coalescing (vários quadros por NTB) e NDP32 — só se
  o throughput de 1 quadro/NTB se mostrar insuficiente (o gargalo
  real é a pilha stop-and-wait, não o USB).
- Interrupt IN generalizado (`queue_int_in_ep`) para as
  notificações, em vez do polling do GET.

### 5.5. A fachada `netdev`

**Feita na parte A (2026-12-13)** — `kernel/src/kernel/netdev.rs`
(122 linhas): guarda qual driver está ativo e expõe `ready() /
mac() / send_frame() / poll_rx()` com as mesmas assinaturas do
`virtio_net.rs`. Ordem de tentativa no PC real: **rede USB (RNDIS,
depois NCM) → NIC Ethernet (fallback, §3 de `rede-pc-real.md`) →
virtio-net (só QEMU)**. Cada `init()` devolve -1 se o hardware não
existir; o boot segue. `net.rs` passa a chamar `netdev::` nos 8
pontos de chamada + `ensure_configured` (a §5.1 contava 4 pontos +
`ensure_configured` — o número exato no código atual é 8).
O `main.rs` chama `netdev::init()` **depois** do `xhci::init()`
(a rede USB só é detectada na enumeração). Nesta parte A, só o
virtio-net existe como backend real (`rndis::init()` é um stub que
detecta o slot e devolve -1); validado no QEMU com `nettest` PASS
e `usbtest` PASS, sem regressão.

---

## 6. O que reaproveitar como referência direta e o que escrever do zero

**Reaproveitável como referência direta (constantes, structs,
sequências — são fatos de protocolo, não código):**
- Todos os números das §1–§2: tipos de mensagem, OIDs, bits de
  filtro, status, assinaturas NTB, códigos de requisição CDC,
  códigos de notificação, layouts de structs (todas LE, packed).
- A sequência de init dos dois protocolos, incluindo a ordem dos
  QUERYs, o `in_len = 48` do MAC, o toggle de altsetting do NCM
  e os valores padrão (NTB 16384, datagrama 8192, 40 datagramas).
- Os predicados de validação do RX (`rndis_rx_fixup`,
  `cdc_ncm_rx_verify_nth16/ndp16`) — copiar as **condições**,
  não o código.
- A política de retry do RPC (10 tentativas, 40 ms, timeout 5 s)
  e o tratamento de STALL como "sem resposta ainda".
- O desenho do `rndis-bridge` (MIT, userspace, libusb) como
  referência de **modelo de execução**: handshake por controle +
  bulk IN contínuo + DHCP por cima — é o programa mais próximo do
  que o OvsbK vai fazer (host sem IRQ, polling), embora em C e
  sobre libusb.

**Tem que ser escrito do zero para o OvsbK:**
- Todo o código Rust (`#![no_std]`, sem libc, sem heap — buffers
  estáticos como o `virtio_net.rs` faz): o RPC de controle, o
  desembrulhar de pacotes/NTBs, a máquina de estados do init.
- O transporte no `xhci.rs`: wrappers `pub(crate)`, o bulk IN
  assíncrono, o `set_interface`, o Configure Endpoint de rede —
  nada disso existe para um consumidor que não seja o BOT/HID.
- A fachada `netdev` e a detecção na enumeração.
- A adaptação do modelo de execução: o Linux usa URBs
  assíncronos + workqueues + `msleep`; o OvsbK usa polling puro
  com deadlines por contagem/spins — o RPC tem que ser
  reescrito nesse modelo (o loop de 10 tentativas do Linux vira
  um loop com contador, sem `sleep`).

**Licença (importante):** o código do Linux é **GPL-2.0** — o
OvsbK é código próprio do usuário. Usar o Linux **como
referência de protocolo** (ler e reescrever), **não copiar**
funções, structs com comentários, nem trechos de código. Os
valores numéricos e os formatos de mensagem vêm das
especificações ([MS-RNDIS], CDC NCM) e são fatos, não expressão
protegida — mas a implementação Rust tem que ser original. O
`rndis-bridge` é MIT (mais permissivo), mas a mesma regra vale:
referência, não cópia.

---

## 7. O que ficou não verificado

Registrar como **não verificado** em vez de inventar:

1. **O triple exato do POCO F3** (`E0/01/03` vs `02/02/FF` vs
   outro) e se ele apresenta RNDIS ou NCM com o MIUI/HyperOS
   atual. Só o `lsusb -v` / `dmesg` do R1 confirma. O driver
   cobre os 3 triples RNDIS + o NCM, então qualquer um dos casos
   funciona — mas o **primeiro protocolo a implementar** depende
   dessa confirmação.
2. **O endereço do gateway** `192.168.42.129`: duas fontes
   independentes concordam (o `rndis-bridge` usa `.129` como
   fallback e um guia de tethering o cita como típico), e o
   AOSP confirma o prefixo `192.168.42.0/24` — mas o último
   octeto da constante `USB_NEAR_IFACE_ADDR` no `IpServer.java`
   não foi lido integralmente nesta sessão. **Não fixar nada:**
   o DHCP entrega o gateway; o `.129` é só expectativa para o
   teste.
3. **STALL no `GET_ENCAPSULATED_RESPONSE` no xHCI do OvsbK:**
   o Linux trata como "sem resposta ainda" e o próximo SETUP
   limpa o stall. No `xhci.rs` não há teste desse caminho — se o
   GET ficar falhando depois de um stall, pode ser preciso um
   Reset Endpoint (primitiva inexistente hoje).
4. **O PDF da especificação CDC NCM da USB-IF** (`NCM10.zip`):
   não foi baixado nesta sessão (o site da USB-IF exige
   navegação). Os formatos NTB foram verificados no código do
   Linux (`cdc_ncm.c`, `cdc_ncm.h`, `uapi/linux/usb/cdc.h`), que
   espelham a spec — suficiente para implementar, mas a leitura
   da spec original continua recomendada antes do NCM.
5. **Timeouts genéricos de controle do Linux**
   (`USB_CTRL_GET_TIMEOUT` / `USB_CTRL_SET_TIMEOUT`): valor não
   verificado nesta sessão. O desenho do OvsbK usa 5 s (o valor
   explícito do `RNDIS_CONTROL_TIMEOUT_MS`) e contagem de
   tentativas, não esses timeouts.
6. **Comportamento do POCO F3 com HyperOS 2 / Android 14+:**
   a migração para NCM foi aberta a outros fabricantes no
   Android 12+; não há registro verificado de que a Xiaomi tenha
   migrado o tethering do POCO F3 para NCM. A detecção na
   enumeração cobre os dois casos.
7. **Nada foi testado no hardware real** — nenhum número desta
   pesquisa substitui o R4 (DHCP + `nettest` no gabicnt-2 com o
   celular). Em particular: o `MaxTransferSize` real do gadget
   do POCO F3 (esperado 1580), o `PacketAlignmentFactor` real
   (esperado 0) e os OIDs que o gadget dele de fato responde.

---

## 8. Fontes (todas abertas em 2026-12-13; código do Linux em `master`)

### Linux — host (referência principal do protocolo)

- `drivers/net/usb/rndis_host.c` — `rndis_command`,
  `generic_rndis_bind`, `rndis_rx_fixup`, `rndis_tx_fixup`,
  tabela `products[]`
  https://raw.githubusercontent.com/torvalds/linux/master/drivers/net/usb/rndis_host.c
- `include/linux/usb/rndis_host.h` — structs `rndis_data_hdr`,
  `rndis_init(_c)`, `rndis_query(_c)`, `rndis_set(_c)`,
  `rndis_keepalive(_c)`, `RNDIS_DEFAULT_FILTER`,
  `CONTROL_BUFFER_SIZE`, `RNDIS_CONTROL_TIMEOUT_MS`
  https://raw.githubusercontent.com/torvalds/linux/master/include/linux/usb/rndis_host.h
- `include/linux/rndis.h` — tipos de mensagem, status, OIDs,
  bits de filtro, meios físicos
  https://raw.githubusercontent.com/torvalds/linux/master/include/linux/rndis.h
- `drivers/net/usb/cdc_ether.c` — `usbnet_generic_cdc_bind`
  (detecção dos triples RNDIS, quirk Android de Union,
  `SET_ETHERNET_PACKET_FILTER`), `usbnet_get_endpoints`
  https://raw.githubusercontent.com/torvalds/linux/master/drivers/net/usb/cdc_ether.c
- `drivers/net/usb/cdc_ncm.c` — `cdc_ncm_bind_common`,
  `cdc_ncm_init`, `cdc_ncm_setup`, `cdc_ncm_update_rxtx_max`,
  `cdc_ncm_fill_tx_frame`, `cdc_ncm_rx_fixup`,
  `cdc_ncm_rx_verify_nth16/ndp16`, `cdc_ncm_status`
  https://raw.githubusercontent.com/torvalds/linux/master/drivers/net/usb/cdc_ncm.c
- `include/linux/usb/cdc_ncm.h` — `cdc_ncm_ctx`, tamanhos
  padrão de NTB (16384/65536), `CDC_NCM_MIN_DATAGRAM_SIZE`
  https://raw.githubusercontent.com/torvalds/linux/master/include/linux/usb/cdc_ncm.h
- `include/uapi/linux/usb/cdc.h` — códigos de requisição CDC
  (`0x00`–`0x8A`), notificações (`0x00`/`0x01`/`0x2A`),
  `usb_cdc_ncm_ntb_parameters`, `nth16/32`, `ndp16/32`,
  `bmNetworkCapabilities`, formatos NTB
  https://raw.githubusercontent.com/torvalds/linux/master/include/uapi/linux/usb/cdc.h
- `drivers/net/usb/usbnet.c` — `usbnet_get_endpoints`,
  `usbnet_get_ethernet_addr`, `usbnet_read_cmd` /
  `usbnet_write_cmd`
  https://raw.githubusercontent.com/torvalds/linux/master/drivers/net/usb/usbnet.c

### Linux — gadget (o lado do Android)

- `drivers/usb/gadget/function/f_rndis.c` — descritores do
  gadget RNDIS (interface `02/02/FF`, IAD, endpoints HS 512 B,
  notify de 8 B a cada 32 ms)
  https://raw.githubusercontent.com/torvalds/linux/master/drivers/usb/gadget/function/f_rndis.c
- `drivers/usb/gadget/function/rndis.c` — `oid_supported_list`,
  `gen_ndis_query_resp`, `rndis_init_response`
  (`MaxTransferSize = mtu + 14 + 44 + 22`),
  `rndis_msg_parser`, `rndis_keepalive_response`
  https://raw.githubusercontent.com/torvalds/linux/master/drivers/usb/gadget/function/rndis.c
- `drivers/usb/gadget/function/rndis.h` — structs
  `rndis_*_msg_type`, `RNDIS_MAX_TOTAL_SIZE = 1558`
  https://raw.githubusercontent.com/torvalds/linux/master/drivers/usb/gadget/function/rndis.h

### Especificações

- [MS-RNDIS] v20140501 (Microsoft, PDF espelhado) — formatos
  das mensagens, OIDs, sequência de init
  http://www.drivers-software-download.org/sites/default/files/2021-05/%5BMS-RNDIS%5D.pdf
- Microsoft Learn, "Example Connectionless (802.3)
  Initialization Sequence" — ordem INITIALIZE → QUERY/SET →
  SET do packet filter
  https://docs.microsoft.com/en-us/windows-hardware/drivers/network/example-connectionless--802-3--initialization-sequence
- uTasker RNDIS (M. J. Butcher) — captura real de
  `INITIALIZE_CMPLT` (`MaxTransferSize 0x616`, alinhamento 8) e
  nota de erro no `MessageLength` da spec
  https://www.utasker.com/docs/uTasker/uTaskerRNDIS.pdf
- USB CDC NCM 1.0 (`NCM10`, USB-IF) — **não baixada nesta
  sessão** (ver §7.4); formatos verificados via `cdc_ncm.c` /
  `uapi/linux/usb/cdc.h`
- RNDIS — panorama (vectree.io)
  https://vectree.io/pdf/c/rndis

### Android / tethering

- AOSP `Tethering/src/android/net/ip/IpServer.java` —
  `USB_NEAR_IFACE_ADDR` (`192.168.42.x`), `NCM_PREFIXES`
  (42/51/52/53), `DHCP_LEASE_TIME_SECS = 3600`
  https://android.googlesource.com/platform/packages/modules/Connectivity/+/74a4fa9b37/Tethering/src/android/net/ip/IpServer.java
- `rndis-bridge` (MIT) — RNDIS em userspace com polling
  (modelo de execução mais próximo do OvsbK): handshake
  INITIALIZE → MAC → filtro; fallback `192.168.42.100` via
  `192.168.42.129`
  https://github.com/theboringhumane/rndis-bridge
- OpenWrt, Android USB Tethering — `dmesg` do `rndis_host`
  (`register 'rndis_host'`, MAC `0a:94:ee:f0:44:b6`) e DHCP em
  `192.168.42.x`
  https://github.com/falithurrahman/tl-mr3420_v5_openwrt/blob/master/Android%20USB%20Tethering/Installation.md
- Guia de tethering Android no Linux — `rndis_host`, faixa
  `192.168.42.x`, gateway típico `192.168.42.129`
  https://www.erropedia.com/solution.php?slug=fix-usb-tethering-not-working-on-linux-phone-to-pc

### Repo (verificado localmente em 2026-12-13)

- `kernel/src/drivers/xhci.rs` — `ctrl_transfer` (:1240),
  `bulk_transfer` (:1445), `queue_int_in` (:1390),
  `enumerate_port` (:2047), `storage_init` (:1758),
  `MAX_SLOTS = 4` (:152), `BULK_BUF` 4 KiB (:311), `UsbDev`
  (:399), `poll()` (:675); sem `set_interface`
- `kernel/src/drivers/virtio_net.rs` — contrato
  `ready/mac/send_frame/poll_rx/init` (:362–491)
- `kernel/src/kernel/net.rs` — chamadas `virtio_net::`
  (:516, :577, :598, :749, :1424, :1471, :1495),
  `rx_frame` (:2335), gateway de fallback (:1468)
- `kernel/src/kernel/main.rs:328` — `virtio_net::init()` no boot
