# Rede no PC real (gabicnt-2) — caminho até a internet funcionando

> **Data:** 2026-12-12 · **Frente:** Fase 11, rede no PC real · **Repo:**
> `~/workspace/ovsbk-orra/`, branch `roadmap/fase1-addrspace`, HEAD `93eeb60`
> · **Status: levantamento + estudo + Fase 11 parte A implementada
> (2026-12-13): fachada `netdev`, transporte xHCI assíncrono,
> detecção de rede USB na enumeração e buffers próprios — validado
> no QEMU (virtio-net sem regressão, `nettest` PASS). Parte B
> implementada (2026-12-13): driver RNDIS completo
> (`drivers/rndis.rs` — INITIALIZE → QUERY do MAC → SET do filtro
> + TX/RX por bulk, hotplug mínimo) — validado no QEMU sem celular
> (init -1, boot segue, `nettest` PASS no virtio-net); o teste no
> hardware real (R4) continua pendente — ver
> `docs/rede-teste-pc-real.md`.** O driver do NIC **só começa**
> quando o `lspci -nn` do usuário confirmar o modelo da placa.
>
> **Requisito do usuário (2026-12-12):** tem que rodar a internet do PC,
> tudo do PC — ele vai fazer a transição pro OVSB como sistema principal
> no PC real. A rede é **obrigatória antes de declarar o PC usável**, mas
> **não bloqueia o mínimo viável do pendrive** (boot + VESA 2D +
> persistência). Nada aqui muda o MVP.
>
> **Correção do usuário (2026-12-12 21:32) — caminho principal MUDOU:**
> a internet do PC vem do **celular via USB (tethering USB)**, não da
> placa Ethernet do PC. O Android apresenta o celular como dispositivo
> de rede USB (RNDIS, ou CDC-NCM em alguns aparelhos — a confirmar no
> aparelho dele, ver §2.5). O driver Ethernet (e1000e/r8169, §3) vira
> **secundário/fallback**, não o caminho principal. Esta emenda reordena
> o plano: o driver de rede USB entra como item obrigatório depois do
> MVP do pendrive; o Ethernet fica depois, como fallback. A pergunta
> "cabo ou Wi-Fi?" da §5 está **respondida** (nem um nem outro — é
> tethering USB); o Wi-Fi continua follow-up separado.

Documentos irmãos: `docs/hardware-real-gaps.md` (§4, Rede),
`docs/pendrive-boot-plano.md` (§2.5, virtio-net; §4, PC gabicnt-2),
`docs/ROADMAP-NOVAS-FASES.md` (Fase 11 — checklist atual, **não editado
aqui**; as linhas a adicionar estão na §8 deste documento, p/ o
coordenador integrar).

---

## 0. Resumo curto

**A internet no PC real é um driver de distância — e o driver é o de
rede USB, não o da placa Ethernet.** Tudo acima do fio já existe e já
funciona no QEMU: pilha TCP/IP própria, DHCP, DNS real, sockets
AF_INET e TLS (item 40). O que falta é **só** o dispositivo de rede
real — o virtio-net some fora do QEMU e não há nada no lugar dele.
No PC do usuário, esse dispositivo é o **celular em tethering USB**:
o POCO F3 ligado por cabo apresenta-se como adaptador de rede USB
(RNDIS por padrão no Android — a confirmar no aparelho, ver §2.5) e
o OVSB fala com ele pelo xHCI, que já existe. O driver da placa
Ethernet do PC (§3) é só o fallback, p/ o caso de o celular não
estar ligado ou o tethering falhar. O resto (DHCP, roteamento, DNS,
TLS) reaproveita quase sem tocar, com 2 ressalvas pequenas (§6:
gateway de fallback do slirp e relógio p/ validar certificado TLS).

**Ordem certa:** boot + VESA + persistência (MVP, B1–B6 do plano do
pendrive) → driver de rede USB (RNDIS) + DHCP sobre ele → validação
no PC real com o celular em tethering → driver Ethernet (fallback)
→ HTTPS (item 40) no PC real → declarar o PC usável.

---

## 1. O que já existe e reaproveita

Levantamento lido no código (`kernel/src/kernel/net.rs`, 2378 linhas;
`kernel/src/drivers/virtio_net.rs`, 593 linhas; `userland/nettest.c`,
`userland/dnstest.c`; `ROADMAP.md` item 40; memória do item 40).

| Peça | Onde | Status hoje (QEMU) | No PC real |
|---|---|---|---|
| Pilha TCP/IP própria (Ethernet + ARP + IPv4 + ICMP + UDP + TCP) | `kernel/src/kernel/net.rs` | Pronta e validada no QEMU (slirp) | **Reaproveita sem tocar** — é agnóstica ao driver (ver §2) |
| Sockets AF_INET (stream/dgram/raw-ICMP) p/ o userland | `net.rs` + `kernel/src/compat/linux/syscalls.rs` (socket 41..55) | Prontos | Reaproveita sem tocar |
| DHCP client (DISCOVER/OFFER/REQUEST/ACK, preguiçoso, 3 tentativas) | `net.rs::dhcp_run` (~l.1424–1497) | Pronto (pega IP/máscara/gateway/DNS do slirp) | Reaproveita — DHCP é broadcast, funciona igual numa LAN real; ver ressalva do gateway (§6) |
| DNS real | Resolver do musl no userland sobre UDP + `dns_server()` (`net.rs`, via getsockopt `SO_ORRA_DNS`, opção 6 do DHCP) | Validado (`/bin/dnstest`: DHCP-UDP/TCP + 8.8.8.8-UDP/TCP) | Reaproveita — o DNS vem da opção 6 do DHCP da LAN real |
| ICMP / ping | `net.rs` (echo reply + SOCK_RAW) | Pronto (`/bin/nettest` pinga o gateway) | Reaproveita |
| TLS / HTTPS (item 40) | OpenSSL 3.3.7 + nghttp2 no libsoup, certificados CA da Mozilla (113 certs), TLS 1.3 provado no host (Lia, 2026-12-10) | Pronto no host; dentro do ORRA, o proxy barra o TCP externo — nunca provado fim-a-fim | Reaproveita — **mas** precisa de relógio real p/ validar certificado (ver §6) e do Surf sem travar (handshake de pid, Frente 1) |
| Testes de rede | `/bin/nettest` (DHCP → ping → HTTP GET), `/bin/dnstest` (6 passos de DNS) | Prontos no QEMU | Reaproveita — o `nettest` precisa de um servidor HTTP na LAN real no lugar do `10.0.2.2:18081` do harness (ver §7) |
| Descoberta PCI | `kernel/src/drivers/pci.rs` (`find(vendor, device)`, `find_by_class(base, sub, prog-if)`) | Pronta (usada por virtio-net, xHCI etc.) | Reaproveita — o NIC pode ser achado por ID **ou** por classe Ethernet `02-00-00` |

### O que funciona sem o virtio-net e o que depende dele

- **Funciona sem o virtio-net (independente de driver):** toda a pilha
  (`net.rs`), os sockets, o DHCP, o DNS, o TLS, os testes. Nada disso
  importa quadro Ethernet de lugar nenhum — tudo passa pela interface
  da §2.
- **Depende do virtio-net hoje (e só disso):** 4 chamadas diretas em
  `net.rs` (`virtio_net::ready()`, `mac()`, `send_frame()`,
  `poll_rx()`) + 1 chamada de init em `main.rs:328`
  (`drivers::virtio_net::init()`). **É só isso que um driver novo
  precisa substituir** — o resto da stack não sabe que o virtio-net
  existe.

---

## 2. A interface entre o driver e a stack (o contrato)

Hoje a stack chama o driver por **4 funções** e o driver devolve
quadros por **1 função**. Um driver novo (e1000e ou r8169) só precisa
implementar o mesmo formato — nada na pilha muda.

**Da stack p/ o driver** (`net.rs` → driver):

| Função | Assinatura (como no `virtio_net.rs`) | O que faz |
|---|---|---|
| `ready()` | `-> bool` | O driver achou o hardware e está pronto? A stack devolve `ENETUNREACH` se não. |
| `mac()` | `-> [u8; 6]` | MAC da interface (lido do hardware no init). Vai p/ `CFG.mac` e p/ `/sys/class/net/eth0/address`. |
| `send_frame(frame)` | `(&[u8]) -> i32` | Envia **um quadro Ethernet completo** (até 1514 B), 0 ou -1. A stack monta Ethernet+IP+TCP/UDP e entrega pronto. |
| `poll_rx()` | `()` | Drena o RX: cada quadro pronto vai p/ `net::rx_frame` e o buffer é re-postado. Chamado por `net::net_poll()` dentro dos loops de espera das syscalls (`syscall.rs:1938`) — **sem IRQ, sem thread de rede**. |

**Do driver p/ a stack:**

| Função | Assinatura | O que faz |
|---|---|---|
| `net::rx_frame(ptr, len)` | `(*const u8, usize)` | Entrada de todo quadro recebido (`net.rs:2335`). Copia o que precisa, aprende MAC→IP p/ o cache ARP, despacha ARP ou IP. O driver só entrega o ponteiro + tamanho; a cópia é da stack. |

**Init (boot):** `main.rs` chama `drivers::virtio_net::init() -> i32`
(0 = OK, -1 = ausente/falha) e segue sem rede se falhar — o driver
novo tem que ser **opcional do mesmo jeito** (nunca travar o boot).
Registro no `drivers/mod.rs` (`pub mod virtio_net;` é o modelo).

**Modelo de execução (vale p/ qualquer driver novo):** polling puro,
sem IRQ — igual ao virtio-net e ao xHCI. O driver checa o registrador
de status/interrupção do NIC dentro do `poll_rx()` e nunca bloqueia.
Buffers DMA com VA == PA (estáticos, como os `RX_POOL`/`TX_BUF` do
virtio-net — o kernel não tem mapeamento DMA separado).

### O que faltava plugar — FEITO na parte A (2026-12-13)

Até a parte A, `net.rs` chamava `virtio_net::` **direto** — não havia
uma fachada de "dispositivo de rede". A parte A criou o `netdev` fino
(`kernel/src/kernel/netdev.rs`, 122 linhas):

1. Tenta os drivers em ordem e guarda qual está ativo. **Ordem no PC
   real (depois da correção de 2026-12-12): rede USB (RNDIS, §2.5)
   primeiro, NIC Ethernet (§3) depois, virtio-net por último (só
   existe no QEMU).** No QEMU continua só o virtio-net (provado:
   `nettest` PASS, DHCP 10.0.2.15 + ping + HTTP + DNS). A ordem
   importa porque os dois podem existir ao mesmo tempo no PC real
   (celular espetado + placa Ethernet com cabo) — e o caminho
   principal tem que ser o do celular. Nesta parte A, só o
   virtio-net existe como backend real: o `rndis::init()` é um stub
   (detecta o slot de rede USB e devolve -1) e o NIC ainda não tem
   driver (R5).
2. Expõe `ready() / mac() / send_frame() / poll_rx()` com a mesma
   assinatura — `net.rs` passa a chamar `netdev::` em vez de
   `virtio_net::` (8 pontos: `:516`, `:577`, `:598`, `:749`, `:1424`,
   `:1471`, `:1495`, `:1497`, + `use crate::netdev;`).
3. `main.rs` chama `netdev::init()` (1 linha, no lugar do
   `virtio_net::init()` direto) — **depois** do `xhci::init()`: a
   rede USB só é detectada na enumeração, então o `init()` da
   fachada tem que vir depois do USB. O log do boot mostra
   `Fase 11 - netdev: virtio-net` (ou `usbnet` / `ausente`).

Sem essa fachada, o driver novo teria que ser chamado por `if` dentro
da stack — era o único acoplamento a desfazer, e era pequeno.

---

## 2.5. Caminho principal — tethering USB do celular (RNDIS)

**O celular:** POCO F3, Android 13, MIUI/HyperOS. O usuário liga o
celular no PC por cabo USB e ativa o tethering USB (Configurações →
Conexão e compartilhamento → Tethering USB, ou pelo atalho do
painel). O Android apresenta o celular como dispositivo de rede USB
e faz NAT do tráfego p/ a rede móvel/Wi-Fi do celular, com servidor
DHCP próprio (historicamente na faixa `192.168.42.0/24`; versões
mais novas usam `192.168.43.0/24` — o que vale é o que o DHCP do
celular entregar, não um endereço fixo).

### RNDIS ou CDC-NCM? (a confirmar no aparelho)

O Android usa **RNDIS por padrão na imensa maioria dos aparelhos
não-Pixel** — é o que o Linux atende com o driver `rndis_host`
(interface `usb0`, DHCP em cima). A exceção conhecida é o **Pixel 6
e mais novos**, que migraram o tethering p/ **CDC-NCM** (o padrão
aberto; Android 12+ abriu essa porta p/ outros fabricantes também).
O POCO F3 é de 2021, com firmware de fabricante (MIUI) — o esperado
é **RNDIS**, mas CDC-NCM não está descartado até ver o aparelho.
CDC-ECM **não** é o que o Android apresenta p/ tethering (ECM é o
que adaptadores USB-Ethernet usam) — os dois candidatos reais são
RNDIS e CDC-NCM.

**Como confirmar (no teste, R1):** no Gentoo, com o tethering
ligado, `lsusb -v` mostra as interfaces do celular. RNDIS aparece
com um dos trigêmeos de classe `E0/01/03`, `EF/04/01` ou
`02/02/FF` (interface de comunicação) + interface de dados classe
`0x0A`; CDC-NCM aparece como `02/0D/00` (comunicação) +
`0x0A` (dados). No Linux o `dmesg` diz direto (`rndis_host ...
register 'rndis_host'` vs `cdc_ncm ...`). **O OVSB vai descobrir
sozinho na enumeração** (§2.5.2): o driver lê as classes das
interfaces e decide. Se for RNDIS, implementa-se o RNDIS primeiro;
se for NCM, implementa-se o NCM primeiro e o RNDIS fica como
segundo protocolo (o esqueleto é o mesmo — só muda o encapsulamento
do quadro e as mensagens de controle).

### 2.5.1. O que o RNDIS precisa (protocolo, em resumo)

RNDIS é Ethernet tunelada em USB (especificação [MS-RNDIS] da
Microsoft, protocolo proprietário mas documentado e implementado
pelo Linux, FreeBSD e outros). O host (OVSB) vê uma placa Ethernet
comum — a pilha TCP/IP não sabe que há USB no meio.

| Peça | Como funciona |
|---|---|
| Endpoints | **Bulk OUT** (host → celular) + **Bulk IN** (celular → host) p/ os dados + **Interrupt IN** p/ notificações (`RESPONSE_AVAILABLE`) |
| Mensagens de controle | Vão por **transferência de controle no EP0** (requisições de classe CDC `SEND_ENCAPSULATED_COMMAND` / `GET_ENCAPSULATED_RESPONSE`, `0x00`/`0x01`): `INITIALIZE` (negocia versão e tamanho máximo de transferência) → `QUERY` (`OID_802_3_PERMANENT_ADDRESS` p/ ler o MAC; `OID_GEN_MAXIMUM_FRAME_SIZE`, `OID_GEN_LINK_SPEED`) → `SET` (`OID_GEN_CURRENT_PACKET_FILTER` p/ ligar o recebimento) → `KEEPALIVE` periódico |
| Dados | Cada quadro Ethernet vai embrulhado num `RNDIS_PACKET_MSG` (cabeçalho de 44 B: tipo, tamanho, offset/len dos dados, offset/len do out-of-band) no bulk OUT; o bulk IN devolve `RNDIS_PACKET_MSG` do mesmo formato. Um transfer pode trazer **vários** pacotes concatenados — o `poll_rx` tem que desembrulhar todos |
| DHCP | Em cima, normal: o celular é o servidor DHCP da rede USB; o `dhcp_run` do `net.rs` já existente funciona sem tocar (broadcast na interface USB) |
| MAC | Vem do `QUERY OID_802_3_PERMANENT_ADDRESS` — é o que alimenta `netdev::mac()` e o `CFG.mac` |

**Tamanho estimado:** médio, ~600–1000 linhas Rust (mínimo: init +
QUERY/SET + embrulho/desembrulho de pacotes + polling; sem
KEEPALIVE robusto nem múltiplos pacotes por transferência no
primeiro corte, se o celular aceitar — validar no teste). O CDC-NCM,
se for ele, é parecido ou um pouco menor (sem as mensagens RNDIS —
o controle é por notificações CDC padrão e os dados vão em NTBs).

**Docs de referência:** [MS-RNDIS] (Microsoft, especificação do
protocolo); Linux `drivers/net/usb/rndis_host.c` + `cdc_ether.c`
(a referência de como o host implementa — ler antes de escrever);
Wikipedia "RNDIS" (trigêmeos de classe e panorama Android).

### 2.5.2. Onde o driver de rede USB pluga no código que já existe

O xHCI já tem **tudo que o transporte precisa** — o driver de rede
USB é um consumidor novo em cima dele, não um re-trabalho do USB.
Levantamento lido em `kernel/src/drivers/xhci.rs` (2523 linhas):

| O que o RNDIS precisa | Onde já existe no `xhci.rs` | O que falta |
|---|---|---|
| Transferência de controle no EP0 (mensagens RNDIS) | `ctrl_transfer(slot, setup, data_pa, len, dir_in)` (:1190) — genérica; `get_descriptor`/`set_configuration` já usam | **Feito na parte A (2026-12-13):** wrapper público `xhci::usb_control` (adquire o `XhciGuard` sozinho). Chamar com os setups de `SEND_ENCAPSULATED_COMMAND` / `GET_ENCAPSULATED_RESPONSE` (novo uso, mesma função) |
| Bulk OUT/IN | `bulk_transfer(slot, ep_addr, buf_pa, len)` (:1395) + anéis bulk OUT/IN por slot (`BULK_OUT_RING`/`BULK_IN_RING`) — hoje usados só pelo BOT | **Feito na parte A:** `xhci::usb_bulk_out` (síncrono, teto curto ~3 s via `bulk_transfer_timeout`) p/ o TX + **variante assíncrona nova** `usb_bulk_in_enqueue` / `usb_bulk_in_poll` p/ o RX (o pré-requisito que faltava — ver §5.3 de `rede-usb-pesquisa.md`). Reutiliza o anel por slot; o celular tem slot próprio |
| Interrupt IN (notificação `RESPONSE_AVAILABLE`) | `queue_int_in(si)` (:1340) + anel INT por slot — hoje usado só pelo HID | Primeiro corte: **não usar** (o RPC faz polling direto do GET; a notificação é ignorada como o Linux faz). O `Configure Endpoint` da rede já inclui o endpoint interrupt desde a parte A. Generalizar p/ `queue_int_in_ep` fica p/ depois |
| Descobrir o celular na enumeração | `enumerate_port` (:1920) lê device descriptor + config descriptor completo e **varre as interfaces** procurando HID (classe 3) e mass storage BOT (classe 8, sub 6, proto 0x50) | **Feito na parte A:** a varredura reconhece interface de comunicação RNDIS (trigêmeos `E0/01/03`, `EF/04/01`, `02/02/FF`) ou NCM (`02/0D/00`, registrado como TODO — sem driver ainda) e a interface de dados (classe `0x0A`); guarda `usbnet`/`usbnet_proto`/`comm_iface`/`data_iface` + `bulk_out_ep`/`bulk_in_ep`/`int_ep_addr` no `UsbDev` (mesmo padrão dos campos `mass_storage`/`bulk_*_ep`) + `Configure Endpoint` p/ os 3 endpoints (`usbnet_configure_endpoints`, modelo `storage_init`) |
| Trava de acesso ao HC | `XhciGuard` (trava global; todos os BOT passam por ela) | O driver de rede passa pela mesma trava — serializa com o pendrive (cada wrapper público a adquire sozinho; nada de chamar com o guard segurado) |
| `poll()` do xHCI | `pub fn poll()` (:673) drena o event ring | O `poll_rx` da rede chama o `poll()` do xHCI e depois drena o bulk IN do celular |

**Limites do xHCI que o plano tem que respeitar:**

- **Só 4 slots** (`MAX_SLOTS = 4`): teclado + mouse + pendrive +
  celular = **exatamente 4**. Com os 4 ocupados não cabe mais
  nenhum dispositivo — e não há suporte a hub USB. Na prática:
  testar com teclado e mouse PS/2 (o gabicnt-2 tem porta PS/2) ou
  aceitar que o 4º dispositivo não enumera. **Não** é bloqueador
  do tethering, mas é o teto — registrar no teste quantos slots
  estavam ocupados.
- **Buffer de bulk único de 4 KiB, compartilhado** (`BULK_BUF`,
  :308): hoje é do BOT. **Feito na parte A (2026-12-13):** o driver
  de rede tem buffers próprios — `NET_RX_BUF` 16 KiB (cobre o
  `MaxTransferSize` 16384 do RNDIS) + `NET_TX_BUF` 2 KiB (quadro
  1514 B + cabeçalho RNDIS 44 B), estáticos, VA == PA
  (`xhci::net_rx_buf_pa()` / `net_tx_buf_pa()`).
- **O celular é USB 2.0 (High Speed).** O POCO F3 tem USB-C mas só
  USB 2.0 — ele enumera como High Speed no xHCI, o que o xHCI
  cobre. **Mas tem que estar numa porta USB 3.0 (azul) do PC:**
  as portas USB 2.0 do Panther Point podem estar roteadas p/ o
  EHCI, que o OVSB não tem (gaps §2). Se o celular for espetado
  numa porta preta e não enumerar, trocar p/ a azul antes de
  concluir que o driver está quebrado.
- **Ligar o tethering re-enumera o celular.** Com o tethering
  desligado o celular aparece como MTP/ADB (outra função USB);
  ao ligar, o gadget troca de função e o dispositivo
  re-enumera (reset no barramento). O driver tem que lidar com
  o celular **aparecendo depois do boot** (hotplug por Port
  Status Change já existe) e com o slot mudando — nada de
  assumir "celular no slot N" fixo. E o tethering tem que estar
  **ligado antes** de rodar o `nettest`, senão não há interface
  de rede p/ o DHCP achar.

### 2.5.3. Como fica a stack em cima do USB

Nada na pilha muda: o driver de rede USB implementa o mesmo
contrato da §2 (`ready/mac/send_frame/poll_rx` + `init` opcional)
e a fachada `netdev` o escolhe como primeiro. O DHCP (`dhcp_run`)
roda igual — o servidor é o celular em vez do slirp, e as
ressalvas da §6 continuam valendo (confirmar que o gateway veio
da opção 3 do DHCP do celular, não do fallback `10.0.2.2`; o
celular entrega gateway + DNS na opção 3/6 como qualquer roteador).
O `nettest`/`dnstest` reaproveitam sem tocar — só o servidor HTTP
do passo 3 do `nettest` continua precisando de um alvo na rede
(ver §4/R3: com internet de verdade, pode apontar p/ um IP real
da internet em vez de um servidor na LAN).

**Esqueleto do driver (estudo — não é código compilado):**

```rust
// kernel/src/drivers/usbnet.rs  (nome a confirmar na implementação;
//   pode virar rndis.rs + cdc_ncm.rs se os dois protocolos forem
//   implementados — o esqueleto abaixo é o RNDIS)

// Descoberta: na varredura de interfaces do enumerate_port
// (xhci.rs): classe E0/01/03, EF/04/01 ou 02/02/FF (RNDIS) ou
// 02/0D/00 (NCM) + dados classe 0x0A -> marca o slot como rede USB.

pub fn init() -> i32;          // 0 = OK, -1 = sem celular/falha (boot segue)
pub fn ready() -> bool;        // init OK + link (tethering ativo)?
pub fn mac() -> [u8; 6];       // MAC via QUERY OID_802_3_PERMANENT_ADDRESS
pub fn send_frame(frame: &[u8]) -> i32;  // embrulha em RNDIS_PACKET_MSG, bulk OUT
pub fn poll_rx();              // drena bulk IN -> desembrulha -> net::rx_frame(ptr, len)
```

Passos do `init()` (RNDIS):

1. Achar o slot de rede USB (marcado na enumeração; se não houver,
   `-1` — o boot segue e a `netdev` tenta o próximo driver).
2. `Configure Endpoint` p/ bulk OUT + bulk IN + interrupt IN
   (modelo: `storage_init`, xhci.rs:1631).
3. `INITIALIZE` por controle (EP0) → negociar `MaxTransferSize`.
4. `QUERY` p/ ler o MAC + `MaximumFrameSize`.
5. `SET OID_GEN_CURRENT_PACKET_FILTER` (directed + broadcast +
   multicast) p/ ligar o recebimento.
6. `READY = true`. O DHCP roda por cima na primeira chamada de
   `net_poll`/`dhcp_run` como hoje.

## 3. O NIC (fallback) ainda NÃO foi confirmado — os dois casos

**Este é o caminho secundário agora.** O driver Ethernet só entra
depois que o tethering USB estiver funcionando (checklist §4, R5),
como fallback p/ quando o celular não estiver ligado ou o tethering
falhar. Nada abaixo mudou tecnicamente — só a prioridade. O `lspci`
continua sendo o que decide qual dos dois casos implementar, e
continua bloqueando **este** driver (não o tethering).

**Busca por pistas no repo (2026-12-12):** grep por `82579`,
`RTL8111`, `8168`, `e1000`, `r8169`, `Realtek`, `ethernet controller`
em `PROGRESS.md`, `ROADMAP.md`, `docs/`, `kernel/`, `userland/` e
`Makefile` **não achou nenhuma pista do modelo** — só a frase do
`hardware-real-gaps.md` §4 ("placas H61/B75 dessa época costumam ter
Realtek RTL8111/8168 ou Intel 82579V — confirmar no PC com `lspci`")
e a do `pendrive-boot-plano.md` §8 ("provável Intel 82579V ou
Realtek"). **Nenhum modelo pode ser afirmado sem o `lspci`.**

**O que falta do usuário:** no Gentoo, rodar e mandar a saída de:

```bash
lspci -nn | grep -i net
```

(o `lspci` não saiu porque o SSH da VM pro PC foi bloqueado —
`Operation not permitted`; ver gaps §4). A linha do Ethernet
controller decide tudo. Se vier um terceiro modelo (ex.: outro
Realtek/Intel/Broadcom), o plano abaixo precisa de um terceiro caso —
registrar a saída inteira do `lspci -nn`, não só a linha de rede
(também confirma xHCI `8086:1e31`, HDA `8086:1e20`, VGA `8086:0152`).

**Correção ao gaps §4:** lá está escrito "e1000 (Intel)". O 82579V
**não** é e1000 — é **e1000e** (família diferente: o e1000 é o 82540EM
e afins; o 82579V é o GbE integrado do PCH Panther Point, driver
`e1000e` no Linux). O nome certo p/ cada caso está na tabela abaixo.

### Caso A — Intel 82579V → driver e1000e

| Item | Valor |
|---|---|
| PCI ID (confirmado na web, 2026-12-12) | `8086:1503` (82579LM é `8086:1502`) — classe `02-00-00`, driver Linux `e1000e` (`drivers/net/ethernet/intel/e1000e/netdev.c`) |
| Onde plugar | `pci::find(0x8086, 0x1503)`; BAR0 MMIO 128 KiB (ex.: `0xfe500000–0xfe51ffff`) + BAR1 4 KiB; I/O ports existem mas desabilitados — **usar MMIO** |
| O que o driver precisa fazer | Reset + `CTRL`/`STATUS`; ler MAC de `RAL0/RAH0`; anel RX/TX de descritores (legado, 1 fila); PHY **integrado** via MDIC (autoneg, sem PHY externo — o init do PHY é o que mais difere do 82574); habilitar RX/TX (`RCTL`/`TCTL`); `poll_rx` lê `ICR`/descritores |
| Tamanho estimado | **Médio, ~800–1500 linhas Rust** (mínimo: sem offloads, sem MSI, 1 fila, polling; o `e1000e` do Linux tem ~10k linhas com tudo — o mínimo é uma fração) |
| Docs de referência | Linux `drivers/net/ethernet/intel/e1000e/` (`netdev.c`, `82579.c`, `hw.h`, `regs.h`); datasheet "Intel 82579 Gigabit Ethernet Controller Datasheet" (Intel); OSDev "Intel 8254x Ethernet" só como intro — **não** é o mesmo chip (82579 ≠ 8254x) |
| Teste antes do PC real | **Dá, em parte, no QEMU:** `-device e1000e` emula o 82574L (`8086:10D3`), mesma família e mesmo layout de registradores — dá p/ validar anéis, RX/TX, DHCP e `nettest` no QEMU com slirp antes de levar ao PC. O init do PHY do 82579 é o que só o PC real prova. |

### Caso B — Realtek RTL8111/8168 → driver r8169

| Item | Valor |
|---|---|
| PCI ID (confirmado na web, 2026-12-12) | `10ec:8168` (toda a linha RTL8111/8168/8211/8411) — classe `02-00`, driver Linux `r8169` (`drivers/net/ethernet/realtek/r8169_main.c`); existe também o `r8168` fora-da-árvore da Realtek |
| Onde plugar | `pci::find(0x10EC, 0x8168)`; BAR0 I/O (256 B) **ou** BAR2 MMIO (4 KiB) — o chip aceita os dois; **MMIO é o preferido** (o modo I/O é legado e limitado) |
| O que o driver precisa fazer | Reset (`ChipCmd`); ler MAC dos registradores `MAC0–5` (offset 0x00); anel RX/TX de descritores; PHY via MDIO (`BMCR`, autoneg); habilitar RX/TX (`RxConfig`/`TxConfig`); `poll_rx` lê `IntrStatus`/descritores. **Atenção:** o 8168 tem muitas revisões de silício (rev 03/06/… mudam quirks) — o driver tem que ler a revisão e só ligar o que a revisão suporta |
| Tamanho estimado | **Médio, ~600–1200 linhas Rust** (mínimo: sem offloads, sem MSI, polling; o `r8169` do Linux tem ~7k linhas com tudo) |
| Docs de referência | Linux `drivers/net/ethernet/realtek/r8169_main.c`; datasheet RTL8111/8168 (Realtek — o documento oficial é o "RTL8111/8168 datasheet"); o driver `r8168` da Realtek como 2ª fonte |
| Teste antes do PC real | **Não dá no QEMU:** o QEMU não emula o RTL8168 (o `-device rtl8139` é o 8139, outro chip, driver `r8139too` — não serve). O primeiro teste do r8169 é **no PC real**, com o `nettest`/`dnstest`. Por isso o caso B é mais arriscado que o A. |

### O que muda entre os dois casos (resumo)

| Ponto | Caso A (Intel 82579V / e1000e) | Caso B (Realtek 8111/8168 / r8169) |
|---|---|---|
| Nome do driver no OVSB | `drivers/e1000e.rs` | `drivers/r8169.rs` |
| PCI ID | `8086:1503` | `10ec:8168` |
| Acesso aos registradores | MMIO BAR0 128 KiB (obrigatório) | MMIO BAR2 4 KiB (preferido; I/O é alternativa) |
| PHY | Integrado, via MDIC | Via MDIO (`BMCR`) |
| MAC | `RAL0/RAH0` | Registradores `MAC0–5` |
| Revisões de silício | 82579V é um chip só (LM é outro ID) | Várias revisões — ler e tratar quirks por revisão |
| Validação no QEMU antes do PC | Sim (`-device e1000e` → 82574L) | Não (sem emulação do 8168) |
| Tamanho | ~800–1500 linhas | ~600–1200 linhas |
| **O que NÃO muda** | A stack (`net.rs`), o DHCP, o DNS, o TLS, os testes, a fachada `netdev`, o `main.rs` (só soma 1 linha de init), o MVP do pendrive | idem |

**O que os dois casos compartilham (pré-requisito comum, fora do
driver):** generalizar as janelas MMIO — hoje só existem 2 janelas de
4 MB (`paging.rs`: `map_mmio_window` p/ virtio-gpu e
`map_mmio_window2` p/ xHCI). O NIC precisa de uma **3ª janela**
(128 KiB p/ o e1000e, 4 KiB p/ o r8169). É trabalho pequeno
(generalizar p/ N janelas), mas tem que entrar antes do driver —
ver gaps §5.

---

## 4. Checklist ordenado até a internet funcionando no PC real

Ordem de dependência — cada passo validado antes do próximo. Os
passos R0 são o MVP do pendrive (outra frente); a rede começa no R1.
**Reordenado em 2026-12-12 (correção do usuário): o caminho
principal é o tethering USB (R1–R4); o Ethernet é fallback (R5).**

- [ ] **R0 — MVP do pendrive pronto** (outra frente: B1–B6 do
  `pendrive-boot-plano.md`): boot por pendrive, VESA 2D, persistência
  em `/home`. Sem isso não há "PC usável" p/ testar rede em cima.
- [ ] **R1 — Confirmar o que o celular apresenta + o NIC (fallback).**
  No Gentoo, com o POCO F3 espetado numa porta USB 3.0 (azul) e o
  tethering USB ligado: `lsusb -v` (ou `dmesg`) p/ ver se o celular
  apresenta **RNDIS** (trigêmeos `E0/01/03`, `EF/04/01` ou
  `02/02/FF`) ou **CDC-NCM** (`02/0D/00`) — **isso decide qual
  protocolo o driver implementa primeiro (§2.5)**. Junto, rodar o
  `lspci -nn | grep -i net` p/ confirmar o NIC do fallback
  (`8086:1503` → caso A, e1000e; `10ec:8168` → caso B, r8169;
  outro → novo caso) e registrar a saída inteira do `lspci`
  (xHCI, HDA, VGA). **A pergunta "cabo ou Wi-Fi?" está respondida
  (tethering USB) — não precisa mais perguntar.**
- [x] **R2 — Fachada `netdev` + buffer de rede USB. FEITO na parte A
  (2026-12-13).** Desacoplado `net.rs` do `virtio_net::` (§2) com a
  ordem de tentativa **rede USB → NIC → virtio-net**, e criado o
  buffer RX/TX próprio da rede USB (`NET_RX_BUF` 16 KiB +
  `NET_TX_BUF` 2 KiB). Validado no QEMU: virtio-net continua
  funcionando igual (`nettest` PASS — DHCP 10.0.2.15 + ping + HTTP +
  DNS; `usbtest` PASS devs=3 + STOR PASS com o xHCI presente). A 3ª
  janela MMIO (gaps §5) **sai deste passo** — ela só serve p/ o NIC,
  então vai p/ o R5 junto com o driver Ethernet.
- [x] **R3 — Driver de rede USB (RNDIS primeiro, ou NCM conforme o
  R1).** `drivers/usbnet.rs` (ou `rndis.rs`/`cdc_ncm.rs`) + detecção
  na enumeração do xHCI + `pub mod` em `drivers/mod.rs` + init em
  `main.rs` (opcional, como o virtio-net). **Parte A (2026-12-13)
  já fez o transporte (`usb_control` / `usb_bulk_out` / bulk IN
  assíncrono / `usb_set_interface`), a detecção na enumeração, o
  `Configure Endpoint` e os buffers. Parte B (2026-12-13) fez o
  driver RNDIS em si (`drivers/rndis.rs`: RPC de controle com
  STALL = "sem resposta", INITIALIZE → QUERY do MAC → SET do
  filtro 0x2D + TX/RX por bulk, hotplug mínimo com re-init e
  throttle) + o gancho na `netdev` (tenta o RNDIS quando nenhum
  backend está ativo) + o DHCP só consumir a tentativa com link
  (`ensure_configured`).**
  **Sem validação no QEMU:**
  o QEMU não emula um celular em tethering — o primeiro teste é
  no PC real (R4). O que dá p/ testar antes no QEMU é só a fachada
  `netdev` (R2) + o comportamento sem celular (init -1, boot
  segue, `nettest` PASS no virtio-net).
- [ ] **R4 — DHCP + roteamento + DNS sobre o tethering + validação no
  PC real (com o usuário).** Passo a passo em
  `docs/rede-teste-pc-real.md`. Boot por pendrive no gabicnt-2 com o
  celular espetado (porta azul) e o tethering ligado → `nettest`
  (DHCP → ping no gateway do celular → HTTP) e `dnstest` (DNS por
  UDP/TCP p/ o DNS do DHCP e p/ 8.8.8.8). **Atenção:** o `nettest`
  atual fixa o gateway do slirp (`10.0.2.2`) nos passos de ping e
  HTTP — no PC real ele para no ping mesmo com a internet
  funcionando; o que vale no R4 é o IP do DHCP (`192.168.42.x`) +
  o `dnstest` PASS (o passo 3 do `nettest` pode apontar p/ um IP
  real da internet depois da adaptação — ver
  `rede-teste-pc-real.md` §6). Critério: IP da rede do celular
  (`192.168.42.x`/`43.x`) + gateway pingável + DNS resolvendo
  `example.com` → abrir um site real no Surf (HTTP primeiro).
  Registrar IP, gateway, DNS, o protocolo (RNDIS/NCM) e o tempo
  do DHCP. **É este passo que prova a internet no PC real.**
- [ ] **R5 — Driver do NIC (fallback, caso A ou B conforme o R1).**
  `drivers/e1000e.rs` ou `drivers/r8169.rs` + 3ª janela MMIO
  (gaps §5) + `pub mod` + init em `main.rs`. Caso A: validar
  primeiro no QEMU com `-device e1000e` (82574L). Caso B: sem
  QEMU — validação no PC real. Critério: com o celular
  **desplugado** e o cabo Ethernet plugado, `nettest` PASS — a
  `netdev` tem que cair p/ o NIC sozinha quando não há rede USB.
- [ ] **R6 — HTTPS (item 40) no PC real.** Com a rede no ar (por
  USB ou por Ethernet): Surf abrindo Google/YouTube por HTTPS
  (meta do item 40). Depende do relógio real p/ validar certificado
  (§6) e do Surf sem travar (handshake de pid, Frente 1).
  Critério: página carregada, não só "conectou".
- [ ] **R7 — Declarar o PC usável (com rede).** Só depois de R4+R6
  com prova real (o R5 é fallback — o PC já é usável com o
  tethering antes dele). Nada de declarar antes.

**Não entra neste checklist:** som HDA, 3D na HD 2500, ACPI/desligar,
RTC (só o que o TLS precisa — ver §6), Wi-Fi (§5).

---

## 5. Wi-Fi como follow-up separado

**Wi-Fi é outro trampo, separado do tethering USB e do Ethernet —
não entra nesta frente.** Driver Wi-Fi + WPA (autenticação,
handshake, criptografia) é um projeto próprio, do tamanho de um
driver Ethernet ou maior, e depende de saber qual é o chip Wi-Fi
do PC (que nem se sabe se existe — o `lspci` do R1 vai dizer se há
um controlador wireless).

**Pergunta "cabo ou Wi-Fi?" — RESPONDIDA em 2026-12-12:** o usuário
usa **tethering USB do celular** — nem cabo Ethernet nem Wi-Fi do
PC. Por isso o caminho principal desta frente é o driver de rede
USB (§2.5) e o Ethernet virou fallback (§3). O Wi-Fi continua
follow-up separado, só se um dia ele quiser a internet do PC sem
o celular espetado.

---

## 6. Ressalvas: o que a rede real muda em relação ao slirp do QEMU

A stack foi escrita e validada contra o slirp do QEMU. Na LAN real,
4 diferenças merecem atenção na implementação/validação:

1. **Gateway de fallback do slirp (`net.rs:1468`):** se o DHCP não
   trouxer a opção 3 (router), o código usa `0x0A000202`
   (10.0.2.2, o gateway do slirp). Numa LAN real sem opção 3, o
   gateway ficaria errado e nada sairia p/ a internet — o correto
   seria falhar explícito (ou logar) em vez de assumir o IP do
   slirp. Na prática todo DHCP de roteador doméstico manda a opção
   3, então é só uma validação: confirmar no R4 que o gateway veio
   do DHCP, não do fallback. **No tethering vale o mesmo:** o DHCP
   do celular entrega o gateway dele (o próprio celular, ex.
   `192.168.42.1`/`43.1`) na opção 3 — confirmar no R4 que o
   gateway usado é esse, não o `10.0.2.2` do slirp.
2. **Relógio real p/ o TLS:** o OVSB não tem RTC
   (`CLOCK_REALTIME == CLOCK_MONOTONIC`, gaps §7) — a hora certa
   só existe depois do boot. Validação de certificado TLS depende
   da hora: sem RTC, o HTTPS pode recusar certificados válidos (ou
   aceitar vencidos). Antes do R6, decidir: ler o RTC CMOS
   (portas `0x70`/`0x71`, trabalho pequeno, gaps §7) ou pegar a
   hora por NTP depois do DHCP (precisa de UDP, que já existe).
   **Sem uma das duas, o R6 não fecha.**
3. **Sem IPv6:** a pilha é só IPv4 (gaps: "IPv6 não existe no ORRA,
   adiado"). Numa LAN dual-stack, o DHCPv4 continua funcionando —
   não bloqueia nada, só não usa o IPv6.
4. **Limites da pilha que na LAN real pesam mais:** TCP stop-and-
   wait (1 segmento em voo, retransmissão de 1 s, sem janela
   deslizante) = throughput baixo mas funcional; sem fragmentação
   IP (fragmento é descartado — MTU 1500 da LAN está dentro); DHCP
   com **uma tentativa por boot COM link** (`dhcp_tried` — desde a
   parte B, `ensure_configured` só consome a tentativa quando o
   `netdev::ready()` é verdadeiro, então ligar o tethering depois
   do boot e rodar o `nettest` de novo funciona sem rebootar; com
   link, continua uma só tentativa por boot); sem loopback (127.0.0.1 dá
   `ENETUNREACH` — documentado, não muda).

Nenhuma dessas é bloqueador do driver — são validações/ajustes
pequenos do R4/R6.

---

## 7. Esqueleto do driver Ethernet (estudo — não é código compilado)

> O esqueleto do **driver de rede USB (caminho principal)** está na
> §2.5.3. Este aqui é só o do NIC (fallback, §3).

O que a implementação vai criar, quando o `lspci` chegar. Este
esqueleto é **estudo**: não foi escrito como arquivo `.rs`, não
compila e não entra no build — serve p/ a implementação começar
direto, sem re-levantar a interface.

```rust
// kernel/src/drivers/e1000e.rs  OU  kernel/src/drivers/r8169.rs
// (só um dos dois, conforme o lspci do R1)

// PCI IDs — onde plugar (pci::find):
//   caso A: const VENDOR: u16 = 0x8086; const DEVICE: u16 = 0x1503; // 82579V
//   caso B: const VENDOR: u16 = 0x10EC; const DEVICE: u16 = 0x8168; // RTL8111/8168

pub fn init() -> i32;          // 0 = OK, -1 = sem dispositivo/falha (boot segue)
pub fn ready() -> bool;        // init OK?
pub fn mac() -> [u8; 6];       // MAC lido do hardware no init
pub fn send_frame(frame: &[u8]) -> i32;  // quadro Ethernet completo, 0 ou -1
pub fn poll_rx();              // drena RX -> crate::net::rx_frame(ptr, len)
```

Passos do `init()` (iguais nos dois casos, registradores diferentes):

1. `pci::find(VENDOR, DEVICE)` → `(bus, dev, func)`; sem achar, `-1`.
2. Habilitar MMIO + bus master no command register (`pci::read32/
   write32(..., 4) | 7` — igual ao virtio-net).
3. Ler a BAR (MMIO), mapear com a **3ª janela MMIO** (generalizar
   `paging.rs` p/ N janelas — pré-requisito do R5, junto com o
   driver do NIC).
4. Reset do chip + ler o MAC + alocar anéis RX/TX de descritores
   (buffers estáticos, VA == PA, como o virtio-net).
5. Subir o link: PHY autoneg (MDIC no 82579 / MDIO no 8168) e
   esperar link-up (com timeout — sem link, `ready()` falso mas o
   boot segue).
6. Habilitar RX/TX, postar os buffers de RX, `READY = true`.

Plugar em: `drivers/mod.rs` (`pub mod e1000e;` ou `pub mod r8169;`),
`main.rs` (1 linha de init ao lado do virtio-net, §2), e a fachada
`netdev` (§2) p/ a stack enxergar o driver novo sem tocar em
`net.rs`.

---

## 8. Linhas exatas p/ o roadmap (`docs/ROADMAP-NOVAS-FASES.md`, Fase 11)

> **Não editar o roadmap diretamente** — outro agente está
> atualizando o checklist da Fase 11 lá. Estas são as linhas p/ o
> coordenador integrar no final.

Adicionar na Fase 11, depois do item 11.5 (ou como sub-itens de
11.2/11.5, a critério do coordenador):

```markdown
- [ ] **11.6.** Rede no PC real — internet funcionando no gabicnt-2 via **tethering USB do celular** (driver de rede USB + DHCP + roteamento + DNS + TLS), com o Ethernet como fallback. Depois do MVP do pendrive (boot + VESA + persistência), antes de declarar o PC usável.
- [ ] **11.6.1.** Confirmar o que o celular apresenta: com o POCO F3 espetado (porta USB 3.0) e o tethering ligado, `lsusb -v`/`dmesg` no Gentoo — RNDIS ou CDC-NCM (decide o protocolo do driver). Junto, confirmar o NIC do fallback com `lspci -nn` (`8086:1503` → e1000e p/ Intel 82579V; `10ec:8168` → r8169 p/ Realtek RTL8111/8168).
- [ ] **11.6.2.** Fachada `netdev` (desacoplar `net.rs` do `virtio_net::`; ordem de tentativa: rede USB → NIC → virtio-net) + buffer RX/TX próprio da rede USB.
- [ ] **11.6.3.** Driver de rede USB (`drivers/usbnet.rs`, RNDIS primeiro ou NCM conforme o 11.6.1) + detecção na enumeração do xHCI. Sem validação no QEMU (não há celular em tethering emulado) — primeiro teste no PC real.
- [ ] **11.6.4.** DHCP + roteamento + DNS sobre o tethering + validação no PC real com o usuário (`nettest` + `dnstest`; passo 3 do `nettest` pode apontar p/ um IP real da internet) → abrir um site real no Surf (HTTP). É este item que prova a internet no PC real.
- [ ] **11.6.5.** Driver do NIC como fallback (`drivers/e1000e.rs` ou `drivers/r8169.rs`, conforme o 11.6.1) + 3ª janela MMIO. Caso Intel: validar antes no QEMU com `-device e1000e` (82574L). Critério: com o celular desplugado e o cabo plugado, `nettest` PASS.
- [ ] **11.6.6.** HTTPS (item 40) no PC real — Surf abrindo Google/YouTube. Depende de relógio real (RTC ou NTP) p/ validar certificado.
- [ ] **11.6.7.** Validação final no PC real com o usuário + declarar o PC usável (com rede).
- [ ] **11.7 (follow-up, fora desta frente).** Wi-Fi no PC real (driver + WPA) — só se o usuário quiser internet sem o celular espetado (ver `docs/rede-pc-real.md` §5).
```

E na seção "Regras do usuário" da Fase 11, se couber:

```markdown
- Rede: **tethering USB do celular primeiro** (driver de rede USB nesta frente). Ethernet é fallback. Wi-Fi é follow-up separado.
```

---

## 9. O que ficou aguardando

1. **RNDIS ou CDC-NCM no POCO F3?** — a pergunta que decide o
   protocolo do driver. Confirmar no Gentoo com o tethering ligado
   (`lsusb -v` / `dmesg`) junto com o `lspci`. O esperado é RNDIS
   (POCO F3 é de 2021, firmware de fabricante), mas só o aparelho
   confirma — e o OVSB descobre sozinho na enumeração se o driver
   souber ler os dois trigêmeos.
2. **`lspci -nn` do usuário no Gentoo** (a linha do Ethernet
   controller) — sem ele, o driver do **fallback** não começa (o
   tethering não depende dele). O SSH da VM pro PC está bloqueado,
   então só o usuário roda.
3. **MVP do pendrive (B1–B6)** — a rede vem depois dele, não antes.
4. **Relógio real (RTC ou NTP)** — só vira obrigatório no R6 (HTTPS);
   decidir na hora do R6, não agora.

## 10. Referências (arquivos verificados)

- `kernel/src/drivers/xhci.rs` — xHCI completo; `ctrl_transfer`
  (:1190), `bulk_transfer` (:1395) + anéis bulk por slot, `queue_int_in`
  (:1340), `enumerate_port` (:1920, varredura de interfaces HID/BOT),
  `storage_init` (:1631, modelo p/ Configure Endpoint), `XhciGuard`,
  `MAX_SLOTS = 4` (:152), buffer de bulk único de 4 KiB (:308).
- `kernel/src/kernel/net.rs` — pilha TCP/IP, DHCP, `rx_frame` (:2335), `dhcp_run` (:1424), gateway de fallback (:1468), `net_poll` (:516).
- `kernel/src/drivers/virtio_net.rs` — o driver atual; interface `ready/mac/send_frame/poll_rx/init` (:362–491).
- `kernel/src/kernel/main.rs:328` — `virtio_net::init()` no boot.
- `kernel/src/drivers/pci.rs` — `find` (:96), `find_by_class` (:119).
- `kernel/src/drivers/mod.rs` — registro dos drivers.
- `kernel/src/kernel/syscall.rs:1938` — `net_poll()` nos loops de espera.
- `userland/nettest.c`, `userland/dnstest.c` — testes de rede (DHCP, ping, HTTP, DNS).
- `docs/hardware-real-gaps.md` §4 (Rede), §5 (MMIO), §7 (RTC/ACPI) e tabela geral.
- `docs/pendrive-boot-plano.md` §2.5 (virtio-net), §4 (PC gabicnt-2), §8 (checklist B1–B7).
- `docs/ROADMAP-NOVAS-FASES.md` — Fase 11 (checklist atual, não editado aqui).
- `ROADMAP.md` — item 40 (HTTPS/TLS, em andamento, Lia).
- PCI IDs confirmados na web em 2026-12-12: Intel 82579V `8086:1503`,
  driver `e1000e` (linux-hardware.org / LKDDb); Realtek RTL8111/8168
  `10ec:8168`, driver `r8169` (linux-hardware.org / LKDDb).
- Linux (referência p/ a implementação): `drivers/net/ethernet/intel/e1000e/`
  (`netdev.c`, `82579.c`, `hw.h`) e
  `drivers/net/ethernet/realtek/r8169_main.c`.
- RNDIS / tethering Android (confirmado na web em 2026-12-12):
  [MS-RNDIS] (Microsoft, especificação do protocolo); Linux
  `drivers/net/usb/rndis_host.c` + `cdc_ether.c`; Wikipedia "RNDIS"
  (trigêmeos de classe `E0/01/03`, `EF/04/01`, `02/02/FF`; Android
  usa RNDIS no tethering na maioria dos aparelhos não-Pixel; Pixel 6+
  migrou p/ CDC-NCM). DHCP do Android historicamente em
  `192.168.42.0/24` (versões mais novas: `192.168.43.0/24`).
