// OvsbOS ORRA - Driver USB xHCI (Fase 5 item 17).
//
// O primeiro hardware de verdade do ORRA: um controlador USB 3.0
// xHCI (`-device qemu-xhci` no QEMU 8.2.2). Por que xHCI e nao
// UHCI/OHCI/EHCI: o xHCI cobre USB 1/2/3 num so controlador (o
// QEMU expoe qemu-xhci como PCI classe 0x0C0330), e EHCI/UHCI sao
// legado — o item 19 (hardware real) ja mira HDA/AHCI/e1000, e o
// xHCI e o que existe em qualquer PC moderno.
//
// O driver:
//   - acha o controlador por classe PCI 0x0C0330 (vale p/
//     qemu-xhci 1b36:000d, NEC 1033:0194 e Intel PCH 8086:1e31);
//   - mapeia a BAR0 (MMIO) na segunda janela MMIO (a primeira ja
//     pertence ao virtio-gpu — ver paging::map_mmio_window2);
//   - sobe o controlador: reset, DCBAA, command ring, event ring
//     (1 segmento, 256 TRBs), MaxSlotsEn=4, Run/Stop;
//   - enumera as portas: reset da porta, Enable Slot, Address
//     Device, GET_DESCRIPTOR (device/config), SET_CONFIGURATION;
//   - HID keyboard: Configure Endpoint p/ o interrupt IN + polling
//     por interrupcao, com os reports de 8 bytes em /dev/usbhid.
//   - Sem IRQ (o PIC mascara tudo exceto timer/teclado/mouse):
//     polling puro do event ring — como o virtio-blk, o virtio-net
//     e o AC97. O poll() roda nas threads init/child (junto com o
//     keyboard_poll) e no caminho de read/poll do /dev/usbhid.
//
// Buffers de DMA sao estaticos em .bss (VA == PA, como os pools do
// virtio-net e os chunks do AC97): o dispositivo faz DMA neles e o
// endereco tem que ser estavel. Aneis com Link TRB no fim (TC=1);
// cycle bit comeca em 1 (DCS/RCS=1).
//
// Caminho de teste: /dev/usbhid (char major 180 minor 0, so
// leitura — read() devolve um report HID de 8 bytes) + /bin/usbtest
// (lista os dispositivos por ioctl e espera uma tecla).
//
// **Caminho do Codigo:** `src/drivers/xhci.rs`
// **Depende de:** [pci.rs](pci.rs), [../kernel/paging.rs](../kernel/paging.rs)
//   (segunda janela MMIO), [../kernel/process.rs](../kernel/process.rs)
//   (sched_active/scheduler p/ ceder no wait)
// **E dependencia de:** [../kernel/syscall.rs](../kernel/syscall.rs)
//   (FD_USB em open/read/ioctl/poll) e [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs)
//   (/dev/usbhid no VFS)

use crate::drivers::pci;
use crate::{serial_write_num, serial_write_str};

// --- PCI / identificacao ---

/// Classe PCI do xHCI: base 0x0C (serial bus), sub 0x03 (USB),
/// prog-if 0x30 (xHCI).
const PCI_CLASS_XHCI: (u8, u8, u8) = (0x0C, 0x03, 0x30);

// --- Registradores de capacidade (offsets na BAR0) ---

const CAP_CAPLENGTH: usize = 0x00; // u8
const CAP_HCIVERSION: usize = 0x02; // u16
const CAP_HCSPARAMS1: usize = 0x04; // u32
const CAP_HCSPARAMS2: usize = 0x08; // u32
const CAP_HCCPARAMS1: usize = 0x10; // u32
const CAP_DBOFF: usize = 0x14; // u32
const CAP_RTSOFF: usize = 0x18; // u32

// --- Registradores operacionais (base = BAR0 + CAPLENGTH) ---

const OP_USBCMD: usize = 0x00; // u32
const OP_USBSTS: usize = 0x04; // u32
const OP_PAGESIZE: usize = 0x08; // u32
const OP_DNCTRL: usize = 0x14; // u32
const OP_CRCR: usize = 0x18; // u64
const OP_DCBAAP: usize = 0x30; // u64
const OP_CONFIG: usize = 0x38; // u32
const OP_PORTSC: usize = 0x400; // u32 por porta, stride 0x10

// USBCMD.
const CMD_RS: u32 = 1 << 0; // Run/Stop
const CMD_HCRESET: u32 = 1 << 1; // Host Controller Reset
const CMD_INTE: u32 = 1 << 2; // Interrupter Enable (0: polling)

// USBSTS.
const STS_HCHALTED: u32 = 1 << 0;
const STS_CNR: u32 = 1 << 11; // Controller Not Ready
const STS_HCE: u32 = 1 << 12; // Host Controller Error

// PORTSC (xHCI 5.4.8 / QEMU hcd-xhci.c): os bits de mudanca
// (CSC..CEC) estavam todos +1 e o PR estava no bit do OCA —
// por isso o reset das portas 5/6 nunca acontecia (escrevia no
// bit RO de over-current) e a espera era pelo PLC, nao pelo PRC.
// A porta 3 funcionava por acidente: a SeaBIOS ja a deixara
// habilitada (PED=1), entao o reset era pulado.
const PORT_CCS: u32 = 1 << 0; // Current Connect Status
const PORT_PED: u32 = 1 << 1; // Port Enabled/Disabled
const PORT_OCA: u32 = 1 << 3; // Over-current Active (RO)
const PORT_PR: u32 = 1 << 4; // Port Reset
const PORT_PP: u32 = 1 << 9; // Port Power
const PORT_SPEED_SHIFT: u32 = 10;
const PORT_CSC: u32 = 1 << 17; // Connect Status Change
const PORT_PEC: u32 = 1 << 18;
const PORT_WRC: u32 = 1 << 19;
const PORT_OCC: u32 = 1 << 20;
const PORT_PRC: u32 = 1 << 21; // Port Reset Change
const PORT_PLC: u32 = 1 << 22;
const PORT_CEC: u32 = 1 << 23;
/// Bits RW1C do PORTSC: escrever 1 LIMPA; na escrita de reset
/// eles vao a 0 p/ nao apagar mudancas pendentes.
const PORT_RWC_BITS: u32 = PORT_CSC | PORT_PEC | PORT_WRC | PORT_OCC | PORT_PRC | PORT_PLC | PORT_CEC;

// --- Registradores de runtime (base = BAR0 + RTSOFF, interrupter 0) ---
// Spec xHCI §5.5.2: os primeiros 32 bytes do espaco de runtime sao
// MFINDEX (0x00) + reservado; o conjunto de registradores do
// interrupter 0 comeca em +0x20. O driver antigo usava +0x00/+0x08/
// +0x10/+0x18 e o QEMU ignorava todas as escritas (reg < 0x20) —
// o "IMAN=4" lido era na verdade o MFINDEX (contador de microframe).

const RT_IMAN: usize = 0x20; // u32 (bit 0 = IP, RW1C; bit 1 = IE)
const RT_ERSTSZ: usize = 0x28; // u32
const RT_ERSTBA: usize = 0x30; // u64 (low)
const RT_ERSTBA_HI: usize = 0x34; // u32 (a escrita high dispara o er_reset)
const RT_ERDP: usize = 0x38; // u64 (low; bit 3 = EHB)
const RT_ERDP_HI: usize = 0x3C; // u32

// --- TRBs ---

const TRB_CYCLE: u32 = 1 << 0;
const TRB_TC: u32 = 1 << 1; // Toggle Cycle (Link TRB)
const TRB_CHAIN: u32 = 1 << 4;
const TRB_IOC: u32 = 1 << 5;
const TRB_IDT: u32 = 1 << 6; // Immediate Data (Setup TRB)
const TRB_TYPE_SHIFT: u32 = 10;

/// Tipos de TRB.
const TRB_NORMAL: u32 = 1;
const TRB_SETUP: u32 = 2;
const TRB_DATA: u32 = 3;
const TRB_STATUS: u32 = 4;
const TRB_LINK: u32 = 6;
const TRB_ENABLE_SLOT: u32 = 9;
const TRB_DISABLE_SLOT: u32 = 10;
const TRB_ADDRESS_DEVICE: u32 = 11;
const TRB_CONFIGURE_EP: u32 = 12;
const TRB_EVALUATE_CTX: u32 = 13;

/// Tipos de evento (event ring).
const EVT_TRANSFER: u32 = 32;
const EVT_CMD_COMPLETE: u32 = 33;
const EVT_PORT_STATUS: u32 = 34;

/// Completion codes.
const CC_SUCCESS: u32 = 1;
const CC_SHORT_PACKET: u32 = 13;

// --- Tamanhos dos aneis ---

const MAX_SLOTS: usize = 4; // CONFIG.MaxSlotsEn (qemu-xhci tem 4 portas)
const CMD_RING_TRBS: usize = 64; // 63 uteis + Link
const EVT_RING_TRBS: usize = 256;
const EP_RING_TRBS: usize = 32; // 31 uteis + Link
const MAX_DEVICES: usize = 4;
const HID_QUEUE_LEN: usize = 16; // reports de 8 bytes em voo p/ o read()

// --- MMIO (volatile) ---

fn mmio_r8(base: usize, off: usize) -> u8 {
    unsafe { core::ptr::read_volatile((base + off) as *const u8) }
}
fn mmio_r16(base: usize, off: usize) -> u16 {
    unsafe { core::ptr::read_volatile((base + off) as *const u16) }
}
fn mmio_r32(base: usize, off: usize) -> u32 {
    unsafe { core::ptr::read_volatile((base + off) as *const u32) }
}
fn mmio_r64(base: usize, off: usize) -> u64 {
    unsafe { core::ptr::read_volatile((base + off) as *const u64) }
}
fn mmio_w32(base: usize, off: usize, v: u32) {
    unsafe { core::ptr::write_volatile((base + off) as *mut u32, v) }
}
fn mmio_w64(base: usize, off: usize, v: u64) {
    unsafe { core::ptr::write_volatile((base + off) as *mut u64, v) }
}

fn log_hex(mut v: u64) {
    let mut buf = [0u8; 16];
    let mut i = 16;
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

/// Cede a CPU (yield) se o escalonador ja esta ativo; senao gira.
/// Mesmo padrao do TxGuard do virtio-net (o init roda antes do
/// scheduler, e o wait la nao pode chamar scheduler()).
fn yield_or_spin() {
    if crate::process::sched_active() {
        unsafe {
            crate::process::scheduler();
        }
    } else {
        core::hint::spin_loop();
    }
}

/// Espera `cond()` ficar verdadeira, com teto de `max_spins`
/// iteracoes (cada uma cede a CPU quando o scheduler esta ativo).
/// Devolve true se a condicao foi satisfeita.
///
/// Por que spin e nao `pit::now_ms()`: durante o init (kmain, antes
/// do enter_userland) as interrupcoes estao desligadas (IF=0 — nao
/// ha `sti` no kernel; o IF so liga no iretq p/ o Ring 3), entao o
/// IRQ0 nao dispara, o IRQ_TICKS nao avanca e o now_ms() fica
/// congelado — um deadline por tempo nunca dispara e o wait gira
/// p/ sempre sem log (foi o que travou a primeira enumeracao USB).
/// Os outros drivers usam a mesma saida (contagem de spins, ex.:
/// o reset do codec AC97). O teto e generoso p/ o TCG.
fn wait_for<F: FnMut() -> bool>(mut cond: F, max_spins: u32) -> bool {
    for _ in 0..max_spins {
        if cond() {
            return true;
        }
        yield_or_spin();
    }
    false
}

// --- Estruturas de DMA (estaticas, VA == PA) ---

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Trb {
    param: u64,
    status: u32,
    ctrl: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ErstEntry {
    base: u64,
    size: u32,
    rsvd: u32,
}

/// DCBAA: 256 entradas de 8 B (64 B alinhado), uma por slot.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Dcbaa([u64; 256]);
static mut DCBAA: Dcbaa = Dcbaa([0; 256]);

/// Command ring (64 TRBs, 64 B alinhado).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct CmdRing([Trb; CMD_RING_TRBS]);
static mut CMD_RING: CmdRing = CmdRing([Trb { param: 0, status: 0, ctrl: 0 }; CMD_RING_TRBS]);

/// Event ring (256 TRBs, 64 B alinhado) + tabela de segmentos.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct EvtRing([Trb; EVT_RING_TRBS]);
static mut EVT_RING: EvtRing = EvtRing([Trb { param: 0, status: 0, ctrl: 0 }; EVT_RING_TRBS]);
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Erst([ErstEntry; 1]);
static mut ERST: Erst = Erst([ErstEntry { base: 0, size: 0, rsvd: 0 }; 1]);

/// Input context (32 B de controle + 32 contextos de ate 64 B).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct InputCtx([u8; 2080]);
static mut INPUT_CTX: InputCtx = InputCtx([0; 2080]);

/// Device contexts: um por slot (32 contextos x 64 B = 2048 B).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct DevCtx([u8; 2048]);
static mut DEV_CTX: [DevCtx; MAX_SLOTS] = [DevCtx([0; 2048]); MAX_SLOTS];

/// Aneis de EP0 e de interrupt IN, um por slot.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct EpRing([Trb; EP_RING_TRBS]);
static mut EP0_RING: [EpRing; MAX_SLOTS] = [EpRing([Trb { param: 0, status: 0, ctrl: 0 }; EP_RING_TRBS]); MAX_SLOTS];
static mut INT_RING: [EpRing; MAX_SLOTS] = [EpRing([Trb { param: 0, status: 0, ctrl: 0 }; EP_RING_TRBS]); MAX_SLOTS];

/// Aneis de bulk OUT/IN (mass storage BOT), um por slot.
static mut BULK_OUT_RING: [EpRing; MAX_SLOTS] = [EpRing([Trb { param: 0, status: 0, ctrl: 0 }; EP_RING_TRBS]); MAX_SLOTS];
static mut BULK_IN_RING: [EpRing; MAX_SLOTS] = [EpRing([Trb { param: 0, status: 0, ctrl: 0 }; EP_RING_TRBS]); MAX_SLOTS];

/// Buffer de dados do control transfer (descritores), um por slot.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct CtrlBuf([u8; 256]);
static mut CTRL_BUF: [CtrlBuf; MAX_SLOTS] = [CtrlBuf([0; 256]); MAX_SLOTS];

/// Buffer do interrupt IN (report HID), um por slot.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct IntBuf([u8; 64]);
static mut INT_BUF: [IntBuf; MAX_SLOTS] = [IntBuf([0; 64]); MAX_SLOTS];

/// Buffer do bulk (BOT: CBW/CSW/dados, 4096 B = 8 setores). Unico
/// e compartilhado: todos os BOT passam pelo XhciGuard, entao um
/// so buffer basta (mesmo desenho do STAGE do block.rs).
static mut BULK_BUF: [u8; 4096] = [0; 4096];

/// Buffer do CSW (13 B): separado do BULK_BUF porque o CSW chega
/// DEPOIS do data stage — se fosse lido no BULK_BUF, destruiria
/// os 13 primeiros bytes dos dados lidos (o staging do usbblk
/// read e o proprio BULK_BUF).
static mut CSW_BUF: [u8; 16] = [0; 16];

/// Buffer do CBW (31 B): separado do BULK_BUF porque o CBW e
/// montado ANTES do data stage, e no WRITE o staging do usbblk
/// write JA esta no BULK_BUF; montar o CBW nele destruiria os 31
/// primeiros bytes dos dados (bug achado pelo stor-cmp do usbtest:
/// o pendrive recebia o CBW no lugar dos dados).
static mut CBW_BUF: [u8; 32] = [0; 32];

/// Scratchpad (so se o HC pedir; o qemu-xhci pede 0).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct ScratchArr([u64; 8]);
static mut SCRATCH_ARR: ScratchArr = ScratchArr([0; 8]);
#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct ScratchPage([u8; 4096]);
static mut SCRATCH_PAGES: [ScratchPage; 8] = [ScratchPage([0; 4096]); 8];

// --- Estado do controlador ---

static mut MMIO: usize = 0; // VA da BAR0 (segunda janela MMIO)
static mut OP_BASE: usize = 0;
static mut RT_BASE: usize = 0;
static mut DB_BASE: usize = 0;
static mut CTX_SIZE: usize = 64; // 32 ou 64 B (HCCPARAMS1.CSZ)
static mut MAX_PORTS: usize = 0;
static mut READY: bool = false;

// Command ring: produtor.
static mut CMD_PROD: usize = 0;
static mut CMD_CYCLE: u32 = 1;
// Event ring: consumidor.
static mut EVT_CONS: usize = 0;
static mut EVT_CYCLE: u32 = 1;

// Ultimo Command Completion Event visto (p/ o waiter de comando).
static mut LAST_CCE_PA: u64 = 0;
static mut LAST_CCE_CODE: u32 = 0;
static mut LAST_CCE_SLOT: u32 = 0;
// Ultimo Transfer Event visto (p/ o waiter de control transfer).
static mut LAST_XFER_PA: u64 = 0;
static mut LAST_XFER_CODE: u32 = 0;
static mut LAST_XFER_RESID: u32 = 0;
// Porta com mudanca de status pendente (hotplug).
static mut HOTPLUG_PORT: usize = usize::MAX;

/// Trava global do xHCI (mesma classe de bug do TX do virtio-net
/// e do anel do AC97): o poll() das threads de kernel, o read() do
/// /dev/usbhid e os control transfers da enumeracao concorrem pelo
/// mesmo event ring e pelos mesmos aneis.
static XHCI_BUSY: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

struct XhciGuard;
impl XhciGuard {
    fn acquire() -> XhciGuard {
        loop {
            if XHCI_BUSY
                .compare_exchange(
                    false,
                    true,
                    core::sync::atomic::Ordering::Acquire,
                    core::sync::atomic::Ordering::Relaxed,
                )
                .is_ok()
            {
                return XhciGuard;
            }
            yield_or_spin();
        }
    }
}
impl Drop for XhciGuard {
    fn drop(&mut self) {
        XHCI_BUSY.store(false, core::sync::atomic::Ordering::Release);
    }
}

// --- Dispositivos enumerados ---

#[derive(Clone, Copy, Default)]
struct UsbDev {
    present: bool,
    slot: u32, // slot id do HC (1..=MAX_SLOTS)
    port: u32, // numero da porta (1-based)
    speed: u32, // 1=FS, 2=LS, 3=HS, 4=SS
    vid: u16,
    pid: u16,
    class: u8,
    subclass: u8,
    protocol: u8,
    mps0: u16, // MPS do EP0 (512 p/ SuperSpeed)
    hid: bool, // HID boot protocol (teclado OU mouse) com int IN
    hid_mouse: bool, // o HID e mouse (proto 2); senao teclado (proto 1)
    mass_storage: bool, // BOT (classe 8, sub 6, proto 0x50)
    bulk_out_ep: u8, // endereco do bulk OUT (ex.: 0x01)
    bulk_in_ep: u8, // endereco do bulk IN (ex.: 0x82)
    bulk_out_mps: u16,
    bulk_in_mps: u16,
    int_ep_addr: u8, // 0x81 = EP1 IN
    int_ep_mps: u16,
    int_ep_interval: u8,
    int_armed: bool, // ha um interrupt IN em voo
}

/// Indice = slot id - 1.
static mut DEVICES: [UsbDev; MAX_DEVICES] = [UsbDev {
    present: false,
    slot: 0,
    port: 0,
    speed: 0,
    vid: 0,
    pid: 0,
    class: 0,
    subclass: 0,
    protocol: 0,
    mps0: 0,
    hid: false,
    hid_mouse: false,
    mass_storage: false,
    bulk_out_ep: 0,
    bulk_in_ep: 0,
    bulk_out_mps: 0,
    bulk_in_mps: 0,
    int_ep_addr: 0,
    int_ep_mps: 0,
    int_ep_interval: 0,
    int_armed: false,
}; MAX_DEVICES];

// Estado dos aneis de endpoint por slot (indice = slot - 1).
static mut EP0_PROD: [usize; MAX_SLOTS] = [0; MAX_SLOTS];
static mut EP0_CYCLE: [u32; MAX_SLOTS] = [1; MAX_SLOTS];
static mut INT_PROD: [usize; MAX_SLOTS] = [0; MAX_SLOTS];
static mut INT_CYCLE: [u32; MAX_SLOTS] = [1; MAX_SLOTS];
static mut BULK_OUT_PROD: [usize; MAX_SLOTS] = [0; MAX_SLOTS];
static mut BULK_OUT_CYCLE: [u32; MAX_SLOTS] = [1; MAX_SLOTS];
static mut BULK_IN_PROD: [usize; MAX_SLOTS] = [0; MAX_SLOTS];
static mut BULK_IN_CYCLE: [u32; MAX_SLOTS] = [1; MAX_SLOTS];
/// PA do interrupt IN em voo por slot (0 = nenhum).
static mut INT_TRB_PA: [u64; MAX_SLOTS] = [0; MAX_SLOTS];

/// Pendrive (mass storage BOT): capacidade em setores de 512 B
/// (0 = sem pendrive) e slot do pendrive (0 = nenhum). So o
/// PRIMEIRO pendrive enumerado e usado (o qemu-xhci do harness
/// tem um so).
static mut USBBLK_SECTORS: u64 = 0;
static mut USBBLK_SLOT: u32 = 0;
/// Tag do CBW (incrementa a cada comando BOT).
static mut BOT_TAG: u32 = 1;
/// Re-arme pendente do interrupt IN por slot. O re-arme NAO pode
/// acontecer dentro do handle_transfer_event (que roda dentro do
/// poll_events_locked, iterando o event ring): o doorbell dispara
/// kick_epctx -> xfer_report -> escrita no event ring ENQUANTO o
/// loop o consome, e o HC deixava de buscar o TRB seguinte (so 1
/// report HID chegava). O re-arme e feito no poll(), fora do loop.
static mut INT_REARM: [bool; MAX_SLOTS] = [false; MAX_SLOTS];
/// Contador de chamadas de poll() (diagnostico temporario item 17).
static mut POLL_COUNT: u64 = 0;

// Fila de reports HID (8 B cada) p/ o read() do /dev/usbhid.
static mut HID_QUEUE: [[u8; 8]; HID_QUEUE_LEN] = [[0; 8]; HID_QUEUE_LEN];
static mut HID_HEAD: usize = 0; // proximo a ler
static mut HID_TAIL: usize = 0; // proximo a escrever
static mut HID_DROPPED: u64 = 0; // reports descartados (fila cheia)
/// Ultimo report HID por slot (p/ o diff press/release da injecao
/// no teclado do sistema — ver hid_inject_keyboard).
static mut HID_PREV: [[u8; 8]; MAX_SLOTS] = [[0; 8]; MAX_SLOTS];
/// Ultimo botao do mouse HID por slot (bitmask: 1=esq, 2=dir,
/// 4=meio) — p/ o diff de botoes da injecao no mouse do sistema.
static mut MOUSE_PREV_BTN: [u8; MAX_SLOTS] = [0; MAX_SLOTS];

// --- API publica ---

/// O controlador esta pronto (init OK)?
pub fn ready() -> bool {
    unsafe { READY }
}

/// Numero de dispositivos enumerados.
pub fn device_count() -> usize {
    let _g = XhciGuard::acquire();
    unsafe { DEVICES.iter().filter(|d| d.present).count() }
}

/// Preenche o buffer do usuario com a lista de dispositivos.
/// Layout (tudo u32, little-endian): count, e por dispositivo
/// (13 u32): slot, port, speed, vid, pid, class, subclass,
/// protocol, mps0, hid, int_ep_addr, int_ep_mps, int_ep_interval.
/// Devolve o numero de dispositivos copiados. O chamador valida
/// o ponteiro (user_range_ok) antes — aqui so copia.
pub fn fill_dev_list(dst: *mut u8, max_bytes: usize) -> usize {
    let _g = XhciGuard::acquire();
    let devs: [UsbDev; MAX_DEVICES] = unsafe { DEVICES };
    let mut n = 0usize;
    let mut off = 0usize;
    // count (u32) no inicio.
    if max_bytes < 4 {
        return 0;
    }
    unsafe {
        core::ptr::write_volatile(dst.cast::<u32>(), 0);
    }
    off += 4;
    for d in devs.iter() {
        if !d.present {
            continue;
        }
        if off + 52 > max_bytes {
            break;
        }
        let fields: [u32; 13] = [
            d.slot,
            d.port,
            d.speed,
            d.vid as u32,
            d.pid as u32,
            d.class as u32,
            d.subclass as u32,
            // Protocolo: p/ HID e o protocolo da INTERFACE (1 =
            // teclado, 2 = mouse) — o protocolo do device (campo
            // bDeviceProtocol) e 0 nesses devices; p/ os outros,
            // o protocolo do device.
            if d.hid {
                if d.hid_mouse { 2 } else { 1 }
            } else {
                d.protocol as u32
            },
            d.mps0 as u32,
            d.hid as u32,
            d.int_ep_addr as u32,
            d.int_ep_mps as u32,
            d.int_ep_interval as u32,
        ];
        unsafe {
            let p = dst.add(off).cast::<u32>();
            for (i, f) in fields.iter().enumerate() {
                core::ptr::write_volatile(p.add(i), *f);
            }
        }
        off += 52;
        n += 1;
    }
    unsafe {
        core::ptr::write_volatile(dst.cast::<u32>(), n as u32);
    }
    n
}

/// Ha report HID enfileirado? (Faz um poll do event ring antes.)
pub fn has_report() -> bool {
    let _g = XhciGuard::acquire();
    poll_events_locked();
    // Re-arme adiado do interrupt IN (fora do loop do event ring).
    for si in 0..MAX_SLOTS {
        if unsafe { INT_REARM[si] } {
            unsafe { INT_REARM[si] = false; }
            queue_int_in(si);
        }
    }
    unsafe { HID_HEAD != HID_TAIL }
}

/// Le UM report HID de 8 bytes p/ `dst`. Bloqueia com yield por
/// ate ~2 s (guest time) esperando um report; sem report, -11
/// (EAGAIN). Sem dispositivo, -19 (ENODEV). `max` < 8 -> -22.
pub fn read_report(dst: *mut u8, max: usize) -> isize {
    if !ready() {
        return -19;
    }
    if max < 8 {
        return -22;
    }
    // Espera com yield por ate ~2 s (guest time). A trava e
    // adquirida por iteracao e solta antes de ceder — sem isso o
    // read monopolizaria o event ring e o poll das threads nunca
    // entraria p/ re-armar o interrupt IN.
    let deadline = crate::drivers::pit::now_ms() + 2000;
    loop {
        {
            let _g = XhciGuard::acquire();
            poll_events_locked();
            unsafe {
                if HID_HEAD != HID_TAIL {
                    let r = HID_QUEUE[HID_HEAD % HID_QUEUE_LEN];
                    HID_HEAD += 1;
                    core::ptr::copy_nonoverlapping(r.as_ptr(), dst, 8);
                    return 8;
                }
            }
        }
        if crate::drivers::pit::now_ms() >= deadline {
            return -11; // EAGAIN
        }
        yield_or_spin();
    }
}

/// Poll do event ring + hotplug. Chamado pelas threads de kernel
/// (init/child, junto com keyboard_poll) e pelo caminho de
/// read/poll do /dev/usbhid. Barato sem eventos: uma leitura
/// volatil do cycle bit do proximo TRB.
pub fn poll() {
    if !ready() {
        return;
    }
    let _g = XhciGuard::acquire();
    unsafe {
        POLL_COUNT += 1;
        if POLL_COUNT % 500 == 0 {
            serial_write_str("[USB] poll hb n=");
            serial_write_num(POLL_COUNT as usize);
            serial_write_str("\n");
        }
    }
    poll_events_locked();
    // Re-arme adiado do interrupt IN (fora do loop do event ring).
    for si in 0..MAX_SLOTS {
        if unsafe { INT_REARM[si] } {
            serial_write_str("[USB] poll-rearm si=");
            serial_write_num(si);
            serial_write_str("\n");
            unsafe { INT_REARM[si] = false; }
            queue_int_in(si);
        }
    }
    // Hotplug: porta com mudanca de status pendente.
    let port = unsafe { HOTPLUG_PORT };
    if port != usize::MAX {
        unsafe {
            HOTPLUG_PORT = usize::MAX;
        }
        let psc = portsc(port);
        if psc & PORT_CCS != 0 {
            // Dispositivo conectado: enumera se a porta nao tem
            // dispositivo ainda.
            let has = unsafe { DEVICES.iter().any(|d| d.present && d.port as usize == port) };
            if !has {
                enumerate_port(port);
            }
        } else {
            // Dispositivo removido: marca como ausente (o slot
            // fica alocado — teardown completo de slot e trabalho
            // futuro; documentado nas limitacoes). Limpa os bits
            // de mudanca p/ o proximo attach gerar evento.
            unsafe {
                for d in DEVICES.iter_mut() {
                    if d.present && d.port as usize == port {
                        d.present = false;
                        d.int_armed = false;
                        serial_write_str("[USB] dev removido porta=");
                        serial_write_num(port);
                        serial_write_str("\n");
                    }
                }
            }
            portsc_clear_change(port);
        }
    }
}

// --- Aneis (produtor) ---

/// Escreve um TRB no anel (`base`, `size` TRBs, Link no fim) e
/// devolve a PA do TRB escrito. Atualiza o Link TRB ao dar a
/// volta (cycle bit = ciclo atual, TC=1) e alterna o ciclo.
/// Chamar com o guard segurado.
fn ring_write(
    base: *mut Trb,
    size: usize,
    prod: &mut usize,
    cycle: &mut u32,
    trb: Trb,
) -> u64 {
    let idx = *prod;
    let mut t = trb;
    t.ctrl |= *cycle;
    unsafe {
        core::ptr::write_volatile(base.add(idx), t);
    }
    let pa = base as u64 + (idx as u64) * 16;
    *prod += 1;
    if *prod == size - 1 {
        // Proximo e o Link: marca o ciclo atual nele e da a volta.
        unsafe {
            let link = base.add(size - 1);
            let mut lt = core::ptr::read_volatile(link);
            lt.ctrl = *cycle | TRB_TC | (TRB_LINK << TRB_TYPE_SHIFT);
            core::ptr::write_volatile(link, lt);
        }
        *prod = 0;
        *cycle ^= 1;
    }
    pa
}

/// Inicializa o Link TRB no fim de um anel (param = base do anel,
/// TC=1, cycle 0 — o produtor marca o ciclo ao dar a volta).
fn ring_init_link(base: *mut Trb, size: usize) {
    unsafe {
        let link = base.add(size - 1);
        core::ptr::write_volatile(
            link,
            Trb {
                param: base as u64,
                status: 0,
                ctrl: TRB_TC | (TRB_LINK << TRB_TYPE_SHIFT),
            },
        );
    }
}

/// Dump do estado do HC + aneis (diagnostico de timeout).
fn dump_state() {
    unsafe {
        serial_write_str("[USB] dump usbcmd=0x");
        log_hex(mmio_r32(OP_BASE, OP_USBCMD) as u64);
        serial_write_str(" usbsts=0x");
        log_hex(mmio_r32(OP_BASE, OP_USBSTS) as u64);
        serial_write_str(" crcr=0x");
        log_hex(mmio_r64(OP_BASE, OP_CRCR));
        serial_write_str(" dcbaap=0x");
        log_hex(mmio_r64(OP_BASE, OP_DCBAAP));
        serial_write_str(" erdp=0x");
        log_hex(mmio_r64(RT_BASE, RT_ERDP));
        serial_write_str(" cons=");
        serial_write_num(EVT_CONS);
        serial_write_str(" cyc=");
        serial_write_num(EVT_CYCLE as usize);
        serial_write_str("\n[USB] evt[0..3]:");
        let base = core::ptr::addr_of!(EVT_RING).cast::<Trb>();
        for i in 0..3usize {
            let t = core::ptr::read_volatile(base.add(i));
            serial_write_str(" (");
            log_hex(t.param);
            serial_write_str(",");
            log_hex(t.status as u64);
            serial_write_str(",");
            log_hex(t.ctrl as u64);
            serial_write_str(")");
        }
        serial_write_str("\n");
    }
}

/// Escreve um comando no command ring e devolve a PA do TRB.
fn cmd_post(trb_type: u32, param: u64, slot: u32) -> u64 {
    unsafe {
        let base = core::ptr::addr_of_mut!(CMD_RING).cast::<Trb>();
        let mut prod = CMD_PROD;
        let mut cycle = CMD_CYCLE;
        let pa = ring_write(
            base,
            CMD_RING_TRBS,
            &mut prod,
            &mut cycle,
            Trb {
                param,
                status: 0,
                ctrl: TRB_IOC | (trb_type << TRB_TYPE_SHIFT) | (slot << 24),
            },
        );
        CMD_PROD = prod;
        CMD_CYCLE = cycle;
        pa
    }
}

/// Toca a doorbell do slot (`slot` 0 = command ring; senao o
/// Device Context Index do endpoint: EP0 = 1, EP1 IN = 3).
fn doorbell(slot: usize, target: u32) {
    unsafe {
        mmio_w32(DB_BASE, slot * 4, target & 0xFF);
    }
}

// --- Event ring (consumidor) ---

fn portsc(port: usize) -> u32 {
    unsafe { mmio_r32(OP_BASE, OP_PORTSC + (port - 1) * 0x10) }
}

fn portsc_write(port: usize, v: u32) {
    unsafe { mmio_w32(OP_BASE, OP_PORTSC + (port - 1) * 0x10, v) }
}

/// Limpa os bits de mudanca (RW1C: CSC..CEC) do PORTSC da porta,
/// preservando os demais (PP, PLS, CCS, PED; PR vai a 0 p/ nao
/// iniciar um reset). O SO tem que reconhecer a mudanca: sem isso
/// o CSC fica setado desde o boot e o QEMU nao gera evento de Port
/// Status Change no proximo attach — xhci_port_notify retorna cedo
/// quando o bit ja esta setado (bug 11: hotplug nunca acontecia).
fn portsc_clear_change(port: usize) {
    let psc = portsc(port);
    portsc_write(port, (psc & !(PORT_RWC_BITS | PORT_PR)) | PORT_RWC_BITS);
}

/// Injeta UM usage HID como scancode set 1 (make ou break).
/// Tecla estendida: prefixo 0xE0 antes do codigo (press) ou do
/// codigo | 0x80 (release).
fn inject_hid_usage(usage: u8, pressed: bool) {
    if let Some((code, ext)) = crate::keyboard::hid_usage_to_scancode(usage) {
        // DEBUG temporario (item 17).
        serial_write_str("[USB] hid inj usage=");
        serial_write_num(usage as usize);
        serial_write_str(" sc=");
        serial_write_num(code as usize);
        serial_write_str(" ext=");
        serial_write_num(ext as usize);
        serial_write_str(" pressed=");
        serial_write_num(pressed as usize);
        serial_write_str("\n");
        if ext {
            crate::keyboard::keyboard_inject_scancode(0xE0);
        }
        let sc = if pressed { code } else { code | 0x80 };
        crate::keyboard::keyboard_inject_scancode(sc);
    }
}

/// Report HID de teclado -> teclado do sistema. O report e o
/// estado atual (bitmap de modificadores + ate 6 usages): o diff
/// contra o report anterior gera press (make) e release (break).
/// Sem isso o teclado USB so alimentaria o /dev/usbhid e nao
/// serviria p/ digitar no terminal/X — e o QEMU, com um usb-kbd
/// presente, manda o QMP send-key so p/ o USB (o PS/2 fica mudo).
fn hid_inject_keyboard(si: usize, rep: &[u8; 8]) {
    // DEBUG temporario (item 17): confirma injecao HID->teclado.
    serial_write_str("[USB] hid inj slot=");
    serial_write_num(si);
    serial_write_str(" mod=");
    serial_write_num(rep[0] as usize);
    serial_write_str(" keys=");
    for i in 2..8 {
        serial_write_num(rep[i] as usize);
        serial_write_str(" ");
    }
    serial_write_str("\n");
    unsafe {
        let prev = HID_PREV[si];
        // Modificadores (byte 0, bitmask).
        let pm = prev[0];
        let cm = rep[0];
        for bit in 0..8u8 {
            let mask = 1u8 << bit;
            let was = pm & mask != 0;
            let now = cm & mask != 0;
            if now && !was {
                inject_hid_usage(0xE0 + bit, true);
            } else if was && !now {
                inject_hid_usage(0xE0 + bit, false);
            }
        }
        // Teclas (bytes 2..8) como conjuntos (a ordem muda).
        for i in 2..8 {
            let u = rep[i];
            if u != 0 && !prev[2..8].contains(&u) {
                inject_hid_usage(u, true);
            }
        }
        for i in 2..8 {
            let u = prev[i];
            if u != 0 && !rep[2..8].contains(&u) {
                inject_hid_usage(u, false);
            }
        }
        HID_PREV[si] = *rep;
        serial_write_str("[USB] inj-kbd done si=");
        serial_write_num(si);
        serial_write_str("\n");
    }
}

/// Report HID de mouse (boot protocol, 4 B: botoes, dx, dy, roda)
/// -> mouse do sistema (evdev event1, como o PS/2). A roda e
/// ignorada (o caminho evdev so tem REL_X/REL_Y — ver input.rs).
/// O report traz o estado atual (nao transicoes): os botoes vao
/// por diff contra o report anterior; dx/dy sao deltas com sinal.
fn hid_inject_mouse(si: usize, rep: &[u8; 8]) {
    // DEBUG temporario (item 17).
    serial_write_str("[USB] mouse inj slot=");
    serial_write_num(si);
    serial_write_str(" btn=");
    serial_write_num(rep[0] as usize);
    serial_write_str(" dx=");
    serial_write_num(rep[1] as usize);
    serial_write_str(" dy=");
    serial_write_num(rep[2] as usize);
    serial_write_str("\n");
    let btn = rep[0] & 0x07;
    let dx = rep[1] as i8 as i32;
    let dy = rep[2] as i8 as i32;
    unsafe {
        let prev = MOUSE_PREV_BTN[si];
        if btn != prev || dx != 0 || dy != 0 {
            let old = crate::mouse::MouseButtons {
                left: prev & 1 != 0,
                right: prev & 2 != 0,
                middle: prev & 4 != 0,
            };
            let new = crate::mouse::MouseButtons {
                left: btn & 1 != 0,
                right: btn & 2 != 0,
                middle: btn & 4 != 0,
            };
            crate::input::push_mouse_packet(dx, dy, old, new);
            MOUSE_PREV_BTN[si] = btn;
        }
    }
}

/// Processa um Transfer Event. Interrupt IN do teclado: copia o
/// report p/ a fila HID e re-arma outro. O resto vai p/ o
/// LAST_XFER (o waiter do control transfer).
fn handle_transfer_event(param: u64, code: u32, resid: u32, slot: u32, _ep: u32) {
    // DEBUG temporario (item 17): loga TODO Transfer Event p/ ver
    // se o 2o interrupt IN gera evento (e com qual param).
    serial_write_str("[USB] xfer ev param=0x");
    log_hex(param);
    serial_write_str(" slot=");
    serial_write_num(slot as usize);
    serial_write_str(" code=");
    serial_write_num(code as usize);
    serial_write_str(" resid=");
    serial_write_num(resid as usize);
    serial_write_str("\n");
    unsafe {
        // Interrupt IN em voo neste slot?
        if slot >= 1 && (slot as usize) <= MAX_SLOTS {
            let si = (slot - 1) as usize;
            if INT_TRB_PA[si] != 0 && INT_TRB_PA[si] == param {
                INT_TRB_PA[si] = 0;
                if code == CC_SUCCESS || code == CC_SHORT_PACKET {
                    // Report HID (8 B, ou menos com short packet).
                    // Copia p/ um buffer local primeiro: a injecao
                    // no teclado do sistema NAO pode depender da
                    // fila /dev/usbhid ter espaco (bug 10: a injecao
                    // estava dentro do `if` da fila e parava depois
                    // de 16 reports sem ninguem ler o /dev/usbhid —
                    // o terminal morria no 9o caractere digitado).
                    let n = (8usize).saturating_sub(resid as usize).min(8);
                    let src = core::ptr::addr_of!(INT_BUF).cast::<u8>().add(si * 64);
                    let mut rep: [u8; 8] = [0; 8];
                    core::ptr::copy_nonoverlapping(src, rep.as_mut_ptr(), n);
                    if DEVICES[si].hid_mouse {
                        // Mouse HID: vai direto p/ o mouse do sistema
                        // (evdev event1, como o PS/2) — NAO entra na
                        // fila /dev/usbhid, que e so p/ o teclado
                        // (o usbtest leria um report de mouse como se
                        // fosse tecla).
                        hid_inject_mouse(si, &rep);
                    } else if DEVICES[si].hid {
                        hid_inject_keyboard(si, &rep);
                        if HID_TAIL - HID_HEAD < HID_QUEUE_LEN {
                            let dst = &mut HID_QUEUE[HID_TAIL % HID_QUEUE_LEN];
                            dst.copy_from_slice(&rep);
                            HID_TAIL += 1;
                        } else {
                            HID_DROPPED += 1;
                        }
                    }
                    // Re-arma o proximo interrupt IN — adiado p/ o
                    // poll() (ver INT_REARM): nao tocar o doorbell
                    // aqui dentro do loop do event ring.
                    INT_REARM[si] = true;
                    serial_write_str("[USB] xfer rearm-set si=");
                    serial_write_num(si);
                    serial_write_str("\n");
                } else {
                    // Stall ou erro: nao re-arma (o endpoint
                    // precisaria de Reset Endpoint — fora do escopo;
                    // logado p/ diagnostico).
                    serial_write_str("[USB] int IN erro slot=");
                    serial_write_num(slot as usize);
                    serial_write_str(" code=");
                    serial_write_num(code as usize);
                    serial_write_str("\n");
                    DEVICES[si].int_armed = false;
                }
                return;
            }
        }
        LAST_XFER_PA = param;
        LAST_XFER_CODE = code;
        LAST_XFER_RESID = resid;
    }
}

/// Drena o event ring. Chamar com o guard segurado.
fn poll_events_locked() {
    unsafe {
        let mut handled: u32 = 0;
        loop {
            let trb = core::ptr::read_volatile(
                core::ptr::addr_of!(EVT_RING).cast::<Trb>().add(EVT_CONS),
            );
            if handled > 0 {
                serial_write_str("[USB] evt-next cons=");
                serial_write_num(EVT_CONS);
                serial_write_str(" ctrl=0x");
                log_hex(trb.ctrl as u64);
                serial_write_str(" cyc=");
                serial_write_num(EVT_CYCLE as usize);
                serial_write_str("\n");
            }
            if trb.ctrl & TRB_CYCLE != EVT_CYCLE {
                break; // sem evento
            }
            handled += 1;
            let ty = (trb.ctrl >> TRB_TYPE_SHIFT) & 0x3F;
            match ty {
                EVT_TRANSFER => {
                    let code = (trb.status >> 24) & 0xFF;
                    let resid = trb.status & 0x00FF_FFFF;
                    let slot = (trb.ctrl >> 24) & 0xFF;
                    let ep = (trb.ctrl >> 16) & 0xFF;
                    handle_transfer_event(trb.param, code, resid, slot, ep);
                }
                EVT_CMD_COMPLETE => {
                    LAST_CCE_PA = trb.param;
                    LAST_CCE_CODE = (trb.status >> 24) & 0xFF;
                    LAST_CCE_SLOT = (trb.ctrl >> 24) & 0xFF;
                }
                EVT_PORT_STATUS => {
                    let port = ((trb.param >> 24) & 0xFF) as usize;
                    // DEBUG temporario (item 17, hotplug): o evento
                    // chegou? (QEMU: param = portnr << 24.)
                    serial_write_str("[USB] evt-port-status port=");
                    serial_write_num(port);
                    serial_write_str("\n");
                    HOTPLUG_PORT = port;
                }
                _ => {
                    serial_write_str("[USB] evento desconhecido tipo=");
                    serial_write_num(ty as usize);
                    serial_write_str("\n");
                }
            }
            EVT_CONS += 1;
            if EVT_CONS == EVT_RING_TRBS {
                EVT_CONS = 0;
                EVT_CYCLE ^= 1;
            }
            // Atualiza o ERDP (dequeue pointer + EHB) e limpa o IP.
            // Duas escritas de 32 (mesmo motivo do setup: escrita de
            // 8 bytes so alcanca o caso "low" no QEMU).
            serial_write_str("[USB] evt-erdp-pre cons=");
            serial_write_num(EVT_CONS);
            serial_write_str("\n");
            let deq = core::ptr::addr_of!(EVT_RING) as u64 + (EVT_CONS as u64) * 16;
            mmio_w32(RT_BASE, RT_ERDP, (deq | (1 << 3)) as u32);
            mmio_w32(RT_BASE, RT_ERDP_HI, (deq >> 32) as u32);
            if mmio_r32(RT_BASE, RT_IMAN) & 1 != 0 {
                mmio_w32(RT_BASE, RT_IMAN, 1);
            }
            serial_write_str("[USB] evt-erdp-post cons=");
            serial_write_num(EVT_CONS);
            serial_write_str("\n");
        }
        if handled > 0 {
            serial_write_str("[USB] evt-drained n=");
            serial_write_num(handled as usize);
            serial_write_str(" cons=");
            serial_write_num(EVT_CONS);
            serial_write_str("\n");
        }
    }
}

// --- Comandos (sincronos, com timeout) ---

/// Executa um comando e espera o Command Completion Event.
/// Devolve (completion code, slot id do evento). Timeout 2 s.
fn cmd_exec(trb_type: u32, param: u64, slot: u32) -> (u32, u32) {
    unsafe {
        LAST_CCE_PA = 0;
        LAST_CCE_CODE = 0;
        LAST_CCE_SLOT = 0;
    }
    let pa = cmd_post(trb_type, param, slot);
    doorbell(0, 0);
    // Espera o Command Completion Event (teto de spins — ver
    // wait_for: now_ms() nao anda no init).
    for _ in 0..5_000_000u32 {
        poll_events_locked();
        unsafe {
            if LAST_CCE_PA == pa {
                return (LAST_CCE_CODE, LAST_CCE_SLOT);
            }
        }
        yield_or_spin();
    }
    serial_write_str("[USB] cmd timeout tipo=");
    serial_write_num(trb_type as usize);
    serial_write_str("\n");
    dump_state();
    (0xFF, 0)
}

// --- Contextos ---

/// Escreve um dword no Input Context (offset em bytes).
fn input_ctx_w32(off: usize, v: u32) {
    unsafe {
        let p = core::ptr::addr_of_mut!(INPUT_CTX).cast::<u8>().add(off).cast::<u32>();
        core::ptr::write_volatile(p, v);
    }
}

/// Slot Context no Input Context: route 0, speed, entries, RH port.
fn input_slot_ctx(speed: u32, entries: u32, rh_port: u32) {
    let base = 32usize; // apos o Input Control Context
    input_ctx_w32(base, (speed << 20) | (entries << 27));
    input_ctx_w32(base + 4, rh_port << 16);
    input_ctx_w32(base + 8, 0);
    input_ctx_w32(base + 12, 0);
    if unsafe { CTX_SIZE } == 64 {
        input_ctx_w32(base + 16, 0);
        input_ctx_w32(base + 20, 0);
        input_ctx_w32(base + 24, 0);
        input_ctx_w32(base + 28, 0);
    }
}

/// Endpoint Context no Input Context (indice `idx`: 1 = EP0, 3 = EP1 IN).
/// `deq_pa` = PA do transfer ring | DCS(1).
fn input_ep_ctx(idx: usize, ep_type: u32, mps: u32, interval: u32, deq_pa: u64) {
    let cs = unsafe { CTX_SIZE };
    let base = 32 + idx * cs;
    // dw0: EP State 0 (Disabled no input ctx), Mult 0, MaxPStreams 0,
    // LSA 0, Interval.
    input_ctx_w32(base, interval << 16);
    // dw1: CErr 3, EP Type, Max Burst Size 0, Max Packet Size.
    input_ctx_w32(base + 4, 3 | (ep_type << 3) | (mps << 16));
    // dw2/dw3: TR Dequeue Pointer (64 bits) + DCS.
    unsafe {
        let p = core::ptr::addr_of_mut!(INPUT_CTX).cast::<u8>().add(base + 8).cast::<u64>();
        core::ptr::write_volatile(p, deq_pa | 1);
    }
    // dw4: Average TRB Length = MPS, Max ESIT Payload = MPS.
    input_ctx_w32(base + 16, mps | (mps << 16));
    if cs == 64 {
        input_ctx_w32(base + 20, 0);
        input_ctx_w32(base + 24, 0);
        input_ctx_w32(base + 28, 0);
    }
}

/// Zera o Input Context e programa os Add/Drop flags (bit N =
/// contexto N; 0 = slot, 1 = EP0, 3 = EP1 IN — SEM deslocamento:
/// o QEMU le os flags crus e exige Add == 0x3 no Address Device.
/// O "<< 2" antigo era o bug: escrevia 0xC onde o HC espera 0x3.)
fn input_ctx_begin(add: u32, drop: u32) {
    unsafe {
        core::ptr::write_bytes(core::ptr::addr_of_mut!(INPUT_CTX).cast::<u8>(), 0, 2080);
    }
    input_ctx_w32(0, drop);
    input_ctx_w32(4, add);
}

fn input_ctx_pa() -> u64 {
    core::ptr::addr_of!(INPUT_CTX) as u64
}

fn ep0_ring_pa(si: usize) -> u64 {
    core::ptr::addr_of!(EP0_RING).cast::<u8>() as u64 + (si as u64) * (EP_RING_TRBS as u64 * 16)
}

fn int_ring_pa(si: usize) -> u64 {
    core::ptr::addr_of!(INT_RING).cast::<u8>() as u64 + (si as u64) * (EP_RING_TRBS as u64 * 16)
}

fn ctrl_buf_pa(si: usize) -> u64 {
    core::ptr::addr_of!(CTRL_BUF).cast::<u8>() as u64 + (si as u64) * 256
}

// --- Control transfers ---

/// Control transfer no EP0 do slot. `setup` = pacote de 8 bytes.
/// `data` = buffer (CTRL_BUF do slot) p/ o data stage; `len` =
/// wLength. `dir_in` = true p/ IN (device -> host). Devolve os
/// bytes transferidos ou um codigo de erro negativo.
fn ctrl_transfer(slot: u32, setup: [u8; 8], data_pa: u64, len: usize, dir_in: bool) -> Result<usize, i32> {
    let si = (slot - 1) as usize;
    let has_data = len > 0;
    // TRT do Setup: 0 = sem dados, 2 = OUT, 3 = IN.
    let trt: u32 = if !has_data {
        0
    } else if dir_in {
        3
    } else {
        2
    };
    unsafe {
        LAST_XFER_PA = 0;
        LAST_XFER_CODE = 0;
        LAST_XFER_RESID = 0;
    }
    // Setup TRB (IDT=1: o pacote vai no proprio TRB).
    let setup_pa = unsafe {
        let base = core::ptr::addr_of_mut!(EP0_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        let mut prod = EP0_PROD[si];
        let mut cycle = EP0_CYCLE[si];
        let pa = ring_write(
            base,
            EP_RING_TRBS,
            &mut prod,
            &mut cycle,
            Trb {
                param: u64::from_le_bytes(setup),
                // Setup TRB: o pacote de setup tem sempre 8 bytes
                // (xHCI 6.4.1.2.1); o tamanho do data stage vai no
                // Data TRB, nao aqui — o QEMU rejeita status != 8.
                status: 8,
                ctrl: TRB_IDT | TRB_CHAIN | (trt << 16) | (TRB_SETUP << TRB_TYPE_SHIFT),
            },
        );
        EP0_PROD[si] = prod;
        EP0_CYCLE[si] = cycle;
        pa
    };
    // Data TRB (se houver).
    let mut data_trb_pa: u64 = 0;
    if has_data {
        data_trb_pa = unsafe {
            let base = core::ptr::addr_of_mut!(EP0_RING).cast::<Trb>().add(si * EP_RING_TRBS);
            let mut prod = EP0_PROD[si];
            let mut cycle = EP0_CYCLE[si];
            let pa = ring_write(
                base,
                EP_RING_TRBS,
                &mut prod,
                &mut cycle,
                Trb {
                    param: data_pa,
                    status: len as u32,
                    ctrl: TRB_CHAIN
                        | ((dir_in as u32) << 16)
                        | (TRB_DATA << TRB_TYPE_SHIFT),
                },
            );
            EP0_PROD[si] = prod;
            EP0_CYCLE[si] = cycle;
            pa
        };
    }
    // Status TRB (direcao oposta ao data; sem dados -> IN).
    let status_dir: u32 = if dir_in { 0 } else { 1 };
    let status_pa = unsafe {
        let base = core::ptr::addr_of_mut!(EP0_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        let mut prod = EP0_PROD[si];
        let mut cycle = EP0_CYCLE[si];
        let pa = ring_write(
            base,
            EP_RING_TRBS,
            &mut prod,
            &mut cycle,
            Trb {
                param: 0,
                status: 0,
                ctrl: TRB_IOC | (status_dir << 16) | (TRB_STATUS << TRB_TYPE_SHIFT),
            },
        );
        EP0_PROD[si] = prod;
        EP0_CYCLE[si] = cycle;
        pa
    };
    // Barreira: os TRBs tem que estar visiveis antes da doorbell.
    unsafe {
        core::arch::asm!("", options(nostack, preserves_flags));
    }
    doorbell(slot as usize, 1); // DCI 1 = EP0
    // Espera o evento do Status TRB (ou erro no Setup/Data).
    // Teto de spins — ver wait_for (now_ms() nao anda no init).
    let mut data_resid: u32 = 0;
    for _ in 0..5_000_000u32 {
        poll_events_locked();
        unsafe {
            if LAST_XFER_PA == status_pa {
                if LAST_XFER_CODE == CC_SUCCESS {
                    return Ok(len - data_resid as usize);
                }
                return Err(-(LAST_XFER_CODE as i32));
            }
            if LAST_XFER_PA == data_trb_pa && data_trb_pa != 0 {
                if LAST_XFER_CODE == CC_SHORT_PACKET {
                    data_resid = LAST_XFER_RESID;
                    LAST_XFER_PA = 0; // consome e segue esperando o Status
                } else if LAST_XFER_CODE != CC_SUCCESS {
                    return Err(-(LAST_XFER_CODE as i32));
                }
            }
            if LAST_XFER_PA == setup_pa && LAST_XFER_CODE != CC_SUCCESS {
                return Err(-(LAST_XFER_CODE as i32));
            }
        }
        yield_or_spin();
    }
    serial_write_str("[USB] ctrl timeout slot=");
    serial_write_num(slot as usize);
    serial_write_str("\n");
    // DEBUG temporario (item 17): o HC consumiu os TRBs do EP0?
    // Dump do anel EP0 (6 TRBs) + dequeue pointer do EP0 no
    // device context + CTRL_BUF (descritor) + event ring (6 TRBs).
    unsafe {
        let base = core::ptr::addr_of_mut!(EP0_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        serial_write_str("[USB] dbg ep0ring:");
        for i in 0..6usize {
            let t = core::ptr::read_volatile(base.add(i));
            serial_write_str(" (");
            log_hex(t.param);
            serial_write_str(",");
            log_hex(t.status as u64);
            serial_write_str(",");
            log_hex(t.ctrl as u64);
            serial_write_str(")");
        }
        serial_write_str("\n");
        let dctx = core::ptr::addr_of!(DEV_CTX).cast::<u8>().add(si * 2048);
        let deq = core::ptr::read_volatile(dctx.add(32 + 8).cast::<u64>());
        serial_write_str("[USB] dbg devctx ep0 deq=0x");
        log_hex(deq);
        serial_write_str(" ep0ctx0=0x");
        log_hex(core::ptr::read_volatile(dctx.add(32).cast::<u32>()) as u64);
        serial_write_str(" ep0ctx1=0x");
        log_hex(core::ptr::read_volatile(dctx.add(36).cast::<u32>()) as u64);
        serial_write_str("\n");
        serial_write_str("[USB] dbg ctrlbuf:");
        let cb = core::ptr::addr_of!(CTRL_BUF).cast::<u8>().add(si * 256);
        for i in 0..18usize {
            serial_write_str(" ");
            log_hex(core::ptr::read_volatile(cb.add(i)) as u64);
        }
        serial_write_str("\n");
        serial_write_str("[USB] dbg evt:");
        let eb = core::ptr::addr_of!(EVT_RING).cast::<Trb>();
        for i in 0..6usize {
            let t = core::ptr::read_volatile(eb.add(i));
            serial_write_str(" (");
            log_hex(t.param);
            serial_write_str(",");
            log_hex(t.status as u64);
            serial_write_str(",");
            log_hex(t.ctrl as u64);
            serial_write_str(")");
        }
        serial_write_str("\n");
    }
    dump_state();
    Err(-110) // ETIMEDOUT
}

/// GET_DESCRIPTOR (device/config) via EP0. `dtype`: 1 = device,
/// 2 = config. Le `len` bytes p/ o CTRL_BUF do slot.
fn get_descriptor(slot: u32, dtype: u8, index: u8, len: usize) -> Result<usize, i32> {
    let setup: [u8; 8] = [
        0x80,
        6,
        index,
        dtype,
        0,
        0,
        len as u8,
        (len >> 8) as u8,
    ];
    let si = (slot - 1) as usize;
    ctrl_transfer(slot, setup, ctrl_buf_pa(si), len, true)
}

/// SET_CONFIGURATION (sem data stage).
fn set_configuration(slot: u32, value: u8) -> Result<usize, i32> {
    let setup: [u8; 8] = [0x00, 9, value, 0, 0, 0, 0, 0];
    ctrl_transfer(slot, setup, 0, 0, false)
}

// --- Interrupt IN ---

/// Enfileira um interrupt IN no anel do slot (1 TRB Normal, 8 B).
/// Chamar com o guard segurado.
fn queue_int_in(si: usize) {
    unsafe {
        serial_write_str("[USB] qii si=");
        serial_write_num(si);
        serial_write_str(" present=");
        serial_write_num(DEVICES[si].present as usize);
        serial_write_str(" hid=");
        serial_write_num(DEVICES[si].hid as usize);
        serial_write_str(" slot=");
        serial_write_num(DEVICES[si].slot as usize);
        serial_write_str("\n");
        if !DEVICES[si].present || !DEVICES[si].hid {
            return;
        }
        let base = core::ptr::addr_of_mut!(INT_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        let mut prod = INT_PROD[si];
        let mut cycle = INT_CYCLE[si];
        let buf_pa = core::ptr::addr_of!(INT_BUF).cast::<u8>() as u64 + (si as u64) * 64;
        let pa = ring_write(
            base,
            EP_RING_TRBS,
            &mut prod,
            &mut cycle,
            Trb {
                param: buf_pa,
                status: 8,
                ctrl: TRB_IOC | (TRB_NORMAL << TRB_TYPE_SHIFT),
            },
        );
        INT_PROD[si] = prod;
        INT_CYCLE[si] = cycle;
        INT_TRB_PA[si] = pa;
        DEVICES[si].int_armed = true;
        core::arch::asm!("", options(nostack, preserves_flags));
        doorbell(DEVICES[si].slot as usize, 3); // DCI 3 = EP1 IN
        serial_write_str("[USB] qii db ok si=");
        serial_write_num(si);
        serial_write_str(" pa=0x");
        log_hex(pa);
        serial_write_str("\n");
    }
}

fn bulk_out_ring_pa(si: usize) -> u64 {
    core::ptr::addr_of!(BULK_OUT_RING).cast::<u8>() as u64 + (si as u64) * (EP_RING_TRBS as u64 * 16)
}

fn bulk_in_ring_pa(si: usize) -> u64 {
    core::ptr::addr_of!(BULK_IN_RING).cast::<u8>() as u64 + (si as u64) * (EP_RING_TRBS as u64 * 16)
}

fn bulk_buf_pa() -> u64 {
    core::ptr::addr_of!(BULK_BUF) as u64
}

/// DCI (Device Context Index) do endpoint: EP0 = 1, EP1 OUT = 2,
/// EP1 IN = 3, EP2 OUT = 4, EP2 IN = 5 (o indice do contexto e o
/// proprio DCI). O endereco do endpoint carrega os dois: numero
/// nos bits 3:0, direcao no bit 7.
fn ep_dci(ep_addr: u8) -> usize {
    ((ep_addr & 0x0F) as usize) * 2 + if ep_addr & 0x80 != 0 { 1 } else { 0 }
}

/// Uma transferencia bulk sincrona (1 Normal TRB, IOC) no anel
/// bulk do slot. `ep_addr` define o anel (OUT/IN) e o DCI.
/// Devolve os bytes transferidos (short packet desconta o residuo)
/// ou -errno. Chamar com o guard segurado (o waiter drena o event
/// ring como o ctrl_transfer — e as teclas do interrupt IN que
/// chegam no meio sao injetadas normalmente, sem tocar LAST_XFER).
fn bulk_transfer(slot: u32, ep_addr: u8, buf_pa: u64, len: usize) -> Result<usize, i32> {
    let si = (slot - 1) as usize;
    let is_in = ep_addr & 0x80 != 0;
    let dci = ep_dci(ep_addr);
    let pa = unsafe {
        let (base, prod, cycle) = if is_in {
            (
                core::ptr::addr_of_mut!(BULK_IN_RING).cast::<Trb>().add(si * EP_RING_TRBS),
                &mut BULK_IN_PROD[si],
                &mut BULK_IN_CYCLE[si],
            )
        } else {
            (
                core::ptr::addr_of_mut!(BULK_OUT_RING).cast::<Trb>().add(si * EP_RING_TRBS),
                &mut BULK_OUT_PROD[si],
                &mut BULK_OUT_CYCLE[si],
            )
        };
        let mut p = *prod;
        let mut c = *cycle;
        let pa = ring_write(
            base,
            EP_RING_TRBS,
            &mut p,
            &mut c,
            Trb {
                param: buf_pa,
                status: len as u32,
                ctrl: TRB_IOC | (TRB_NORMAL << TRB_TYPE_SHIFT),
            },
        );
        *prod = p;
        *cycle = c;
        pa
    };
    unsafe {
        core::arch::asm!("", options(nostack, preserves_flags));
    }
    doorbell(slot as usize, dci as u32);
    // Espera o Transfer Event do nosso TRB (LAST_XFER_PA == pa).
    for _ in 0..5_000_000u32 {
        poll_events_locked();
        unsafe {
            if LAST_XFER_PA == pa {
                if LAST_XFER_CODE == CC_SUCCESS {
                    return Ok(len);
                }
                if LAST_XFER_CODE == CC_SHORT_PACKET {
                    return Ok(len - LAST_XFER_RESID as usize);
                }
                return Err(-(LAST_XFER_CODE as i32));
            }
        }
        yield_or_spin();
    }
    serial_write_str("[USB] bulk timeout slot=");
    serial_write_num(slot as usize);
    serial_write_str(" ep=0x");
    log_hex(ep_addr as u64);
    serial_write_str("\n");
    Err(-110) // ETIMEDOUT
}

// --- Mass storage BOT + SCSI ---

/// Um comando BOT (Bulk-Only Transport, USB MSC §5): CBW (31 B)
/// -> data stage (opcional, `data_len` bytes, `dir_in`) -> CSW
/// (13 B). `data` e um buffer DO KERNEL (BULK_BUF ou estagio do
/// chamador). `data_len` <= 4096 (os chamadores fatiam: o setor
/// de 8 em 8, INQUIRY/CAPACITY sao pequenos). Devolve os bytes do
/// data stage ou -errno (EIO se o CSW vier com status != 0,
/// assinatura ou tag errada).
fn bot_transfer(slot: u32, cdb: &[u8], data: *mut u8, data_len: usize, dir_in: bool) -> Result<usize, i32> {
    let si = (slot - 1) as usize;
    let (out_ep, in_ep) = unsafe {
        (
            DEVICES[si].bulk_out_ep,
            DEVICES[si].bulk_in_ep,
        )
    };
    let tag = unsafe {
        let t = BOT_TAG;
        BOT_TAG = BOT_TAG.wrapping_add(1);
        t
    };
    // CBW (31 B) em CBW_BUF (separado: ver o comentario do buffer).
    let cbw_pa = core::ptr::addr_of!(CBW_BUF) as u64;
    unsafe {
        let b = core::ptr::addr_of_mut!(CBW_BUF).cast::<u8>();
        core::ptr::write_bytes(b, 0, 31);
        core::ptr::write_volatile(b.add(0), 0x55);
        core::ptr::write_volatile(b.add(1), 0x53);
        core::ptr::write_volatile(b.add(2), 0x42);
        core::ptr::write_volatile(b.add(3), 0x43); // 'USBC'
        core::ptr::write_volatile(b.add(4), (tag & 0xFF) as u8);
        core::ptr::write_volatile(b.add(5), ((tag >> 8) & 0xFF) as u8);
        core::ptr::write_volatile(b.add(6), ((tag >> 16) & 0xFF) as u8);
        core::ptr::write_volatile(b.add(7), ((tag >> 24) & 0xFF) as u8);
        core::ptr::write_volatile(b.add(8), (data_len & 0xFF) as u8);
        core::ptr::write_volatile(b.add(9), ((data_len >> 8) & 0xFF) as u8);
        core::ptr::write_volatile(b.add(10), ((data_len >> 16) & 0xFF) as u8);
        core::ptr::write_volatile(b.add(11), ((data_len >> 24) & 0xFF) as u8);
        core::ptr::write_volatile(b.add(12), if dir_in { 0x80 } else { 0 });
        core::ptr::write_volatile(b.add(13), 0); // LUN 0
        core::ptr::write_volatile(b.add(14), cdb.len() as u8);
        for (i, byte) in cdb.iter().enumerate() {
            core::ptr::write_volatile(b.add(15 + i), *byte);
        }
    }
    bulk_transfer(slot, out_ep, cbw_pa, 31)?;
    // Data stage (fatiado em 4096 B = BULK_BUF). Se `data` JA e o
    // BULK_BUF (o staging do usbblk_read/write_user), a copia e
    // pulada — o DMA le/escreve direto nele.
    let buf_pa = bulk_buf_pa();
    let mut done = 0usize;
    while done < data_len {
        let chunk = core::cmp::min(data_len - done, 4096);
        if dir_in {
            let n = bulk_transfer(slot, in_ep, buf_pa, chunk)?;
            if data as usize != buf_pa as usize {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        core::ptr::addr_of!(BULK_BUF).cast::<u8>(),
                        data.add(done),
                        n,
                    );
                }
            }
            done += n;
            if n < chunk {
                break; // short packet: o device nao tem mais dados
            }
        } else {
            if (data as usize) + done != buf_pa as usize {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        data.add(done),
                        core::ptr::addr_of_mut!(BULK_BUF).cast::<u8>(),
                        chunk,
                    );
                }
            }
            let n = bulk_transfer(slot, out_ep, buf_pa, chunk)?;
            done += n;
            if n < chunk {
                break;
            }
        }
    }
    // CSW (13 B) em CSW_BUF (separado: ver o comentario do buffer).
    let csw_pa = core::ptr::addr_of!(CSW_BUF) as u64;
    let n = bulk_transfer(slot, in_ep, csw_pa, 13)?;
    if n < 13 {
        return Err(-5); // EIO: CSW curto
    }
    unsafe {
        let b = core::ptr::addr_of!(CSW_BUF).cast::<u8>();
        let sig = core::ptr::read_volatile(b.add(0)) as u32
            | ((core::ptr::read_volatile(b.add(1)) as u32) << 8)
            | ((core::ptr::read_volatile(b.add(2)) as u32) << 16)
            | ((core::ptr::read_volatile(b.add(3)) as u32) << 24);
        let rtag = core::ptr::read_volatile(b.add(4)) as u32
            | ((core::ptr::read_volatile(b.add(5)) as u32) << 8)
            | ((core::ptr::read_volatile(b.add(6)) as u32) << 16)
            | ((core::ptr::read_volatile(b.add(7)) as u32) << 24);
        let status = core::ptr::read_volatile(b.add(12));
        if sig != 0x5342_5355 || rtag != tag {
            // 'USBS' (0x53425355), tag tem que casar.
            return Err(-5);
        }
        if status != 0 {
            return Err(-5); // CSW status != 0 (CHECK CONDITION etc.)
        }
    }
    Ok(done)
}

/// SCSI TEST UNIT READY (sem data stage).
fn scsi_test_unit_ready(slot: u32) -> Result<(), i32> {
    let cdb: [u8; 6] = [0x00, 0, 0, 0, 0, 0];
    bot_transfer(slot, &cdb, core::ptr::null_mut(), 0, true).map(|_| ())
}

/// SCSI INQUIRY (36 B: vendor em [8..16], produto em [16..32]).
fn scsi_inquiry(slot: u32, dst: *mut u8) -> Result<usize, i32> {
    let cdb: [u8; 6] = [0x12, 0, 0, 0, 36, 0];
    bot_transfer(slot, &cdb, dst, 36, true)
}

/// SCSI READ CAPACITY(10): (setores, tamanho do bloco).
fn scsi_read_capacity(slot: u32) -> Result<(u64, u32), i32> {
    let cdb: [u8; 10] = [0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut buf = [0u8; 8];
    bot_transfer(slot, &cdb, buf.as_mut_ptr(), 8, true)?;
    let last_lba = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as u64;
    let blk = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    Ok((last_lba + 1, blk))
}

/// SCSI READ(10): `nsec` setores de 512 B a partir de `lba`.
fn scsi_read10(slot: u32, lba: u64, nsec: u32, dst: *mut u8) -> Result<usize, i32> {
    let cdb: [u8; 10] = [
        0x28,
        0,
        (lba >> 24) as u8,
        (lba >> 16) as u8,
        (lba >> 8) as u8,
        lba as u8,
        0,
        (nsec >> 8) as u8,
        nsec as u8,
        0,
    ];
    bot_transfer(slot, &cdb, dst, nsec as usize * 512, true)
}

/// SCSI WRITE(10): `nsec` setores de 512 B a partir de `lba`.
fn scsi_write10(slot: u32, lba: u64, nsec: u32, src: *const u8) -> Result<usize, i32> {
    let cdb: [u8; 10] = [
        0x2A,
        0,
        (lba >> 24) as u8,
        (lba >> 16) as u8,
        (lba >> 8) as u8,
        lba as u8,
        0,
        (nsec >> 8) as u8,
        nsec as u8,
        0,
    ];
    bot_transfer(slot, &cdb, src as *mut u8, nsec as usize * 512, false)
}

/// Configura os endpoints bulk do pendrive e levanta o /dev/usbblk
/// (TEST UNIT READY + INQUIRY + READ CAPACITY). Chamar com o guard
/// segurado, apos o SET_CONFIGURATION da enumeracao.
fn storage_init(slot: u32) {
    let si = (slot - 1) as usize;
    let dev = unsafe { DEVICES[si] };
    let dci_out = ep_dci(dev.bulk_out_ep);
    let dci_in = ep_dci(dev.bulk_in_ep);
    // Configure Endpoint: Add slot + bulk OUT + bulk IN.
    let add = 1u32 | (1u32 << dci_out) | (1u32 << dci_in);
    input_ctx_begin(add, 0);
    input_slot_ctx(dev.speed, core::cmp::max(dci_out, dci_in) as u32, dev.port);
    input_ep_ctx(dci_out, 2, dev.bulk_out_mps as u32, 0, bulk_out_ring_pa(si));
    input_ep_ctx(dci_in, 6, dev.bulk_in_mps as u32, 0, bulk_in_ring_pa(si));
    let (code, _) = cmd_exec(TRB_CONFIGURE_EP, input_ctx_pa(), slot);
    if code != CC_SUCCESS {
        serial_write_str("[USB] Configure Endpoint (bulk) falhou code=");
        serial_write_num(code as usize);
        serial_write_str("\n");
        return;
    }
    // TEST UNIT READY com retry (o device pode demorar a ficar
    // pronto depois do SET_CONFIGURATION).
    let mut ready = false;
    for _ in 0..20 {
        if scsi_test_unit_ready(slot).is_ok() {
            ready = true;
            break;
        }
        yield_or_spin();
    }
    if !ready {
        serial_write_str("[USB] pendrive nao ficou pronto (TUR)\n");
        return;
    }
    let mut inq = [0u8; 36];
    if scsi_inquiry(slot, inq.as_mut_ptr()).is_ok() {
        serial_write_str("[USB] pendrive: ");
        for i in 8..32usize {
            let c = inq[i];
            if c == 0 {
                break;
            }
            crate::serial_putchar(c);
        }
        serial_write_str("\n");
    }
    match scsi_read_capacity(slot) {
        Ok((sectors, blk)) => {
            if blk != 512 {
                serial_write_str("[USB] pendrive com bloco != 512 (");
                serial_write_num(blk as usize);
                serial_write_str(") — sem suporte\n");
                return;
            }
            unsafe {
                USBBLK_SECTORS = sectors;
                USBBLK_SLOT = slot;
            }
            serial_write_str("[USB] usbblk pronto setores=");
            serial_write_num(sectors as usize);
            serial_write_str(" (");
            serial_write_num((sectors * 512 / 1048576) as usize);
            serial_write_str(" MiB)\n");
        }
        Err(e) => {
            serial_write_str("[USB] READ CAPACITY falhou err=");
            serial_write_num((-e) as usize);
            serial_write_str("\n");
        }
    }
}

// --- API publica: /dev/usbblk ---

/// O pendrive esta pronto (capacidade > 0)?
pub fn usbblk_ready() -> bool {
    unsafe { USBBLK_SECTORS > 0 }
}

/// Capacidade do pendrive em setores de 512 B (0 sem pendrive).
pub fn usbblk_capacity_sectors() -> u64 {
    unsafe { USBBLK_SECTORS }
}

/// Capacidade do pendrive em bytes (0 sem pendrive).
pub fn usbblk_capacity_bytes() -> u64 {
    usbblk_capacity_sectors() * 512
}

/// Le `nsec` setores a partir de `lba` p/ o buffer DO KERNEL
/// `dst` (fatiado em 8 setores = 4096 B). Com o guard segurado.
/// Retorna 0 ou -errno.
fn usbblk_read_sectors_locked(lba: u64, nsec: u32, dst: *mut u8) -> i32 {
    let slot = unsafe { USBBLK_SLOT };
    if slot == 0 {
        return -19; // ENODEV
    }
    let mut done = 0u32;
    while done < nsec {
        let chunk = core::cmp::min(nsec - done, 8);
        match scsi_read10(slot, lba + done as u64, chunk, unsafe { dst.add(done as usize * 512) }) {
            Ok(n) if n == chunk as usize * 512 => {}
            _ => return -5, // EIO
        }
        done += chunk;
    }
    0
}

/// Escreve `nsec` setores a partir de `lba` do buffer DO KERNEL
/// `src` (fatiado em 8 setores). Com o guard segurado.
/// Retorna 0 ou -errno.
fn usbblk_write_sectors_locked(lba: u64, nsec: u32, src: *const u8) -> i32 {
    let slot = unsafe { USBBLK_SLOT };
    if slot == 0 {
        return -19; // ENODEV
    }
    let mut done = 0u32;
    while done < nsec {
        let chunk = core::cmp::min(nsec - done, 8);
        match scsi_write10(slot, lba + done as u64, chunk, unsafe { src.add(done as usize * 512) }) {
            Ok(n) if n == chunk as usize * 512 => {}
            _ => return -5, // EIO
        }
        done += chunk;
    }
    0
}

/// Le `nbytes` do pendrive (offset `byte_off`, buffer de USUARIO)
/// — mesmo contrato do block::read_user: offset e tamanho em
/// multiplos de 512, EOF = 0 alem da capacidade.
pub fn usbblk_read_user(byte_off: u64, user_buf: usize, nbytes: usize) -> Result<usize, i32> {
    if !usbblk_ready() {
        return Err(-19); // ENODEV
    }
    if nbytes == 0 {
        return Ok(0);
    }
    if byte_off % 512 != 0 || nbytes % 512 != 0 {
        return Err(-22); // EINVAL: I/O de bloco e alinhado a setor
    }
    let cap = usbblk_capacity_bytes();
    if byte_off >= cap {
        return Ok(0); // EOF
    }
    let mut n = core::cmp::min(nbytes as u64, cap - byte_off) as usize;
    n &= !511usize;
    if n == 0 {
        return Ok(0);
    }
    let _g = XhciGuard::acquire();
    let mut lba = byte_off / 512;
    let mut done = 0usize;
    while done < n {
        let chunk = core::cmp::min(n - done, 4096);
        let nsec = (chunk / 512) as u32;
        let r = usbblk_read_sectors_locked(
            lba,
            nsec,
            core::ptr::addr_of_mut!(BULK_BUF).cast::<u8>(),
        );
        if r < 0 {
            return Err(r);
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                core::ptr::addr_of!(BULK_BUF).cast::<u8>(),
                (user_buf + done) as *mut u8,
                chunk,
            );
        }
        done += chunk;
        lba += nsec as u64;
    }
    Ok(done)
}

/// Escreve `nbytes` do buffer de USUARIO no pendrive (offset
/// `byte_off`) — mesmo contrato do block::write_user: multiplos
/// de 512, ENOSPC alem da capacidade (sem escrita parcial).
pub fn usbblk_write_user(byte_off: u64, user_buf: usize, nbytes: usize) -> Result<usize, i32> {
    if !usbblk_ready() {
        return Err(-19); // ENODEV
    }
    if nbytes == 0 {
        return Ok(0);
    }
    if byte_off % 512 != 0 || nbytes % 512 != 0 {
        return Err(-22); // EINVAL
    }
    let cap = usbblk_capacity_bytes();
    if byte_off >= cap {
        return Err(-28); // ENOSPC
    }
    if byte_off + nbytes as u64 > cap {
        return Err(-28); // ENOSPC: escrita parcial nao e feita
    }
    let _g = XhciGuard::acquire();
    let mut lba = byte_off / 512;
    let mut done = 0usize;
    while done < nbytes {
        let chunk = core::cmp::min(nbytes - done, 4096);
        let nsec = (chunk / 512) as u32;
        unsafe {
            core::ptr::copy_nonoverlapping(
                (user_buf + done) as *const u8,
                core::ptr::addr_of_mut!(BULK_BUF).cast::<u8>(),
                chunk,
            );
        }
        let r = usbblk_write_sectors_locked(
            lba,
            nsec,
            core::ptr::addr_of!(BULK_BUF).cast::<u8>(),
        );
        if r < 0 {
            return Err(r);
        }
        done += chunk;
        lba += nsec as u64;
    }
    Ok(done)
}

// --- Enumeracao ---

/// Le um byte do CTRL_BUF do slot.
fn ctrl_byte(si: usize, off: usize) -> u8 {
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(CTRL_BUF).cast::<u8>().add(si * 256 + off)) }
}

fn ctrl_u16(si: usize, off: usize) -> u16 {
    ctrl_byte(si, off) as u16 | ((ctrl_byte(si, off + 1) as u16) << 8)
}

/// Enumera o dispositivo na porta `port` (1-based). Retorna o
/// slot id ou 0 em falha. Chamar com o guard segurado.
fn enumerate_port(port: usize) -> u32 {
    serial_write_str("[USB] porta ");
    serial_write_num(port);
    serial_write_str(" conectada\n");
    // Reset da porta (se ja nao estiver habilitada).
    let mut psc = portsc(port);
    if psc & PORT_PED == 0 {
        portsc_write(port, (psc & !PORT_RWC_BITS) | PORT_PR);
        if !wait_for(|| portsc(port) & PORT_PRC != 0, 20_000_000) {
            serial_write_str("[USB] reset da porta timeout psc=0x");
            log_hex(portsc(port) as u64);
            serial_write_str("\n");
            return 0;
        }
        // Limpa o PRC (RW1C: escrever 1).
        portsc_write(port, (portsc(port) & !PORT_RWC_BITS) | PORT_PRC);
        psc = portsc(port);
        if psc & PORT_PED == 0 {
            serial_write_str("[USB] porta nao habilitou apos reset\n");
            return 0;
        }
    }
    let speed = (psc >> PORT_SPEED_SHIFT) & 0xF;
    // Enable Slot.
    let (code, slot) = cmd_exec(TRB_ENABLE_SLOT, 0, 0);
    if code != CC_SUCCESS || slot == 0 || slot as usize > MAX_SLOTS {
        serial_write_str("[USB] Enable Slot falhou code=");
        serial_write_num(code as usize);
        serial_write_str("\n");
        return 0;
    }
    let si = (slot - 1) as usize;
    // DCBAA[slot] = device context.
    unsafe {
        let dcbaa = core::ptr::addr_of_mut!(DCBAA).cast::<u64>();
        core::ptr::write_volatile(
            dcbaa.add(slot as usize),
            core::ptr::addr_of!(DEV_CTX).cast::<u8>() as u64 + (si as u64) * 2048,
        );
        // Zera o device context e os aneis do slot.
        core::ptr::write_bytes(
            core::ptr::addr_of_mut!(DEV_CTX).cast::<u8>().add(si * 2048),
            0,
            2048,
        );
        EP0_PROD[si] = 0;
        EP0_CYCLE[si] = 1;
        INT_PROD[si] = 0;
        INT_CYCLE[si] = 1;
        INT_TRB_PA[si] = 0;
        BULK_OUT_PROD[si] = 0;
        BULK_OUT_CYCLE[si] = 1;
        BULK_IN_PROD[si] = 0;
        BULK_IN_CYCLE[si] = 1;
        HID_PREV[si] = [0; 8];
        MOUSE_PREV_BTN[si] = 0;
        let ep0 = core::ptr::addr_of_mut!(EP0_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        ring_init_link(ep0, EP_RING_TRBS);
        let intr = core::ptr::addr_of_mut!(INT_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        ring_init_link(intr, EP_RING_TRBS);
        let bout = core::ptr::addr_of_mut!(BULK_OUT_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        ring_init_link(bout, EP_RING_TRBS);
        let bin = core::ptr::addr_of_mut!(BULK_IN_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        ring_init_link(bin, EP_RING_TRBS);
    }
    // Address Device (MPS 8 inicial; o descritor corrige depois).
    input_ctx_begin(0b11, 0); // Add: slot (bit 0) + EP0 (bit 1)
    input_slot_ctx(speed, 1, port as u32);
    input_ep_ctx(1, 4, 8, 0, ep0_ring_pa(si));
    let (code, _) = cmd_exec(TRB_ADDRESS_DEVICE, input_ctx_pa(), slot);
    if code != CC_SUCCESS {
        serial_write_str("[USB] Address Device falhou code=");
        serial_write_num(code as usize);
        serial_write_str("\n");
        return 0;
    }
    // Primeiros 8 bytes do device descriptor -> bMaxPacketSize0.
    if get_descriptor(slot, 1, 0, 8).is_err() {
        serial_write_str("[USB] GET_DESCRIPTOR(8) falhou\n");
        return 0;
    }
    let raw_mps0 = ctrl_byte(si, 7);
    // bMaxPacketSize0: p/ SuperSpeed e um expoente (MPS = 2^exp,
    // 9 -> 512); p/ LS/FS/HS e o tamanho em bytes.
    let mps0: u32 = if speed == 4 && raw_mps0 != 0 {
        1u32 << raw_mps0.min(9)
    } else {
        raw_mps0 as u32
    };
    if mps0 != 8 && mps0 != 0 {
        // Evaluate Context com o MPS certo.
        input_ctx_begin(0b11, 0);
        input_slot_ctx(speed, 1, port as u32);
        input_ep_ctx(1, 4, mps0 as u32, 0, ep0_ring_pa(si));
        let (code, _) = cmd_exec(TRB_EVALUATE_CTX, input_ctx_pa(), slot);
        if code != CC_SUCCESS {
            serial_write_str("[USB] Evaluate Context falhou code=");
            serial_write_num(code as usize);
            serial_write_str("\n");
            return 0;
        }
    }
    // Device descriptor completo (18 B).
    if get_descriptor(slot, 1, 0, 18).is_err() {
        serial_write_str("[USB] GET_DESCRIPTOR(18) falhou\n");
        return 0;
    }
    let vid = ctrl_u16(si, 8);
    let pid = ctrl_u16(si, 10);
    let class = ctrl_byte(si, 4);
    let subclass = ctrl_byte(si, 5);
    let protocol = ctrl_byte(si, 6);
    let raw_mps0 = ctrl_byte(si, 7);
    let mps0: u16 = if speed == 4 && raw_mps0 != 0 {
        (1u32 << raw_mps0.min(9)) as u16
    } else {
        raw_mps0 as u16
    };
    // Config descriptor: 9 B p/ pegar wTotalLength, depois tudo.
    if get_descriptor(slot, 2, 0, 9).is_err() {
        serial_write_str("[USB] GET_DESCRIPTOR(cfg 9) falhou\n");
        return 0;
    }
    let total_len = ctrl_u16(si, 2) as usize;
    let cfg_value = ctrl_byte(si, 5);
    if total_len > 9 && total_len <= 256 {
        if get_descriptor(slot, 2, 0, total_len).is_err() {
            serial_write_str("[USB] GET_DESCRIPTOR(cfg full) falhou\n");
            return 0;
        }
    }
    // Varre os descritores atras de HID (teclado/mouse) + interrupt
    // IN e de mass storage BOT + bulk OUT/IN.
    let mut hid = false;
    let mut hid_mouse = false;
    let mut mass_storage = false;
    let mut bulk_out_ep: u8 = 0;
    let mut bulk_in_ep: u8 = 0;
    let mut bulk_out_mps: u16 = 0;
    let mut bulk_in_mps: u16 = 0;
    let mut int_ep_addr: u8 = 0;
    let mut int_ep_mps: u16 = 0;
    let mut int_ep_interval: u8 = 0;
    let mut off = 9usize;
    let mut cur_hid_proto: u8 = 0; // 0 = nao-HID, 1 = teclado, 2 = mouse
    let mut cur_ms = false; // interface atual e mass storage BOT
    while off + 2 < total_len {
        let len = ctrl_byte(si, off) as usize;
        let dtype = ctrl_byte(si, off + 1);
        if len < 2 || off + len > total_len {
            break;
        }
        if dtype == 4 && len >= 9 {
            // Interface: HID boot (classe 3, sub 1, proto 1/2) ou
            // mass storage BOT (classe 8, sub 6, proto 0x50).
            let cls = ctrl_byte(si, off + 5);
            let sub = ctrl_byte(si, off + 6);
            let proto = ctrl_byte(si, off + 7);
            cur_hid_proto = if cls == 3 && sub == 1 && proto == 1 {
                1
            } else if cls == 3 && sub == 1 && proto == 2 {
                2
            } else {
                0
            };
            cur_ms = cls == 8 && sub == 6 && proto == 0x50;
        } else if dtype == 5 && len >= 7 {
            // Endpoint: interrupt IN (HID) ou bulk OUT/IN (BOT).
            let addr = ctrl_byte(si, off + 2);
            let attrs = ctrl_byte(si, off + 3);
            let mps = ctrl_u16(si, off + 4);
            if cur_hid_proto != 0 && addr & 0x80 != 0 && attrs & 0x03 == 3 {
                int_ep_addr = addr;
                int_ep_mps = mps;
                int_ep_interval = ctrl_byte(si, off + 6);
                hid = true;
                hid_mouse = cur_hid_proto == 2;
            } else if cur_ms && attrs & 0x03 == 2 {
                if addr & 0x80 != 0 {
                    bulk_in_ep = addr;
                    bulk_in_mps = mps;
                } else {
                    bulk_out_ep = addr;
                    bulk_out_mps = mps;
                }
                if bulk_out_ep != 0 && bulk_in_ep != 0 {
                    mass_storage = true;
                }
            }
        }
        off += len;
    }
    // SET_CONFIGURATION.
    if set_configuration(slot, cfg_value).is_err() {
        serial_write_str("[USB] SET_CONFIGURATION falhou\n");
        return 0;
    }
    // Registra o dispositivo.
    unsafe {
        DEVICES[si] = UsbDev {
            present: true,
            slot,
            port: port as u32,
            speed,
            vid,
            pid,
            class,
            subclass,
            protocol,
            mps0,
            hid,
            hid_mouse,
            mass_storage,
            bulk_out_ep,
            bulk_in_ep,
            bulk_out_mps,
            bulk_in_mps,
            int_ep_addr,
            int_ep_mps,
            int_ep_interval,
            int_armed: false,
        };
    }
    serial_write_str("[USB] dev slot=");
    serial_write_num(slot as usize);
    serial_write_str(" porta=");
    serial_write_num(port);
    serial_write_str(" vid=0x");
    log_hex(vid as u64);
    serial_write_str(" pid=0x");
    log_hex(pid as u64);
    serial_write_str(" class=");
    serial_write_num(class as usize);
    if hid {
        if hid_mouse {
            serial_write_str(" HID mouse EP");
        } else {
            serial_write_str(" HID teclado EP");
        }
        serial_write_num(int_ep_addr as usize);
        serial_write_str(" mps=");
        serial_write_num(int_ep_mps as usize);
        serial_write_str(" int=");
        serial_write_num(int_ep_interval as usize);
    }
    if mass_storage {
        serial_write_str(" BOT out=0x");
        log_hex(bulk_out_ep as u64);
        serial_write_str(" mps=");
        serial_write_num(bulk_out_mps as usize);
        serial_write_str(" in=0x");
        log_hex(bulk_in_ep as u64);
        serial_write_str(" mps=");
        serial_write_num(bulk_in_mps as usize);
    }
    serial_write_str("\n");
    // Reconhece a mudanca de status da porta (limpa os bits RW1C):
    // sem isso o CSC fica setado desde o boot e o QEMU nao gera
    // evento de Port Status Change no proximo attach (bug 11 —
    // hotplug nunca acontecia). CCS/PED nao sao tocados.
    portsc_clear_change(port);
    // HID (teclado ou mouse): Configure Endpoint + primeiro
    // interrupt IN.
    if hid {
        input_ctx_begin(0b1001, 0); // Add: slot (bit 0) + EP1 IN (bit 3)
        input_slot_ctx(speed, 3, port as u32);
        // Interval p/ FS interrupt: bInterval em ms -> campo
        // xHCI (125 us): usa log2 aproximado (fls); o QEMU so
        // usa isso p/ a taxa de polling — valor exato nao e
        // critico p/ o funcionamento.
        let mut interval: u32 = 1;
        let mut v = int_ep_interval as u32;
        while v > 1 {
            v >>= 1;
            interval += 1;
        }
        input_ep_ctx(3, 7, int_ep_mps as u32, interval, int_ring_pa(si));
        let (code, _) = cmd_exec(TRB_CONFIGURE_EP, input_ctx_pa(), slot);
        if code != CC_SUCCESS {
            serial_write_str("[USB] Configure Endpoint falhou code=");
            serial_write_num(code as usize);
            serial_write_str("\n");
            return slot;
        }
        queue_int_in(si);
        if hid_mouse {
            serial_write_str("[USB] mouse HID armado slot=");
        } else {
            serial_write_str("[USB] teclado HID armado slot=");
        }
        serial_write_num(slot as usize);
        serial_write_str("\n");
    }
    // Mass storage BOT: Configure Endpoint p/ bulk + SCSI
    // (TEST UNIT READY, INQUIRY, READ CAPACITY) — levanta o
    // /dev/usbblk.
    if mass_storage {
        storage_init(slot);
    }
    slot
}

// --- Init ---

/// Handoff BIOS -> OS (extended capability "Legacy Support",
/// id 1): se a BIOS ainda e dona, pede a posse e espera ela
/// soltar. O qemu-xhci nao tem essa capability (so "Supported
/// Protocol") — o passeio existe p/ hardware real.
fn bios_handoff() {
    unsafe {
        let xecp = (mmio_r32(MMIO, CAP_HCCPARAMS1) >> 16) & 0xFFFF;
        if xecp == 0 {
            return;
        }
        let mut off = (xecp * 4) as usize;
        for _ in 0..16 {
            if off + 8 > 0x4000 {
                break;
            }
            let id = mmio_r8(MMIO, off);
            let next = mmio_r8(MMIO, off + 1) as usize;
            if id == 1 {
                // Legacy Support: +4 = semaforos (bit 16 = BIOS
                // Owned, bit 24 = OS Owned).
                let sem = mmio_r32(MMIO, off + 4);
                if sem & (1 << 16) != 0 {
                    serial_write_str("[USB] BIOS dona, pedindo posse\n");
                    mmio_w32(MMIO, off + 4, sem | (1 << 24));
                    if !wait_for(
                        || mmio_r32(MMIO, off + 4) & (1 << 16) == 0,
                        5_000_000,
                    ) {
                        serial_write_str("[USB] BIOS nao soltou o xHCI\n");
                    }
                }
                return;
            }
            if next == 0 {
                break;
            }
            off += next * 4;
        }
    }
}

/// Inicializa o xHCI. Retorna 0 em sucesso, -1 sem dispositivo
/// ou com falha em qualquer passo (o chamador segue sem USB).
pub fn init() -> i32 {
    serial_write_str("[USB] xHCI\n");
    let (bus, dev, func) = match pci::find_by_class(
        PCI_CLASS_XHCI.0,
        PCI_CLASS_XHCI.1,
        PCI_CLASS_XHCI.2,
    ) {
        Some(t) => t,
        None => {
            serial_write_str("[USB] no device\n");
            return -1;
        }
    };
    serial_write_str("[USB] PCI bus=");
    serial_write_num(bus as usize);
    serial_write_str(" dev=");
    serial_write_num(dev as usize);
    serial_write_str(" func=");
    serial_write_num(func as usize);
    serial_write_str(" ven=0x");
    log_hex(pci::read16(bus, dev, func, 0) as u64);
    serial_write_str(" dev=0x");
    log_hex(pci::read16(bus, dev, func, 2) as u64);
    serial_write_str("\n");
    // Habilita Memory + Bus Master no command register.
    let cmd = pci::read32(bus, dev, func, 4) | 0x06;
    pci::write32(bus, dev, func, 4, cmd);
    // BAR0 = MMIO (64-bit). Tem que ser memoria, nao I/O.
    let bar0 = pci::bar_address(bus, dev, func, 0);
    let bar0_low = pci::read32(bus, dev, func, 0x10);
    if bar0_low & 1 != 0 || bar0 == 0 {
        serial_write_str("[USB] BAR0 nao e MMIO\n");
        return -1;
    }
    let mmio = crate::paging::map_mmio_window2(bar0) as usize;
    if mmio == 0 {
        serial_write_str("[USB] MMIO nao mapeado\n");
        return -1;
    }
    unsafe {
        MMIO = mmio;
    }
    serial_write_str("[USB] mmio=0x");
    log_hex(bar0);
    serial_write_str(" va=0x");
    log_hex(mmio as u64);
    serial_write_str("\n");
    // Dump cru dos primeiros 64 B da BAR (diagnostico): 16 dwords.
    serial_write_str("[USB] cap dump:");
    for i in 0..16usize {
        serial_write_str(" ");
        log_hex(unsafe { mmio_r32(MMIO, i * 4) } as u64);
    }
    serial_write_str("\n");
    // Capacidades.
    let caplen = unsafe { mmio_r8(MMIO, CAP_CAPLENGTH) } as usize;
    // A versao e lida do dword 0 (o dump prova que o mmio_r32
    // funciona; o mmio_r16 devolvia 0 aqui no QEMU).
    let hciversion = (unsafe { mmio_r32(MMIO, 0) } >> 16) as u16;
    let hcsparams1 = unsafe { mmio_r32(MMIO, CAP_HCSPARAMS1) };
    let hcsparams2 = unsafe { mmio_r32(MMIO, CAP_HCSPARAMS2) };
    let hccparams1 = unsafe { mmio_r32(MMIO, CAP_HCCPARAMS1) };
    let dboff = unsafe { mmio_r32(MMIO, CAP_DBOFF) } as usize;
    let rtsoff = unsafe { mmio_r32(MMIO, CAP_RTSOFF) } as usize;
    let max_slots = (hcsparams1 & 0xFF) as usize;
    let max_ports = ((hcsparams1 >> 24) & 0xFF) as usize;
    let csz = if hccparams1 & (1 << 2) != 0 { 64 } else { 32 };
    // Max Scratchpad Buffers: bits 25:21 (low) + 31:27 (high).
    let max_scratch = (((hcsparams2 >> 21) & 0x1F) | (((hcsparams2 >> 27) & 0x1F) << 5)) as usize;
    unsafe {
        OP_BASE = MMIO + caplen;
        RT_BASE = MMIO + rtsoff;
        DB_BASE = MMIO + dboff;
        CTX_SIZE = csz;
        MAX_PORTS = max_ports;
    }
    serial_write_str("[USB] xHCI ");
    serial_write_num((hciversion >> 8) as usize);
    serial_write_str(".");
    serial_write_num((hciversion & 0xFF) as usize);
    serial_write_str(" slots=");
    serial_write_num(max_slots);
    serial_write_str(" portas=");
    serial_write_num(max_ports);
    serial_write_str(" ctx=");
    serial_write_num(csz);
    serial_write_str(" scratch=");
    serial_write_num(max_scratch);
    serial_write_str(" caplen=");
    serial_write_num(caplen);
    serial_write_str(" hcs1=0x");
    log_hex(hcsparams1 as u64);
    serial_write_str(" hcc1=0x");
    log_hex(hccparams1 as u64);
    serial_write_str(" dboff=0x");
    log_hex(dboff as u64);
    serial_write_str(" rtsoff=0x");
    log_hex(rtsoff as u64);
    serial_write_str("\n");
    if caplen == 0 || max_ports == 0 || max_ports > 32 {
        serial_write_str("[USB] capacidades invalidas\n");
        return -1;
    }
    bios_handoff();
    // Para o controlador (se estiver rodando) e reseta.
    let mut usbcmd = unsafe { mmio_r32(OP_BASE, OP_USBCMD) };
    if usbcmd & CMD_RS != 0 {
        usbcmd &= !CMD_RS;
        unsafe { mmio_w32(OP_BASE, OP_USBCMD, usbcmd) };
        if !wait_for(
            || unsafe { mmio_r32(OP_BASE, OP_USBSTS) } & STS_HCHALTED != 0,
            5_000_000,
        ) {
            serial_write_str("[USB] stop timeout\n");
            return -1;
        }
    }
    unsafe { mmio_w32(OP_BASE, OP_USBCMD, CMD_HCRESET) };
    if !wait_for(
        || unsafe { mmio_r32(OP_BASE, OP_USBCMD) } & CMD_HCRESET == 0,
        5_000_000,
    ) {
        serial_write_str("[USB] reset timeout\n");
        return -1;
    }
    // Espera o Controller Not Ready limpar.
    if !wait_for(
        || unsafe { mmio_r32(OP_BASE, OP_USBSTS) } & STS_CNR == 0,
        5_000_000,
    ) {
        serial_write_str("[USB] CNR nao limpou\n");
        return -1;
    }
    // PAGESIZE: precisa de pagina de 4 KiB.
    if unsafe { mmio_r32(OP_BASE, OP_PAGESIZE) } & 1 == 0 {
        serial_write_str("[USB] sem pagina de 4 KiB\n");
        return -1;
    }
    // DCBAA (zerado) + scratchpad (se o HC pedir).
    unsafe {
        core::ptr::write_bytes(core::ptr::addr_of_mut!(DCBAA).cast::<u8>(), 0, 2048);
        if max_scratch > 0 {
            let n = max_scratch.min(8);
            let arr = core::ptr::addr_of_mut!(SCRATCH_ARR).cast::<u64>();
            for i in 0..n {
                core::ptr::write_volatile(
                    arr.add(i),
                    core::ptr::addr_of!(SCRATCH_PAGES).cast::<u8>() as u64 + (i as u64) * 4096,
                );
            }
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!(DCBAA).cast::<u64>(),
                core::ptr::addr_of!(SCRATCH_ARR) as u64,
            );
            serial_write_str("[USB] scratchpad n=");
            serial_write_num(n);
            serial_write_str("\n");
        }
        mmio_w64(OP_BASE, OP_DCBAAP, core::ptr::addr_of!(DCBAA) as u64);
    }
    // Command ring: Link TRB no fim, CRCR com RCS=1.
    unsafe {
        core::ptr::write_bytes(core::ptr::addr_of_mut!(CMD_RING).cast::<u8>(), 0, CMD_RING_TRBS * 16);
        let base = core::ptr::addr_of_mut!(CMD_RING).cast::<Trb>();
        ring_init_link(base, CMD_RING_TRBS);
        CMD_PROD = 0;
        CMD_CYCLE = 1;
        mmio_w64(OP_BASE, OP_CRCR, core::ptr::addr_of!(CMD_RING) as u64 | 1);
    }
    // Event ring: 1 segmento de 256 TRBs, ERDP na base.
    unsafe {
        core::ptr::write_bytes(core::ptr::addr_of_mut!(EVT_RING).cast::<u8>(), 0, EVT_RING_TRBS * 16);
        let erst = core::ptr::addr_of_mut!(ERST).cast::<ErstEntry>();
        // Tamanho do segmento na ERST: spec xHCI §6.5, bits 15:0
        // do dword em offset 8 (numero de TRBs, 16..4096). O QEMU
        // le o dword inteiro e mata o HC (HCE) se for < 16 ou
        // > 4096 — o "<< 16" antigo (0x1000000) era o bug: o HCE
        // que ele "explicava" vinha na verdade dos regs de runtime
        // errados (+0x00 em vez de +0x20), nao do tamanho.
        core::ptr::write_volatile(
            erst,
            ErstEntry {
                base: core::ptr::addr_of!(EVT_RING) as u64,
                size: EVT_RING_TRBS as u32,
                rsvd: 0,
            },
        );
        EVT_CONS = 0;
        EVT_CYCLE = 1;
        // Programa o event ring do interrupter 0 (offsets +0x20, ver
        // constantes acima) e desliga interrupcao (polling: IE=0).
        // Registradores de 64 bits em DUAS escritas de 32: o QEMU
        // despacha uma escrita de 8 bytes so para o caso "low" e
        // nunca executa a escrita "high" — e a escrita high do
        // ERSTBA que dispara o xhci_er_reset (le o ERST da RAM e
        // arma er_start/er_size). Sem ela, o primeiro evento apos
        // RS=1 cai em "ERDP out of bounds" e o HC morre (HCE).
        let erst_addr = core::ptr::addr_of!(ERST) as u64;
        let evtr_addr = core::ptr::addr_of!(EVT_RING) as u64;
        mmio_w32(RT_BASE, RT_ERSTSZ, 1);
        mmio_w32(RT_BASE, RT_ERSTBA, erst_addr as u32);
        mmio_w32(RT_BASE, RT_ERSTBA_HI, (erst_addr >> 32) as u32);
        mmio_w32(RT_BASE, RT_ERDP, evtr_addr as u32);
        mmio_w32(RT_BASE, RT_ERDP_HI, (evtr_addr >> 32) as u32);
        mmio_w32(RT_BASE, RT_IMAN, 0); // polling: IE=0
        // Verificacao de setup (readback): mostra quais escritas
        // pegaram antes de ligar o HC (RS=1).
        serial_write_str("[USB] setup crcr=0x");
        log_hex(mmio_r64(OP_BASE, OP_CRCR));
        serial_write_str(" dcbaap=0x");
        log_hex(mmio_r64(OP_BASE, OP_DCBAAP));
        serial_write_str(" erstsz=");
        serial_write_num(mmio_r32(RT_BASE, RT_ERSTSZ) as usize);
        serial_write_str(" erstba=0x");
        log_hex(mmio_r64(RT_BASE, RT_ERSTBA));
        serial_write_str(" erdp=0x");
        log_hex(mmio_r64(RT_BASE, RT_ERDP));
        serial_write_str(" erst0=0x");
        log_hex(core::ptr::read_volatile(erst.cast::<u64>()));
        serial_write_str(" erst1=0x");
        log_hex(core::ptr::read_volatile(erst.cast::<u32>().add(2)) as u64);
        serial_write_str("\n");
    }
    // MaxSlotsEn = 4; roda (RS=1, INTE=0: polling).
    unsafe {
        mmio_w32(OP_BASE, OP_CONFIG, MAX_SLOTS as u32);
        mmio_w32(OP_BASE, OP_USBCMD, CMD_RS);
    }
    if !wait_for(
        || unsafe { mmio_r32(OP_BASE, OP_USBSTS) } & STS_HCHALTED == 0,
        5_000_000,
    ) {
        serial_write_str("[USB] nao saiu do halt\n");
        return -1;
    }
    if unsafe { mmio_r32(OP_BASE, OP_USBSTS) } & STS_HCE != 0 {
        serial_write_str("[USB] host controller error\n");
        return -1;
    }
    // Enumera as portas com dispositivo conectado.
    let mut ndev = 0usize;
    for port in 1..=max_ports {
        if portsc(port) & PORT_CCS != 0 {
            let _g = XhciGuard::acquire();
            if enumerate_port(port) != 0 {
                ndev += 1;
            }
        }
    }
    unsafe {
        READY = true;
    }
    serial_write_str("[USB] xHCI init OK devs=");
    serial_write_num(ndev);
    serial_write_str("\n");
    0
}
