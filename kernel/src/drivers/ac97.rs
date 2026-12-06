// OvsbOS ORRA - Driver AC97 (Intel 82801AA, Fase 4 item 16).
//
// O primeiro som do ORRA: um AC97 do QEMU (`-device AC97`).
//
// Escolha (avaliada no QEMU 8.2.2; as 3 opcoes existem la):
//   - virtio-snd: 4 virtqueues (control/event/tx/rx) + protocolo de
//     mensagens de controle (jacks/streams/parametros PCM, transfers
//     por periodo). Maior superficie de spec das 3; sem precedente no
//     codigo p/ o protocolo. Fica p/ depois, se um dia fizer sentido.
//   - HDA (intel-hda + hda-duplex): CORB/RIRB + verbs de codec (pin
//     widgets, amplificadores, power states) + stream descriptors
//     com BDL proprio. E o alvo certo p/ hardware real — o item 19
//     ja lista HDA la — mas e o driver mais pesado p/ um primeiro som.
//   - AC97: mixer (256 B de regs u16 via NAMBAR) + bus-master (3
//     canais x 7 regs via NABMBAR) + um anel de 32 descritores.
//     Taxa fixa 48 kHz S16 stereo. Modelo de registradores minimo,
//     QEMU maduro desde 2000, polling puro (sem IRQ, como o
//     virtio-blk e o virtio-net — o PIC mascara tudo exceto
//     timer/teclado/mouse).
//   Por isso AC97 primeiro; HDA vem no item 19 (hardware real).
//
// Caminho de audio: /dev/dsp (estilo OSS), formato fixo 48 kHz
// S16_LE stereo. open -> FD_SND; write() copia o PCM p/ o anel de
// descritores e bloqueia (yield) quando o anel esta cheio; ioctl
// SNDCTL_DSP_SYNC drena (espera tudo tocar) e GETOSPACE informa o
// espaco livre. Sem captura (read = EINVAL), sem mixer em userspace
// (o driver desmuta master + PCM out no init).
//
// Anel: 32 descritores (BDL, 8 B cada) + 32 chunks estaticos de
// 2048 B (64 KiB, VA == PA — o dispositivo faz DMA neles, como os
// pools de RX/TX do virtio-net). Cada chunk vira um descritor
// (addr fisico + len em AMOSTRAS — o AC97 conta amostras u16, nao
// bytes — IOC=0, BUP=0). O escritor posta e avanca LVI; o hardware
// monotonicos POSTED/COMPLETED (u64) + LAST_CIV: um slot esta livre
// quando (POSTED - COMPLETED) < 32. Quando o canal para (DCH —
// tudo tocado), COMPLETED = POSTED; no proximo write o canal e
// resetado e o anel recomeca do slot 0 (o CIV volta a 0 no reset,
// entao nao ha replay de buffer antigo).
//
// Sem o dispositivo (QEMU sem `-device AC97`), `init` retorna -1
// e /dev/dsp nao existe (open da ENODEV). O driver roda em contexto
// de thread do kernel (kmain / syscall), sem IRQ.
//
// Verificacao no host: `-audiodev wav,id=snd0,path=...` — o QEMU
// grava o PCM do guest num .wav; o harness (tests/dbg-snd.py)
// confere energia + frequencia (440 Hz e 880 Hz) no arquivo.
//
// **Caminho do Codigo:** `src/drivers/ac97.rs`
// **Depende de:** [pci.rs](pci.rs), [../kernel/process.rs](../kernel/process.rs)
//   (sched_active/scheduler p/ ceder no wait)
// **E dependencia de:** [../kernel/syscall.rs](../kernel/syscall.rs)
//   (FD_SND em open/write/ioctl) e [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs)
//   (/dev/dsp no VFS)

use crate::drivers::pci;
use crate::{serial_write_num, serial_write_str};

pub const AC97_PCI_VENDOR: u16 = 0x8086;
pub const AC97_PCI_DEVICE: u16 = 0x2415; // Intel 82801AA AC97 Audio

// Mixer (NAMBAR, BAR0): registradores u16.
// Registradores do mixer AC97 (offsets a partir do NAMBAR). O
// registrador de reset (0x00) LE 0x0000 sempre — nao confundir com
// o vendor ID (0x7C). BUG do item 16: o driver lia o vendor de
// 0x00 e declarava "codec sem resposta" com o codec saudavel.
const MIX_MASTER_VOL: u16 = 0x02; // 0x0000 = max, sem mute
const MIX_PCM_OUT_VOL: u16 = 0x18; // 0x0000 = max, sem mute
const MIX_VENDOR_ID: u16 = 0x7C; // leitura: vendor ID (QEMU: 0x8086)

// Bus master (NABMBAR, BAR1). Canal PCM out em +0x10.
const BM_PO: u16 = 0x10; // base do canal PCM out
const BM_BDBAR: u16 = 0x00; // u32, endereco fisico do BDL
const BM_CIV: u16 = 0x04; // u8, indice do buffer tocando
const BM_LVI: u16 = 0x05; // u8, ultimo indice valido
const BM_SR: u16 = 0x06; // u16, status
const BM_CR: u16 = 0x0B; // u8, controle
const BM_GLOB_CNT: u16 = 0x2C; // u32, controle global

// Bits do status register (SR).
const SR_DCH: u16 = 0x0001; // DMA controller halted (tudo tocado)
// const SR_CELV: u16 = 0x0002; // CIV == LVI (nao usado: polling por CIV)
// const SR_BCIS: u16 = 0x0010; // buffer completion (nao usado: polling por CIV)

// Bits do control register (CR).
const CR_RP: u8 = 0x01; // Run/Pause (1 = roda)
const CR_RR: u8 = 0x02; // Reset Registers

// Bits do GLOB_CNT (ICH: bit 1 = cold reset, bit 2 = warm reset).
const GLOB_COLD_RST: u32 = 0x02; // cold reset do codec
const GLOB_WARM_RST: u32 = 0x04; // warm reset do codec

// Formato fixo do /dev/dsp.
pub const SND_RATE: u32 = 48000;
pub const SND_CHANNELS: u32 = 2;
pub const SND_BYTES_PER_FRAME: usize = 4; // S16 stereo

// Anel: 32 descritores x 8 B; 32 chunks de 2048 B (cada um ~10,7 ms).
const N_SLOTS: usize = 32;
const CHUNK: usize = 2048;

#[repr(C, align(8))]
struct Bdl([u8; N_SLOTS * 8]);

static mut BDL: Bdl = Bdl([0; N_SLOTS * 8]);

/// Chunks de PCM com alinhamento de 16 B. BUG 7 (item 16, o bug
/// do ruido): o CHUNKS era `[[u8; 2048]; 32]` sem alinhamento e
/// caiu num endereco IMPAR (0x...139). No descritor AC97 o bit 0
/// do endereco e o flag BUP — o hardware usa addr & ~1 — entao o
/// DMA lia 1 byte antes do chunk e o PCM saia embaralhado (ruido
/// branco em vez de seno, L != R, sem correlacao com 440/880 Hz),
/// embora o BDL, o BDBAR e o CIV estivessem certos. Com align(16)
/// o endereco e par e o DMA le o chunk exato.
#[repr(C, align(16))]
struct Chunks([[u8; CHUNK]; N_SLOTS]);

static mut CHUNKS: Chunks = Chunks([[0; CHUNK]; N_SLOTS]);
static mut NAMBAR: u16 = 0;
static mut NABMBAR: u16 = 0;
static mut READY: bool = false;

// Estado do anel (sempre sob a trava SND_BUSY).
static mut HEAD: usize = 0; // proximo slot a preencher
static mut POSTED: u64 = 0; // buffers postados (monotonico)
static mut COMPLETED: u64 = 0; // buffers concluidos (monotonico)
static mut LAST_CIV: u8 = 0;

/// Trava do anel (mesma classe de bug do TX do virtio-net): dois
/// processos podem escrever no /dev/dsp ao mesmo tempo (escalonador
/// preemptivo, item 3) e intercalar chunks no mesmo anel. O bloqueio
/// e com yield: quem espera slot livre cede a CPU, entao o bloqueio
/// termina. Se o escalonador ainda nao esta ativo (init), gira em
/// spin puro.
static SND_BUSY: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

struct SndGuard;
impl SndGuard {
    fn acquire() -> SndGuard {
        loop {
            if SND_BUSY
                .compare_exchange(
                    false,
                    true,
                    core::sync::atomic::Ordering::Acquire,
                    core::sync::atomic::Ordering::Relaxed,
                )
                .is_ok()
            {
                return SndGuard;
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
impl Drop for SndGuard {
    fn drop(&mut self) {
        SND_BUSY.store(false, core::sync::atomic::Ordering::Release);
    }
}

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

fn bm(port: u16) -> u16 {
    unsafe { NABMBAR + port }
}

/// O dispositivo esta pronto (init OK)?
pub fn ready() -> bool {
    unsafe { READY }
}

/// Reseta o canal PCM out (CR_RR) e reprograma o BDBAR (o reset
/// pode limpar os registradores do canal, inclusive CIV -> 0).
fn reset_channel() {
    outb(bm(BM_PO + BM_CR), CR_RR);
    for _ in 0..1000 {
        core::hint::spin_loop();
    }
    outb(bm(BM_PO + BM_CR), 0);
    outl(
        bm(BM_PO + BM_BDBAR),
        core::ptr::addr_of!(BDL) as u32,
    );
    outb(bm(BM_PO + BM_LVI), 0);
}

/// Atualiza COMPLETED a partir do CIV do hardware. Chamar com a
/// trava segurada. Regras: CIV avancando de a p/ b completa
/// (b - a) mod 32 buffers; DCH (canal parado) significa que tudo o
/// que foi postado ja tocou (COMPLETED = POSTED).
fn poll_completed() {
    unsafe {
        let civ = inb(bm(BM_PO + BM_CIV));
        if civ != LAST_CIV {
            let d = ((civ as u32 + N_SLOTS as u32 - LAST_CIV as u32) % N_SLOTS as u32) as u64;
            COMPLETED += d;
            LAST_CIV = civ;
        }
        let sr = inw(bm(BM_PO + BM_SR));
        if sr & SR_DCH != 0 {
            COMPLETED = POSTED;
            LAST_CIV = civ;
        }
    }
}

/// Espaco livre no anel, em bytes (p/ SNDCTL_DSP_GETOSPACE e poll).
pub fn free_space() -> usize {
    let _guard = SndGuard::acquire();
    poll_completed();
    let used = unsafe { (POSTED - COMPLETED) as usize };
    (N_SLOTS - used) * CHUNK
}

/// Escreve PCM (S16_LE stereo 48 kHz) no anel. Bloqueia (yield)
/// quando o anel esta cheio. Consome floor(len/4)*4 bytes (frames
/// de 4 B) e devolve o consumido. Nunca devolve 0 com len >= 4
/// (exceto sem dispositivo — o open ja barra isso).
pub fn write_pcm(data: &[u8]) -> usize {
    if !ready() || data.is_empty() {
        return 0;
    }
    let _guard = SndGuard::acquire();
    let n = data.len() & !(SND_BYTES_PER_FRAME - 1);
    let mut off = 0usize;
    while off < n {
        // Espera um slot livre (o hardware drena enquanto isso).
        loop {
            poll_completed();
            let used = unsafe { POSTED - COMPLETED };
            if (used as usize) < N_SLOTS {
                break;
            }
            if crate::process::sched_active() {
                unsafe {
                    crate::process::scheduler();
                }
            } else {
                core::hint::spin_loop();
            }
        }
        // Se o canal parou (drain anterior ou nunca rodou), reseta
        // e recomeca o anel do slot 0 (CIV volta a 0 no reset — sem
        // replay de buffer antigo).
        unsafe {
            let sr = inw(bm(BM_PO + BM_SR));
            if sr & SR_DCH != 0 {
                reset_channel();
                HEAD = 0;
                POSTED = 0;
                COMPLETED = 0;
                LAST_CIV = 0;
            }
        }
        let chunk = core::cmp::min(CHUNK, n - off);
        let slot = unsafe { HEAD };
        unsafe {
            CHUNKS.0[slot][..chunk].copy_from_slice(&data[off..off + chunk]);
            let bdl = core::ptr::addr_of_mut!(BDL).cast::<u8>();
            let e = bdl.add(slot * 8);
            core::ptr::write_volatile(
                e.cast::<u32>(),
                core::ptr::addr_of!(CHUNKS).cast::<u8>().add(slot * CHUNK) as u32,
            );
            // BUG 8 (item 16): o comprimento do descritor AC97 e em
            // AMOSTRAS (u16), nao em bytes — com `chunk` (bytes) o
            // hardware tocava 2x os dados (o WAV saia com 6 s em
            // vez de 3 s). 2048 B = 1024 amostras S16.
            core::ptr::write_volatile(e.add(4).cast::<u32>(), (chunk / 2) as u32);
            // Barreira: o descritor tem que estar visivel antes do LVI.
            core::arch::asm!("", options(nostack, preserves_flags));
            outb(bm(BM_PO + BM_LVI), slot as u8);
            POSTED += 1;
            HEAD = (HEAD + 1) % N_SLOTS;
            // Garante RUN.
            let cr = inb(bm(BM_PO + BM_CR));
            if cr & CR_RP == 0 {
                outb(bm(BM_PO + BM_CR), cr | CR_RP);
            }
        }
        off += chunk;
    }
    n
}

/// Espera tudo o que foi postado tocar e para o canal. Devolve
/// true se drenou, false em timeout (o chamador decide — o sndtest
/// trata timeout como FAIL).
pub fn drain() -> bool {
    if !ready() {
        return false;
    }
    let _guard = SndGuard::acquire();
    // ~3 s de audio cabem em ~300 yields de 10 ms; o teto e
    // generoso p/ o TCG (o relogio virtual anda mais devagar que o
    // de parede, entao o drain pode levar mais que 3 s).
    for _ in 0..6000u32 {
        poll_completed();
        if unsafe { POSTED == COMPLETED } {
            break;
        }
        if crate::process::sched_active() {
            unsafe {
                crate::process::scheduler();
            }
        } else {
            core::hint::spin_loop();
        }
    }
    let done = unsafe { POSTED == COMPLETED };
    let cr = inb(bm(BM_PO + BM_CR));
    outb(bm(BM_PO + BM_CR), cr & !CR_RP);
    done
}

/// Inicializa o AC97. Retorna 0 em sucesso, -1 sem dispositivo ou
/// com falha em qualquer passo (o chamador segue sem som).
pub fn init() -> i32 {
    serial_write_str("[SND] AC97\n");
    let (bus, dev, func) = match pci::find(AC97_PCI_VENDOR, AC97_PCI_DEVICE) {
        Some(t) => t,
        None => {
            serial_write_str("[SND] no device\n");
            return -1;
        }
    };
    serial_write_str("[SND] PCI bus=");
    serial_write_num(bus as usize);
    serial_write_str(" dev=");
    serial_write_num(dev as usize);
    serial_write_str(" func=");
    serial_write_num(func as usize);
    serial_write_str("\n");
    // Habilita I/O + bus master no command register.
    let cmd = pci::read32(bus, dev, func, 4) | 0x05;
    pci::write32(bus, dev, func, 4, cmd);
    // BAR0 = NAMBAR (mixer), BAR1 = NABMBAR (bus master): as duas
    // tem que ser espaco de I/O (bit 0 = 1) p/ este driver.
    let bar0 = pci::read32(bus, dev, func, 0x10);
    let bar1 = pci::read32(bus, dev, func, 0x14);
    if bar0 & 1 == 0 || bar1 & 1 == 0 {
        serial_write_str("[SND] BAR nao e I/O\n");
        return -1;
    }
    let nambar = (bar0 & 0xFFFF_FFFC) as u16;
    let nabmbar = (bar1 & 0xFFFF_FFFC) as u16;
    if nambar == 0 || nabmbar == 0 {
        serial_write_str("[SND] BAR zerada\n");
        return -1;
    }
    unsafe {
        NAMBAR = nambar;
        NABMBAR = nabmbar;
    }
    serial_write_str("[SND] nambar=0x");
    log_hex(nambar as u32);
    serial_write_str(" nabmbar=0x");
    log_hex(nabmbar as u32);
    serial_write_str("\n");

    // Cold reset do codec (GLOB_CNT bit 1), depois AC-link ligado
    // (GLOB_CNT = 0). Se o codec nao responder, tenta warm reset.
    // BUG 1 (item 16): o vendor ID era lido de MIX_RESET (0x00) —
    // o registrador de reset LE 0x0000 sempre; o vendor ID de
    // verdade esta em 0x7C. O driver declarava "codec sem resposta"
    // com o codec saudavel. BUG 2: os bits de cold/warm reset
    // estavam trocados (cold = bit 1, warm = bit 2 no ICH) — o
    // "cold reset" era um warm reset. BUG 3: o fallback de warm
    // reset so rodava com vendor == 0xFFFF, nunca com 0x0000.
    outl(nabmbar + BM_GLOB_CNT, GLOB_COLD_RST);
    for _ in 0..100_000 {
        core::hint::spin_loop();
    }
    outl(nabmbar + BM_GLOB_CNT, 0);
    for _ in 0..100_000 {
        core::hint::spin_loop();
    }
    let mut vendor = inw(nambar + MIX_VENDOR_ID);
    if vendor == 0xFFFF || vendor == 0x0000 {
        serial_write_str("[SND] cold reset sem resposta, tentando warm\n");
        outl(nabmbar + BM_GLOB_CNT, GLOB_WARM_RST);
        for _ in 0..100_000 {
            core::hint::spin_loop();
        }
        outl(nabmbar + BM_GLOB_CNT, 0);
        for _ in 0..100_000 {
            core::hint::spin_loop();
        }
        vendor = inw(nambar + MIX_VENDOR_ID);
    }
    serial_write_str("[SND] codec vendor=0x");
    log_hex(vendor as u32);
    serial_write_str("\n");
    if vendor == 0xFFFF || vendor == 0x0000 {
        serial_write_str("[SND] codec sem resposta\n");
        return -1;
    }

    // Desmuta: master + PCM out no maximo (o reset deixa 0x8000).
    outw(nambar + MIX_MASTER_VOL, 0x0000);
    outw(nambar + MIX_PCM_OUT_VOL, 0x0000);
    serial_write_str("[SND] master=0x");
    log_hex(inw(nambar + MIX_MASTER_VOL) as u32);
    serial_write_str(" pcmout=0x");
    log_hex(inw(nambar + MIX_PCM_OUT_VOL) as u32);
    serial_write_str("\n");

    // Canal PCM out: BDL + LVI 0 + reset + parado.
    unsafe {
        core::ptr::write_bytes(core::ptr::addr_of_mut!(BDL).cast::<u8>(), 0, N_SLOTS * 8);
    }
    reset_channel();
    unsafe {
        READY = true;
    }
    serial_write_str("[SND] init OK! 48kHz S16 stereo\n");
    0
}
