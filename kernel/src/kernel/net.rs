// OvsbOS ORRA - Pilha TCP/IP minima em kernel (Fase 4 item 15).
//
// Ethernet + ARP + IPv4 + ICMP (ping) + UDP + TCP, com DHCP client
// e sockets AF_INET (stream/dgram/raw-ICMP) p/ o userland. Desenho:
//   - Sem IRQ e sem thread de rede: tudo e dirigido pelos loops de
//     espera das syscalls (`net_poll` = drena o RX do backend ativo
//     (netdev) +
//     retransmissoes do TCP). Pacote que chega enquanto ninguem espera
//     fica na fila de RX ate a proxima syscall de rede — aceitavel
//     p/ o uso do item (o desktop nao usa AF_INET).
//   - TCP stop-and-wait: um segmento em voo por vez, retransmissao
//     de 1 s (max 5), sem janela deslizante, sem congestion control,
//     sem TIME_WAIT (o close manda FIN e libera o TCB na hora —
//     documentado). MSS 1460. Sem fragmentacao IP (fragmento e
//     descartado — o slirp nao fragmenta o trafego do teste).
//   - UDP: fila de datagramas por socket (4 x 1500 B). DNS e feito
//     pelo userland (o resolver do musl) sobre UDP — o kernel so
//     entrega os datagramas.
//   - DHCP: DISCOVER/OFFER/REQUEST/ACK por broadcast, preguicoso
//     (roda na primeira operacao AF_INET que precisa de IP; uma
//     tentativa por boot — sem ela, ENETUNREACH).
//   - ICMP: echo reply (responde ping) e SOCK_RAW/IPPROTO_ICMP p/
//     o userland mandar echo request (o `nettest` usa p/ pingar o
//     gateway). Loopback (127.0.0.1) NAO existe: conectar nele da
//     ENETUNREACH (documentado).
//   - Checksums calculados pela pilha (sem offload: o driver nao
//     negocia CSUM/GSO). O checksum UDP e calculado de verdade
//     (o slirp aceitaria 0, mas o correto e calcular).
//
// Concorrencia: tabelas sob `spin::Mutex` (padrao do socket.rs);
// nunca se segura uma trava durante `send_frame` ou `scheduler()`
// (o TX pode ceder a CPU) — as secoes criticas sao curtas e copiam
// o estado p/ fora antes de qualquer I/O.
//
// **Caminho do Codigo:** `src/kernel/net.rs`
// **Depende de:** [netdev.rs](netdev.rs)
//   (fachada de dispositivo de rede — o driver por baixo e o
//   virtio-net no QEMU, a rede USB no PC real)
//   (driver), [../drivers/pit.rs](../drivers/pit.rs) (tempo p/
//   retransmissao/DHCP), [process.rs](process.rs) (scheduler),
//   [syscall.rs](syscall.rs) (`check_blocked`)
// **E dependencia de:** [syscall.rs](syscall.rs) (read/write/poll),
//   [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs)
//   (socket AF_INET: 41..55, 51/52 getsockname/getpeername)

use alloc::boxed::Box;
use spin::Mutex;

use crate::drivers::pit;
use crate::netdev;

// --- Constantes do protocolo ---

const ETH_P_IP: u16 = 0x0800;
const ETH_P_ARP: u16 = 0x0806;
const IP_ICMP: u8 = 1;
const IP_TCP: u8 = 6;
const IP_UDP: u8 = 17;
const TCP_FIN: u8 = 0x01;
const TCP_SYN: u8 = 0x02;
const TCP_RST: u8 = 0x04;
const TCP_PSH: u8 = 0x08;
const TCP_ACK: u8 = 0x10;
const MSS: usize = 1460;
const MTU: usize = 1500;
const TCP_RX_SIZE: usize = 16384;
const UDP_Q: usize = 4;
const MAX_SOCKS: usize = 32;
const MAX_TCBS: usize = 16;
const ARP_CACHE: usize = 16;

// Errnos Linux (negativos no retorno).
const EINVAL: i32 = -22;
const EAGAIN: i32 = -11;
const ENOTCONN: i32 = -107;
const ECONNREFUSED: i32 = -111;
const ETIMEDOUT: i32 = -110;
const EADDRINUSE: i32 = -98;
const ENETUNREACH: i32 = -101;
const EISCONN: i32 = -106;
const EPIPE: i32 = -32;
const ECONNRESET: i32 = -104;
const EOPNOTSUPP: i32 = -95;
const EINTR: i32 = -4;
const ENOMEM: i32 = -12;
const EADDRNOTAVAIL: i32 = -99;

// Tipos de socket (campo `kind` do InetSock).
pub const SK_STREAM: u8 = 1;
pub const SK_DGRAM: u8 = 2;
pub const SK_RAW: u8 = 3;

// Estados de socket stream.
const SS_CLOSED: u8 = 0;
const SS_LISTEN: u8 = 1;
const SS_SYN_SENT: u8 = 2;
const SS_ESTABLISHED: u8 = 3;
const SS_CLOSE_WAIT: u8 = 4;

// Estados de TCB.
const TC_SYN_SENT: u8 = 2;
const TC_SYN_RCVD: u8 = 3;
const TC_ESTABLISHED: u8 = 4;
const TC_FIN_WAIT1: u8 = 5;
const TC_FIN_WAIT2: u8 = 6;
const TC_CLOSE_WAIT: u8 = 7;
const TC_CLOSED: u8 = 0;

// O que a retransmissao deve reenviar.
const RTX_NONE: u8 = 0;
const RTX_SYN: u8 = 1;
const RTX_DATA: u8 = 2;
const RTX_FIN: u8 = 3;

// --- Helpers de byte order / checksum ---

fn be16(b: &[u8], off: usize) -> u16 {
    ((b[off] as u16) << 8) | b[off + 1] as u16
}
fn be32(b: &[u8], off: usize) -> u32 {
    ((b[off] as u32) << 24)
        | ((b[off + 1] as u32) << 16)
        | ((b[off + 2] as u32) << 8)
        | b[off + 3] as u32
}
fn put_be16(b: &mut [u8], off: usize, v: u16) {
    b[off] = (v >> 8) as u8;
    b[off + 1] = v as u8;
}
fn put_be32(b: &mut [u8], off: usize, v: u32) {
    b[off] = (v >> 24) as u8;
    b[off + 1] = (v >> 16) as u8;
    b[off + 2] = (v >> 8) as u8;
    b[off + 3] = v as u8;
}

/// Soma de ones-complement sobre `data` (comprimento impar ganha
/// zero no fim). Devolve o checksum ja complementado.
fn csum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i + 1 < data.len() {
        sum += be16(data, i) as u32;
        i += 2;
    }
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Checksum de um pseudo-cabecalho IP + dados (TCP/UDP).
fn csum_pseudo(src: u32, dst: u32, proto: u8, data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    sum += (src >> 16) as u16 as u32 + (src & 0xFFFF) as u32;
    sum += (dst >> 16) as u16 as u32 + (dst & 0xFFFF) as u32;
    sum += proto as u32;
    sum += data.len() as u32;
    let mut i = 0;
    while i + 1 < data.len() {
        sum += be16(data, i) as u32;
        i += 2;
    }
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

fn ip_to_str(ip: u32) -> [u8; 16] {
    let mut s = [0u8; 16];
    let mut n = 0usize;
    for i in 0..4 {
        let mut v = ((ip >> (24 - i * 8)) & 0xFF) as u32;
        // Centenas, dezenas, unidades (sem zeros a esquerda).
        let mut digits = [0u8; 3];
        let mut nd = 0usize;
        if v == 0 {
            digits[0] = b'0';
            nd = 1;
        } else {
            let mut tmp = [0u8; 3];
            let mut t = 0usize;
            while v > 0 {
                tmp[t] = b'0' + (v % 10) as u8;
                v /= 10;
                t += 1;
            }
            while t > 0 {
                digits[nd] = tmp[t - 1];
                nd += 1;
                t -= 1;
            }
        }
        for d in 0..nd {
            s[n] = digits[d];
            n += 1;
        }
        if i < 3 {
            s[n] = b'.';
            n += 1;
        }
    }
    let mut out = [0u8; 16];
    out[..n].copy_from_slice(&s[..n]);
    out
}

fn log_ip(ip: u32) {
    let s = ip_to_str(ip);
    let mut i = 0;
    while i < s.len() && s[i] != 0 {
        crate::serial_putchar(s[i]);
        i += 1;
    }
}

// --- Estado global ---

#[derive(Clone, Copy)]
struct NetConfig {
    mac: [u8; 6],
    ip: u32,
    netmask: u32,
    gateway: u32,
    dns: u32,
    configured: bool,
    dhcp_tried: bool,
    ip_id: u16,
    isn_base: u32,
    next_port: u16,
}

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig {
            mac: [0; 6],
            ip: 0,
            netmask: 0,
            gateway: 0,
            dns: 0,
            configured: false,
            dhcp_tried: false,
            ip_id: 0,
            isn_base: 0x1000_0000,
            next_port: 49152,
        }
    }
}

static CFG: Mutex<NetConfig> = Mutex::new(NetConfig {
    mac: [0; 6],
    ip: 0,
    netmask: 0,
    gateway: 0,
    dns: 0,
    configured: false,
    dhcp_tried: false,
    ip_id: 0,
    isn_base: 0x1000_0000,
    next_port: 49152,
});

#[derive(Clone, Copy, Default)]
struct ArpEntry {
    ip: u32,
    mac: [u8; 6],
    valid: bool,
    seen_ms: u64,
}

static ARP: Mutex<[ArpEntry; ARP_CACHE]> = Mutex::new([ArpEntry {
    ip: 0,
    mac: [0; 6],
    valid: false,
    seen_ms: 0,
}; ARP_CACHE]);
static ARP_NEXT: Mutex<usize> = Mutex::new(0);

/// Slot do DHCP: a resposta (OFFER/ACK) chega por udp_input e fica
/// aqui ate o `dhcp_run` ler.
static mut DHCP_RX: [u8; 1500] = [0; 1500];
static mut DHCP_RX_LEN: usize = 0;
/// Estamos esperando resposta de DHCP (udp_input entrega p/ o slot).
static DHCP_WAITING: Mutex<bool> = Mutex::new(false);

/// Loopback p/ o proprio IP: pacote IP (sem cabecalho Ethernet)
/// destinado a nos mesmos, aguardando entrega por `net_poll`.
/// Um slot so — o teste manda um pacote de cada vez; um segundo
/// pacote com o slot ocupado e descartado (documentado). `ip_send_raw`
/// enfileira e `net_poll` drena via `ip_input`. A entrega nunca e
/// sincrona no envio: o remetente pode estar com SOCKS/TCBS travado
/// (ex.: tcp_send_seg chamado de dentro do tcp_input) e `ip_input`
/// trava esses mesmos Mutexes — entregar na hora deadlockaria.
/// O pacote vive no HEAP (Box): a pilha do kernel tem so 12 KB e
/// `ip_send_raw` ja usa ~1,5 KB com o quadro `f` — um [u8; 1500] na
/// pilha estourou a pilha dentro de sock_connect/wait_until
/// (KSTACK-OVERFLOW, q15).
static LOOPBACK: Mutex<Option<(Box<[u8; 1500]>, usize)>> = Mutex::new(None);

/// Reentrancia do poll_rx: o `arp_lookup` pode ser chamado de dentro
/// do processamento de um quadro (tcp_input); sem a trava, o wait
/// dele chamaria poll_rx de novo e travaria esperando um ARP que
/// ninguem drena. Com a trava, o poll interno vira no-op e o quadro
/// que precisa de ARP e descartado (o peer retransmite — ver
/// `ip_send`).
static POLLING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// [u8; 1500] nao tem Default no Rust (so ate 32): impl manual.
#[derive(Clone, Copy)]
struct Dgram {
    src_ip: u32,
    src_port: u16,
    len: u16,
    data: [u8; 1500],
}

impl Default for Dgram {
    fn default() -> Self {
        Dgram { src_ip: 0, src_port: 0, len: 0, data: [0; 1500] }
    }
}

#[derive(Clone, Copy)]
struct InetSock {
    used: bool,
    refs: u16,
    kind: u8,
    proto: u8, // RAW: IPPROTO (1 = ICMP); resto: 0
    state: u8, // stream: SS_*; dgram/raw: 0
    local_port: u16,
    local_ip: u32,
    remote_ip: u32,
    remote_port: u16,
    tcb: i16, // indice do TCB (-1 = nenhum)
    rxq: [Dgram; UDP_Q],
    rx_head: usize,
    rx_count: usize,
    pending: [i16; 4], // listener: TCBs com handshake completo
    pending_count: usize,
    backlog: usize,
    err: i32, // erro pendente (ex.: ECONNREFUSED do connect)
}

impl Default for InetSock {
    fn default() -> Self {
        InetSock {
            used: false,
            refs: 0,
            kind: 0,
            proto: 0,
            state: SS_CLOSED,
            local_port: 0,
            local_ip: 0,
            remote_ip: 0,
            remote_port: 0,
            tcb: -1,
            rxq: [Dgram::default(); UDP_Q],
            rx_head: 0,
            rx_count: 0,
            pending: [-1; 4],
            pending_count: 0,
            backlog: 0,
            err: 0,
        }
    }
}

static SOCKS: Mutex<[InetSock; MAX_SOCKS]> = Mutex::new([InetSock {
    used: false,
    refs: 0,
    kind: 0,
    proto: 0,
    state: SS_CLOSED,
    local_port: 0,
    local_ip: 0,
    remote_ip: 0,
    remote_port: 0,
    tcb: -1,
    rxq: [Dgram {
        src_ip: 0,
        src_port: 0,
        len: 0,
        data: [0; 1500],
    }; UDP_Q],
    rx_head: 0,
    rx_count: 0,
    pending: [-1; 4],
    pending_count: 0,
    backlog: 0,
    err: 0,
}; MAX_SOCKS]);

#[derive(Clone, Copy)]
struct Tcb {
    used: bool,
    state: u8,
    local_port: u16,
    remote_ip: u32,
    remote_port: u16,
    snd_una: u32,
    snd_nxt: u32,
    snd_isn: u32,
    rcv_nxt: u32,
    rxbuf: [u8; TCP_RX_SIZE],
    rx_head: usize,
    rx_tail: usize,
    listener: i16, // socket ouvinte (-1 = ativo)
    rtx_deadline: u64,
    rtx_count: u8,
    rtx_what: u8,
    fin_rcvd: bool,
    dead: bool,
    /// Socket dono (abertura ativa; -1 = passiva, ate o accept).
    sock: i16,
}

impl Default for Tcb {
    fn default() -> Self {
        Tcb {
            used: false,
            state: TC_CLOSED,
            local_port: 0,
            remote_ip: 0,
            remote_port: 0,
            snd_una: 0,
            snd_nxt: 0,
            snd_isn: 0,
            rcv_nxt: 0,
            rxbuf: [0; TCP_RX_SIZE],
            rx_head: 0,
            rx_tail: 0,
            listener: -1,
            rtx_deadline: 0,
            rtx_count: 0,
            rtx_what: RTX_NONE,
            fin_rcvd: false,
            dead: false,
            sock: -1,
        }
    }
}

static TCBS: Mutex<[Tcb; MAX_TCBS]> = Mutex::new([Tcb {
    used: false,
    state: TC_CLOSED,
    local_port: 0,
    remote_ip: 0,
    remote_port: 0,
    snd_una: 0,
    snd_nxt: 0,
    snd_isn: 0,
    rcv_nxt: 0,
    rxbuf: [0; TCP_RX_SIZE],
    rx_head: 0,
    rx_tail: 0,
    listener: -1,
    rtx_deadline: 0,
    rtx_count: 0,
    rtx_what: RTX_NONE,
    fin_rcvd: false,
    dead: false,
    sock: -1,
}; MAX_TCBS]);

// --- Utilidades de espera ---

enum WaitRes {
    Ready,
    Timeout,
    Intr,
}

/// Espera ate `cond()` ser verdade, ou o timeout. A cada iteracao
/// drena o RX e roda as retransmissoes; cede a CPU entre elas.
/// Nunca segurar trava de tabela durante a espera: o `cond` e
/// avaliado com travas curtas dentro dele.
fn wait_until<F: FnMut() -> bool>(mut cond: F, timeout_ms: u64) -> WaitRes {
    let deadline = pit::now_ms().wrapping_add(timeout_ms);
    loop {
        net_poll();
        if cond() {
            return WaitRes::Ready;
        }
        if pit::now_ms() >= deadline {
            return WaitRes::Timeout;
        }
        if unsafe { crate::syscall::check_blocked() } {
            return WaitRes::Intr;
        }
        unsafe {
            crate::process::scheduler();
        }
    }
}

/// Drena o RX e roda as retransmissoes do TCP. Chamado por todos os
/// loops de espera (nunca dentro de `send_frame`).
pub(crate) fn net_poll() {
    // Trava de reentrancia (ver POLLING): se ja estamos dentro do
    // poll_rx (ex.: arp_lookup chamado do tcp_input), nao reentra.
    if POLLING
        .compare_exchange(
            false,
            true,
            core::sync::atomic::Ordering::Acquire,
            core::sync::atomic::Ordering::Relaxed,
        )
        .is_err()
    {
        return;
    }
    netdev::poll_rx();
    // Loopback: entrega pacotes p/ o proprio IP (enfileirados por
    // ip_send_raw) pelo caminho normal de RX.
    let lb = LOOPBACK.lock().take();
    if let Some((pkt, len)) = lb {
        ip_input(&pkt[..len]);
    }
    tcp_tick();
    POLLING.store(false, core::sync::atomic::Ordering::Release);
}

// --- ARP ---

fn arp_cache_lookup(ip: u32) -> Option<[u8; 6]> {
    let cache = ARP.lock();
    for e in cache.iter() {
        if e.valid && e.ip == ip {
            return Some(e.mac);
        }
    }
    None
}

fn arp_cache_store(ip: u32, mac: [u8; 6]) {
    let mut cache = ARP.lock();
    for e in cache.iter_mut() {
        if e.valid && e.ip == ip {
            e.mac = mac;
            e.seen_ms = pit::now_ms();
            return;
        }
    }
    let mut next = ARP_NEXT.lock();
    let i = *next % ARP_CACHE;
    *next = (*next + 1) % ARP_CACHE;
    cache[i].ip = ip;
    cache[i].mac = mac;
    cache[i].valid = true;
    cache[i].seen_ms = pit::now_ms();
}

fn arp_send_request(target: u32) {
    let cfg = CFG.lock();
    let src_ip = cfg.ip;
    let src_mac = cfg.mac;
    drop(cfg);
    let mut f = [0u8; 42];
    // Ethernet: broadcast.
    f[0..6].copy_from_slice(&[0xFF; 6]);
    f[6..12].copy_from_slice(&src_mac);
    put_be16(&mut f, 12, ETH_P_ARP);
    // ARP: htype=1, ptype=0x0800, hlen=6, plen=4, op=1 (request).
    put_be16(&mut f, 14, 1);
    put_be16(&mut f, 16, ETH_P_IP);
    f[18] = 6;
    f[19] = 4;
    put_be16(&mut f, 20, 1);
    f[22..28].copy_from_slice(&src_mac);
    put_be32(&mut f, 28, src_ip);
    f[32..38].copy_from_slice(&[0; 6]);
    put_be32(&mut f, 38, target);
    let _ = netdev::send_frame(&f);
}

fn arp_send_reply(target_ip: u32, target_mac: [u8; 6]) {
    let cfg = CFG.lock();
    let src_ip = cfg.ip;
    let src_mac = cfg.mac;
    drop(cfg);
    let mut f = [0u8; 42];
    f[0..6].copy_from_slice(&target_mac);
    f[6..12].copy_from_slice(&src_mac);
    put_be16(&mut f, 12, ETH_P_ARP);
    put_be16(&mut f, 14, 1);
    put_be16(&mut f, 16, ETH_P_IP);
    f[18] = 6;
    f[19] = 4;
    put_be16(&mut f, 20, 2); // reply
    f[22..28].copy_from_slice(&src_mac);
    put_be32(&mut f, 28, src_ip);
    f[32..38].copy_from_slice(&target_mac);
    put_be32(&mut f, 38, target_ip);
    let _ = netdev::send_frame(&f);
}

/// Resolve o MAC de `ip` (cache + request com espera). Retorna None
/// em timeout (3 tentativas de 1 s). Chamado fora do processamento
/// de RX (nunca dentro de `rx_frame` — ver `ip_send`).
fn arp_lookup(ip: u32) -> Option<[u8; 6]> {
    if let Some(m) = arp_cache_lookup(ip) {
        return Some(m);
    }
    for _ in 0..3 {
        arp_send_request(ip);
        if let WaitRes::Ready = wait_until(|| arp_cache_lookup(ip).is_some(), 1000) {
            return arp_cache_lookup(ip);
        }
    }
    None
}

fn arp_input(frame: &[u8]) {
    if frame.len() < 28 {
        return;
    }
    let op = be16(frame, 6);
    let sender_mac = [frame[8], frame[9], frame[10], frame[11], frame[12], frame[13]];
    let sender_ip = be32(frame, 14);
    let target_ip = be32(frame, 24);
    if be16(frame, 0) != 1 || be16(frame, 2) != ETH_P_IP || frame[4] != 6 || frame[5] != 4 {
        return;
    }
    if op == 2 {
        // Reply: guarda no cache (mesmo que nao tenhamos pedido —
        // o slirp as vezes anuncia o gateway).
        arp_cache_store(sender_ip, sender_mac);
        return;
    }
    if op != 1 {
        return;
    }
    // Request: e p/ o nosso IP? (sem IP configurado, nao responde.)
    let our_ip = CFG.lock().ip;
    if our_ip != 0 && target_ip == our_ip {
        arp_cache_store(sender_ip, sender_mac);
        arp_send_reply(sender_ip, sender_mac);
    }
}

// --- Camada IP ---

/// Monta e envia um pacote IP. `src` 0 = nosso IP. Sem ARP p/
/// broadcast (dst 255.255.255.255) ou p/ `src` 0 (DHCP, ainda sem
/// IP). `can_wait` = false dentro do processamento de RX (ver
/// `ip_send_noblock`): sem MAC, manda o ARP e descarta o pacote
/// (o peer retransmite) em vez de travar o poll_rx.
///
/// Roteamento via gateway: destino fora da sub-rede (dst &
/// netmask != nosso IP & netmask) e enviado p/ o MAC do gateway,
/// nao p/ o MAC do destino — antes o ARP era feito p/ o IP externo
/// direto, o MAC nunca vinha (o slirp so responde ARP pelo
/// gateway/DNS) e o primeiro SYN era descartado, empurrando a
/// conexao p/ a retransmissao (ver RTX_SYN no tcp_tick). Sem
/// gateway configurado (DHCP ainda nao rodou) mantem o ARP p/ o
/// destino. O cabecalho IP continua com o `dst` real; so o
/// next-hop Ethernet muda.
fn ip_send_raw(src: u32, dst: u32, proto: u8, payload: &[u8], can_wait: bool) -> i32 {
    let cfg = CFG.lock();
    let src_ip = if src == 0 { cfg.ip } else { src };
    let src_mac = cfg.mac;
    let netmask = cfg.netmask;
    let gateway = cfg.gateway;
    drop(cfg);
    // Next-hop Ethernet: gateway quando o destino esta fora da
    // sub-rede, o proprio destino quando esta dentro (ou quando nao
    // ha gateway/netmask configurados — DHCP ainda nao rodou).
    let next_hop = if gateway != 0 && netmask != 0 && (dst & netmask) != (src_ip & netmask) {
        gateway
    } else {
        dst
    };
    // Loopback: destino = nosso proprio IP (ex.: UDP p/ si mesmo).
    // O pacote nunca vai p/ o fio — o slirp nao devolve quadros
    // enderecados ao proprio guest (descarta). Enfileira p/ o
    // `net_poll` entregar pelo caminho normal de RX.
    let is_loopback = dst == src_ip;
    let dst_mac = if dst == 0xFFFF_FFFF {
        [0xFF; 6]
    } else if is_loopback {
        src_mac // nao usado (so p/ nao quebrar o codigo abaixo)
    } else if can_wait {
        match arp_lookup(next_hop) {
            Some(m) => m,
            None => return -1,
        }
    } else {
        match arp_cache_lookup(next_hop) {
            Some(m) => m,
            None => {
                // Sem MAC e sem poder esperar: pede o ARP e descarta
                // (o peer retransmite o SYN/dado e a proxima vez o
                // cache ja tem).
                arp_send_request(next_hop);
                return -1;
            }
        }
    };
    let total = 20 + payload.len();
    if total + 14 > MTU + 14 {
        return -1;
    }
    // Quadro no HEAP (Box), nao na pilha: o ip_send_raw aninha
    // (syscall -> espera de ARP -> net_poll -> RX -> TCP -> aqui de
    // novo; 3 niveis ja foram vistos) e cada nivel com o quadro
    // [u8; MTU+14] na pilha somava ~1,5 KB — o KSTACK-OVERFLOW da
    // sonda de DNS (connect/sendto p/ 10.0.2.3, MAC sem cache).
    // Mesmo precedente do LOOPBACK (Box, q15): a pilha do kernel
    // tem so 12 KB e o prologo reserva o quadro inteiro antes de
    // qualquer early return — reordenar o codigo nao adianta.
    let mut f = Box::new([0u8; MTU + 14]);
    f[0..6].copy_from_slice(&dst_mac);
    f[6..12].copy_from_slice(&src_mac);
    put_be16(&mut f[..], 12, ETH_P_IP);
    // IPv4.
    f[14] = 0x45; // versao 4, IHL 5
    f[15] = 0; // TOS
    put_be16(&mut f[..], 16, total as u16);
    let id = {
        let mut cfg = CFG.lock();
        cfg.ip_id = cfg.ip_id.wrapping_add(1);
        cfg.ip_id
    };
    put_be16(&mut f[..], 18, id);
    put_be16(&mut f[..], 20, 0); // flags+fragmento (sem fragmentacao)
    f[22] = 64; // TTL
    f[23] = proto;
    put_be16(&mut f[..], 24, 0); // checksum (calculado abaixo)
    put_be32(&mut f[..], 26, src_ip);
    put_be32(&mut f[..], 30, dst);
    let c = csum(&f[14..34]);
    put_be16(&mut f[..], 24, c);
    f[34..34 + payload.len()].copy_from_slice(payload);
    if is_loopback {
        // Pacote IP (sem Ethernet) p/ o loopback; se o slot estiver
        // ocupado, descarta (um pacote de cada vez — documentado).
        let mut lb = LOOPBACK.lock();
        if lb.is_none() {
            let mut pkt = Box::new([0u8; 1500]);
            pkt[..total].copy_from_slice(&f[14..14 + total]);
            *lb = Some((pkt, total));
        }
        return 0;
    }
    netdev::send_frame(&f[..14 + total])
}

/// Envio IP com espera de ARP (contexto de syscall).
fn ip_send(dst: u32, proto: u8, payload: &[u8]) -> i32 {
    ip_send_raw(0, dst, proto, payload, true)
}

fn ip_input(frame: &[u8]) {
    if frame.len() < 20 {
        return;
    }
    if frame[0] >> 4 != 4 || frame[0] & 0x0F < 5 {
        return;
    }
    let ihl = (frame[0] & 0x0F) as usize * 4;
    if frame.len() < ihl {
        return;
    }
    if csum(&frame[..ihl]) != 0 {
        return; // checksum IP invalido
    }
    let total = be16(frame, 2) as usize;
    if total < ihl || total > frame.len() {
        return;
    }
    let proto = frame[9];
    let src = be32(frame, 12);
    let dst = be32(frame, 16);
    // Aceita: nosso IP, broadcast, ou qualquer um antes do DHCP
    // (so existe trafego DHCP nessa fase).
    let (our_ip, configured) = {
        let cfg = CFG.lock();
        (cfg.ip, cfg.configured)
    };
    if configured && dst != our_ip && dst != 0xFFFF_FFFF {
        return;
    }
    // Fragmento: descarta (sem remontagem — documentado).
    if be16(frame, 6) & 0x1FFF != 0 || be16(frame, 6) & 0x2000 != 0 {
        return;
    }
    let payload = &frame[ihl..total];
    match proto {
        IP_ICMP => icmp_input(src, payload),
        IP_UDP => udp_input(src, payload),
        IP_TCP => tcp_input(src, payload),
        _ => {}
    }
}

// --- ICMP ---

fn icmp_input(src: u32, pkt: &[u8]) {
    if pkt.len() < 8 {
        return;
    }
    let typ = pkt[0];
    // Erros ICMP (tipo 3 etc.): ignorados por enquanto — a pilha nao
    // entrega erro ICMP p/ o socket (sem ECONNREFUSED em UDP; ver
    // PROGRESS.md).
    if typ == 8 {
        // Echo request -> reply (troca src/dst, tipo 0, recalcula).
        let mut reply = [0u8; 1500];
        let n = pkt.len().min(1500);
        reply[..n].copy_from_slice(&pkt[..n]);
        reply[0] = 0;
        reply[1] = 0;
        put_be16(&mut reply, 2, 0);
        let c = csum(&reply[..n]);
        put_be16(&mut reply, 2, c);
        let _ = ip_send_raw(0, src, IP_ICMP, &reply[..n], false);
    } else if typ == 0 {
        // Echo reply -> entrega aos sockets RAW de ICMP.
        let mut socks = SOCKS.lock();
        for s in socks.iter_mut() {
            if s.used && s.kind == SK_RAW && s.proto == IP_ICMP {
                push_dgram(s, src, 0, pkt);
            }
        }
    }
}

// --- UDP ---

fn udp_checksum(src: u32, dst: u32, udp: &[u8]) -> u16 {
    csum_pseudo(src, dst, IP_UDP, udp)
}

fn udp_send_raw(src_ip: u32, src_port: u16, dst_ip: u32, dst_port: u16, data: &[u8]) -> i32 {
    let mut pkt = [0u8; 1500];
    let total = 8 + data.len();
    if total > 1472 {
        return -1;
    }
    put_be16(&mut pkt, 0, src_port);
    put_be16(&mut pkt, 2, dst_port);
    put_be16(&mut pkt, 4, total as u16);
    put_be16(&mut pkt, 6, 0);
    pkt[8..8 + data.len()].copy_from_slice(data);
    let c = udp_checksum(src_ip, dst_ip, &pkt[..total]);
    put_be16(&mut pkt, 6, if c == 0 { 0xFFFF } else { c });
    ip_send_raw(src_ip, dst_ip, IP_UDP, &pkt[..total], true)
}

fn udp_input(src: u32, pkt: &[u8]) {
    if pkt.len() < 8 {
        return;
    }
    let src_port = be16(pkt, 0);
    let dst_port = be16(pkt, 2);
    let len = be16(pkt, 4) as usize;
    if len < 8 || len > pkt.len() {
        return;
    }
    let data = &pkt[8..len];
    // DHCP: porta 68 antes de configurar (ou sempre, se esperando).
    let waiting = *DHCP_WAITING.lock();
    let configured = CFG.lock().configured;
    if dst_port == 68 && (!configured || waiting) {
        unsafe {
            let n = data.len().min(1500);
            DHCP_RX[..n].copy_from_slice(&data[..n]);
            DHCP_RX_LEN = n;
        }
        return;
    }
    let mut socks = SOCKS.lock();
    for s in socks.iter_mut() {
        if s.used && s.kind == SK_DGRAM && s.local_port == dst_port {
            push_dgram(s, src, src_port, data);
            return;
        }
    }
    // Sem socket: descarta (sem ICMP port unreachable — documentado).
}

/// Enfileira um datagrama na fila do socket (descarta se cheia).
/// Chamado com a trava de SOCKS segurada (udp_input/icmp_input) ou
/// com o socket ja travado — nao trava de novo.
fn push_dgram(s: &mut InetSock, src_ip: u32, src_port: u16, data: &[u8]) {
    if s.rx_count >= UDP_Q {
        return;
    }
    let idx = (s.rx_head + s.rx_count) % UDP_Q;
    let d = &mut s.rxq[idx];
    d.src_ip = src_ip;
    d.src_port = src_port;
    let n = data.len().min(1500);
    d.len = n as u16;
    d.data[..n].copy_from_slice(&data[..n]);
    s.rx_count += 1;
}

fn udp_dequeue(idx: usize, buf: &mut [u8]) -> Option<(usize, u32, u16)> {
    let mut socks = SOCKS.lock();
    let s = &mut socks[idx];
    if s.rx_count == 0 {
        return None;
    }
    let d = &s.rxq[s.rx_head];
    let n = core::cmp::min(buf.len(), d.len as usize);
    buf[..n].copy_from_slice(&d.data[..n]);
    let src = (d.src_ip, d.src_port);
    s.rx_head = (s.rx_head + 1) % UDP_Q;
    s.rx_count -= 1;
    Some((n, src.0, src.1))
}

// --- TCP ---

fn tcp_alloc() -> Option<usize> {
    let mut tcbs = TCBS.lock();
    for (i, t) in tcbs.iter_mut().enumerate() {
        if !t.used {
            *t = Tcb::default();
            t.used = true;
            return Some(i);
        }
    }
    None
}

fn tcp_free(idx: usize) {
    let mut tcbs = TCBS.lock();
    if idx < MAX_TCBS {
        tcbs[idx] = Tcb::default();
    }
}

/// Envia um segmento TCP (sem payload ou com). `flags` inclui
/// SYN/ACK/FIN/PSH/RST. `seq` e `ack` explicitos.
fn tcp_send_seg(tcb_idx: usize, flags: u8, seq: u32, ack: u32, data: &[u8]) -> i32 {
    let (local_port, remote_ip, remote_port) = {
        let tcbs = TCBS.lock();
        let t = &tcbs[tcb_idx];
        (t.local_port, t.remote_ip, t.remote_port)
    };
    let mut seg = [0u8; 1500];
    put_be16(&mut seg, 0, local_port);
    put_be16(&mut seg, 2, remote_port);
    put_be32(&mut seg, 4, seq);
    put_be32(&mut seg, 8, ack);
    seg[12] = 0x50; // data offset 5 (20 B), sem opcoes
    seg[13] = flags;
    put_be16(&mut seg, 14, TCP_RX_SIZE as u16); // janela anunciada
    put_be16(&mut seg, 16, 0); // checksum (abaixo)
    put_be16(&mut seg, 18, 0); // urgent
    seg[20..20 + data.len()].copy_from_slice(data);
    let total = 20 + data.len();
    let src_ip = CFG.lock().ip;
    let c = csum_pseudo(src_ip, remote_ip, IP_TCP, &seg[..total]);
    put_be16(&mut seg, 16, if c == 0 { 0xFFFF } else { c });
    // Sem espera de ARP (can_wait=false), como tcp_send_ack/RST e o
    // reply ICMP: o tcp_send_seg roda tambem dentro do tcp_input e
    // do tcp_tick (via net_poll), e a espera aninharia — o arp_lookup
    // chama wait_until -> net_poll -> tcp_tick -> tcp_send_seg de
    // novo, cada nivel com ~1,5 KB de quadro na pilha (o seg aqui +
    // o f do ip_send_raw), ate o KSTACK-OVERFLOW de 12 KB. Visto na
    // sonda de DNS (connect p/ 10.0.2.3, MAC ainda sem cache).
    // Sem MAC, o ip_send_raw manda o ARP e descarta o segmento; o
    // peer/retransmissao resolve: o SYN inicial e reenviado pelo
    // RTX_SYN do tcp_tick (1 s) e os dados pelo loop do tcp_send.
    ip_send_raw(0, remote_ip, IP_TCP, &seg[..total], false)
}

/// ACK puro (sem dados) — usado nas respostas do tcp_input (sem
/// espera de ARP: descarta se o MAC ainda nao existe).
fn tcp_send_ack(tcb_idx: usize) {
    let (local_port, remote_ip, remote_port, seq, ack) = {
        let tcbs = TCBS.lock();
        let t = &tcbs[tcb_idx];
        (t.local_port, t.remote_ip, t.remote_port, t.snd_nxt, t.rcv_nxt)
    };
    let mut seg = [0u8; 20];
    put_be16(&mut seg, 0, local_port);
    put_be16(&mut seg, 2, remote_port);
    put_be32(&mut seg, 4, seq);
    put_be32(&mut seg, 8, ack);
    seg[12] = 0x50;
    seg[13] = TCP_ACK;
    put_be16(&mut seg, 14, TCP_RX_SIZE as u16);
    put_be16(&mut seg, 16, 0);
    put_be16(&mut seg, 18, 0);
    let src_ip = CFG.lock().ip;
    let c = csum_pseudo(src_ip, remote_ip, IP_TCP, &seg);
    put_be16(&mut seg, 16, if c == 0 { 0xFFFF } else { c });
    let _ = ip_send_raw(0, remote_ip, IP_TCP, &seg, false);
}

fn tcp_input(src: u32, pkt: &[u8]) {
    if pkt.len() < 20 {
        return;
    }
    let src_port = be16(pkt, 0);
    let dst_port = be16(pkt, 2);
    let seq = be32(pkt, 4);
    let ack = be32(pkt, 8);
    let doff = ((pkt[12] >> 4) as usize) * 4;
    if doff < 20 || pkt.len() < doff {
        return;
    }
    let flags = pkt[13];
    let data = &pkt[doff..];
    // Checksum TCP (pseudo-cabecalho).
    let our_ip = CFG.lock().ip;

    // Procura o TCB (local=dst_port, remoto=src:src_port).
    let tcb_idx = {
        let tcbs = TCBS.lock();
        let mut found = None;
        for (i, t) in tcbs.iter().enumerate() {
            if t.used
                && t.local_port == dst_port
                && t.remote_ip == src
                && t.remote_port == src_port
            {
                found = Some(i);
                break;
            }
        }
        found
    };
    if let Some(ti) = tcb_idx {
        tcp_input_tcb(ti, flags, seq, ack, data);
        return;
    }
    // Sem TCB: SYN p/ um ouvinte -> abertura passiva.
    if flags & TCP_RST != 0 {
        return;
    }
    if flags & TCP_SYN == 0 {
        // Sem SYN e sem TCB: RST de volta (nao e o nosso SYN).
        tcp_send_rst(src, src_port, dst_port, seq, ack, flags);
        return;
    }
    let listener = {
        let socks = SOCKS.lock();
        let mut found = None;
        for (i, s) in socks.iter().enumerate() {
            if s.used && s.kind == SK_STREAM && s.state == SS_LISTEN && s.local_port == dst_port {
                found = Some(i);
                break;
            }
        }
        found
    };
    let li = match listener {
        Some(i) => i,
        None => {
            // Porta fechada: RST.
            tcp_send_rst(src, src_port, dst_port, seq, ack, flags);
            return;
        }
    };
    // Cria o TCB em SYN_RCVD e responde SYN+ACK.
    let ti = match tcp_alloc() {
        Some(i) => i,
        None => return, // sem TCB livre: descarta (o peer retransmite)
    };
    let isn = {
        let mut cfg = CFG.lock();
        cfg.isn_base = cfg.isn_base.wrapping_add(0x10000);
        cfg.isn_base
    };
    {
        let mut tcbs = TCBS.lock();
        let t = &mut tcbs[ti];
        t.state = TC_SYN_RCVD;
        t.local_port = dst_port;
        t.remote_ip = src;
        t.remote_port = src_port;
        t.snd_isn = isn;
        t.snd_una = isn;
        t.snd_nxt = isn.wrapping_add(1);
        t.rcv_nxt = seq.wrapping_add(1);
        t.listener = li as i16;
        t.rtx_deadline = pit::now_ms() + 1000;
        t.rtx_count = 0;
        t.rtx_what = RTX_SYN;
    }
    let _ = tcp_send_seg(ti, TCP_SYN | TCP_ACK, isn, seq.wrapping_add(1), &[]);
}

fn tcp_send_rst(src: u32, src_port: u16, dst_port: u16, seq: u32, ack: u32, flags: u8) {
    let (rseq, rack) = if flags & TCP_ACK != 0 {
        (ack, 0)
    } else {
        (0, seq.wrapping_add(1))
    };
    let mut seg = [0u8; 20];
    put_be16(&mut seg, 0, dst_port);
    put_be16(&mut seg, 2, src_port);
    put_be32(&mut seg, 4, rseq);
    put_be32(&mut seg, 8, rack);
    seg[12] = 0x50;
    seg[13] = TCP_RST | if flags & TCP_ACK != 0 { 0 } else { TCP_ACK };
    put_be16(&mut seg, 14, 0);
    put_be16(&mut seg, 16, 0);
    put_be16(&mut seg, 18, 0);
    let src_ip = CFG.lock().ip;
    let c = csum_pseudo(src_ip, src, IP_TCP, &seg);
    put_be16(&mut seg, 16, if c == 0 { 0xFFFF } else { c });
    let _ = ip_send_raw(0, src, IP_TCP, &seg, false);
}

fn tcp_input_tcb(ti: usize, flags: u8, seq: u32, ack: u32, data: &[u8]) {
    if flags & TCP_RST != 0 {
        let mut tcbs = TCBS.lock();
        let t = &mut tcbs[ti];
        t.dead = true;
        t.state = TC_CLOSED;
        return;
    }
    let mut send_ack = false;
    let mut became_established = false;
    {
        let mut tcbs = TCBS.lock();
        let t = &mut tcbs[ti];
        match t.state {
            TC_SYN_SENT => {
                // ACK do nosso SYN (com ou sem SYN do peer).
                if flags & TCP_ACK != 0 && ack == t.snd_nxt {
                    if flags & TCP_SYN != 0 {
                        t.rcv_nxt = seq.wrapping_add(1);
                    }
                    t.state = TC_ESTABLISHED;
                    t.snd_una = ack;
                    t.rtx_what = RTX_NONE;
                    send_ack = true;
                    became_established = true;
                }
            }
            TC_SYN_RCVD => {
                if flags & TCP_ACK != 0 && ack == t.snd_nxt {
                    t.state = TC_ESTABLISHED;
                    t.snd_una = ack;
                    t.rtx_what = RTX_NONE;
                    became_established = true;
                }
            }
            TC_ESTABLISHED | TC_FIN_WAIT1 | TC_FIN_WAIT2 | TC_CLOSE_WAIT => {
                // ACK de dados/FIN que mandamos.
                if flags & TCP_ACK != 0 {
                    // ack em u32 com wrap: so avanca (comparacao com
                    // distancia < 2^31).
                    let adv = ack.wrapping_sub(t.snd_una);
                    if adv > 0 && adv < 0x8000_0000 && ack.wrapping_sub(t.snd_isn) <= t.snd_nxt.wrapping_sub(t.snd_isn) {
                        t.snd_una = ack;
                        if t.rtx_what == RTX_DATA && t.snd_una == t.snd_nxt {
                            t.rtx_what = RTX_NONE;
                        }
                        if t.rtx_what == RTX_FIN && t.snd_una == t.snd_nxt {
                            t.rtx_what = RTX_NONE;
                            if t.state == TC_FIN_WAIT1 {
                                t.state = TC_FIN_WAIT2;
                            }
                        }
                    }
                }
                // Dados: so aceita em ordem (seq == rcv_nxt).
                if !data.is_empty() {
                    if seq == t.rcv_nxt {
                        let free = TCP_RX_SIZE - ((t.rx_tail + TCP_RX_SIZE - t.rx_head) % TCP_RX_SIZE) - 1;
                        let n = core::cmp::min(data.len(), free);
                        for i in 0..n {
                            t.rxbuf[t.rx_tail] = data[i];
                            t.rx_tail = (t.rx_tail + 1) % TCP_RX_SIZE;
                        }
                        t.rcv_nxt = t.rcv_nxt.wrapping_add(n as u32);
                        send_ack = true;
                    } else {
                        // Fora de ordem: re-ACK com o rcv_nxt atual.
                        send_ack = true;
                    }
                }
                // FIN do peer.
                if flags & TCP_FIN != 0 {
                    if seq.wrapping_add(data.len() as u32) == t.rcv_nxt {
                        t.fin_rcvd = true;
                        t.rcv_nxt = t.rcv_nxt.wrapping_add(1);
                        send_ack = true;
                        match t.state {
                            TC_ESTABLISHED => t.state = TC_CLOSE_WAIT,
                            TC_FIN_WAIT1 => t.state = TC_FIN_WAIT2,
                            TC_FIN_WAIT2 => {
                                t.dead = true;
                                t.state = TC_CLOSED;
                            }
                            _ => {}
                        }
                    } else {
                        send_ack = true;
                    }
                }
            }
            _ => {}
        }
    }
    if became_established {
        // Abertura ativa (connect nao-bloqueante): o socket dono
        // passa a ESTABLISHED (o poll ve POLLOUT por ele).
        let owner = {
            let tcbs = TCBS.lock();
            tcbs[ti].sock
        };
        if owner >= 0 {
            let mut socks = SOCKS.lock();
            if (owner as usize) < MAX_SOCKS && socks[owner as usize].used {
                socks[owner as usize].state = SS_ESTABLISHED;
            }
        }
        // Abertura passiva: enfileira no ouvinte.
        let listener = {
            let tcbs = TCBS.lock();
            tcbs[ti].listener
        };
        if listener >= 0 {
            let mut socks = SOCKS.lock();
            let li = listener as usize;
            if li < MAX_SOCKS && socks[li].used && socks[li].pending_count < 4 {
                let pc = socks[li].pending_count;
                socks[li].pending[pc] = ti as i16;
                socks[li].pending_count = pc + 1;
            }
        }
    }
    if send_ack {
        tcp_send_ack(ti);
    }
}

/// Retransmissoes (chamado pelo net_poll): SYN/DATA/FIN sem ACK
/// por mais de 1 s, ate 5 vezes; depois marca o TCB como morto.
fn tcp_tick() {
    let now = pit::now_ms();
    let mut to_resend: [(usize, u8); MAX_TCBS] = [(0, 0); MAX_TCBS];
    let mut n = 0usize;
    {
        let mut tcbs = TCBS.lock();
        for (i, t) in tcbs.iter_mut().enumerate() {
            if !t.used || t.dead || t.rtx_what == RTX_NONE {
                continue;
            }
            if now < t.rtx_deadline {
                continue;
            }
            if t.rtx_count >= 5 {
                t.dead = true;
                t.rtx_what = RTX_NONE;
                continue;
            }
            t.rtx_count += 1;
            t.rtx_deadline = now + 1000;
            to_resend[n] = (i, t.rtx_what);
            n += 1;
        }
    }
    for &(ti, what) in to_resend[..n].iter() {
        match what {
            RTX_SYN => {
                let (isn, ack, state) = {
                    let tcbs = TCBS.lock();
                    (tcbs[ti].snd_isn, tcbs[ti].rcv_nxt, tcbs[ti].state)
                };
                // Cliente (SYN_SENT, ainda sem SYN+ACK do peer):
                // retransmite SYN PURO. SYN+ACK com ack=0 e invalido
                // p/ o peer — o libslirp so aceita SYN puro p/
                // conexao nova (tcp_input.c:780-820: qualquer coisa
                // diferente de TH_SYN vai p/ dropwithreset) e
                // descarta o segmento com RST sem criar o socket de
                // saida; por isso o TCP externo nunca saia do host e
                // o connect() devolvia -111. O SYN+ACK so vale p/ o
                // lado servidor (SYN_RCVD, rcv_nxt ja valido).
                let flags = if state == TC_SYN_RCVD {
                    TCP_SYN | TCP_ACK
                } else {
                    TCP_SYN
                };
                let _ = tcp_send_seg(ti, flags, isn, ack, &[]);
            }
            RTX_DATA => {
                // Reenvia o primeiro segmento nao confirmado (o
                // stop-and-wait so tem um em voo): os dados estao no
                // buffer de envio? Nao guardamos copia — o remetente
                // reenvia pelo `tcp_send` (ver RTX_DATA no tcp_send:
                // o loop de espera reenvia sozinho). Aqui so marca.
                // (Nada a fazer: o wait do tcp_send reenvia.)
            }
            RTX_FIN => {
                let (seq, ack) = {
                    let tcbs = TCBS.lock();
                    (
                        tcbs[ti].snd_nxt.wrapping_sub(1),
                        tcbs[ti].rcv_nxt,
                    )
                };
                let _ = tcp_send_seg(ti, TCP_FIN | TCP_ACK, seq, ack, &[]);
            }
            _ => {}
        }
    }
}

// --- DHCP ---

fn dhcp_msg_build(out: &mut [u8; 548], xid: u32, msg_type: u8, req_ip: u32, srv_ip: u32) -> usize {
    // DHCP fixo (236 B) + opcoes.
    for b in out.iter_mut() {
        *b = 0;
    }
    out[0] = 1; // BOOTREQUEST
    out[1] = 1; // Ethernet
    out[2] = 6; // hlen
    out[3] = 0; // hops
    put_be32(out, 4, xid);
    put_be16(out, 8, 0); // secs
    put_be16(out, 10, 0x8000); // flags: broadcast
    // ciaddr (12) = 0; yiaddr (16) = 0; siaddr (20) = 0; giaddr (24) = 0.
    let mac = CFG.lock().mac;
    out[28..34].copy_from_slice(&mac);
    // sname (44..108) e file (108..236) zerados.
    // Magic cookie.
    out[236..240].copy_from_slice(&[99, 130, 83, 99]);
    let mut o = 240;
    out[o] = 53;
    out[o + 1] = 1;
    out[o + 2] = msg_type;
    o += 3;
    if msg_type == 3 {
        // REQUEST: IP pedido (50) + servidor (54).
        out[o] = 50;
        out[o + 1] = 4;
        put_be32(out, o + 2, req_ip);
        o += 6;
        out[o] = 54;
        out[o + 1] = 4;
        put_be32(out, o + 2, srv_ip);
        o += 6;
    }
    // Parameter request list (55): subnet, router, DNS, lease.
    out[o] = 55;
    out[o + 1] = 4;
    out[o + 2] = 1;
    out[o + 3] = 3;
    out[o + 4] = 6;
    out[o + 5] = 51;
    o += 6;
    out[o] = 255; // END
    o += 1;
    o
}

/// Espera uma resposta DHCP (tipo `want`, 53) ate `timeout_ms`.
/// Devolve (yiaddr, server_id, netmask, gateway, dns) ou None.
fn dhcp_wait(want: u8, timeout_ms: u64) -> Option<(u32, u32, u32, u32, u32)> {
    *DHCP_WAITING.lock() = true;
    let res = wait_until(
        || unsafe { DHCP_RX_LEN > 0 },
        timeout_ms,
    );
    *DHCP_WAITING.lock() = false;
    if !matches!(res, WaitRes::Ready) {
        return None;
    }
    let (len, mut buf) = unsafe {
        let n = DHCP_RX_LEN;
        DHCP_RX_LEN = 0;
        (n, [0u8; 1500])
    };
    unsafe {
        buf[..len].copy_from_slice(&DHCP_RX[..len]);
    }
    if len < 240 {
        return None;
    }
    let yiaddr = be32(&buf, 16);
    let siaddr = be32(&buf, 20);
    // Opcoes a partir de 240 (depois do magic cookie).
    let mut o = 240;
    let mut mtype = 0u8;
    let mut netmask = 0u32;
    let mut gateway = 0u32;
    let mut dns = 0u32;
    let mut server = siaddr;
    while o + 1 < len {
        let code = buf[o];
        if code == 255 {
            break;
        }
        if code == 0 {
            o += 1;
            continue;
        }
        let l = buf[o + 1] as usize;
        if o + 2 + l > len {
            break;
        }
        match code {
            53 if l == 1 => mtype = buf[o + 2],
            1 if l == 4 => netmask = be32(&buf, o + 2),
            3 if l >= 4 => gateway = be32(&buf, o + 2),
            6 if l >= 4 => dns = be32(&buf, o + 2),
            54 if l == 4 => server = be32(&buf, o + 2),
            _ => {}
        }
        o += 2 + l;
    }
    if mtype != want || yiaddr == 0 {
        return None;
    }
    Some((yiaddr, server, netmask, gateway, dns))
}

fn dhcp_run() -> i32 {
    if !netdev::ready() {
        return ENETUNREACH;
    }
    let xid = (pit::now_ms() as u32) ^ 0x4F565342; // "OVSB"
    let mut msg = [0u8; 548];
    // DISCOVER (3 tentativas).
    let mut offer = None;
    for _ in 0..3 {
        let n = dhcp_msg_build(&mut msg, xid, 1, 0, 0);
        let _ = udp_send_raw(0, 68, 0xFFFF_FFFF, 67, &msg[..n]);
        if let Some(o) = dhcp_wait(2, 2000) {
            offer = Some(o);
            break;
        }
    }
    let (yiaddr, server, netmask, gateway, dns) = match offer {
        Some(o) => o,
        None => {
            crate::serial_write_str("[NET] dhcp: sem OFFER\n");
            return ENETUNREACH;
        }
    };
    // REQUEST (3 tentativas).
    let mut ack = None;
    for _ in 0..3 {
        let n = dhcp_msg_build(&mut msg, xid, 3, yiaddr, server);
        let _ = udp_send_raw(0, 68, 0xFFFF_FFFF, 67, &msg[..n]);
        if let Some(a) = dhcp_wait(5, 2000) {
            ack = Some(a);
            break;
        }
    }
    let (yiaddr2, _, netmask2, gateway2, dns2) = match ack {
        Some(a) => a,
        None => {
            crate::serial_write_str("[NET] dhcp: sem ACK\n");
            return ENETUNREACH;
        }
    };
    let _ = (netmask, gateway, dns);
    {
        let mut cfg = CFG.lock();
        cfg.ip = yiaddr2;
        cfg.netmask = if netmask2 != 0 { netmask2 } else { 0xFFFFFF00 };
        cfg.gateway = if gateway2 != 0 { gateway2 } else { 0x0A000202 };
        cfg.dns = dns2;
        cfg.configured = true;
        cfg.mac = netdev::mac();
    }
    crate::serial_write_str("[NET] dhcp ip=");
    log_ip(yiaddr2);
    crate::serial_write_str(" gw=");
    log_ip(if gateway2 != 0 { gateway2 } else { 0x0A000202 });
    crate::serial_write_str(" dns=");
    log_ip(dns2);
    crate::serial_write_str("\n");
    0
}

/// Garante IP configurado (DHCP preguicoso, uma tentativa por
/// boot COM link). 0 = OK, ENETUNREACH = sem rede/sem DHCP.
///
/// Sem link (ex.: tethering ainda desligado), a tentativa NAO e
/// consumida: o proximo ensure_configured tenta de novo quando o
/// link subir (hotplug da Fase 11 parte B — ligar o tethering
/// depois do boot e rodar o nettest funciona sem rebootar). Com
/// link, continua uma so tentativa de DHCP por boot.
fn ensure_configured() -> i32 {
    if CFG.lock().configured {
        return 0;
    }
    if CFG.lock().dhcp_tried {
        return ENETUNREACH;
    }
    if !netdev::ready() {
        return ENETUNREACH;
    }
    {
        let mut cfg = CFG.lock();
        cfg.dhcp_tried = true;
        cfg.mac = netdev::mac();
    }
    dhcp_run()
}

// --- API de sockets (usada pela camada de syscall) ---

fn ephemeral_port() -> u16 {
    loop {
        // Nao segurar CFG durante a trava de SOCKS (ordem de travas).
        let p = {
            let mut cfg = CFG.lock();
            let p = cfg.next_port;
            cfg.next_port = if cfg.next_port >= 65535 { 49152 } else { cfg.next_port + 1 };
            p
        };
        let socks = SOCKS.lock();
        let mut used = false;
        for s in socks.iter() {
            if s.used && s.local_port == p {
                used = true;
                break;
            }
        }
        if !used {
            return p;
        }
    }
}

pub fn sock_kind(idx: usize) -> u8 {
    let socks = SOCKS.lock();
    if idx < MAX_SOCKS && socks[idx].used {
        socks[idx].kind
    } else {
        0
    }
}

pub fn sock_create(kind: u8, proto: u8) -> Option<usize> {
    let mut socks = SOCKS.lock();
    for (i, s) in socks.iter_mut().enumerate() {
        if !s.used {
            *s = InetSock::default();
            s.used = true;
            s.refs = 1;
            s.kind = kind;
            s.proto = proto;
            s.tcb = -1;
            return Some(i);
        }
    }
    None
}

pub fn sock_add_ref(idx: usize) {
    let mut socks = SOCKS.lock();
    if idx < MAX_SOCKS && socks[idx].used {
        socks[idx].refs = socks[idx].refs.saturating_add(1);
    }
}

/// Fecha um socket (refcount; na ultima ref manda FIN se TCP
/// estabelecido e libera o TCB e a fila de accept).
pub fn sock_destroy(idx: usize) {
    let mut socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used {
        return;
    }
    if socks[idx].refs > 1 {
        socks[idx].refs -= 1;
        return;
    }
    let s = socks[idx];
    drop(socks);
    if s.kind == SK_STREAM {
        if s.state == SS_LISTEN {
            // Libera os TCBs pendentes.
            for p in s.pending {
                if p >= 0 {
                    tcp_free(p as usize);
                }
            }
        } else if s.tcb >= 0 {
            let ti = s.tcb as usize;
            let (state, seq, ack) = {
                let tcbs = TCBS.lock();
                (tcbs[ti].state, tcbs[ti].snd_nxt, tcbs[ti].rcv_nxt)
            };
            if state == TC_ESTABLISHED || state == TC_CLOSE_WAIT {
                let _ = tcp_send_seg(ti, TCP_FIN | TCP_ACK, seq, ack, &[]);
            } else if state == TC_SYN_SENT {
                let (isn, rack) = {
                    let tcbs = TCBS.lock();
                    (tcbs[ti].snd_isn, tcbs[ti].rcv_nxt)
                };
                let _ = tcp_send_seg(ti, TCP_RST, isn, rack, &[]);
            }
            tcp_free(ti);
        }
    }

    let mut socks = SOCKS.lock();
    socks[idx] = InetSock::default();
}

pub fn sock_bind(idx: usize, ip: u32, port: u16) -> i32 {
    // Porta efemera ANTES de travar SOCKS (ephemeral_port trava
    // SOCKS por dentro — travar duas vezes deadlocka o spin::Mutex).
    let want = if port == 0 { ephemeral_port() } else { port };
    let mut socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used {
        return EINVAL;
    }
    // 127.0.0.1 nao existe (sem loopback — documentado).
    if ip == 0x7F00_0001 {
        return EADDRNOTAVAIL;
    }
    // Conflito: mesma porta ja ligada (mesmo tipo).
    for (i, s) in socks.iter().enumerate() {
        if i != idx && s.used && s.local_port == want && s.kind == socks[idx].kind {
            return EADDRINUSE;
        }
    }
    socks[idx].local_port = want;
    socks[idx].local_ip = ip;
    0
}

pub fn sock_listen(idx: usize, backlog: usize) -> i32 {
    let mut socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used || socks[idx].kind != SK_STREAM {
        return EINVAL;
    }
    if socks[idx].state != SS_CLOSED {
        return EINVAL;
    }
    if socks[idx].local_port == 0 {
        drop(socks);
        let p = ephemeral_port();
        socks = SOCKS.lock();
        socks[idx].local_port = p;
    }
    socks[idx].state = SS_LISTEN;

    socks[idx].backlog = backlog;
    0
}

/// Accept bloqueante (ou EAGAIN em nonblock): espera um handshake
/// completo na fila do ouvinte e cria o socket do lado aceito.
pub fn sock_accept(idx: usize, nonblock: bool) -> Result<usize, i32> {
    loop {
        let tcb = {
            let mut socks = SOCKS.lock();
            if idx >= MAX_SOCKS || !socks[idx].used || socks[idx].state != SS_LISTEN {
                return Err(EINVAL);
            }
            if socks[idx].pending_count > 0 {
                let t = socks[idx].pending[0];
                for i in 1..socks[idx].pending_count {
                    socks[idx].pending[i - 1] = socks[idx].pending[i];
                }
                socks[idx].pending_count -= 1;
                Some(t)
            } else {
                None
            }
        };
        if let Some(t) = tcb {
            let ti = t as usize;
            let (local_port, remote_ip, remote_port) = {
                let tcbs = TCBS.lock();
                (tcbs[ti].local_port, tcbs[ti].remote_ip, tcbs[ti].remote_port)
            };
            let ns = match sock_create(SK_STREAM, 0) {
                Some(i) => i,
                None => {
                    tcp_free(ti);
                    return Err(ENOMEM);
                }
            };
            {
                let mut socks = SOCKS.lock();
                socks[ns].state = SS_ESTABLISHED;
                socks[ns].local_port = local_port;
                socks[ns].remote_ip = remote_ip;
                socks[ns].remote_port = remote_port;
                socks[ns].tcb = ti as i16;
            }
            {
                let mut tcbs = TCBS.lock();
                tcbs[ti].sock = ns as i16;
            }
            return Ok(ns);
        }
        if nonblock {
            return Err(EAGAIN);
        }
        match wait_until(
            || {
                let socks = SOCKS.lock();
                idx < MAX_SOCKS && socks[idx].used && socks[idx].pending_count > 0
            },
            60_000,
        ) {
            WaitRes::Ready => continue,
            WaitRes::Timeout => return Err(ETIMEDOUT),
            WaitRes::Intr => return Err(EINTR),
        }
    }
}

pub fn sock_connect(idx: usize, ip: u32, port: u16, nonblock: bool) -> i32 {
    // Loopback nao existe.
    if ip == 0x7F00_0001 || ip == 0 {
        return ENETUNREACH;
    }
    let kind = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used {
            return EINVAL;
        }
        socks[idx].kind
    };
    if kind == SK_DGRAM || kind == SK_RAW {
        // UDP/RAW "conectado": so guarda o destino padrao.
        let mut socks = SOCKS.lock();
        socks[idx].remote_ip = ip;
        socks[idx].remote_port = port;
        if socks[idx].local_port == 0 {
            drop(socks);
            let p = ephemeral_port();
            socks = SOCKS.lock();
            socks[idx].local_port = p;
        }
        return 0;
    }
    if kind != SK_STREAM {
        return EINVAL;
    }
    let rc = ensure_configured();
    if rc != 0 {
        return rc;
    }
    // Porta local efemera, se ainda nao ligada.
    {
        let mut socks = SOCKS.lock();
        if socks[idx].state != SS_CLOSED {
            return EISCONN;
        }
        if socks[idx].local_port == 0 {
            drop(socks);
            let p = ephemeral_port();
            socks = SOCKS.lock();
            socks[idx].local_port = p;
        }
    }
    let ti = match tcp_alloc() {
        Some(i) => i,
        None => return ENOMEM,
    };
    let (local_port, isn) = {
        let socks = SOCKS.lock();
        let lp = socks[idx].local_port;
        let mut cfg = CFG.lock();
        cfg.isn_base = cfg.isn_base.wrapping_add(0x10000);
        (lp, cfg.isn_base)
    };
    {
        let mut tcbs = TCBS.lock();
        let t = &mut tcbs[ti];
        t.state = TC_SYN_SENT;
        t.local_port = local_port;
        t.remote_ip = ip;
        t.remote_port = port;
        t.snd_isn = isn;
        t.snd_una = isn;
        t.snd_nxt = isn.wrapping_add(1);
        t.rcv_nxt = 0;
        t.listener = -1;
        t.sock = idx as i16;
        t.rtx_deadline = pit::now_ms() + 1000;
        t.rtx_count = 0;
        t.rtx_what = RTX_SYN;
    }
    {
        let mut socks = SOCKS.lock();
        socks[idx].tcb = ti as i16;
        socks[idx].state = SS_SYN_SENT;
        socks[idx].remote_ip = ip;
        socks[idx].remote_port = port;
    }
    let _ = tcp_send_seg(ti, TCP_SYN, isn, 0, &[]);
    if nonblock {
        return -115; // EINPROGRESS
    }
    match wait_until(
        || {
            let tcbs = TCBS.lock();
            ti < MAX_TCBS && (tcbs[ti].state == TC_ESTABLISHED || tcbs[ti].dead)
        },
        10_000,
    ) {
        WaitRes::Ready => {
            let dead = TCBS.lock()[ti].dead;
            if dead {
                tcp_free(ti);
                let mut socks = SOCKS.lock();
                socks[idx].tcb = -1;
                socks[idx].state = SS_CLOSED;
                ECONNREFUSED
            } else {
                let mut socks = SOCKS.lock();
                socks[idx].state = SS_ESTABLISHED;
                0
            }
        }
        WaitRes::Timeout => {
            tcp_free(ti);
            let mut socks = SOCKS.lock();
            socks[idx].tcb = -1;
            socks[idx].state = SS_CLOSED;
            ETIMEDOUT
        }
        WaitRes::Intr => {
            tcp_free(ti);
            let mut socks = SOCKS.lock();
            socks[idx].tcb = -1;
            socks[idx].state = SS_CLOSED;
            EINTR
        }
    }
}

/// Envio TCP stop-and-wait: um segmento por vez, espera o ACK.
/// `data` e copiado em pedacos de MSS. Retorna bytes enviados ou
/// errno negativo.
fn tcp_send(idx: usize, data: &[u8]) -> Result<usize, i32> {
    let ti = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used || socks[idx].tcb < 0 {
            return Err(ENOTCONN);
        }
        socks[idx].tcb as usize
    };
    let mut sent = 0usize;
    while sent < data.len() {
        let chunk = core::cmp::min(MSS, data.len() - sent);
        // Estado antes de enviar.
        let (state, dead) = {
            let tcbs = TCBS.lock();
            (tcbs[ti].state, tcbs[ti].dead)
        };
        if dead {
            return Err(if sent > 0 { sent as i32 } else { ECONNRESET });
        }
        if state != TC_ESTABLISHED && state != TC_CLOSE_WAIT {
            return Err(if sent > 0 { sent as i32 } else { ENOTCONN });
        }
        let (seq, ack) = {
            let tcbs = TCBS.lock();
            (tcbs[ti].snd_nxt, tcbs[ti].rcv_nxt)
        };
        let mut seg = [0u8; MSS];
        seg[..chunk].copy_from_slice(&data[sent..sent + chunk]);
        let rc = tcp_send_seg(ti, TCP_PSH | TCP_ACK, seq, ack, &seg[..chunk]);
        if rc != 0 {
            return Err(if sent > 0 { sent as i32 } else { EPIPE });
        }
        {
            let mut tcbs = TCBS.lock();
            tcbs[ti].snd_nxt = tcbs[ti].snd_nxt.wrapping_add(chunk as u32);
            tcbs[ti].rtx_deadline = pit::now_ms() + 1000;
            tcbs[ti].rtx_count = 0;
            tcbs[ti].rtx_what = RTX_DATA;
        }
        // Espera o ACK deste segmento (retransmite a cada 1 s, 5x).
        let target = seq.wrapping_add(chunk as u32);
        let mut tries = 0u8;
        loop {
            let (una, dead, rtx) = {
                let tcbs = TCBS.lock();
                (tcbs[ti].snd_una, tcbs[ti].dead, tcbs[ti].rtx_what)
            };
            let adv = una.wrapping_sub(seq);
            if adv >= chunk as u32 || (rtx == RTX_NONE && una == target) {
                break;
            }
            if dead {
                return Err(if sent > 0 { sent as i32 } else { ECONNRESET });
            }
            match wait_until(
                || {
                    let tcbs = TCBS.lock();
                    let adv2 = tcbs[ti].snd_una.wrapping_sub(seq);
                    adv2 >= chunk as u32 || tcbs[ti].dead || tcbs[ti].rtx_what == RTX_NONE
                },
                1000,
            ) {
                WaitRes::Ready => continue,
                WaitRes::Timeout => {
                    tries += 1;
                    if tries > 5 {
                        return Err(if sent > 0 { sent as i32 } else { ETIMEDOUT });
                    }
                    // Reenvia o segmento.
                    let (seq2, ack2) = {
                        let tcbs = TCBS.lock();
                        (tcbs[ti].snd_nxt.wrapping_sub(chunk as u32), tcbs[ti].rcv_nxt)
                    };
                    let mut seg2 = [0u8; MSS];
                    seg2[..chunk].copy_from_slice(&data[sent..sent + chunk]);
                    let _ = tcp_send_seg(ti, TCP_PSH | TCP_ACK, seq2, ack2, &seg2[..chunk]);
                    {
                        let mut tcbs = TCBS.lock();
                        tcbs[ti].rtx_deadline = pit::now_ms() + 1000;
                        tcbs[ti].rtx_count = 0;
                    }
                }
                WaitRes::Intr => return Err(EINTR),
            }
        }
        sent += chunk;
    }
    Ok(sent)
}

/// Leitura TCP: bloqueia ate haver dado, EOF (FIN) ou morte.
fn tcp_recv(idx: usize, buf: &mut [u8], nonblock: bool) -> Result<usize, i32> {
    let ti = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used || socks[idx].tcb < 0 {
            return Err(ENOTCONN);
        }
        socks[idx].tcb as usize
    };
    loop {
        let (n, fin, dead) = {
            let mut tcbs = TCBS.lock();
            let t = &mut tcbs[ti];
            let avail = (t.rx_tail + TCP_RX_SIZE - t.rx_head) % TCP_RX_SIZE;
            if avail > 0 {
                let m = core::cmp::min(avail, buf.len());
                for i in 0..m {
                    buf[i] = t.rxbuf[t.rx_head];
                    t.rx_head = (t.rx_head + 1) % TCP_RX_SIZE;
                }
                (m, false, false)
            } else {
                (0, t.fin_rcvd, t.dead)
            }
        };
        if n > 0 {
            return Ok(n);
        }
        if fin || dead {
            return Ok(0); // EOF
        }
        if nonblock {
            return Err(EAGAIN);
        }
        match wait_until(
            || {
                let tcbs = TCBS.lock();
                let t = &tcbs[ti];
                ((t.rx_tail + TCP_RX_SIZE - t.rx_head) % TCP_RX_SIZE) > 0 || t.fin_rcvd || t.dead
            },
            60_000,
        ) {
            WaitRes::Ready => continue,
            // Bloqueante de verdade: sem dado e sem EOF, espera de
            // novo (um timeout aqui viraria EOF falso).
            WaitRes::Timeout => continue,
            WaitRes::Intr => return Err(EINTR),
        }
    }
}

/// Envio por socket (write/send sem destino): TCP conectado, UDP
/// conectado ou RAW conectado.
pub fn sock_send(idx: usize, data: &[u8], nonblock: bool) -> Result<usize, i32> {
    let (kind, remote_ip, remote_port, local_port) = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used {
            return Err(EINVAL);
        }
        (
            socks[idx].kind,
            socks[idx].remote_ip,
            socks[idx].remote_port,
            socks[idx].local_port,
        )
    };
    match kind {
        SK_STREAM => {
            if nonblock {
                // Stop-and-wait nao cabe em nonblock sem estado extra:
                // tenta uma vez e volta EAGAIN se nao enviar tudo.
                // (O X nao usa AF_INET; o nettest usa bloqueante.)
                return tcp_send_nb(idx, data);
            }
            tcp_send(idx, data)
        }
        SK_DGRAM => {
            if remote_ip == 0 {
                return Err(ENOTCONN);
            }
            let rc = ensure_configured();
            if rc != 0 {
                return Err(rc);
            }
            let lp = if local_port == 0 {
                let p = ephemeral_port();
                let mut socks = SOCKS.lock();
                socks[idx].local_port = p;
                p
            } else {
                local_port
            };
            let src_ip = CFG.lock().ip;
            match udp_send_raw(src_ip, lp, remote_ip, remote_port, data) {
                0 => Ok(data.len()),
                _ => Err(EPIPE),
            }
        }
        SK_RAW => {
            if remote_ip == 0 {
                return Err(ENOTCONN);
            }
            let rc = ensure_configured();
            if rc != 0 {
                return Err(rc);
            }
            match ip_send(remote_ip, socks_proto(idx), data) {
                0 => Ok(data.len()),
                _ => Err(EPIPE),
            }
        }
        _ => Err(EINVAL),
    }
}

fn socks_proto(idx: usize) -> u8 {
    SOCKS.lock()[idx].proto
}

/// TCP nonblock: envia um segmento e volta na hora (sem esperar o
/// ACK — o proximo send reenvia se preciso). Simplificacao honesta:
/// so vale p/ dados pequenos (<= MSS); o resto volta EAGAIN.
fn tcp_send_nb(idx: usize, data: &[u8]) -> Result<usize, i32> {
    let ti = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used || socks[idx].tcb < 0 {
            return Err(ENOTCONN);
        }
        socks[idx].tcb as usize
    };
    let (state, dead) = {
        let tcbs = TCBS.lock();
        (tcbs[ti].state, tcbs[ti].dead)
    };
    if dead {
        return Err(ECONNRESET);
    }
    if state != TC_ESTABLISHED {
        return Err(EAGAIN);
    }
    if data.len() > MSS {
        return Err(EAGAIN);
    }
    let (seq, ack) = {
        let tcbs = TCBS.lock();
        (tcbs[ti].snd_nxt, tcbs[ti].rcv_nxt)
    };
    let rc = tcp_send_seg(ti, TCP_PSH | TCP_ACK, seq, ack, data);
    if rc != 0 {
        return Err(EPIPE);
    }
    {
        let mut tcbs = TCBS.lock();
        tcbs[ti].snd_nxt = tcbs[ti].snd_nxt.wrapping_add(data.len() as u32);
        tcbs[ti].rtx_deadline = pit::now_ms() + 1000;
        tcbs[ti].rtx_count = 0;
        tcbs[ti].rtx_what = RTX_DATA;
    }
    Ok(data.len())
}

/// Envio com destino explicito (sendto): UDP ou RAW.
pub fn sock_sendto(idx: usize, data: &[u8], ip: u32, port: u16) -> Result<usize, i32> {
    let kind = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used {
            return Err(EINVAL);
        }
        socks[idx].kind
    };
    match kind {
        SK_STREAM => {
            // sendto num TCP conectado: so aceita o proprio peer.
            let (rip, rport) = {
                let socks = SOCKS.lock();
                (socks[idx].remote_ip, socks[idx].remote_port)
            };
            if rip != 0 && (rip != ip || rport != port) {
                return Err(EISCONN);
            }
            tcp_send(idx, data)
        }
        SK_DGRAM => {
            if ip == 0x7F00_0001 {
                return Err(ENETUNREACH);
            }
            let rc = ensure_configured();
            if rc != 0 {
                return Err(rc);
            }
            let lp = {
                let socks = SOCKS.lock();
                socks[idx].local_port
            };
            let lp = if lp == 0 {
                let p = ephemeral_port();
                let mut socks = SOCKS.lock();
                socks[idx].local_port = p;
                p
            } else {
                lp
            };
            let src_ip = CFG.lock().ip;
            match udp_send_raw(src_ip, lp, ip, port, data) {
                0 => Ok(data.len()),
                _ => Err(EPIPE),
            }
        }
        SK_RAW => {
            if ip == 0x7F00_0001 {
                return Err(ENETUNREACH);
            }
            let rc = ensure_configured();
            if rc != 0 {
                return Err(rc);
            }
            let proto = socks_proto(idx);
            match ip_send(ip, proto, data) {
                0 => Ok(data.len()),
                _ => Err(EPIPE),
            }
        }
        _ => Err(EINVAL),
    }
}

/// Leitura por socket (read/recv sem origem).
pub fn sock_recv(idx: usize, buf: &mut [u8], nonblock: bool) -> Result<usize, i32> {
    let kind = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used {
            return Err(EINVAL);
        }
        socks[idx].kind
    };
    match kind {
        SK_STREAM => tcp_recv(idx, buf, nonblock),
        SK_DGRAM | SK_RAW => {
            loop {
                if let Some((n, _, _)) = udp_dequeue(idx, buf) {
                    return Ok(n);
                }
                if nonblock {
                    return Err(EAGAIN);
                }
                match wait_until(
                    || {
                        let socks = SOCKS.lock();
                        idx < MAX_SOCKS && socks[idx].used && socks[idx].rx_count > 0
                    },
                    60_000,
                ) {
                    WaitRes::Ready => continue,
                    // Bloqueante de verdade: espera de novo (um
                    // timeout aqui viraria EOF falso).
                    WaitRes::Timeout => continue,
                    WaitRes::Intr => return Err(EINTR),
                }
            }
        }
        _ => Err(EINVAL),
    }
}

/// Leitura com origem (recvfrom): devolve (n, src_ip, src_port).
pub fn sock_recvfrom(idx: usize, buf: &mut [u8], nonblock: bool) -> Result<(usize, u32, u16), i32> {
    let kind = {
        let socks = SOCKS.lock();
        if idx >= MAX_SOCKS || !socks[idx].used {
            return Err(EINVAL);
        }
        socks[idx].kind
    };
    match kind {
        SK_STREAM => {
            let n = tcp_recv(idx, buf, nonblock)?;
            let (rip, rport) = {
                let socks = SOCKS.lock();
                (socks[idx].remote_ip, socks[idx].remote_port)
            };
            Ok((n, rip, rport))
        }
        SK_DGRAM | SK_RAW => {
            loop {
                if let Some((n, ip, port)) = udp_dequeue(idx, buf) {
                    return Ok((n, ip, port));
                }
                if nonblock {
                    return Err(EAGAIN);
                }
                match wait_until(
                    || {
                        let socks = SOCKS.lock();
                        idx < MAX_SOCKS && socks[idx].used && socks[idx].rx_count > 0
                    },
                    60_000,
                ) {
                    WaitRes::Ready => continue,
                    // Bloqueante de verdade: espera de novo.
                    WaitRes::Timeout => continue,
                    WaitRes::Intr => return Err(EINTR),
                }
            }
        }
        _ => Err(EINVAL),
    }
}

// --- Prontidao (poll/epoll) ---

pub fn sock_readable(idx: usize) -> bool {
    let socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used {
        return false;
    }
    let s = &socks[idx];
    match s.kind {
        SK_STREAM => {
            if s.state == SS_LISTEN {
                return s.pending_count > 0;
            }
            if s.tcb < 0 {
                return false;
            }
            let tcbs = TCBS.lock();
            let t = &tcbs[s.tcb as usize];
            ((t.rx_tail + TCP_RX_SIZE - t.rx_head) % TCP_RX_SIZE) > 0 || t.fin_rcvd || t.dead
        }
        SK_DGRAM | SK_RAW => s.rx_count > 0,
        _ => false,
    }
}

pub fn sock_writable(idx: usize) -> bool {
    let socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used {
        return false;
    }
    let s = &socks[idx];
    match s.kind {
        SK_STREAM => {
            if s.state == SS_LISTEN {
                return false;
            }
            if s.tcb < 0 {
                return false;
            }
            let tcbs = TCBS.lock();
            let t = &tcbs[s.tcb as usize];
            t.state == TC_ESTABLISHED && !t.dead
        }
        SK_DGRAM | SK_RAW => true,
        _ => false,
    }
}

/// O peer morreu (RST ou timeout): poll reporta POLLERR|POLLHUP.
pub fn sock_dead(idx: usize) -> bool {
    let socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used {
        return false;
    }
    let s = &socks[idx];
    if s.kind != SK_STREAM || s.tcb < 0 {
        return false;
    }
    TCBS.lock()[s.tcb as usize].dead
}

pub fn sock_has_pending(idx: usize) -> bool {
    let socks = SOCKS.lock();
    idx < MAX_SOCKS && socks[idx].used && socks[idx].pending_count > 0
}

pub fn sock_getsockname(idx: usize) -> Option<(u32, u16)> {
    // Sem IP ainda, o getsockname dispara o DHCP (o Linux ja teria
    // o IP da interface; aqui ele e preguicoso). Antes de travar
    // SOCKS (ordem de travas).
    if !CFG.lock().configured {
        let _ = ensure_configured();
    }
    let socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used {
        return None;
    }
    let ip = if socks[idx].local_ip != 0 {
        socks[idx].local_ip
    } else {
        CFG.lock().ip
    };
    Some((ip, socks[idx].local_port))
}

pub fn sock_getpeername(idx: usize) -> Option<(u32, u16)> {
    let socks = SOCKS.lock();
    if idx >= MAX_SOCKS || !socks[idx].used {
        return None;
    }
    if socks[idx].remote_ip == 0 {
        return None;
    }
    Some((socks[idx].remote_ip, socks[idx].remote_port))
}

// --- Entrada de quadros (chamado pelo driver) ---

/// Um quadro Ethernet completo chegou (sem cabecalho de transporte).
/// Copia o que precisa p/ as filas da pilha antes de voltar (o
/// buffer de RX e re-postado na sequencia).
pub fn rx_frame(ptr: *const u8, len: usize) {
    if len < 14 || ptr.is_null() {
        return;
    }
    let frame = unsafe { core::slice::from_raw_parts(ptr, len) };
    let ethertype = be16(frame, 12);
    // Aprende o MAC do remetente (todo pacote IP vale como ARP):
    // sem isso, responder a um ping ou a um SYN precisaria de um
    // ARP request com espera dentro do processamento de RX (o que
    // travaria o poll_rx — ver POLLING).
    if ethertype == ETH_P_IP && len >= 34 {
        let src_mac = [frame[6], frame[7], frame[8], frame[9], frame[10], frame[11]];
        let src_ip = be32(frame, 26);
        arp_cache_store(src_ip, src_mac);
    }
    match ethertype {
        ETH_P_ARP => arp_input(&frame[14..]),
        ETH_P_IP => ip_input(&frame[14..]),
        _ => {}
    }
}

/// IP configurado (p/ diagnostico; 0 = sem rede).
pub fn our_ip() -> u32 {
    CFG.lock().ip
}

/// Servidor DNS da opcao 6 do DHCP (correcao do teste manual, pre-
/// requisito do item 22). Dispara o DHCP preguiçoso como o
/// getsockname; sem rede (ou DHCP sem opcao 6), 0. O valor e o IP
/// em network order, como todo IP da pilha (o slirp entrega
/// 10.0.2.3). Lido pelo userland via getsockopt SO_ORRA_DNS.
pub fn dns_server() -> u32 {
    if !CFG.lock().configured {
        let _ = ensure_configured();
    }
    CFG.lock().dns
}

/// MAC da eth0 (p/ o /sys/class/net/eth0/address, Fase 6 item 29).
/// Zeros antes do backend de rede configurar (o mac vem do device no init).
pub fn our_mac() -> [u8; 6] {
    CFG.lock().mac
}
