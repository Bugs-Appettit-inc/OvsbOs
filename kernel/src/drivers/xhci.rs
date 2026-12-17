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
// Hotplug (2026-12-17): o desenho (bitmap de portas pendentes,
// rescan periodico do root hub, debounce + retry com backoff,
// teardown com Disable Slot) segue o padrao do xhci/usb do
// FreeBSD (BSD-2-Clause) e a spec xHCI; nenhum codigo foi copiado
// verbatim e nada veio do Linux (GPL-2.0-only, incompativel com o
// GPLv3 do projeto). Creditos em NOTICE.md na raiz.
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
const PORT_PLS_SHIFT: u32 = 5; // Port Link State (bits 8:5)
const PORT_PLS_MASK: u32 = 0xF << PORT_PLS_SHIFT;
const PORT_WPR: u32 = 1 << 31; // Warm Port Reset (portas SS)
const PORT_LWS: u32 = 1 << 16; // Link Write Strobe (PLS so muda com LWS=1)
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
const TRB_RESET_EP: u32 = 14;
const TRB_SET_TR_DEQ: u32 = 16;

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
const MAX_PORTS_CAP: usize = 32; // bitmap de hotplug (u32) cobre ate 32 portas
const HOTPLUG_MAX_TRIES: u8 = 5; // tentativas de enumeracao antes de desistir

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
    // Teto de parede (2026-12-16, PC real): com o relogio por TSC
    // calibrado, now_ms() anda mesmo com IF=0 — 5M de spins no
    // i3 real sao segundos por espera e a enumeracao somava minutos
    // com a tela parada no padrao de teste. 3 s de parede no maximo.
    let deadline = crate::drivers::pit::now_ms() + 3000;
    for i in 0..max_spins {
        if cond() {
            return true;
        }
        if i & 4095 == 0 && crate::drivers::pit::tsc_hz() > 0
            && crate::drivers::pit::now_ms() >= deadline
        {
            return false;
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

/// Buffers proprios da rede USB (Fase 11 parte A): o BULK_BUF e
/// unico e compartilhado com o BOT — a rede nao pode dividi-lo
/// (um bulk IN de rede em voo destruiria os dados do pendrive e
/// vice-versa). RX 16 KiB (cobre o MaxTransferSize 16384 do RNDIS
/// + agregacao de pacotes num mesmo transfer), TX 2 KiB (quadro
/// Ethernet 1514 B + cabecalho RNDIS 44 B, com folga p/ o pad de
/// alinhamento do NCM). Estaticos, VA == PA, como os demais.
/// Um so par de buffers: um unico celular em tethering por vez.
static mut NET_RX_BUF: [u8; 16384] = [0; 16384];
static mut NET_TX_BUF: [u8; 2048] = [0; 2048];

/// Tamanhos dos buffers de rede USB (p/ o driver RNDIS/NCM).
pub(crate) const NET_RX_BUF_LEN: usize = 16384;
pub(crate) const NET_TX_BUF_LEN: usize = 2048;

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
// Hotplug: bitmap de portas com mudanca pendente (bit porta-1).
// Antes era UMA porta (usize): dois attaches/remocoes quase juntos
// sobrescreviam um ao outro e o primeiro nunca enumerava.
static mut HOTPLUG_PENDING: u32 = 0;
/// Tentativas seguidas que falharam por porta (backoff/desistencia).
static mut PORT_TRIES: [u8; MAX_PORTS_CAP] = [0; MAX_PORTS_CAP];
/// Instante (now_ms) em que a porta pendente pode ser tratada
/// (debounce do attach + backoff de retry).
static mut PORT_NEXT_MS: [u64; MAX_PORTS_CAP] = [0; MAX_PORTS_CAP];
/// Porta que esgotou as tentativas: so volta a tentar depois de
/// desconectar (CCS=0 limpa) — sem isso o rescan re-enumeraria um
/// device quebrado p/ sempre, travando a kpoll a cada volta.
static mut PORT_GAVE_UP: [bool; MAX_PORTS_CAP] = [false; MAX_PORTS_CAP];
static mut LAST_SCAN_MS: u64 = 0;
static mut POLL_CALLS: u64 = 0;
static mut UNKNOWN_EVT_LOGGED: u32 = 0;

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
    ms_iface: u8, // numero da interface BOT (p/ o Mass Storage Reset)
    // Rede USB (Fase 11 parte A): tethering do celular. Os
    // endpoints bulk/int sao os MESMOS campos do BOT/HID (um
    // dispositivo nao e as duas coisas ao mesmo tempo).
    usbnet: bool, // rede USB (RNDIS ou CDC-NCM) com dados 0x0A
    usbnet_proto: u8, // 0 = nenhuma, 1 = RNDIS, 2 = CDC-NCM
    comm_iface: u8, // numero da interface de comunicacao
    data_iface: u8, // numero da interface de dados (classe 0x0A)
    bulk_out_ep: u8, // endereco do bulk OUT (ex.: 0x01)
    bulk_in_ep: u8, // endereco do bulk IN (ex.: 0x82)
    bulk_out_mps: u16,
    bulk_in_mps: u16,
    int_ep_addr: u8, // 0x81 = EP1 IN
    int_ep_mps: u16,
    int_ep_interval: u8,
    int_armed: bool, // ha um interrupt IN em voo
    hid_ep_ok: bool, // Configure Endpoint do interrupt IN aceito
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
    ms_iface: 0,
    usbnet: false,
    usbnet_proto: 0,
    comm_iface: 0,
    data_iface: 0,
    bulk_out_ep: 0,
    bulk_in_ep: 0,
    bulk_out_mps: 0,
    bulk_in_mps: 0,
    int_ep_addr: 0,
    int_ep_mps: 0,
    int_ep_interval: 0,
    int_armed: false,
    hid_ep_ok: false,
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

/// Bulk IN assincrono (rede USB, Fase 11 parte A): PA do TRB em
/// voo por slot (0 = nenhum), tamanho pedido, e o resultado
/// guardado quando o Transfer Event chega. Nao reutiliza o
/// LAST_XFER do waiter sincrono: um evento posterior o
/// sobrescreveria e a conclusao do bulk IN se perderia — e o
/// waiter sincrono (BOT/controle) nao pode ver o evento da rede
/// (o handle_transfer_event o consome aqui e retorna antes de
/// tocar no LAST_XFER).
static mut BULK_IN_ASYNC_PA: [u64; MAX_SLOTS] = [0; MAX_SLOTS];
static mut BULK_IN_ASYNC_LEN: [usize; MAX_SLOTS] = [0; MAX_SLOTS];
static mut BULK_IN_ASYNC_DONE: [bool; MAX_SLOTS] = [false; MAX_SLOTS];
static mut BULK_IN_ASYNC_CODE: [u32; MAX_SLOTS] = [0; MAX_SLOTS];
static mut BULK_IN_ASYNC_RESID: [u32; MAX_SLOTS] = [0; MAX_SLOTS];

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
/// Interrupt IN completou com erro (stall etc.): Reset Endpoint +
/// Set TR Dequeue + re-arme, adiado p/ fora do loop do event ring
/// (mesmo motivo do INT_REARM). Antes o erro matava o HID p/ sempre.
static mut INT_RESET_PENDING: [bool; MAX_SLOTS] = [false; MAX_SLOTS];
static mut INT_ERR_TRIES: [u8; MAX_SLOTS] = [0; MAX_SLOTS];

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

/// Ha um teclado USB HID presente? (p/ o devtmpfs do /dev/usbhid,
/// Fase 6 item 29: o no so existe com o teclado conectado.)
pub fn has_hid_keyboard() -> bool {
    let _g = XhciGuard::acquire();
    unsafe {
        DEVICES
            .iter()
            .any(|d| d.present && d.hid && !d.hid_mouse)
    }
}

/// Info minima de um dispositivo USB presente (p/ o /sys, item 29:
/// /sys/devices/.../usb1/1-<porta>/).
#[derive(Clone, Copy)]
pub struct UsbDevInfo {
    pub port: u32,
    pub speed: u32, // 1=FS, 2=LS, 3=HS, 4=SS
    pub vid: u16,
    pub pid: u16,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub hid: bool,
    pub hid_mouse: bool,
    pub mass_storage: bool,
    // Rede USB (Fase 11 parte A) + endpoints (p/ o driver RNDIS/NCM).
    pub usbnet: bool,
    pub usbnet_proto: u8, // 0 = nenhuma, 1 = RNDIS, 2 = CDC-NCM
    pub comm_iface: u8,
    pub data_iface: u8,
    pub bulk_out_ep: u8,
    pub bulk_in_ep: u8,
    pub int_ep_addr: u8,
}

/// Copia os dispositivos presentes p/ `out` (ate out.len()).
/// Devolve quantos foram copiados.
pub fn dev_snapshot(out: &mut [UsbDevInfo]) -> usize {
    let _g = XhciGuard::acquire();
    let mut n = 0usize;
    unsafe {
        for d in DEVICES.iter() {
            if !d.present || n >= out.len() {
                continue;
            }
            out[n] = UsbDevInfo {
                port: d.port,
                speed: d.speed,
                vid: d.vid,
                pid: d.pid,
                class: d.class,
                subclass: d.subclass,
                protocol: d.protocol,
                hid: d.hid,
                hid_mouse: d.hid_mouse,
                mass_storage: d.mass_storage,
                usbnet: d.usbnet,
                usbnet_proto: d.usbnet_proto,
                comm_iface: d.comm_iface,
                data_iface: d.data_iface,
                bulk_out_ep: d.bulk_out_ep,
                bulk_in_ep: d.bulk_in_ep,
                int_ep_addr: d.int_ep_addr,
            };
            n += 1;
        }
    }
    n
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
    service_int_rearm();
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
            service_int_rearm();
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

/// Re-arme/reset adiado do interrupt IN (fora do loop do event
/// ring). Chamar com o guard segurado.
fn service_int_rearm() {
    for si in 0..MAX_SLOTS {
        if unsafe { INT_RESET_PENDING[si] } {
            unsafe {
                INT_RESET_PENDING[si] = false;
                INT_REARM[si] = false;
            }
            reset_int_endpoint(si);
        } else if unsafe { INT_REARM[si] } {
            unsafe { INT_REARM[si] = false; }
            queue_int_in(si);
        }
    }
}

/// Reset Endpoint + Set TR Dequeue do interrupt IN e re-arme.
/// O anel volta ao inicio (prod=0, ciclo=1): so ha 1 TRB em voo
/// por desenho, entao nao ha TRB valido alem do que falhou.
fn reset_int_endpoint(si: usize) {
    let dev = unsafe { DEVICES[si] };
    if !dev.present || !dev.hid || !dev.hid_ep_ok {
        return;
    }
    let (code, _) = cmd_exec_ep(TRB_RESET_EP, 0, dev.slot, 3);
    unsafe {
        INT_PROD[si] = 0;
        INT_CYCLE[si] = 1;
        INT_TRB_PA[si] = 0;
        let intr = core::ptr::addr_of_mut!(INT_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        ring_init_link(intr, EP_RING_TRBS);
    }
    let (code2, _) = cmd_exec_ep(TRB_SET_TR_DEQ, int_ring_pa(si) | 1, dev.slot, 3);
    serial_write_str("[USB] int IN reset slot=");
    serial_write_num(dev.slot as usize);
    serial_write_str(" code=");
    serial_write_num(code as usize);
    serial_write_str("/");
    serial_write_num(code2 as usize);
    serial_write_str("\n");
    queue_int_in(si);
}

/// Marca a porta como pendente de hotplug (debounce de 120 ms no
/// attach: o device precisa estabilizar antes do reset da porta).
/// Chamar com o guard segurado (ou no init, single-thread).
fn mark_hotplug(port: usize) {
    if port == 0 || port > MAX_PORTS_CAP {
        return;
    }
    unsafe {
        let bit = 1u32 << (port - 1);
        if HOTPLUG_PENDING & bit == 0 {
            HOTPLUG_PENDING |= bit;
            PORT_NEXT_MS[port - 1] = crate::drivers::pit::now_ms() + 120;
        }
    }
}

/// Agenda a porta p/ daqui a `delay_ms` (retry com backoff).
fn schedule_port(port: usize, delay_ms: u64) {
    if port == 0 || port > MAX_PORTS_CAP {
        return;
    }
    unsafe {
        HOTPLUG_PENDING |= 1u32 << (port - 1);
        PORT_NEXT_MS[port - 1] = crate::drivers::pit::now_ms() + delay_ms;
    }
}

/// Registra uma falha na porta: backoff exponencial e desistencia
/// apos HOTPLUG_MAX_TRIES (volta so com desconexao/reconexao).
fn port_failed(port: usize) {
    unsafe {
        PORT_TRIES[port - 1] = PORT_TRIES[port - 1].saturating_add(1);
        if PORT_TRIES[port - 1] >= HOTPLUG_MAX_TRIES {
            PORT_GAVE_UP[port - 1] = true;
            serial_write_str("[USB] porta ");
            serial_write_num(port);
            serial_write_str(" desistiu apos retries (reconecte)\n");
        } else {
            let shift = (PORT_TRIES[port - 1] as u32).min(3);
            schedule_port(port, 250u64 << shift);
        }
    }
}

/// Indice em DEVICES do device presente na porta, se houver.
fn dev_on_port(port: usize) -> Option<usize> {
    unsafe {
        DEVICES
            .iter()
            .position(|d| d.present && d.port as usize == port)
    }
}

/// Teardown completo de um device removido: solta teclas/botoes
/// presos, limpa estado de transferencias, tira o pendrive do
/// /dev/usbblk e devolve o slot ao HC (Disable Slot). Sem o
/// Disable Slot, cada replug vazava um slot e apos MAX_SLOTS
/// replugs nenhum device novo enumerava. Guard segurado.
fn teardown_device(si: usize) {
    let dev = unsafe { DEVICES[si] };
    if !dev.present {
        return;
    }
    release_hid_state(si);
    unsafe {
        INT_TRB_PA[si] = 0;
        INT_REARM[si] = false;
        INT_RESET_PENDING[si] = false;
        INT_ERR_TRIES[si] = 0;
        BULK_IN_ASYNC_PA[si] = 0;
        BULK_IN_ASYNC_DONE[si] = false;
        if dev.mass_storage && USBBLK_SLOT == dev.slot {
            USBBLK_SECTORS = 0;
            USBBLK_SLOT = 0;
        }
        DEVICES[si] = UsbDev::default();
    }
    disable_slot(dev.slot);
    serial_write_str("[USB] dev removido porta=");
    serial_write_num(dev.port as usize);
    serial_write_str(" slot=");
    serial_write_num(dev.slot as usize);
    serial_write_str("\n");
}

/// Rescan periodico do root hub: pega o que o evento de Port
/// Status Change perdeu (CSC ja setado, evento sobrescrito,
/// device que apareceu antes do READY, PED caido com CCS=1,
/// pendrive/HID que falhou na enumeracao e precisa de retry).
/// So marca pendencias — quem enumera e o poll(), 1 porta/vez.
fn rescan_ports() {
    let max_ports = unsafe { MAX_PORTS }.min(MAX_PORTS_CAP);
    for port in 1..=max_ports {
        let psc = portsc(port);
        let si = dev_on_port(port);
        if psc & PORT_CCS == 0 {
            unsafe {
                PORT_GAVE_UP[port - 1] = false;
                PORT_TRIES[port - 1] = 0;
            }
            if si.is_some() {
                mark_hotplug(port); // remocao (imediata no poll)
            } else if psc & PORT_RWC_BITS != 0 {
                portsc_clear_change(port);
            }
            continue;
        }
        // Conectado. Sem energia na porta: liga e espera.
        if psc & PORT_PP == 0 {
            portsc_write(port, portsc_neutral(psc) | PORT_PP);
            schedule_port(port, 200);
            continue;
        }
        match si {
            None => {
                if !unsafe { PORT_GAVE_UP[port - 1] } {
                    mark_hotplug(port);
                }
            }
            Some(si) => {
                let dev = unsafe { DEVICES[si] };
                if psc & PORT_PED == 0 {
                    // CCS=1 mas porta desabilitada: device trocado
                    // ou resetado por fora — teardown + re-enumera.
                    // Sem checar GAVE_UP, device que nunca habilita
                    // re-enumerava p/ sempre na kpoll (PC real).
                    if !unsafe { PORT_GAVE_UP[port - 1] } {
                        mark_hotplug(port);
                    }
                } else if dev.mass_storage
                    && unsafe { USBBLK_SLOT } == 0
                    && !unsafe { PORT_GAVE_UP[port - 1] }
                {
                    schedule_port(port, 0); // retry do storage_init
                } else if dev.hid && !dev.hid_ep_ok && !unsafe { PORT_GAVE_UP[port - 1] } {
                    schedule_port(port, 0); // retry do Configure EP
                } else {
                    // HID vivo mas sem TRB em voo e sem re-arme
                    // pendente (erro antigo, re-arme perdido):
                    // re-arma direto, e barato.
                    if dev.hid
                        && dev.hid_ep_ok
                        && !dev.int_armed
                        && unsafe { INT_TRB_PA[si] } == 0
                        && !unsafe { INT_REARM[si] }
                        && !unsafe { INT_RESET_PENDING[si] }
                        && unsafe { INT_ERR_TRIES[si] } < 5
                    {
                        queue_int_in(si);
                    }
                    if psc & PORT_RWC_BITS != 0 {
                        portsc_clear_change(port);
                    }
                }
            }
        }
    }
}

/// Trata UMA porta pendente (guard segurado). Enumeracao e
/// sincrona mas com timeouts de parede em cada espera (cmd/ctrl),
/// e o poll() so chama isto p/ 1 porta por vez: a kpoll volta a
/// drenar PS/2/display entre uma porta e outra.
fn handle_port_change(port: usize) {
    let psc = portsc(port);
    if psc & PORT_CCS == 0 {
        if let Some(si) = dev_on_port(port) {
            teardown_device(si);
        }
        unsafe {
            PORT_TRIES[port - 1] = 0;
            PORT_GAVE_UP[port - 1] = false;
        }
        portsc_clear_change(port);
        return;
    }
    if psc & PORT_PP == 0 {
        portsc_write(port, portsc_neutral(psc) | PORT_PP);
        schedule_port(port, 200);
        return;
    }
    if let Some(si) = dev_on_port(port) {
        if psc & PORT_PED == 0 {
            teardown_device(si);
            schedule_port(port, 120);
            return;
        }
        // Device presente: so retries do que faltou na enumeracao.
        let dev = unsafe { DEVICES[si] };
        if dev.mass_storage && unsafe { USBBLK_SLOT } == 0 {
            if storage_init(dev.slot) {
                unsafe { PORT_TRIES[port - 1] = 0; }
            } else {
                port_failed(port);
            }
        } else if dev.hid && !dev.hid_ep_ok {
            if configure_hid_ep(si) {
                queue_int_in(si);
                unsafe { PORT_TRIES[port - 1] = 0; }
            } else {
                port_failed(port);
            }
        }
        portsc_clear_change(port);
        return;
    }
    if unsafe { PORT_GAVE_UP[port - 1] } {
        return;
    }
    let slot = enumerate_port(port);
    if slot == 0 {
        port_failed(port);
        return;
    }
    unsafe { PORT_TRIES[port - 1] = 0; }
    // Enumerou, mas storage/HID podem ter ficado p/ retry.
    if let Some(si) = dev_on_port(port) {
        let dev = unsafe { DEVICES[si] };
        if (dev.mass_storage && unsafe { USBBLK_SLOT } == 0)
            || (dev.hid && !dev.hid_ep_ok)
        {
            schedule_port(port, 1000);
        }
    }
}

/// Poll do event ring + hotplug. Chamado pela kpoll (junto com
/// keyboard_poll) e pelo caminho de read/poll do /dev/usbhid.
/// Barato sem eventos; o rescan do root hub roda a cada ~500 ms
/// (ou a cada 512 chamadas, se o relogio estiver congelado).
pub fn poll() {
    if !ready() {
        return;
    }
    let _g = XhciGuard::acquire();
    unsafe { POLL_CALLS = POLL_CALLS.wrapping_add(1); }
    poll_events_locked();
    service_int_rearm();
    let now = crate::drivers::pit::now_ms();
    // PC real: o OU fazia rescan MMIO a cada 512 chamadas mesmo
    // com relogio vivo (milhares/s). Contador so sem TSC.
    let scan_due = now.wrapping_sub(unsafe { LAST_SCAN_MS }) >= 500
        || (crate::drivers::pit::tsc_hz() == 0
            && unsafe { POLL_CALLS } % 512 == 0);
    if scan_due {
        unsafe { LAST_SCAN_MS = now; }
        // HCE = erro fatal do HC (spec): para de tentar em vez de
        // enumerar contra um controlador morto a cada rescan.
        if unsafe { mmio_r32(OP_BASE, OP_USBSTS) } & STS_HCE != 0 {
            serial_write_str("[USB] host controller error (HCE) — xHCI desligado\n");
            unsafe { READY = false; }
            return;
        }
        rescan_ports();
        // O rescan pode ter enfileirado re-arme de HID.
        service_int_rearm();
    }
    // Uma porta pendente por chamada; remocoes primeiro e sem
    // esperar o debounce (tecla/botao preso solta ja).
    let max_ports = unsafe { MAX_PORTS }.min(MAX_PORTS_CAP);
    for pass in 0..2 {
        for port in 1..=max_ports {
            if unsafe { HOTPLUG_PENDING } & (1u32 << (port - 1)) == 0 {
                continue;
            }
            let removal = portsc(port) & PORT_CCS == 0;
            if (pass == 0) != removal {
                continue;
            }
            if !removal
                && crate::drivers::pit::tsc_hz() > 0
                && now < unsafe { PORT_NEXT_MS[port - 1] }
            {
                continue; // debounce/backoff ainda nao venceu
            }
            unsafe { HOTPLUG_PENDING &= !(1u32 << (port - 1)); }
            handle_port_change(port);
            return;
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
        serial_write_str("[USB] dump mmio=0x");
        log_hex(MMIO as u64);
        serial_write_str(" op=0x");
        log_hex(OP_BASE as u64);
        serial_write_str(" rt=0x");
        log_hex(RT_BASE as u64);
        serial_write_str(" db=0x");
        log_hex(DB_BASE as u64);
        serial_write_str(" cr3=0x");
        log_hex(crate::addrspace::read_cr3() as u64);
        serial_write_str(" v2p(mmio)=");
        match crate::addrspace::virt_to_phys(MMIO) {
            Some(pa) => {
                serial_write_str("0x");
                log_hex(pa as u64);
            }
            None => serial_write_str("None"),
        }
        serial_write_str("\n[USB] dump usbcmd=0x");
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
        serial_write_str("\n[USB] evt_next@cons=");
        serial_write_num(EVT_CONS);
        serial_write_str(":");
        let nt = core::ptr::read_volatile(base.add(EVT_CONS));
        serial_write_str(" (");
        log_hex(nt.param);
        serial_write_str(",");
        log_hex(nt.status as u64);
        serial_write_str(",");
        log_hex(nt.ctrl as u64);
        serial_write_str(")\n");
        // CBW TRB do anel bulk OUT do slot 1 (idx 3 = 4a transferencia)
        let ob = core::ptr::addr_of!(BULK_OUT_RING).cast::<Trb>();
        let cb = core::ptr::read_volatile(ob.add(3));
        serial_write_str("[USB] out_trb[3]: (");
        log_hex(cb.param);
        serial_write_str(",");
        log_hex(cb.status as u64);
        serial_write_str(",");
        log_hex(cb.ctrl as u64);
        serial_write_str(")\n");
    }
}

/// Escreve um comando no command ring e devolve a PA do TRB.
fn cmd_post(trb_type: u32, param: u64, slot: u32) -> u64 {
    cmd_post_ep(trb_type, param, slot, 0)
}

/// Como cmd_post, com o campo Endpoint ID (bits 20:16) p/ os
/// comandos de endpoint (Reset Endpoint, Set TR Dequeue).
fn cmd_post_ep(trb_type: u32, param: u64, slot: u32, ep: u32) -> u64 {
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
                ctrl: TRB_IOC | (trb_type << TRB_TYPE_SHIFT) | (slot << 24) | (ep << 16),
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
/// Valor "neutro" p/ escrever no PORTSC: preserva PP/PLS e zera
/// tudo que tem efeito colateral na escrita — os bits RW1C de
/// mudanca, PR/WPR (iniciariam reset) e PED. PED e RW1C na spec
/// (escrever 1 DESABILITA a porta): o codigo antigo escrevia o
/// PORTSC de volta com PED=1 ao limpar o CSC, o que no QEMU passa
/// mas em hardware real (Intel) derrubaria a porta recem-enumerada.
/// Padrao do xhci do FreeBSD (BSD-2-Clause, ver NOTICE.md).
fn portsc_neutral(psc: u32) -> u32 {
    psc & !(PORT_RWC_BITS | PORT_PED | PORT_PR | PORT_WPR | PORT_LWS)
}

fn portsc_clear_change(port: usize) {
    let psc = portsc(port);
    portsc_write(port, portsc_neutral(psc) | PORT_RWC_BITS);
}

/// Devolve o slot ao HC (Disable Slot) e limpa o DCBAA. Vale p/
/// slot fora dos nossos arrays tambem (Enable Slot devolveu um
/// slot > MAX_SLOTS: sem desabilitar ele vaza no HC).
fn disable_slot(slot: u32) {
    if slot == 0 {
        return;
    }
    let _ = cmd_exec(TRB_DISABLE_SLOT, 0, slot);
    if (slot as usize) <= MAX_SLOTS {
        unsafe {
            let dcbaa = core::ptr::addr_of_mut!(DCBAA).cast::<u64>();
            core::ptr::write_volatile(dcbaa.add(slot as usize), 0);
        }
    }
}

/// Falha de enumeracao depois do Enable Slot: devolve o slot e
/// retorna 0 (o chamador agenda retry com backoff).
fn fail_slot(slot: u32) -> u32 {
    disable_slot(slot);
    0
}

/// Solta teclas/botoes que o HID removido deixou pressionados
/// (sem isso o X fica com a tecla presa p/ sempre).
fn release_hid_state(si: usize) {
    unsafe {
        let prev = HID_PREV[si];
        for bit in 0..8u8 {
            if prev[0] & (1u8 << bit) != 0 {
                inject_hid_usage(0xE0 + bit, false);
            }
        }
        for i in 2..8 {
            if prev[i] != 0 {
                inject_hid_usage(prev[i], false);
            }
        }
        HID_PREV[si] = [0; 8];
        let btn = MOUSE_PREV_BTN[si];
        if btn != 0 {
            let old = crate::mouse::MouseButtons {
                left: btn & 1 != 0,
                right: btn & 2 != 0,
                middle: btn & 4 != 0,
            };
            crate::input::push_mouse_packet(0, 0, old, crate::mouse::MouseButtons::default());
            MOUSE_PREV_BTN[si] = 0;
        }
    }
}

/// Injeta UM usage HID como scancode set 1 (make ou break).
/// Tecla estendida: prefixo 0xE0 antes do codigo (press) ou do
/// codigo | 0x80 (release).
fn inject_hid_usage(usage: u8, pressed: bool) {
    if let Some((code, ext)) = crate::keyboard::hid_usage_to_scancode(usage) {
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
    }
}

/// Report HID de mouse (boot protocol, 4 B: botoes, dx, dy, roda)
/// -> mouse do sistema (evdev event1, como o PS/2). A roda e
/// ignorada (o caminho evdev so tem REL_X/REL_Y — ver input.rs).
/// O report traz o estado atual (nao transicoes): os botoes vao
/// por diff contra o report anterior; dx/dy sao deltas com sinal.
fn hid_inject_mouse(si: usize, rep: &[u8; 8]) {
    let btn = rep[0] & 0x07;
    let dx = rep[1] as i8 as i32;
    let dy = rep[2] as i8 as i32;
    // Uma so linha no serial, na primeira injecao com movimento
    // ou botao (prova que o caminho mouse HID -> evdev esta vivo;
    // logar todo report inundaria o serial a cada movimento).
    if dx != 0 || dy != 0 || btn != 0 {
        static mut MOUSE_INJ_LOGGED: bool = false;
        unsafe {
            if !MOUSE_INJ_LOGGED {
                MOUSE_INJ_LOGGED = true;
                serial_write_str("[USB] mouse inj dx=");
                serial_write_num(rep[1] as usize);
                serial_write_str(" dy=");
                serial_write_num(rep[2] as usize);
                serial_write_str(" btn=");
                serial_write_num(btn as usize);
                serial_write_str("\n");
            }
        }
    }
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
    unsafe {
        // Interrupt IN em voo neste slot?
        if slot >= 1 && (slot as usize) <= MAX_SLOTS {
            let si = (slot - 1) as usize;
            if INT_TRB_PA[si] != 0 && INT_TRB_PA[si] == param {
                INT_TRB_PA[si] = 0;
                if code == CC_SUCCESS || code == CC_SHORT_PACKET {
                    INT_ERR_TRIES[si] = 0;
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
                } else {
                    // Stall/erro: agenda Reset Endpoint + Set TR
                    // Dequeue + re-arme (service_int_rearm, fora do
                    // loop do event ring). Teto de tentativas p/
                    // um device quebrado nao virar loop de resets;
                    // replug/teardown zera o contador.
                    DEVICES[si].int_armed = false;
                    if DEVICES[si].present && INT_ERR_TRIES[si] < 5 {
                        INT_ERR_TRIES[si] += 1;
                        INT_RESET_PENDING[si] = true;
                    } else {
                        serial_write_str("[USB] int IN erro slot=");
                        serial_write_num(slot as usize);
                        serial_write_str(" code=");
                        serial_write_num(code as usize);
                        serial_write_str(" (sem mais reset)\n");
                    }
                }
                return;
            }
        }
        // Bulk IN assincrono em voo neste slot (rede USB)?
        if slot >= 1 && (slot as usize) <= MAX_SLOTS {
            let si = (slot - 1) as usize;
            if BULK_IN_ASYNC_PA[si] != 0 && BULK_IN_ASYNC_PA[si] == param {
                BULK_IN_ASYNC_PA[si] = 0;
                BULK_IN_ASYNC_CODE[si] = code;
                BULK_IN_ASYNC_RESID[si] = resid;
                BULK_IN_ASYNC_DONE[si] = true;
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
        loop {
            let trb = core::ptr::read_volatile(
                core::ptr::addr_of!(EVT_RING).cast::<Trb>().add(EVT_CONS),
            );
            if trb.ctrl & TRB_CYCLE != EVT_CYCLE {
                break; // sem evento
            }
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
                    if port >= 1 && port <= MAX_PORTS_CAP {
                        mark_hotplug(port);
                    }
                }
                _ => {
                    // Log com teto: evento estranho em flood nao
                    // pode inundar o serial nem prender o poll.
                    if UNKNOWN_EVT_LOGGED < 8 {
                        UNKNOWN_EVT_LOGGED += 1;
                        serial_write_str("[USB] evento desconhecido tipo=");
                        serial_write_num(ty as usize);
                        serial_write_str("\n");
                    }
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
            let deq = core::ptr::addr_of!(EVT_RING) as u64 + (EVT_CONS as u64) * 16;
            mmio_w32(RT_BASE, RT_ERDP, (deq | (1 << 3)) as u32);
            mmio_w32(RT_BASE, RT_ERDP_HI, (deq >> 32) as u32);
            if mmio_r32(RT_BASE, RT_IMAN) & 1 != 0 {
                mmio_w32(RT_BASE, RT_IMAN, 1);
            }
        }
    }
}

// --- Comandos (sincronos, com timeout) ---

/// Executa um comando e espera o Command Completion Event.
/// Devolve (completion code, slot id do evento). Timeout 2 s.
fn cmd_exec(trb_type: u32, param: u64, slot: u32) -> (u32, u32) {
    cmd_exec_ep(trb_type, param, slot, 0)
}

fn cmd_exec_ep(trb_type: u32, param: u64, slot: u32, ep: u32) -> (u32, u32) {
    unsafe {
        LAST_CCE_PA = 0;
        LAST_CCE_CODE = 0;
        LAST_CCE_SLOT = 0;
    }
    let pa = cmd_post_ep(trb_type, param, slot, ep);
    doorbell(0, 0);
    // Espera o Command Completion Event (teto de spins — ver
    // wait_for: now_ms() nao anda no init). Cede a CPU so a cada
    // 1024 polls: o waiter mesmo drena o event ring, e o kpoll nao
    // faz trabalho xHCI enquanto o guard esta segurado — ceder a
    // cada poll e puro overhead e sob TCG 5M de scheduler() viravam
    // ~5 min de timeout. O teto e 50M de polls (~30 s de parede):
    // curto demais (5M, ~3 s) disparava espurio sob carga no host
    // (o main loop do QEMU atrasa e o BOT envenena — ver
    // bulk_transfer), e longo demais trava o boot se o stick
    // estiver morto de verdade (o init tenta 10x).
    let cmd_deadline = crate::drivers::pit::now_ms() + 2000;
    for i in 0..50_000_000u32 {
        if i & 4095 == 0 && crate::drivers::pit::tsc_hz() > 0
            && crate::drivers::pit::now_ms() >= cmd_deadline
        {
            break;
        }
        poll_events_locked();
        unsafe {
            if LAST_CCE_PA == pa {
                return (LAST_CCE_CODE, LAST_CCE_SLOT);
            }
        }
        if i & 1023 == 0 {
            yield_or_spin();
        }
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
    // Teto de parede de 2 s quando o TSC esta calibrado (device
    // removido no meio da enumeracao nao prende a kpoll por 5M de
    // yields); sem TSC, o teto de spins continua valendo.
    let ctrl_deadline = crate::drivers::pit::now_ms() + 2000;
    for i in 0..5_000_000u32 {
        if i & 4095 == 0
            && crate::drivers::pit::tsc_hz() > 0
            && crate::drivers::pit::now_ms() >= ctrl_deadline
        {
            break;
        }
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
        if i & 1023 == 0 {
            yield_or_spin();
        }
    }
    serial_write_str("[USB] ctrl timeout slot=");
    serial_write_num(slot as usize);
    serial_write_str("\n");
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
        if !DEVICES[si].present || !DEVICES[si].hid || !DEVICES[si].hid_ep_ok {
            return;
        }
        if INT_TRB_PA[si] != 0 {
            return; // ja ha um interrupt IN em voo (re-arme duplicado)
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

/// PA / ponteiro dos buffers proprios da rede USB (Fase 11 parte
/// A) — p/ o driver RNDIS/NCM passar como `buf_pa` do transporte.
/// VA == PA (estaticos em .bss).
pub(crate) fn net_rx_buf_pa() -> u64 {
    core::ptr::addr_of!(NET_RX_BUF) as u64
}

pub(crate) fn net_rx_buf_ptr() -> *mut u8 {
    core::ptr::addr_of_mut!(NET_RX_BUF).cast::<u8>()
}

pub(crate) fn net_tx_buf_pa() -> u64 {
    core::ptr::addr_of!(NET_TX_BUF) as u64
}

pub(crate) fn net_tx_buf_ptr() -> *mut u8 {
    core::ptr::addr_of_mut!(NET_TX_BUF).cast::<u8>()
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
    bulk_transfer_timeout(slot, ep_addr, buf_pa, len, 50_000_000)
}

/// bulk_transfer com teto de polls explicito (o BOT usa ~30 s;
/// o TX da rede USB usa um teto curto — ver usb_bulk_out).
fn bulk_transfer_timeout(
    slot: u32,
    ep_addr: u8,
    buf_pa: u64,
    len: usize,
    max_polls: u32,
) -> Result<usize, i32> {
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
    // Cede a CPU so a cada 1024 polls (ver cmd_exec): ceder a cada
    // poll fazia o timeout de 5M custar ~5 min sob TCG. O teto
    // padrao e 50M de polls (~30 s): um timeout espurio (HC lento
    // sob carga) envenena o BOT — o CBW ja foi aceito, o driver
    // desiste e o proximo CBW chega com o device no meio do comando
    // anterior, e dai em diante TUDO timeout (visto na run 5: 1
    // timeout no data-IN e depois 8 CBWs seguidos falhando). 30 s
    // cobre o pior atraso visto no host (QMP sem resposta por
    // ~10 s). O `max_polls` e o teto desta chamada (o TX de rede
    // usa 5M, ~3 s).
    for i in 0..max_polls {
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
        if i & 1023 == 0 {
            yield_or_spin();
        }
    }
    serial_write_str("[USB] bulk timeout slot=");
    serial_write_num(slot as usize);
    serial_write_str(" ep=0x");
    log_hex(ep_addr as u64);
    serial_write_str(" pa=0x");
    log_hex(pa);
    serial_write_str(" last_xfer=0x");
    unsafe {
        log_hex(LAST_XFER_PA);
    }
    serial_write_str(" out_prod=");
    serial_write_num(unsafe { BULK_OUT_PROD[si] });
    serial_write_str(" out_cyc=");
    serial_write_num(unsafe { BULK_OUT_CYCLE[si] as usize });
    serial_write_str(" in_prod=");
    serial_write_num(unsafe { BULK_IN_PROD[si] });
    serial_write_str(" in_cyc=");
    serial_write_num(unsafe { BULK_IN_CYCLE[si] as usize });
    serial_write_str("\n");
    dump_state();
    Err(-110) // ETIMEDOUT
}

// --- Transporte p/ o driver de rede USB (Fase 11 parte A) ---
//
// API publica (pub(crate)) em cima do transporte interno: o driver
// RNDIS/NCM (drivers/rndis.rs, parte B) e o unico consumidor além
// do BOT/HID. Regras:
//   - Cada funcao adquire o XhciGuard sozinha: o chamador NAO pode
//     estar segurando o guard (sem reentrancia — o acquire gira
//     p/ sempre). Em particular, nunca chamar daqui de dentro do
//     enumerate_port / storage_init / usbnet_configure_endpoints
//     (que rodam com o guard segurado).
//   - `usb_control` / `usb_bulk_out` sao sincronos (o TX de rede
//     pode bloquear com teto curto); o RX de rede NUNCA usa o
//     bulk sincrono — usa `usb_bulk_in_enqueue` +
//     `usb_bulk_in_poll` (um bulk IN sem dados travaria o kernel
//     ate o timeout a cada poll_rx).
//   - `buf_pa` tem que ser um buffer estatico do kernel (VA == PA)
//     — os buffers de rede sao NET_RX_BUF / NET_TX_BUF
//     (net_rx_buf_pa() / net_tx_buf_pa()).

/// Slot do dispositivo de rede USB (RNDIS/NCM), 0 = nenhum.
/// O celular pode aparecer depois do boot (hotplug por Port Status
/// Change) e trocar de slot — nada de assumir slot fixo.
pub(crate) fn usbnet_slot() -> u32 {
    let _g = XhciGuard::acquire();
    unsafe {
        for d in DEVICES.iter() {
            if d.present && d.usbnet {
                return d.slot;
            }
        }
    }
    0
}

/// (proto, comm_iface, bulk_out_ep, bulk_in_ep) do slot de rede
/// USB, p/ o driver RNDIS/NCM. None se o slot nao for rede USB.
/// (O dev_snapshot nao carrega o slot — o driver precisa dos
/// campos do slot exato que o usbnet_slot() devolveu.)
pub(crate) fn usbnet_info(slot: u32) -> Option<(u8, u8, u8, u8)> {
    if slot == 0 || slot as usize > MAX_SLOTS {
        return None;
    }
    let _g = XhciGuard::acquire();
    unsafe {
        let d = &DEVICES[(slot - 1) as usize];
        if !d.present || !d.usbnet {
            return None;
        }
        Some((d.usbnet_proto, d.comm_iface, d.bulk_out_ep, d.bulk_in_ep))
    }
}

/// Controle EP0 p/ o driver de rede USB (mensagens RNDIS por
/// SEND/GET_ENCAPSULATED_COMMAND, requisicoes CDC do NCM).
/// `setup` = pacote de 8 bytes, `data_pa` = buffer do data stage
/// (NET_RX_BUF/NET_TX_BUF ou o buffer de controle do driver),
/// `len` = wLength. Devolve os bytes transferidos ou -errno
/// (STALL no GET_ENCAPSULATED_RESPONSE sem resposta pronta vira
/// erro aqui — o RPC do RNDIS trata como "tentar de novo", ver
/// docs/rede-usb-pesquisa.md §1.1).
pub(crate) fn usb_control(
    slot: u32,
    setup: [u8; 8],
    data_pa: u64,
    len: usize,
    dir_in: bool,
) -> Result<usize, i32> {
    if slot == 0 || slot as usize > MAX_SLOTS {
        return Err(-19); // ENODEV
    }
    let _g = XhciGuard::acquire();
    ctrl_transfer(slot, setup, data_pa, len, dir_in)
}

/// Bulk OUT sincrono p/ o TX de rede (1 quadro embrulhado por
/// transfer). Teto curto de ~3 s (5M polls): o dispositivo sempre
/// aceita o OUT quando esta vivo; se travar, o correto e erro,
/// nao 30 s de kernel parado. Devolve os bytes ou -errno.
pub(crate) fn usb_bulk_out(slot: u32, ep_addr: u8, buf_pa: u64, len: usize) -> Result<usize, i32> {
    if slot == 0 || slot as usize > MAX_SLOTS || ep_addr & 0x80 != 0 {
        return Err(-22); // EINVAL (slot invalido ou endpoint IN)
    }
    let _g = XhciGuard::acquire();
    bulk_transfer_timeout(slot, ep_addr, buf_pa, len, 5_000_000)
}

/// Enfileira UM bulk IN assincrono no anel bulk IN do slot e
/// devolve a PA do TRB — sem esperar nada. O `poll_rx` da rede
/// checa a conclusao com `usb_bulk_in_poll` e re-enfileira em
/// seguida. Um so bulk IN em voo por slot: com outro em voo (ou
/// com conclusao nao lida) devolve -16 (EBUSY) — o chamador tem
/// que drenar com `usb_bulk_in_poll` antes de enfileirar de novo.
/// `len` e o tamanho do buffer (NET_RX_BUF_LEN = 16384).
pub(crate) fn usb_bulk_in_enqueue(
    slot: u32,
    ep_addr: u8,
    buf_pa: u64,
    len: usize,
) -> Result<u64, i32> {
    if slot == 0 || slot as usize > MAX_SLOTS || ep_addr & 0x80 == 0 || len == 0 {
        return Err(-22); // EINVAL
    }
    let si = (slot - 1) as usize;
    let _g = XhciGuard::acquire();
    unsafe {
        if !DEVICES[si].present {
            return Err(-19); // ENODEV
        }
        if BULK_IN_ASYNC_PA[si] != 0 || BULK_IN_ASYNC_DONE[si] {
            return Err(-16); // EBUSY
        }
        let base = core::ptr::addr_of_mut!(BULK_IN_RING).cast::<Trb>().add(si * EP_RING_TRBS);
        let mut p = BULK_IN_PROD[si];
        let mut c = BULK_IN_CYCLE[si];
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
        BULK_IN_PROD[si] = p;
        BULK_IN_CYCLE[si] = c;
        core::arch::asm!("", options(nostack, preserves_flags));
        doorbell(slot as usize, ep_dci(ep_addr) as u32);
        BULK_IN_ASYNC_PA[si] = pa;
        BULK_IN_ASYNC_LEN[si] = len;
        BULK_IN_ASYNC_DONE[si] = false;
        Ok(pa)
    }
}

/// Checa a conclusao do bulk IN assincrono do slot: drena o event
/// ring e devolve `Some(Ok(n))` com os bytes transferidos (short
/// packet desconta o residuo), `Some(Err(-errno))` se o TRB
/// completou com erro, ou `None` se ainda esta em voo (ou se nao
/// ha bulk IN enfileirado). Nunca bloqueia.
pub(crate) fn usb_bulk_in_poll(slot: u32) -> Option<Result<usize, i32>> {
    if slot == 0 || slot as usize > MAX_SLOTS {
        return None;
    }
    let si = (slot - 1) as usize;
    let _g = XhciGuard::acquire();
    poll_events_locked();
    unsafe {
        if !BULK_IN_ASYNC_DONE[si] {
            return None;
        }
        BULK_IN_ASYNC_DONE[si] = false;
        let code = BULK_IN_ASYNC_CODE[si];
        let resid = BULK_IN_ASYNC_RESID[si] as usize;
        let len = BULK_IN_ASYNC_LEN[si];
        if code == CC_SUCCESS {
            Some(Ok(len))
        } else if code == CC_SHORT_PACKET {
            Some(Ok(len.saturating_sub(resid)))
        } else {
            Some(Err(-(code as i32)))
        }
    }
}

/// SET_INTERFACE (troca de altsetting, sem data stage): o NCM
/// precisa na 2a etapa (toggle alt 1 -> 0 -> 1 da interface de
/// dados). Primitiva pronta agora; o uso e da parte B.
pub(crate) fn usb_set_interface(slot: u32, iface: u8, alt: u8) -> Result<usize, i32> {
    if slot == 0 || slot as usize > MAX_SLOTS {
        return Err(-19); // ENODEV
    }
    // bmRequestType 0x01 (OUT, standard, interface), bRequest 0x0B.
    let setup: [u8; 8] = [0x01, 0x0B, alt, 0, iface, 0, 0, 0];
    let _g = XhciGuard::acquire();
    ctrl_transfer(slot, setup, 0, 0, false)
}

/// Configure Endpoint p/ os endpoints da rede USB (bulk OUT +
/// bulk IN + interrupt IN, se anunciado). Modelo: storage_init.
/// Chamar com o guard segurado, apos o SET_CONFIGURATION da
/// enumeracao. Devolve true se o HC aceitou.
fn usbnet_configure_endpoints(slot: u32) -> bool {
    let si = (slot - 1) as usize;
    let dev = unsafe { DEVICES[si] };
    let dci_out = ep_dci(dev.bulk_out_ep);
    let dci_in = ep_dci(dev.bulk_in_ep);
    let mut add = 1u32 | (1u32 << dci_out) | (1u32 << dci_in);
    let mut entries = core::cmp::max(dci_out, dci_in);
    let dci_int = if dev.int_ep_addr != 0 {
        ep_dci(dev.int_ep_addr)
    } else {
        0
    };
    if dci_int != 0 {
        add |= 1u32 << dci_int;
        entries = core::cmp::max(entries, dci_int);
    }
    input_ctx_begin(add, 0);
    input_slot_ctx(dev.speed, entries as u32, dev.port);
    input_ep_ctx(dci_out, 2, dev.bulk_out_mps as u32, 0, bulk_out_ring_pa(si));
    input_ep_ctx(dci_in, 6, dev.bulk_in_mps as u32, 0, bulk_in_ring_pa(si));
    if dci_int != 0 {
        // Interval: mesmo log2 aproximado do HID (ver
        // enumerate_port) — o primeiro corte nao le o interrupt
        // IN da rede (polling direto do GET, como o Linux).
        let mut interval: u32 = 1;
        let mut v = dev.int_ep_interval as u32;
        while v > 1 {
            v >>= 1;
            interval += 1;
        }
        input_ep_ctx(dci_int, 7, dev.int_ep_mps as u32, interval, int_ring_pa(si));
    }
    let (code, _) = cmd_exec(TRB_CONFIGURE_EP, input_ctx_pa(), slot);
    if code != CC_SUCCESS {
        serial_write_str("[USB] Configure Endpoint (rede) falhou code=");
        serial_write_num(code as usize);
        serial_write_str("\n");
        return false;
    }
    true
}

// --- Mass storage BOT + SCSI ---

/// Um comando BOT (Bulk-Only Transport, USB MSC §5): CBW (31 B)
/// -> data stage (opcional, `data_len` bytes, `dir_in`) -> CSW
/// (13 B). `data` e um buffer DO KERNEL (BULK_BUF ou estagio do
/// chamador). `data_len` <= 4096 (os chamadores fatiam: o setor
/// de 8 em 8, INQUIRY/CAPACITY sao pequenos). Devolve os bytes do
/// data stage ou -errno (EIO se o CSW vier com status != 0,
/// assinatura ou tag errada).
/// Um comando BOT completo (CBW + data + CSW). Se falhar no meio,
/// recupera a sessao antes de devolver o erro: sem o reset, um
/// unico timeout (HC lento sob carga) envenena o BOT — o device
/// fica esperando o resto do comando e o proximo CBW chega fora de
/// sincronia, e dai em diante TUDO timeout (cascata vista na run 2
/// do teste do pendrive). Com o reset, a proxima tentativa (o init
/// tenta o mount 10x) comeca de um estado conhecido.
fn bot_transfer(slot: u32, cdb: &[u8], data: *mut u8, data_len: usize, dir_in: bool) -> Result<usize, i32> {
    match bot_transfer_once(slot, cdb, data, data_len, dir_in) {
        Ok(n) => Ok(n),
        Err(e) => {
            bot_reset(slot);
            Err(e)
        }
    }
}

/// Recupera o BOT apos um comando falhar no meio: Bulk-Only Mass
/// Storage Reset (classe, bRequest 0xFF, wIndex = interface BOT) +
/// Clear Feature (ENDPOINT_HALT) nos dois bulk endpoints. Best
/// effort: os erros sao ignorados (o chamador ja vai devolver o
/// erro original do comando). Chamar com o guard segurado (como
/// o bot_transfer); usa EP0, que nao depende do estado dos aneis
/// bulk. O TRB do comando falho pode completar depois (stale) —
/// inofensivo: o proximo bulk_transfer espera outro `pa`.
fn bot_reset(slot: u32) {
    let si = (slot - 1) as usize;
    let (iface, out_ep, in_ep) = unsafe {
        (
            DEVICES[si].ms_iface,
            DEVICES[si].bulk_out_ep,
            DEVICES[si].bulk_in_ep,
        )
    };
    serial_write_str("[USB] BOT reset slot=");
    serial_write_num(slot as usize);
    serial_write_str("\n");
    // Mass Storage Reset: bmRequestType 0x21 (classe, interface,
    // host->device), bRequest 0xFF, wValue 0, wIndex iface.
    let setup: [u8; 8] = [0x21, 0xFF, 0, 0, iface, 0, 0, 0];
    let _ = ctrl_transfer(slot, setup, 0, 0, false);
    // Clear Feature ENDPOINT_HALT (bRequest 0x01, wValue 0) nos
    // dois endpoints: bmRequestType 0x02 (padrao, endpoint).
    for ep in [out_ep, in_ep] {
        if ep == 0 {
            continue;
        }
        let setup: [u8; 8] = [0x02, 0x01, 0, 0, ep, 0, 0, 0];
        let _ = ctrl_transfer(slot, setup, 0, 0, false);
    }
}

fn bot_transfer_once(slot: u32, cdb: &[u8], data: *mut u8, data_len: usize, dir_in: bool) -> Result<usize, i32> {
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
fn storage_init(slot: u32) -> bool {
    let si = (slot - 1) as usize;
    // Outro pendrive ja e o /dev/usbblk: nao rouba (o rescan
    // chama de novo quando o primeiro sair).
    if unsafe { USBBLK_SLOT } != 0 && unsafe { USBBLK_SLOT } != slot {
        return true;
    }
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
        return false;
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
        return false;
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
                return false;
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
            return true;
        }
        Err(e) => {
            serial_write_str("[USB] READ CAPACITY falhou err=");
            serial_write_num((-e) as usize);
            serial_write_str("\n");
        }
    }
    false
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

// --- API de setores p/ o kernel (Fase 11: ext2 no pendrive) ---

/// Le `nsec` setores a partir de `lba` p/ o buffer DO KERNEL `dst`
/// (mesmo contrato do block::read_sectors; usado pelo ext2 quando o
/// backend e o usbblk). Com o guard segurado. 0 ou -errno.
pub fn usbblk_read_sectors(lba: u64, nsec: u32, dst: *mut u8) -> i32 {
    if !usbblk_ready() {
        return -19; // ENODEV
    }
    if dst.is_null() {
        return -22; // EINVAL
    }
    let _g = XhciGuard::acquire();
    usbblk_read_sectors_locked(lba, nsec, dst)
}

/// Escreve `nsec` setores a partir de `lba` do buffer DO KERNEL
/// `src` (mesmo contrato do block::write_sectors). 0 ou -errno.
pub fn usbblk_write_sectors(lba: u64, nsec: u32, src: *const u8) -> i32 {
    if !usbblk_ready() {
        return -19; // ENODEV
    }
    if src.is_null() {
        return -22; // EINVAL
    }
    let _g = XhciGuard::acquire();
    usbblk_write_sectors_locked(lba, nsec, src)
}

/// SCSI SYNCHRONIZE CACHE(10) (0x35): pede ao pendrive p/ descarregar
/// o cache de escrita no flash. Sem data stage.
fn scsi_synchronize_cache(slot: u32) -> Result<(), i32> {
    let cdb: [u8; 10] = [0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    bot_transfer(slot, &cdb, core::ptr::null_mut(), 0, true).map(|_| ())
}

/// SYNCHRONIZE CACHE no pendrive (flush do cache de escrita).
/// 0 ou -errno (ENODEV sem pendrive, EIO se o device recusar).
/// Best-effort: nem todo pendrive implementa o comando (alguns
/// devolvem CHECK CONDITION) — o chamador (block::flush) trata a
/// falha como aviso, nao erro.
pub fn usbblk_sync() -> i32 {
    let slot = unsafe { USBBLK_SLOT };
    if slot == 0 {
        return -19; // ENODEV
    }
    let _g = XhciGuard::acquire();
    match scsi_synchronize_cache(slot) {
        Ok(()) => 0,
        Err(e) => e,
    }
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
/// Configure Endpoint do interrupt IN do HID (EP1 IN, DCI 3).
/// Marca hid_ep_ok em caso de sucesso. Guard segurado.
fn configure_hid_ep(si: usize) -> bool {
    let dev = unsafe { DEVICES[si] };
    if !dev.present || !dev.hid {
        return false;
    }
    input_ctx_begin(0b1001, 0); // Add: slot (bit 0) + EP1 IN (bit 3)
    input_slot_ctx(dev.speed, 3, dev.port);
    // Interval p/ FS interrupt: bInterval em ms -> campo xHCI
    // (125 us): log2 aproximado (fls); o QEMU so usa isso p/ a
    // taxa de polling — valor exato nao e critico.
    let mut interval: u32 = 1;
    let mut v = dev.int_ep_interval as u32;
    while v > 1 {
        v >>= 1;
        interval += 1;
    }
    input_ep_ctx(3, 7, dev.int_ep_mps as u32, interval, int_ring_pa(si));
    let (code, _) = cmd_exec(TRB_CONFIGURE_EP, input_ctx_pa(), dev.slot);
    if code != CC_SUCCESS {
        serial_write_str("[USB] Configure Endpoint (HID) falhou code=");
        serial_write_num(code as usize);
        serial_write_str("\n");
        return false;
    }
    unsafe { DEVICES[si].hid_ep_ok = true; }
    true
}

fn enumerate_port(port: usize) -> u32 {
    serial_write_str("[USB] porta ");
    serial_write_num(port);
    serial_write_str(" conectada\n");
    // Sem energia na porta: liga e devolve p/ o hotplug tentar de
    // novo apos o debounce (no init, o rescan pega depois).
    let mut psc = portsc(port);
    if psc & PORT_PP == 0 {
        portsc_write(port, portsc_neutral(psc) | PORT_PP);
        serial_write_str("[USB] porta sem energia, ligando PP\n");
        return 0;
    }
    // Reset da porta sempre: device que a BIOS deixou habilitado
    // pode estar enderecado/configurado por ela, e o Address
    // Device abaixo assume estado default (endereco 0). Porta SS
    // em Polling/Compliance (PLS 7/15) pede Warm Reset (WPR).
    let pls = (psc & PORT_PLS_MASK) >> PORT_PLS_SHIFT;
    let warm = pls == 7 || pls == 15;
    portsc_write(
        port,
        portsc_neutral(psc) | if warm { PORT_WPR } else { PORT_PR },
    );
    let done_bit = if warm { PORT_WRC } else { PORT_PRC };
    if !wait_for(|| portsc(port) & done_bit != 0, 20_000_000) {
        serial_write_str("[USB] reset da porta timeout psc=0x");
        log_hex(portsc(port) as u64);
        serial_write_str("\n");
        return 0;
    }
    // Limpa PRC/WRC (RW1C) sem tocar PED (ver portsc_neutral).
    portsc_write(port, portsc_neutral(portsc(port)) | PORT_PRC | PORT_WRC);
    psc = portsc(port);
    if psc & PORT_PED == 0 || psc & PORT_CCS == 0 {
        serial_write_str("[USB] porta nao habilitou apos reset\n");
        return 0;
    }
    let speed = (psc >> PORT_SPEED_SHIFT) & 0xF;
    // Enable Slot.
    let (code, slot) = cmd_exec(TRB_ENABLE_SLOT, 0, 0);
    if code != CC_SUCCESS || slot == 0 || slot as usize > MAX_SLOTS {
        serial_write_str("[USB] Enable Slot falhou code=");
        serial_write_num(code as usize);
        serial_write_str("\n");
        return fail_slot(slot);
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
        BULK_IN_ASYNC_PA[si] = 0;
        BULK_IN_ASYNC_LEN[si] = 0;
        BULK_IN_ASYNC_DONE[si] = false;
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
        return fail_slot(slot);
    }
    // Primeiros 8 bytes do device descriptor -> bMaxPacketSize0.
    if get_descriptor(slot, 1, 0, 8).is_err() {
        serial_write_str("[USB] GET_DESCRIPTOR(8) falhou\n");
        return fail_slot(slot);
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
            return fail_slot(slot);
        }
    }
    // Device descriptor completo (18 B).
    if get_descriptor(slot, 1, 0, 18).is_err() {
        serial_write_str("[USB] GET_DESCRIPTOR(18) falhou\n");
        return fail_slot(slot);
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
        return fail_slot(slot);
    }
    let total_len = ctrl_u16(si, 2) as usize;
    let cfg_value = ctrl_byte(si, 5);
    if total_len > 9 && total_len <= 256 {
        if get_descriptor(slot, 2, 0, total_len).is_err() {
            serial_write_str("[USB] GET_DESCRIPTOR(cfg full) falhou\n");
            return fail_slot(slot);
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
    let mut ms_iface: u8 = 0; // numero da interface BOT (p/ o reset)
    // Rede USB (Fase 11 parte A): interface de comunicacao RNDIS
    // (triples E0/01/03, EF/04/01, 02/02/FF) ou CDC-NCM (02/0D/00)
    // + interface de dados classe 0x0A. O 02/02/FF tambem casa com
    // ACM vendor — o Linux descarta se houver descritor ACM com
    // bmCapabilities != 0; o primeiro corte aceita o triple (TODO
    // parte B: checar o descritor ACM no `extra` da interface).
    let mut usbnet_proto: u8 = 0; // 0 = nenhuma, 1 = RNDIS, 2 = NCM
    let mut comm_iface: u8 = 0; // interface de comunicacao
    let mut data_iface: u8 = 0; // interface de dados (0x0A)
    let mut cur_net_comm = false; // interface atual = comunicacao de rede
    let mut cur_net_data = false; // interface atual = dados de rede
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
            if cur_ms {
                ms_iface = ctrl_byte(si, off + 2); // bInterfaceNumber
            }
            // Rede USB: comunicacao RNDIS/NCM ou dados 0x0A.
            cur_net_comm = false;
            cur_net_data = false;
            if (cls == 0xE0 && sub == 0x01 && proto == 0x03)
                || (cls == 0xEF && sub == 0x04 && proto == 0x01)
                || (cls == 0x02 && sub == 0x02 && proto == 0xFF)
            {
                usbnet_proto = 1; // RNDIS
                comm_iface = ctrl_byte(si, off + 2);
                cur_net_comm = true;
            } else if cls == 0x02 && sub == 0x0D && proto == 0x00 {
                // TODO (parte B, 2a etapa): CDC-NCM detectado mas
                // sem driver — o init do RNDIS devolve -1 e a
                // netdev tenta o proximo backend. Nao decidir NCM
                // aqui; so registrar.
                usbnet_proto = 2; // CDC-NCM
                comm_iface = ctrl_byte(si, off + 2);
                cur_net_comm = true;
            } else if cls == 0x0A && usbnet_proto != 0 {
                data_iface = ctrl_byte(si, off + 2);
                cur_net_data = true;
            }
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
            // Rede USB: bulk OUT/IN na interface de dados, interrupt
            // IN na de comunicacao (RESPONSE_AVAILABLE / notificacao).
            // Os campos bulk_*/int_ep_* sao os mesmos do BOT/HID.
            if cur_net_data && attrs & 0x03 == 2 {
                if addr & 0x80 != 0 {
                    bulk_in_ep = addr;
                    bulk_in_mps = mps;
                } else {
                    bulk_out_ep = addr;
                    bulk_out_mps = mps;
                }
            } else if cur_net_comm && addr & 0x80 != 0 && attrs & 0x03 == 3 {
                int_ep_addr = addr;
                int_ep_mps = mps;
                int_ep_interval = ctrl_byte(si, off + 6);
            }
        }
        off += len;
    }
    // Rede USB: so vale com comunicacao + dados + par bulk OUT/IN.
    // Sem isso, descarta o que o scan achou (nao deixar bulk_*
    // de uma interface de rede incompleta vazar p/ outro uso).
    let mut usbnet = false;
    if usbnet_proto != 0 {
        if data_iface != 0 && bulk_out_ep != 0 && bulk_in_ep != 0 {
            usbnet = true;
        } else {
            usbnet_proto = 0;
            comm_iface = 0;
            data_iface = 0;
            // Os bulk_* so sao zerados se nao forem do BOT (um
            // dispositivo composto raro poderia ser os dois).
            if !mass_storage {
                bulk_out_ep = 0;
                bulk_in_ep = 0;
                bulk_out_mps = 0;
                bulk_in_mps = 0;
            }
        }
    }
    // SET_CONFIGURATION.
    if set_configuration(slot, cfg_value).is_err() {
        serial_write_str("[USB] SET_CONFIGURATION falhou\n");
        return fail_slot(slot);
    }
    // Removido no meio da enumeracao: nao registra fantasma.
    if portsc(port) & PORT_CCS == 0 {
        serial_write_str("[USB] dev removido durante a enumeracao\n");
        return fail_slot(slot);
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
            ms_iface,
            usbnet,
            usbnet_proto,
            comm_iface,
            data_iface,
            bulk_out_ep,
            bulk_in_ep,
            bulk_out_mps,
            bulk_in_mps,
            int_ep_addr,
            int_ep_mps,
            int_ep_interval,
            int_armed: false,
            hid_ep_ok: false,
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
    if usbnet {
        serial_write_str(if usbnet_proto == 1 {
            " RNDIS comm="
        } else {
            " NCM comm="
        });
        serial_write_num(comm_iface as usize);
        serial_write_str(" dados=");
        serial_write_num(data_iface as usize);
        serial_write_str(" out=0x");
        log_hex(bulk_out_ep as u64);
        serial_write_str(" in=0x");
        log_hex(bulk_in_ep as u64);
        if int_ep_addr != 0 {
            serial_write_str(" int=0x");
            log_hex(int_ep_addr as u64);
        }
    }
    serial_write_str("\n");
    // Reconhece a mudanca de status da porta (limpa os bits RW1C):
    // sem isso o CSC fica setado desde o boot e o QEMU nao gera
    // evento de Port Status Change no proximo attach (bug 11 —
    // hotplug nunca acontecia). CCS/PED nao sao tocados.
    portsc_clear_change(port);
    // HID (teclado ou mouse): Configure Endpoint + primeiro
    // interrupt IN. Falha aqui nao perde o device (nem pula o
    // storage de um composto): o rescan tenta de novo.
    if hid {
        if configure_hid_ep(si) {
            queue_int_in(si);
            if hid_mouse {
                serial_write_str("[USB] mouse HID armado slot=");
            } else {
                serial_write_str("[USB] teclado HID armado slot=");
            }
            serial_write_num(slot as usize);
            serial_write_str("\n");
        }
    }
    // Mass storage BOT: Configure Endpoint p/ bulk + SCSI
    // (TEST UNIT READY, INQUIRY, READ CAPACITY) — levanta o
    // /dev/usbblk.
    if mass_storage {
        let _ = storage_init(slot);
    }
    // Rede USB: Configure Endpoint p/ bulk OUT + bulk IN +
    // interrupt IN. O driver RNDIS/NCM (parte B) usa o transporte
    // daqui; sem os endpoints configurados o HC rejeita os TRBs
    // depois. Nao faz mais nada aqui (sem INITIALIZE ainda).
    if usbnet {
        if usbnet_configure_endpoints(slot) {
            serial_write_str("[USB] rede USB configurada slot=");
            serial_write_num(slot as usize);
            serial_write_str(if usbnet_proto == 1 {
                " (RNDIS)\n"
            } else {
                " (NCM — sem driver)\n"
            });
        }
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
    // Intel Panther Point (i3-3220/HM7x, PC real): as portas USB2
    // nascem roteadas p/ o EHCI e o xHCI so ve as SuperSpeed — sem
    // virar o roteamento, pendrive/teclado/mouse USB2 nunca aparecem
    // no xHCI. USB3PRM(0xD0)/USB3_PSSEN(0xD4) e XUSB2PRM(0xD8)/
    // XUSB2PR(0xDC): liga todas as portas que a mascara permite.
    if pci::read16(bus, dev, func, 0) == 0x8086 {
        let usb3prm = pci::read32(bus, dev, func, 0xD0);
        let xusb2prm = pci::read32(bus, dev, func, 0xD8);
        if usb3prm != 0 && usb3prm != 0xFFFF_FFFF {
            pci::write32(bus, dev, func, 0xD4, usb3prm);
        }
        if xusb2prm != 0 && xusb2prm != 0xFFFF_FFFF {
            pci::write32(bus, dev, func, 0xDC, xusb2prm);
        }
        serial_write_str("[USB] Intel roteamento USB2->xHCI usb3prm=0x");
        log_hex(usb3prm as u64);
        serial_write_str(" xusb2prm=0x");
        log_hex(xusb2prm as u64);
        serial_write_str("\n");
    }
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
    // MaxSlotsEn = min(4, slots do HC); roda (RS=1, INTE=0: polling).
    unsafe {
        mmio_w32(OP_BASE, OP_CONFIG, MAX_SLOTS.min(max_slots) as u32);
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
        LAST_SCAN_MS = crate::drivers::pit::now_ms();
    }
    serial_write_str("[USB] xHCI init OK devs=");
    serial_write_num(ndev);
    serial_write_str("\n");
    0
}
