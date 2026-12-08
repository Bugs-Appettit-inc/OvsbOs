# net.rs - Stack de rede AF_INET (ARP/IP/ICMP/UDP/TCP + DHCP)

**Caminho do Código:** `src/kernel/net.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [virtio_net.rs](virtio_net.rs.md) (driver, RX/TX), [pit.rs](pit.rs.md) (`now_ms`), [syscall.rs](syscall.rs.md) (sockets nativos), [process.rs](process.rs.md) (PCB)
**É dependência de:** [syscall.rs](syscall.rs.md) (`sock_*` nativos), [syscalls.rs](../compat/linux/syscalls.rs.md) (socket/connect/sendto/recvfrom/getsockopt Linux 41/42/44/45/55), [initramfs.rs](initramfs.rs.md) (nettest/dnstest)

## 📌 Responsabilidade
- Implementar o stack de rede IPv4 do ORRA sobre o virtio-net: Ethernet, ARP (cache de 16 entradas, sem expiração), IPv4, ICMP echo, UDP (fila de 4 datagramas por socket) e TCP (stop-and-wait, MSS 1460, janela de RX 16 KiB, retransmissão SYN/DATA/FIN a cada 1 s até 5×).
- Fazer o DHCP (opção 6 = servidor DNS) e expor IP/gateway/DNS do guest ao userland (`our_ip`, `dns_server`, `our_mac`).
- Ser o transporte do `web`, do `nettest` e do item 22 (pacotes por HTTP): o userland só vê sockets AF_INET; o stack inteiro roda em ring 0.

## ⚙️ Detalhes de Implementação
- **Configuração:** `DhcpCfg { ip, gw, dns, mask }` em host order; `dhcp_wait`/`dhcp_run` parseiam a oferta (opção 6 → `cfg.dns`); o log de boot imprime `[NET] dhcp ip=... gw=... dns=...`. No QEMU user networking o slirp entrega ip 10.0.2.15, gw 10.0.2.2, dns 10.0.2.3.
- **Sockets:** `InetSock` (max 32) com kind STREAM/DGRAM/RAW; `TcpCb` (max 16) com estados CLOSED/LISTEN/SYN_SENT/SYN_RCVD/ESTABLISHED/FIN_WAIT1/FIN_WAIT2/CLOSE_WAIT. `sock_create/bind/listen/accept/connect/send/sendto/recv/recvfrom/getsockname/getpeername/readable/writable/dead/has_pending`.
- **`dns_server() -> u32` (correção do teste manual, item 22):** dispara o DHCP preguiçoso (como o `getsockname`) e devolve `cfg.dns` em host order. O userland o lê via `getsockopt(fd, SOL_SOCKET=1, 1000)` — `SO_ORRA_DNS`, optname 1000 fora do range Linux de SOL_SOCKET (ver `syscalls.rs.md`); devolve `struct in_addr` (4 bytes, network order) e `*optlen=4`. O resolver real (`userland/apps/dns_resolve.h`, `nettest.c`) usa esse DNS por UDP:53, depois por TCP:53, com fallback p/ 8.8.8.8.
- **`ip_send_raw` — frame no heap:** o frame `[0u8; MTU + 14]` (1560 B) vivia na pilha do kernel (12 KB por processo) e o prólogo reservava-o incondicionalmente — com o aninhamento ARP-wait → `net_poll` → `tcp_tick` → `tcp_send_seg` → `ip_send_raw` (3 níveis aninhados + `tcp_send_rst`), o `KSTACK-OVERFLOW` estourava antes de qualquer early return. Fix: `Box::new([0u8; MTU + 14])`; o frame do `ip_send_raw` caiu de 0x618 para 0x68 (objdump). Precedente: o frame do LOOPBACK já era `Box`.
- **`tcp_send_seg` não espera ARP:** chama `ip_send_raw(..., can_wait=false)` (como `tcp_send_ack`/`tcp_send_rst`/resposta ICMP já faziam). Com MAC sem cache o SYN inicial é descartado e a retransmissão `RTX_SYN` (1 s) o envia quando o ARP reply já foi cacheado; o `tcp_send` reenvia os dados no loop de espera. Antes, `can_wait=true` fazia `arp_lookup` → `wait_until` → `net_poll` → `tcp_tick` → `tcp_send_seg` de novo, aninhando ~1,5 KB por nível na kstack de 12 KB. O `POLLING` AtomicBool guarda o `net_poll` contra reentrância, mas não contra esse aninhamento via envio em contexto de RX/tick.
- **Roteamento via gateway (fix do TCP externo, 2026-12-08):** `ip_send_raw` resolve o MAC do next-hop, não do destino: se `(dst & netmask) != (nosso IP & netmask)`, o ARP é feito p/ `cfg.gateway` (preenchido pelo DHCP, nunca usado antes p/ rotear) e o quadro Ethernet vai p/ o MAC do gateway; o cabeçalho IP continua com o `dst` real. Antes o ARP era p/ o IP externo direto — o slirp só responde ARP pelo gateway/DNS, o MAC nunca vinha e o primeiro SYN era descartado. Sem gateway/netmask configurados (DHCP ainda não rodou) o comportamento antigo é mantido (ARP p/ o destino). Broadcast e loopback não passam pelo roteamento.
- **RTX_SYN por estado (fix do TCP externo, 2026-12-08):** o `tcp_tick` retransmitia o SYN sempre como SYN|ACK com ack=0, mesmo p/ cliente em SYN_SENT — segmento inválido p/ o peer: o libslirp só aceita SYN puro p/ conexão nova (`tcp_input.c:780-820`, qualquer coisa diferente de TH_SYN vai p/ `dropwithreset`) e manda RST sem criar o socket de saída; por isso o tcpdump no host nunca viu SYN saindo e o `connect()` devolvia -111. Agora: SYN puro quando SYN_SENT (cliente), SYN|ACK só quando SYN_RCVD (servidor, `rcv_nxt` já válido).
- **ARP:** `arp_lookup` espera até 2 s pelo reply (`wait_until` + `net_poll`); o cache não expira, então um MAC cacheado nunca some no meio de uma conexão estabelecida (sem EPIPE por perda de rota ARP).
- **TCP:** `sock_connect` espera até 10 s pelo ESTABLISHED; `tcp_tick` retransmite SYN a cada 1 s até 5×; `tcp_send` é stop-and-wait (um segmento em voo, reenvio pelo remetente). `tcp_input` trata SYN/SYN+ACK/ACK/DATA/FIN/RST e enfileira no listener (pending até 4).
- **UDP:** `udp_send_raw`/`udp_input` com checksum pseudo-header; `push_dgram` enfileira (max 4) e descarta o mais antigo quando cheio.
- **ICMP:** echo request/reply; `icmp_input` responde com o mesmo payload.
- **RX:** `rx_frame` (chamado pelo driver) despacha por EtherType (0x0800 IP, 0x0806 ARP); `net_poll` drena a fila de RX do virtio-net e roda `tcp_tick`.

## 🔗 Interligações
- **Conexão com Kernel:** `virtio_net.rs` entrega frames em `rx_frame` e transmite via `send_frame`; `pit.rs` dá o relógio p/ timeouts/retransmissões; `syscall.rs` expõe os sockets nativos (números ORRA) ao userland.
- **Conexão com Userland:** `nettest` (passos DHCP/PING/TCP/UDP/DNS/ACCEPT), `dnstest` (prova do DNS real), `web` e `appstest` (resolver real via `SO_ORRA_DNS`), item 22 (downloads HTTP).

## 💡 Notas e Débitos Técnicos
- Validado no QEMU 2026-12-07 (correção do DNS): `dnstest` — `tcp-dhcp OK 198.18.53.3` (example.com resolvido por TCP p/ o DNS do DHCP, sem o stub), `DONE ok=2/6`, EXC=0; `nettest` PASS com o DNS real; `web http://example.com` resolve o DNS (o HTTP falha no sandbox, ver abaixo).
- **Limitação do sandbox:** UDP de saída do host é bloqueado (EPERM) e TCP direto p/ IPs externos é resetado/recusado — por isso, aqui, só o DNS por TCP p/ o slirp funciona (o slirp encaminha TCP ao resolver do host 198.19.0.1) e o HTTP p/ hosts reais falha com ECONNREFUSED (-111). Numa rede normal (PC do usuário) os caminhos UDP respondem primeiro e o HTTP real funciona.
- O cache ARP sem expiração é uma simplificação aceita: sem churn de MAC no QEMU/slirp, e o `tcp_send` reenvia após retransmissão.
- Sem IPv6 (só IPv4) — decisão do usuário em 2026-12-07, fora do roadmap atual.
- Sem fragmentação IP (MTU 1500, pacotes maiores são truncados) e sem TCP window scaling / SACK / Nagle — stop-and-wait é suficiente p/ HTTP de pacotes pequenos (item 22).
