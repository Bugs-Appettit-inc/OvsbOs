// OvsbOS ORRA - Driver virtio-net, transporte VirtIO-PCI LEGADO (Fase 4 item 15).
//
// A primeira rede do ORRA: um virtio-net-pci do QEMU (`-netdev user
// -device virtio-net-pci`). O driver:
//   - encontra o dispositivo PCI (vendor 0x1AF4, device 0x1000);
//   - usa o transporte LEGADO (BAR0 = espaco de I/O), igual ao
//     virtio-blk do item 11: o `map_mmio_window` de paging.rs so tem
//     UMA janela de 4 MB (0x3FC00000) e o virtio-gpu ja a ocupa. O
//     QEMU 8.2 expoe o virtio-net-pci como dispositivo transicional
//     (legado + moderno), entao o legado funciona e e independente;
//   - negocia so VIRTIO_NET_F_MAC (bit 5) e le o MAC do config (o
//     resto das features — CSUM, GSO, TSO — fica de fora: a pilha
//     calcula os checksums e manda segmentos de no maximo 1460 B);
//   - sobe 2 virtqueues (fila 0 = RX, fila 1 = TX) e expoe a API de
//     quadros p/ a pilha (`kernel/net.rs`): `send_frame` / `poll_rx`.
//   - RX: 32 buffers estaticos de 2048 B postados na fila; cada
//     completion entrega o quadro (com o `virtio_net_hdr` de 10 B na
//     frente) p/ `net::rx_frame` e o buffer e re-postado na hora.
//   - TX: cadeia cabecalho (10 B zerados) + dados (copia do quadro
//     num buffer estatico de 2048 B); espera a completion por polling.
//   - Sem IRQ: o PIC mascara tudo exceto timer/teclado/mouse, entao
//     a linha INTx do dispositivo nunca chega na CPU — polling puro,
//     como o virtio-blk (o ISR e lido p/ limpar a linha, como la).
//
// Sem o dispositivo (QEMU sem `-device virtio-net-pci`), `init`
// retorna -1 e a pilha fica sem interface (socket AF_INET da
// ENETUNREACH). O driver roda em contexto de thread do kernel
// (kmain / syscall), sem IRQ.
//
// **Caminho do Codigo:** `src/drivers/virtio_net.rs`
// **Depende de:** [pci.rs](pci.rs), [../kernel/process.rs](../kernel/process.rs)
//   (sched_active/scheduler p/ ceder no wait)
// **E dependencia de:** [../kernel/net.rs](../kernel/net.rs) (pilha
//   TCP/IP: `send_frame`/`poll_rx`/`mac`)

use crate::drivers::pci;
use crate::{serial_write_num, serial_write_str};

pub const VIRTIO_NET_PCI_VENDOR: u16 = 0x1AF4;
pub const VIRTIO_NET_PCI_DEVICE: u16 = 0x1000; // virtio-net (transicional)

// Registradores do transporte legado (offsets na BAR0 de I/O).
const LEG_DEV_FEATURES: u16 = 0; // u32, leitura
const LEG_DRV_FEATURES: u16 = 4; // u32, escrita
const LEG_QUEUE_ADDR: u16 = 8; // u32, escrita (PFN da fila)
const LEG_QUEUE_SIZE: u16 = 12; // u16, leitura
const LEG_QUEUE_SELECT: u16 = 14; // u16, escrita
const LEG_QUEUE_NOTIFY: u16 = 16; // u16, escrita (indice da fila)
const LEG_STATUS: u16 = 18; // u8
const LEG_ISR: u16 = 19; // u8, leitura (ack)
// Config do dispositivo (offset 20 na BAR0).
const LEG_CFG_MAC: u16 = 20; // 6 bytes

// Status do dispositivo (virtio spec).
const STATUS_ACK: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FEATURES_OK: u8 = 8;

// Feature VIRTIO_NET_F_MAC (bit 5): o MAC vive no config.
const VIRTIO_NET_F_MAC: u32 = 1 << 5;

// Filas: 0 = RX, 1 = TX.
const Q_RX: u16 = 0;
const Q_TX: u16 = 1;
const Q_SIZE: usize = 256; // teto (o QEMU oferece 256 nas duas)

/// Buffers de RX postados (32 x 2048 B: cabecalho virtio de 10 B +
/// quadro Ethernet de ate 1514 B).
const RX_SLOTS: usize = 32;
const RX_BUF_LEN: usize = 2048;
/// Buffer de TX (um quadro por vez, serializado pela trava).
const TX_BUF_LEN: usize = 2048;
/// Cabecalho virtio-net legado (10 B, tudo zero: sem checksum
/// offload, sem GSO — a pilha calcula tudo).
const NET_HDR_LEN: usize = 10;

fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe {
        core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack, preserves_flags));
    }
    v
}
fn outb(port: u16, value: u8) {
    unsafe {
        core::arch::asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}
fn inw(port: u16) -> u16 {
    let v: u16;
    unsafe {
        core::arch::asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack, preserves_flags));
    }
    v
}
fn outw(port: u16, value: u16) {
    unsafe {
        core::arch::asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
    }
}
fn inl(port: u16) -> u32 {
    let v: u32;
    unsafe {
        core::arch::asm!("in eax, dx", in("dx") port, out("eax") v, options(nomem, nostack, preserves_flags));
    }
    v
}
fn outl(port: u16, value: u32) {
    unsafe {
        core::arch::asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
    }
}

fn log_hex(mut v: u32) {
    let mut buf = [0u8; 8];
    let mut i = 8;
    if v == 0 {
        serial_write_str("0");
        return;
    }
    while v != 0 {
        i -= 1;
        let n = (v & 0xF) as u8;
        buf[i] = if n < 10 { b'0' + n } else { b'a' + (n - 10) };
        v >>= 4;
    }
    for b in &buf[i..] {
        crate::serial_putchar(*b);
    }
}

// --- Virtqueue (mesma estrutura do virtio-blk) ---

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VqDesc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VqAvail {
    flags: u16,
    idx: u16,
    ring: [u16; Q_SIZE],
}
impl Default for VqAvail {
    fn default() -> Self {
        VqAvail {
            flags: 0,
            idx: 0,
            ring: [0; Q_SIZE],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VqUsedElem {
    id: u32,
    len: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VqUsed {
    flags: u16,
    idx: u16,
    ring: [VqUsedElem; Q_SIZE],
}
impl Default for VqUsed {
    fn default() -> Self {
        VqUsed {
            flags: 0,
            idx: 0,
            ring: [VqUsedElem::default(); Q_SIZE],
        }
    }
}

struct VirtQueue {
    desc: *mut VqDesc,
    avail: *mut VqAvail,
    used: *mut VqUsed,
    size: u16,
    next_desc: u16,
    last_used: u16,
    free_stack: [i32; Q_SIZE],
    free_top: usize,
}

impl VirtQueue {
    const fn empty() -> Self {
        VirtQueue {
            desc: core::ptr::null_mut(),
            avail: core::ptr::null_mut(),
            used: core::ptr::null_mut(),
            size: 0,
            next_desc: 0,
            last_used: 0,
            free_stack: [-1; Q_SIZE],
            free_top: 0,
        }
    }
}

#[repr(C, align(4096))]
struct Aligned16k([u8; 16384]);

static mut RXQ_MEM: Aligned16k = Aligned16k([0; 16384]);
static mut TXQ_MEM: Aligned16k = Aligned16k([0; 16384]);
static mut RXQ: VirtQueue = VirtQueue::empty();
static mut TXQ: VirtQueue = VirtQueue::empty();
static mut IO_BASE: u16 = 0;
static mut MAC: [u8; 6] = [0; 6];
static mut READY: bool = false;

/// Pool de buffers de RX (estaticos: o dispositivo faz DMA neles e
/// o endereco tem que ser estavel; o descritor i aponta p/ o slot i).
static mut RX_POOL: [[u8; RX_BUF_LEN]; RX_SLOTS] = [[0; RX_BUF_LEN]; RX_SLOTS];
/// Buffer de TX (um quadro por vez, sob a trava) e cabecalho virtio.
static mut TX_BUF: [u8; TX_BUF_LEN] = [0; TX_BUF_LEN];
static mut TX_HDR: [u8; NET_HDR_LEN] = [0; NET_HDR_LEN];

/// Contador de entradas corrompidas descartadas da free-list (mesma
/// defesa do virtio-blk / virtio-gpu).
static mut FREE_CORRUPT: u64 = 0;

/// Trava da fila de TX (mesma classe de bug do CTRLQ do virtio-gpu):
/// dois processos podem transmitir ao mesmo tempo (escalonador
/// preemptivo, item 3) e intercalar cadeias na mesma fila. O bloqueio
/// e com yield: quem espera a completion cede a CPU no vq_wait, entao
/// o bloqueio termina. Se o escalonador ainda nao esta ativo (init),
/// gira em spin puro.
static TX_BUSY: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

struct TxGuard;
impl TxGuard {
    fn acquire() -> TxGuard {
        loop {
            if TX_BUSY
                .compare_exchange(
                    false,
                    true,
                    core::sync::atomic::Ordering::Acquire,
                    core::sync::atomic::Ordering::Relaxed,
                )
                .is_ok()
            {
                return TxGuard;
            }
            if crate::process::sched_active() {
                unsafe {
                    crate::process::scheduler();
                }
            } else {
                core::hint::spin_loop();
            }
        }
    }
}
impl Drop for TxGuard {
    fn drop(&mut self) {
        TX_BUSY.store(false, core::sync::atomic::Ordering::Release);
    }
}

fn vq_alloc_desc(vq: &mut VirtQueue) -> i32 {
    while vq.free_top > 0 {
        vq.free_top -= 1;
        let id = vq.free_stack[vq.free_top];
        if id >= 0 && (id as usize) < vq.size as usize {
            return id;
        }
        unsafe {
            FREE_CORRUPT += 1;
        }
    }
    if vq.next_desc >= vq.size {
        return -1;
    }
    let id = vq.next_desc;
    vq.next_desc += 1;
    id as i32
}

fn vq_free_desc(vq: &mut VirtQueue, id: i32) {
    if id < 0 || id as usize >= vq.size as usize || vq.free_top >= vq.size as usize {
        return;
    }
    for i in 0..vq.free_top {
        if vq.free_stack[i] == id {
            return;
        }
    }
    vq.free_stack[vq.free_top] = id;
    vq.free_top += 1;
}

/// Posta o descritor `head` no avail ring da fila `q` e notifica.
fn vq_post_head(vq: &mut VirtQueue, q: u16, head: u16) {
    unsafe {
        let avail = &mut *vq.avail;
        let i = (avail.idx % vq.size) as usize;
        avail.ring[i] = head;
        core::arch::asm!("", options(nostack, preserves_flags));
        avail.idx = avail.idx.wrapping_add(1);
        core::arch::asm!("", options(nostack, preserves_flags));
        outw(IO_BASE + LEG_QUEUE_NOTIFY, q);
    }
}

/// Espera a completion de UM descritor da fila (o id devolvido).
/// Polling do used ring com timeout (mesmo desenho do virtio-blk);
/// nao libera descritores no timeout (o dispositivo pode completar
/// depois e escrever num buffer realocado).
fn vq_wait(vq: &mut VirtQueue) -> i32 {
    for _round in 0..100u32 {
        for _ in 0..50_000u32 {
            core::hint::spin_loop();
            unsafe {
                let used_idx = core::ptr::read_volatile(&(*vq.used).idx);
                if vq.last_used != used_idx {
                    let i = (vq.last_used % vq.size) as usize;
                    let id = (*vq.used).ring[i].id as i32;
                    vq.last_used = vq.last_used.wrapping_add(1);
                    return id;
                }
            }
        }
        if crate::process::sched_active() {
            unsafe {
                crate::process::scheduler();
            }
        }
    }
    serial_write_str("[NET] vq_wait timeout free_corrupt=");
    serial_write_num(unsafe { FREE_CORRUPT } as usize);
    serial_write_str("\n");
    -1
}

/// Posta um buffer de RX (slot `slot`, descritor = slot) na fila 0.
fn rx_post(slot: usize) {
    unsafe {
        let vq = &mut *core::ptr::addr_of_mut!(RXQ);
        let desc = &mut *vq.desc.add(slot);
        desc.addr = core::ptr::addr_of!(RX_POOL).cast::<u8>().add(slot * RX_BUF_LEN) as u64;
        desc.len = RX_BUF_LEN as u32;
        desc.flags = 2; // WRITE: o dispositivo ESCREVE no buffer
        desc.next = 0;
        vq_post_head(vq, Q_RX, slot as u16);
    }
}

/// A interface esta pronta (init OK)?
pub fn ready() -> bool {
    unsafe { READY }
}

/// MAC da interface (do config do dispositivo).
pub fn mac() -> [u8; 6] {
    unsafe { MAC }
}

/// Envia um quadro Ethernet completo (`frame`, ate 1514 B). Copia
/// p/ o buffer estatico de TX (DMA-direto, VA == PA), cadeia
/// cabecalho + dados, espera a completion. Retorna 0 ou -1.
pub fn send_frame(frame: &[u8]) -> i32 {
    if !ready() || frame.is_empty() || frame.len() > TX_BUF_LEN {
        return -1;
    }
    let _guard = TxGuard::acquire();
    unsafe {
        let vq = &mut *core::ptr::addr_of_mut!(TXQ);
        let d = vq_alloc_desc(vq);
        if d < 0 {
            return -1;
        }
        let dd = vq_alloc_desc(vq);
        if dd < 0 || dd == d {
            vq_free_desc(vq, d);
            return -1;
        }
        TX_BUF[..frame.len()].copy_from_slice(frame);
        let desc = &mut *vq.desc.add(d as usize);
        desc.addr = core::ptr::addr_of!(TX_HDR) as u64;
        desc.len = NET_HDR_LEN as u32;
        desc.flags = 1; // NEXT
        desc.next = dd as u16;
        let ddesc = &mut *vq.desc.add(dd as usize);
        ddesc.addr = core::ptr::addr_of!(TX_BUF) as u64;
        ddesc.len = frame.len() as u32;
        ddesc.flags = 0; // device-read
        ddesc.next = 0;
        vq_post_head(vq, Q_TX, d as u16);
        loop {
            let wid = vq_wait(vq);
            if wid < 0 {
                return -1; // timeout: descritores NAO liberados
            }
            if wid == d {
                break;
            }
        }
        vq_free_desc(vq, d);
        vq_free_desc(vq, dd);
        let _ = inb(IO_BASE + LEG_ISR);
        0
    }
}

/// Drena as completions de RX: cada quadro pronto vai p/
/// `net::rx_frame` (que copia o que precisa e devolve) e o buffer e
/// re-postado na hora. Chamar nos loops de espera da pilha (nunca
/// dentro de `send_frame` — a trava de TX estaria segurada).
pub fn poll_rx() {
    if !ready() {
        return;
    }
    unsafe {
        let vq = &mut *core::ptr::addr_of_mut!(RXQ);
        let mut got_any = false;
        loop {
            let used_idx = core::ptr::read_volatile(&(*vq.used).idx);
            if vq.last_used == used_idx {
                break;
            }
            let i = (vq.last_used % vq.size) as usize;
            let elem = (*vq.used).ring[i];
            vq.last_used = vq.last_used.wrapping_add(1);
            got_any = true;
            let slot = elem.id as usize;
            let len = elem.len as usize;
            if slot < RX_SLOTS && len > NET_HDR_LEN && len <= RX_BUF_LEN {
                let buf = core::ptr::addr_of!(RX_POOL).cast::<u8>().add(slot * RX_BUF_LEN);
                // O quadro Ethernet comeca depois do cabecalho virtio.
                crate::net::rx_frame(buf.add(NET_HDR_LEN), len - NET_HDR_LEN);
            }
            if slot < RX_SLOTS {
                rx_post(slot);
            }
        }
        if got_any {
            let _ = inb(IO_BASE + LEG_ISR);
        }
    }
}

/// Monta uma virtqueue legada (fila `q`, tamanho oferecido) no
/// buffer alinhado `mem`. Retorna o tamanho usado ou 0 em falha.
/// O used ring fica em ALIGN(desc + avail + used_event, 4096) — o
/// mesmo layout do virtio-blk (o compacto do virtio-gpu so vale no
/// transporte moderno).
fn setup_queue(q: u16, mem: *mut u8, vq: &mut VirtQueue) -> usize {
    unsafe {
        outw(IO_BASE + LEG_QUEUE_SELECT, q);
        let qsize = inw(IO_BASE + LEG_QUEUE_SIZE);
        serial_write_str("[NET] queue ");
        serial_write_num(q as usize);
        serial_write_str(" size=");
        serial_write_num(qsize as usize);
        serial_write_str("\n");
        if qsize == 0 || qsize as usize > Q_SIZE {
            return 0;
        }
        core::ptr::write_bytes(mem, 0, 16384);
        let qsize = qsize as usize;
        let desc_size = qsize * core::mem::size_of::<VqDesc>();
        let avail_size = 2 + 2 + qsize * 2;
        let used_off = (desc_size + avail_size + 2 + 4095) & !4095usize;
        vq.desc = mem as *mut VqDesc;
        vq.avail = mem.add(desc_size) as *mut VqAvail;
        vq.used = mem.add(used_off) as *mut VqUsed;
        vq.size = qsize as u16;
        vq.next_desc = 0;
        vq.last_used = 0;
        vq.free_top = 0;
        outl(IO_BASE + LEG_QUEUE_ADDR, (mem as u32) >> 12);
        qsize
    }
}

/// Inicializa o virtio-net. Retorna 0 em sucesso, -1 sem dispositivo
/// ou com falha em qualquer passo (o chamador segue sem rede).
pub fn init() -> i32 {
    serial_write_str("[NET] legacy virtio-net\n");
    let (bus, dev, func) = match pci::find(VIRTIO_NET_PCI_VENDOR, VIRTIO_NET_PCI_DEVICE) {
        Some(t) => t,
        None => {
            serial_write_str("[NET] no device\n");
            return -1;
        }
    };
    serial_write_str("[NET] PCI bus=");
    serial_write_num(bus as usize);
    serial_write_str(" dev=");
    serial_write_num(dev as usize);
    serial_write_str(" func=");
    serial_write_num(func as usize);
    serial_write_str("\n");
    // Habilita MMIO + bus master + I/O no command register.
    let cmd = pci::read32(bus, dev, func, 4) | 7;
    pci::write32(bus, dev, func, 4, cmd);
    // BAR0 tem que ser espaco de I/O (bit 0 = 1) p/ o transporte
    // legado; o endereco e os bits 31:2.
    let bar0 = pci::read32(bus, dev, func, 0x10);
    if bar0 & 1 == 0 {
        serial_write_str("[NET] BAR0 nao e I/O (sem transporte legado)\n");
        return -1;
    }
    let io_base = (bar0 & 0xFFFF_FFFC) as u16;
    if io_base == 0 {
        serial_write_str("[NET] BAR0 zerada\n");
        return -1;
    }
    unsafe {
        IO_BASE = io_base;
    }
    serial_write_str("[NET] io_base=0x");
    log_hex(io_base as u32);
    serial_write_str("\n");

    // Reset + negociacao de features (so o MAC; o resto a pilha faz).
    outb(io_base + LEG_STATUS, 0);
    for _ in 0..100 {
        outb(io_base + LEG_STATUS, 0);
    }
    outb(io_base + LEG_STATUS, STATUS_ACK);
    outb(io_base + LEG_STATUS, STATUS_ACK | STATUS_DRIVER);
    let features = inl(io_base + LEG_DEV_FEATURES);
    serial_write_str("[NET] features=0x");
    log_hex(features);
    serial_write_str("\n");
    let want_features = features & VIRTIO_NET_F_MAC;
    outl(io_base + LEG_DRV_FEATURES, want_features);
    serial_write_str("[NET] mac_feat=");
    serial_write_str(if want_features != 0 { "yes\n" } else { "no\n" });
    outb(io_base + LEG_STATUS, STATUS_ACK | STATUS_DRIVER | STATUS_FEATURES_OK);
    if inb(io_base + LEG_STATUS) & STATUS_FEATURES_OK == 0 {
        serial_write_str("[NET] FEATURES_OK failed\n");
        return -1;
    }

    // Filas 0 (RX) e 1 (TX).
    let rx_mem = core::ptr::addr_of_mut!(RXQ_MEM).cast::<u8>();
    let tx_mem = core::ptr::addr_of_mut!(TXQ_MEM).cast::<u8>();
    unsafe {
        if setup_queue(Q_RX, rx_mem, &mut *core::ptr::addr_of_mut!(RXQ)) == 0 {
            serial_write_str("[NET] RX queue invalida\n");
            return -1;
        }
        if setup_queue(Q_TX, tx_mem, &mut *core::ptr::addr_of_mut!(TXQ)) == 0 {
            serial_write_str("[NET] TX queue invalida\n");
            return -1;
        }
    }
    outb(
        io_base + LEG_STATUS,
        STATUS_ACK | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
    );
    serial_write_str("[NET] DRIVER_OK\n");

    // MAC do config (6 bytes em offset 20).
    let mut mac = [0u8; 6];
    for i in 0..6 {
        mac[i] = inb(io_base + LEG_CFG_MAC + i as u16);
    }
    unsafe {
        MAC = mac;
        READY = true;
    }
    serial_write_str("[NET] mac=");
    for i in 0..6 {
        log_hex(mac[i] as u32);
        if i < 5 {
            serial_write_str(":");
        }
    }
    serial_write_str("\n");

    // Posta os buffers de RX (descritor = slot).
    for slot in 0..RX_SLOTS {
        rx_post(slot);
    }
    serial_write_str("[NET] init OK!\n");
    0
}
