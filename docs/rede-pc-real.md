# Rede no PC real (gabicnt-2) — caminho até a internet funcionando

> **Data:** 2026-12-12 · **Frente:** Fase 11, rede no PC real · **Repo:**
> `~/workspace/ovsbk-orra/`, branch `roadmap/fase1-addrspace`, HEAD `93eeb60`
> · **Status: só levantamento + estudo — nada implementado, nada buildado,
> nada testado no hardware real.** O driver do NIC **só começa** quando o
> `lspci -nn` do usuário confirmar o modelo da placa.
>
> **Requisito do usuário (2026-12-12):** tem que rodar a internet do PC,
> tudo do PC — ele vai fazer a transição pro OVSB como sistema principal
> no PC real. A rede é **obrigatória antes de declarar o PC usável**, mas
> **não bloqueia o mínimo viável do pendrive** (boot + VESA 2D +
> persistência). Nada aqui muda o MVP.

Documentos irmãos: `docs/hardware-real-gaps.md` (§4, Rede),
`docs/pendrive-boot-plano.md` (§2.5, virtio-net; §4, PC gabicnt-2),
`docs/ROADMAP-NOVAS-FASES.md` (Fase 11 — checklist atual, **não editado
aqui**; as linhas a adicionar estão na §8 deste documento, p/ o
coordenador integrar).

---

## 0. Resumo curto

**A internet no PC real é um driver de distância.** Tudo acima do fio
já existe e já funciona no QEMU: pilha TCP/IP própria, DHCP, DNS real,
sockets AF_INET e TLS (item 40). O que falta é **só** o driver da placa
de rede real — o virtio-net some fora do QEMU e não há nada no lugar
dele. O resto (DHCP, roteamento, DNS, TLS) reaproveita quase sem tocar,
com 2 ressalvas pequenas (§6: gateway de fallback do slirp e relógio
p/ validar certificado TLS).

**Ordem certa:** boot + VESA + persistência (MVP, B1–B6 do plano do
pendrive) → driver do NIC → DHCP/roteamento/DNS no PC real → HTTPS
(item 40) no PC real → declarar o PC usável.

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

### O que falta plugar (trabalho pequeno, na hora de implementar)

Hoje `net.rs` chama `virtio_net::` **direto** — não há uma fachada de
"dispositivo de rede". Na implementação, criar um `netdev` fino
(ex.: `kernel/src/kernel/netdev.rs` ou um módulo em `drivers/`):

1. Tenta os drivers em ordem (NIC real primeiro no PC, virtio-net no
   QEMU — ou: NIC se presente, senão virtio-net) e guarda qual está
   ativo.
2. Expõe `ready() / mac() / send_frame() / poll_rx()` com a mesma
   assinatura — `net.rs` passa a chamar `netdev::` em vez de
   `virtio_net::` (4 pontos de chamada + `ensure_configured`).
3. `main.rs` chama `init()` de cada driver (cada um retorna -1 se o
   hardware não existir; o boot segue).

Sem essa fachada, o driver novo teria que ser chamado por `if` dentro
da stack — é o único acoplamento a desfazer, e é pequeno.

---

## 3. O NIC ainda NÃO foi confirmado — os dois casos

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

- [ ] **R0 — MVP do pendrive pronto** (outra frente: B1–B6 do
  `pendrive-boot-plano.md`): boot por pendrive, VESA 2D, persistência
  em `/home`. Sem isso não há "PC usável" p/ testar rede em cima.
- [ ] **R1 — Confirmar o NIC com `lspci -nn` no Gentoo.**
  **Bloqueia a implementação do driver.** Saída esperada: a linha do
  Ethernet controller (`8086:1503` → caso A; `10ec:8168` → caso B;
  outro → novo caso). Registrar também a saída inteira (xHCI, HDA,
  VGA). **Pergunta junto: cabo ou Wi-Fi?** (ver §5.)
- [ ] **R2 — Fachada `netdev` + 3ª janela MMIO.** Desacoplar `net.rs`
  do `virtio_net::` (§2) e generalizar as janelas MMIO p/ N
  (gaps §5). Validar no QEMU: virtio-net continua funcionando
  igual (nenhuma regressão no `nettest`).
- [ ] **R3 — Driver do NIC (caso A ou B, conforme o R1).**
  `drivers/e1000e.rs` ou `drivers/r8169.rs` + `pub mod` em
  `drivers/mod.rs` + init em `main.rs` (opcional, como o virtio-net).
  Caso A: validar primeiro no QEMU com `-device e1000e` (82574L).
  Caso B: sem QEMU — ir direto p/ validação no PC real (R5).
- [ ] **R4 — DHCP + roteamento + DNS na LAN real.** Com o driver no
  ar: `nettest` (DHCP → ping no gateway → HTTP) e `dnstest`
  (DNS por UDP/TCP p/ o DNS do DHCP e p/ 8.8.8.8). O `nettest`
  precisa de um servidor HTTP na LAN real no lugar do `10.0.2.2:18081`
  do harness do QEMU — ex.: um `python3 -m http.server` no Gentoo
  servindo uma página de teste, ou apontar o passo 3 p/ um IP real
  da internet. Critério: IP da LAN + gateway pingável + DNS
  resolvendo `example.com`.
- [ ] **R5 — Validação no PC real (com o usuário).** Boot por
  pendrive no gabicnt-2 com cabo plugado → `nettest` PASS +
  `dnstest` ok → abrir um site real no Surf (HTTP primeiro, depois
  HTTPS). Registrar IP, gateway, DNS e o tempo do DHCP.
- [ ] **R6 — HTTPS (item 40) no PC real.** Com a rede no ar: Surf
  abrindo Google/YouTube por HTTPS (meta do item 40). Depende do
  relógio real p/ validar certificado (§6) e do Surf sem travar
  (handshake de pid, Frente 1). Critério: página carregada, não só
  "conectou".
- [ ] **R7 — Declarar o PC usável (com rede).** Só depois de R5+R6
  com prova real. Nada de declarar antes.

**Não entra neste checklist:** som HDA, 3D na HD 2500, ACPI/desligar,
RTC (só o que o TLS precisa — ver §6), Wi-Fi (§5).

---

## 5. Wi-Fi como follow-up separado

**Wi-Fi é outro trampo, separado do Ethernet — não entra nesta
frente.** Driver Wi-Fi + WPA (autenticação, handshake, criptografia)
é um projeto próprio, do tamanho de um driver Ethernet ou maior, e
depende de saber qual é o chip Wi-Fi do PC (que nem se sabe se
existe — o `lspci` do R1 vai dizer se há um controlador wireless).

**Pergunta p/ o usuário (registrada aqui, a responder junto com o
`lspci`):**

> **Você usa cabo ou Wi-Fi no PC?** Se for cabo, a rede do OVSB é
> só o driver Ethernet desta frente. Se for Wi-Fi (ou se o PC nem
> tem cabo chegado onde ele fica), precisa de uma frente separada
> p/ o Wi-Fi — e vale já mandar o `lspci -nn` completo p/ ver se há
> placa wireless e qual é.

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
   do DHCP, não do fallback.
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
   com **uma tentativa por boot** (`dhcp_tried` — se o cabo estiver
   desplugado no boot e plugar depois, não há retry até rebootar;
   documentar, não corrigir agora); sem loopback (127.0.0.1 dá
   `ENETUNREACH` — documentado, não muda).

Nenhuma dessas é bloqueador do driver — são validações/ajustes
pequenos do R4/R6.

---

## 7. Esqueleto do driver (estudo — não é código compilado)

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
   `paging.rs` p/ N janelas — pré-requisito R2).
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
- [ ] **11.6.** Rede no PC real — internet funcionando no gabicnt-2 (driver do NIC + DHCP + roteamento + DNS + TLS). Depois do MVP do pendrive (boot + VESA + persistência), antes de declarar o PC usável.
- [ ] **11.6.1.** Confirmar o NIC com `lspci -nn` no Gentoo (bloqueia o driver: `8086:1503` → e1000e p/ Intel 82579V; `10ec:8168` → r8169 p/ Realtek RTL8111/8168) + responder: cabo ou Wi-Fi?
- [ ] **11.6.2.** Fachada `netdev` (desacoplar `net.rs` do `virtio_net::`) + 3ª janela MMIO p/ o NIC.
- [ ] **11.6.3.** Driver do NIC (`drivers/e1000e.rs` ou `drivers/r8169.rs`, conforme o 11.6.1). Caso Intel: validar antes no QEMU com `-device e1000e` (82574L).
- [ ] **11.6.4.** DHCP + roteamento + DNS na LAN real (`nettest` + `dnstest` no PC real; servidor HTTP na LAN p/ o passo 3 do `nettest`).
- [ ] **11.6.5.** HTTPS (item 40) no PC real — Surf abrindo Google/YouTube. Depende de relógio real (RTC ou NTP) p/ validar certificado.
- [ ] **11.6.6.** Validação final no PC real com o usuário + declarar o PC usável (com rede).
- [ ] **11.7 (follow-up, fora desta frente).** Wi-Fi no PC real (driver + WPA) — só se o usuário usar Wi-Fi (ver `docs/rede-pc-real.md` §5).
```

E na seção "Regras do usuário" da Fase 11, se couber:

```markdown
- Rede: **Ethernet primeiro** (driver do NIC desta frente). Wi-Fi é follow-up separado.
```

---

## 9. O que ficou aguardando

1. **`lspci -nn` do usuário no Gentoo** (a linha do Ethernet
   controller) — sem ele, nenhum driver começa. O SSH da VM pro PC
   está bloqueado, então só o usuário roda.
2. **Cabo ou Wi-Fi?** — pergunta registrada na §5, junto com o `lspci`.
3. **MVP do pendrive (B1–B6)** — a rede vem depois dele, não antes.
4. **Relógio real (RTC ou NTP)** — só vira obrigatório no R6 (HTTPS);
   decidir na hora do R6, não agora.

## 10. Referências (arquivos verificados)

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
