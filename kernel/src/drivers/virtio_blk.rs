// OvsbOS ORRA - Driver virtio-blk, transporte VirtIO-PCI LEGADO (Fase 3 item 11).
//
// O primeiro disco do ORRA: um virtio-blk-pci do QEMU (`-drive
// file=...,if=virtio,format=raw`). O driver:
//   - encontra o dispositivo PCI (vendor 0x1AF4, device 0x1001);
//   - usa o transporte LEGADO (BAR0 = espaco de I/O, registradores em
//     portas) em vez do moderno (MMIO): o `map_mmio_window` de
//     paging.rs so tem UMA janela de 4 MB (0x3FC00000) e o virtio-gpu
//     ja a ocupa — mapear a BAR do blk ali quebraria o COMMON/NOTIFY
//     da GPU. O QEMU 8.2 expoe o virtio-blk-pci como dispositivo
//     transicional (legado + moderno), entao o legado funciona e e
//     independente. Se um dia houver um mapeador MMIO multi-janela, o
//     transporte moderno pode ser portado (o protocolo de fila e o
//     mesmo; so mudam common/notify/config).
//   - negocia features = 0 (sem FLUSH — o item 12 pode negocia-lo p/
//     durabilidade do FS; sem ele, o writeback do host vale como
//     completo quando a requisicao completa);
//   - sobe 1 virtqueue (fila 0) e faz requisicoes de leitura/escrita
//     de setores (512 B) com a cadeia outhdr + dados + status;
//   - expoe a API de disco p/ a camada de bloco (`kernel/block.rs`):
//     `read_sectors`/`write_sectors` sobre buffers DO KERNEL (o
//     dispositivo faz DMA com o endereco fisico = VA do kernel, que e
//     identity-mapped; buffers de usuario passam pelo staging da
//     camada de bloco, nunca vao direto p/ o descritor).
//
// Sem o dispositivo (QEMU sem `-drive if=virtio`), `init` retorna -1
// e `/dev/vda` nao existe (open da ENODEV). O driver roda em contexto
// de thread do kernel (kmain / syscall), sem IRQ: o `vq_wait` faz
// polling do used ring com timeout, como o virtio-gpu.
//
// **Caminho do Codigo:** `src/drivers/virtio_blk.rs`
// **Depende de:** [pci.rs](pci.rs), [../kernel/process.rs](../kernel/process.rs)
//   (sched_active/scheduler p/ ceder no wait)
// **E dependencia de:** [../kernel/block.rs](../kernel/block.rs) (camada
//   de bloco), [../kernel/syscall.rs](../kernel/syscall.rs) (/dev/vda)

use crate::drivers::pci;
use crate::{serial_write_num, serial_write_str};

pub const VIRTIO_BLK_PCI_VENDOR: u16 = 0x1AF4;
pub const VIRTIO_BLK_PCI_DEVICE: u16 = 0x1001; // virtio-blk (transicional)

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
const LEG_CFG_CAPACITY: u16 = 20; // u64, em setores de 512 B
const LEG_CFG_BLK_SIZE: u16 = 40; // u32

// Status do dispositivo (virtio spec).
const STATUS_ACK: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FEATURES_OK: u8 = 8;

// Tipos de requisicao virtio-blk (linux/virtio_blk.h).
const BLK_T_IN: u32 = 0; // leitura (device -> guest)
const BLK_T_OUT: u32 = 1; // escrita (guest -> device)
const BLK_T_FLUSH: u32 = 4; // flush (Fase 3 item 12: durabilidade do ext2)
// Feature VIRTIO_BLK_F_FLUSH (bit 9): o device garante que os dados
// chegaram no armazenamento estavel (o QEMU faz fdatasync no arquivo
// da imagem com cache=writeback).
const VIRTIO_BLK_F_FLUSH: u32 = 1 << 9;
// Status da requisicao (byte final da cadeia).
const BLK_S_OK: u8 = 0;
const BLK_S_IOERR: u8 = 1;
const BLK_S_UNSUPP: u8 = 2;

const Q_SIZE: usize = 256; // tamanho da fila (o QEMU oferece 256)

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
fn inq(port: u16) -> u64 {
    // Nao ha `in rax, dx`: le dois u32 (baixo, alto).
    let lo = inl(port) as u64;
    let hi = inl(port + 4) as u64;
    (hi << 32) | lo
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

// --- Estruturas do protocolo ---

/// Cabecalho de requisicao virtio-blk (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BlkOutHdr {
    ty: u32,
    reserved: u32,
    sector: u64,
}
const _: () = assert!(core::mem::size_of::<BlkOutHdr>() == 16);

// --- Virtqueue (mesma estrutura do virtio-gpu) ---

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
            // -1 = slot nunca usado (mesma defesa do virtio-gpu,
            // 2026-12-04): com [0; N], um free_top corrompido faz o
            // alloc devolver 0 (slot velho) duas vezes e a fila trava.
            free_stack: [-1; Q_SIZE],
            free_top: 0,
        }
    }
}

#[repr(C, align(4096))]
struct Aligned16k([u8; 16384]);

static mut BLKQ_MEM: Aligned16k = Aligned16k([0; 16384]);
static mut BLKQ: VirtQueue = VirtQueue::empty();
static mut IO_BASE: u16 = 0;
static mut CAPACITY: u64 = 0; // setores de 512 B
static mut BLK_SIZE: u32 = 512;
static mut READY: bool = false;
/// FLUSH negociado com o device (feature bit 9 aceita no init).
static mut FLUSH_OK: bool = false;

/// Contador de entradas corrompidas descartadas da free-list (ver
/// vq_alloc_desc; mesma defesa do virtio-gpu).
static mut FREE_CORRUPT: u64 = 0;

/// Trava da fila (a mesma classe de bug do CTRLQ do virtio-gpu):
/// o flush do display e os submits 3D compartilham a CTRLQ; aqui,
/// dois processos podem chamar read/write no disco ao mesmo tempo
/// (escalonador preemptivo, item 3) e intercalar cadeias na mesma
/// fila. Ao contrario da CTRLQ (try_lock, o chamador retenta), aqui
/// o bloqueio e com yield: a syscall de bloco nao tem como retentar
/// (o userland nao espera -EAGAIN do read/write) e o dono da trava
/// cede a CPU no vq_wait, entao o bloqueio termina. Se o escalonador
/// ainda nao esta ativo (init), gira em spin puro.
static BLK_BUSY: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

struct BlkGuard;
impl BlkGuard {
    fn acquire() -> BlkGuard {
        loop {
            if BLK_BUSY
                .compare_exchange(
                    false,
                    true,
                    core::sync::atomic::Ordering::Acquire,
                    core::sync::atomic::Ordering::Relaxed,
                )
                .is_ok()
            {
                return BlkGuard;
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
impl Drop for BlkGuard {
    fn drop(&mut self) {
        BLK_BUSY.store(false, core::sync::atomic::Ordering::Release);
    }
}

/// Cabecalho e status da requisicao em andamento (estaticos, como
/// os buffers do virtio-gpu: o dispositivo le/escreve via DMA e o
/// endereco tem que ser estavel; a trava serializa o acesso).
static mut REQ_HDR: BlkOutHdr = BlkOutHdr {
    ty: 0,
    reserved: 0,
    sector: 0,
};
static mut REQ_STATUS: u8 = 0xFF;

fn vq_alloc_desc(vq: &mut VirtQueue) -> i32 {
    // Descartar entradas corrompidas da free-list (mesma defesa do
    // virtio-gpu): entrada fora de [0, size) e descartada (contada
    // em FREE_CORRUPT) e tenta-se a proxima; se a lista acabar, cai
    // no next_desc.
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
    // Nao empurrar duplicado (mesma defesa do virtio-gpu): um
    // descritor liberado duas vezes aparece duas vezes na free-list
    // e o alloc o devolve para dois descritores da mesma cadeia.
    for i in 0..vq.free_top {
        if vq.free_stack[i] == id {
            return;
        }
    }
    vq.free_stack[vq.free_top] = id;
    vq.free_top += 1;
}

fn vq_post_head(vq: &mut VirtQueue, head: u16) {
    unsafe {
        let avail = &mut *vq.avail;
        let i = (avail.idx % vq.size) as usize;
        avail.ring[i] = head;
        core::arch::asm!("", options(nostack, preserves_flags));
        avail.idx = avail.idx.wrapping_add(1);
        core::arch::asm!("", options(nostack, preserves_flags));
        // Notify legado: escreve o indice da fila na porta de notify.
        outw(IO_BASE + LEG_QUEUE_NOTIFY, 0);
    }
}

fn vq_wait(vq: &mut VirtQueue) -> i32 {
    // Mesmo desenho do virtio-gpu: gira em rodadas curtas e cede a
    // CPU entre elas (o QEMU sob TCG demora para completar a
    // requisicao); so cede se o escalonador ja esta ativo. Limite
    // FAIL-FAST: 100 rodadas x 50k giros + yields. No timeout NAO
    // libera os descritores (o dispositivo pode completar depois e
    // escrever num buffer realocado — ver virtio_gpu.rs).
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
    serial_write_str("[BLK] vq_wait timeout free_corrupt=");
    serial_write_num(unsafe { FREE_CORRUPT } as usize);
    serial_write_str("\n");
    -1
}

/// Uma requisicao de bloco (leitura ou escrita).
/// `data` aponta para um buffer DO KERNEL (VA == PA, DMA-direto);
/// `nsec` e o numero de setores de 512 B. Retorna 0 ou -1.
fn blk_request(is_write: bool, sector: u64, data: *mut u8, nsec: u32) -> i32 {
    if nsec == 0 {
        return 0;
    }
    let _guard = BlkGuard::acquire();
    unsafe {
        let vq = &mut *core::ptr::addr_of_mut!(BLKQ);
        let d = vq_alloc_desc(vq);
        if d < 0 {
            return -1;
        }
        let mut ids: [i32; 3] = [d, -1, -1];
        let dd = vq_alloc_desc(vq);
        if dd < 0 || dd == d {
            vq_free_desc(vq, d);
            return -1;
        }
        ids[1] = dd;
        let sd = vq_alloc_desc(vq);
        if sd < 0 || sd == d || sd == dd {
            vq_free_desc(vq, d);
            vq_free_desc(vq, dd);
            return -1;
        }
        ids[2] = sd;
        // Cabecalho (device-read) + dados + status (device-write).
        let hdr = &mut *core::ptr::addr_of_mut!(REQ_HDR);
        hdr.ty = if is_write { BLK_T_OUT } else { BLK_T_IN };
        hdr.reserved = 0;
        hdr.sector = sector;
        REQ_STATUS = 0xFF;
        let desc = &mut *vq.desc.add(ids[0] as usize);
        desc.addr = core::ptr::addr_of!(REQ_HDR) as u64;
        desc.len = core::mem::size_of::<BlkOutHdr>() as u32;
        desc.flags = 1; // NEXT
        desc.next = ids[1] as u16;
        let ddesc = &mut *vq.desc.add(ids[1] as usize);
        ddesc.addr = data as u64;
        ddesc.len = nsec * 512;
        // Leitura: o dispositivo ESCREVE nos dados (WRITE); escrita:
        // o dispositivo LE os dados.
        ddesc.flags = if is_write { 1 } else { 1 | 2 }; // NEXT | WRITE
        ddesc.next = ids[2] as u16;
        let sdesc = &mut *vq.desc.add(ids[2] as usize);
        sdesc.addr = core::ptr::addr_of!(REQ_STATUS) as u64;
        sdesc.len = 1;
        sdesc.flags = 2; // WRITE
        sdesc.next = 0;
        vq_post_head(vq, d as u16);
        // Espera a completion DESTE comando (wid == d); completion
        // velha de comando anterior e descartada (ver virtio_gpu.rs).
        loop {
            let wid = vq_wait(vq);
            if wid < 0 {
                return -1; // timeout: descritores NAO liberados
            }
            if wid == d {
                break;
            }
        }
        for id in ids {
            if id >= 0 {
                vq_free_desc(vq, id);
            }
        }
        // Ack da IRQ legada (leitura do ISR limpa o INTx; sem isso o
        // dispositivo manteria a linha levantada).
        let _ = inb(IO_BASE + LEG_ISR);
        match REQ_STATUS {
            BLK_S_OK => 0,
            BLK_S_IOERR => {
                serial_write_str("[BLK] IOERR sector=");
                serial_write_num(sector as usize);
                serial_write_str("\n");
                -1
            }
            BLK_S_UNSUPP => {
                serial_write_str("[BLK] UNSUPP\n");
                -1
            }
            s => {
                serial_write_str("[BLK] status estranho=");
                serial_write_num(s as usize);
                serial_write_str("\n");
                -1
            }
        }
    }
}

/// O disco esta pronto (init OK com capacidade > 0)?
pub fn ready() -> bool {
    unsafe { READY }
}

/// Capacidade em setores de 512 B (0 sem disco).
pub fn capacity_sectors() -> u64 {
    unsafe { CAPACITY }
}

/// Tamanho do setor fisico reportado pelo device (512 no QEMU).
/// As requisicoes sao sempre enderecadas em setores de 512 B
/// (virtio spec), independente do blk_size.
pub fn sector_size() -> u32 {
    unsafe { BLK_SIZE }
}

/// Le `nsec` setores a partir de `lba` para o buffer DO KERNEL
/// `dst` (DMA-direto, VA == PA). Retorna 0 ou -1 (sem disco,
/// fora do range, timeout ou IOERR).
pub fn read_sectors(lba: u64, nsec: u32, dst: *mut u8) -> i32 {
    if !ready() || dst.is_null() {
        return -1;
    }
    if nsec == 0 {
        return 0;
    }
    if lba.checked_add(nsec as u64).is_none() || lba + nsec as u64 > unsafe { CAPACITY } {
        return -1;
    }
    blk_request(false, lba, dst, nsec)
}

/// FLUSH: pede ao device p/ descarregar o cache de escrita no
/// armazenamento estavel (VIRTIO_BLK_T_FLUSH, cadeia cabecalho +
/// status, sem dados). Sem a feature negociada, vira no-op (0).
/// Retorna 0 ou -1.
pub fn flush() -> i32 {
    if !ready() {
        return -1;
    }
    if !unsafe { FLUSH_OK } {
        return 0;
    }
    let _guard = BlkGuard::acquire();
    unsafe {
        let vq = &mut *core::ptr::addr_of_mut!(BLKQ);
        let d = vq_alloc_desc(vq);
        if d < 0 {
            return -1;
        }
        let sd = vq_alloc_desc(vq);
        if sd < 0 || sd == d {
            vq_free_desc(vq, d);
            return -1;
        }
        let hdr = &mut *core::ptr::addr_of_mut!(REQ_HDR);
        hdr.ty = BLK_T_FLUSH;
        hdr.reserved = 0;
        hdr.sector = 0;
        REQ_STATUS = 0xFF;
        let desc = &mut *vq.desc.add(d as usize);
        desc.addr = core::ptr::addr_of!(REQ_HDR) as u64;
        desc.len = core::mem::size_of::<BlkOutHdr>() as u32;
        desc.flags = 1; // NEXT
        desc.next = sd as u16;
        let sdesc = &mut *vq.desc.add(sd as usize);
        sdesc.addr = core::ptr::addr_of!(REQ_STATUS) as u64;
        sdesc.len = 1;
        sdesc.flags = 2; // WRITE
        sdesc.next = 0;
        vq_post_head(vq, d as u16);
        loop {
            let wid = vq_wait(vq);
            if wid < 0 {
                return -1;
            }
            if wid == d {
                break;
            }
        }
        vq_free_desc(vq, d);
        vq_free_desc(vq, sd);
        let _ = inb(IO_BASE + LEG_ISR);
        match REQ_STATUS {
            BLK_S_OK => 0,
            _ => {
                serial_write_str("[BLK] FLUSH status estranho\n");
                -1
            }
        }
    }
}

/// Escreve `nsec` setores a partir de `lba` do buffer DO KERNEL
/// `src` (DMA-direto, VA == PA). Retorna 0 ou -1.
pub fn write_sectors(lba: u64, nsec: u32, src: *const u8) -> i32 {
    if !ready() || src.is_null() {
        return -1;
    }
    if nsec == 0 {
        return 0;
    }
    if lba.checked_add(nsec as u64).is_none() || lba + nsec as u64 > unsafe { CAPACITY } {
        return -1;
    }
    blk_request(true, lba, src as *mut u8, nsec)
}

/// Inicializa o virtio-blk. Retorna 0 em sucesso, -1 sem dispositivo
/// ou com falha em qualquer passo (o chamador segue sem disco).
pub fn init() -> i32 {
    serial_write_str("[BLK] legacy virtio-blk\n");
    let (bus, dev, func) = match pci::find(VIRTIO_BLK_PCI_VENDOR, VIRTIO_BLK_PCI_DEVICE) {
        Some(t) => t,
        None => {
            serial_write_str("[BLK] no device\n");
            return -1;
        }
    };
    serial_write_str("[BLK] PCI bus=");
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
        serial_write_str("[BLK] BAR0 nao e I/O (sem transporte legado)\n");
        return -1;
    }
    let io_base = (bar0 & 0xFFFF_FFFC) as u16;
    if io_base == 0 {
        serial_write_str("[BLK] BAR0 zerada\n");
        return -1;
    }
    unsafe {
        IO_BASE = io_base;
    }
    serial_write_str("[BLK] io_base=0x");
    log_hex(io_base as u32);
    serial_write_str("\n");

    // Reset + negociacao de features (aceita nenhuma: o basico
    // read/write nao precisa de feature).
    outb(io_base + LEG_STATUS, 0);
    for _ in 0..100 {
        outb(io_base + LEG_STATUS, 0);
    }
    outb(io_base + LEG_STATUS, STATUS_ACK);
    outb(io_base + LEG_STATUS, STATUS_ACK | STATUS_DRIVER);
    let features = inl(io_base + LEG_DEV_FEATURES);
    serial_write_str("[BLK] features=0x");
    log_hex(features);
    serial_write_str("\n");
    // Aceita FLUSH se o device oferecer (Fase 3 item 12: o ext2 usa
    // p/ durabilidade; sem ele, o writeback do host vale como completo
    // quando a requisicao completa — o flush() vira no-op).
    let want_features = features & VIRTIO_BLK_F_FLUSH;
    outl(io_base + LEG_DRV_FEATURES, want_features);
    unsafe {
        FLUSH_OK = want_features != 0;
    }
    serial_write_str("[BLK] flush=");
    serial_write_str(if want_features != 0 { "yes\n" } else { "no\n" });
    outb(io_base + LEG_STATUS, STATUS_ACK | STATUS_DRIVER | STATUS_FEATURES_OK);
    if inb(io_base + LEG_STATUS) & STATUS_FEATURES_OK == 0 {
        serial_write_str("[BLK] FEATURES_OK failed\n");
        return -1;
    }
    serial_write_str("[BLK] features ok\n");

    // Fila 0: le o tamanho oferecido, programa o endereco (PFN) e
    // monta os aneis no buffer alinhado (BSS, VA == PA).
    outw(io_base + LEG_QUEUE_SELECT, 0);
    let qsize = inw(io_base + LEG_QUEUE_SIZE);
    serial_write_str("[BLK] queue size=");
    serial_write_num(qsize as usize);
    serial_write_str("\n");
    if qsize == 0 || qsize as usize > Q_SIZE {
        serial_write_str("[BLK] queue size invalido\n");
        return -1;
    }
    let mem = core::ptr::addr_of_mut!(BLKQ_MEM).cast::<u8>();
    unsafe {
        core::ptr::write_bytes(mem, 0, 16384);
    }
    let qsize = qsize as usize;
    let desc_size = qsize * core::mem::size_of::<VqDesc>();
    let avail_size = 2 + 2 + qsize * 2;
    // Offset do used ring (transporte LEGADO — o device calcula
    // sozinho; o guest NAO programa o endereco): o QEMU usa
    // vring_init com VIRTIO_PCI_VRING_ALIGN=4096, entao o used
    // fica em ALIGN(desc + avail + used_event, 4096) = 8192 p/
    // qsize=256. O layout compacto (4612, que o virtio-gpu usa)
    // so vale no transporte MODERNO, onde o guest programa o
    // endereco do used explicitamente (COMMON_QUEUE_DEVICE) — no
    // legado, o device escrevia as completions em 8192 e o
    // vq_wait, olhando 4612, nunca as via (timeout em TODA
    // requisicao, embora o dado chegasse ao disco — provado pelo
    // SELFTEST: used.idx@8194=1, ring[0].id=0, len=1).
    let used_off = (desc_size + avail_size + 2 + 4095) & !4095usize;
    unsafe {
        let vq = &mut *core::ptr::addr_of_mut!(BLKQ);
        vq.desc = mem as *mut VqDesc;
        vq.avail = mem.add(desc_size) as *mut VqAvail;
        vq.used = mem.add(used_off) as *mut VqUsed;
        vq.size = qsize as u16;
        vq.next_desc = 0;
        vq.last_used = 0;
        vq.free_top = 0;
    }
    // O registrador legado recebe o PFN (endereco >> 12); a memoria
    // do kernel e identity-mapped, entao VA == PA.
    outl(io_base + LEG_QUEUE_ADDR, (mem as u32) >> 12);
    outb(
        io_base + LEG_STATUS,
        STATUS_ACK | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
    );
    serial_write_str("[BLK] DRIVER_OK\n");

    // Config do dispositivo: capacidade (setores de 512 B) e blk_size.
    let capacity = inq(io_base + LEG_CFG_CAPACITY);
    let blk_size = inl(io_base + LEG_CFG_BLK_SIZE);
    serial_write_str("[BLK] capacity=");
    serial_write_num(capacity as usize);
    serial_write_str(" setores blk_size=");
    serial_write_num(blk_size as usize);
    serial_write_str("\n");
    if capacity == 0 {
        serial_write_str("[BLK] disco vazio (capacidade 0)\n");
        return -1;
    }
    unsafe {
        CAPACITY = capacity;
        BLK_SIZE = if blk_size == 0 { 512 } else { blk_size };
        READY = true;
    }
    serial_write_str("[BLK] init OK!\n");
    0
}
