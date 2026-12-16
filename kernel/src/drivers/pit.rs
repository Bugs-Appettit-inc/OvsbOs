// OvsbOS ORRA - PIT 8254 (relogio real).
//
// Ate 2026-12-04 o kernel nao tinha relogio: clock_gettime devolvia
// {0,0} e nanosleep retornava na hora. Isso travou o Openbox: o
// servidor X carimba os eventos com o tempo do sistema (tudo 0), e o
// `next_time()` do Openbox espera um PropertyNotify com timestamp != 0
// — o evento chegava com time=0, o `find_timestamp` rejeitava e ele
// ficava bloqueado em XNextEvent p/ sempre, sem nunca virar WM (sem
// SubstructureRedirect, sem _NET_SUPPORTING_WM_CHECK, janela sem
// decoracao). A causa raiz era a falta do relogio, nao o X nem o WM.
//
// O PIT (canal 0, modo 3) gera IRQ0 a 1000 Hz; o handler (pic.rs) ja
// contava os ticks em IRQ_TICKS — so estava mascarado. `pit_init`
// programa o divisor e `pic::unmask_timer` abre o IRQ0. Preempção
// (Fase 1 item 3 do roadmap): o IRQ0 cobra o quantum do processo
// atual (ver process::timer_tick) e o escalonador preempta ao
// expirar — o handler em si continua só incrementando o contador e
// mandando EOI (nunca toca em locks nem no scheduler).
//
// Sem RTC, CLOCK_REALTIME == CLOCK_MONOTONIC (segundos desde o boot).
//
// PC real (2026-12-16): se o firmware deixa a maquina em modo
// IOAPIC, o IRQ0 do PIC nunca chega e um relogio so de IRQ_TICKS
// congela (X no stipple cinza, sem greeter). Por isso o relogio
// de parede e o TSC calibrado contra o canal 2 do PIT por
// polling (calibrate_tsc, sem depender de IRQ); IRQ_TICKS segue
// existindo p/ quantum/contabilidade e p/ a faixa de diagnostico
// mostrar se o IRQ0 esta vivo. O fix de entrega e o virtual-wire
// do LAPIC (drivers/apic.rs); o TSC e o cinto de seguranca.

use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

/// Frequencia de entrada do PIT (Hz).
pub const PIT_FREQ: u64 = 1_193_182;
/// Ticks por segundo (frequencia do IRQ0).
pub const PIT_HZ: u64 = 1000;
/// Divisor do canal 0 p/ 1000 Hz (1193182/1193 = 1000,15 Hz).
pub const PIT_DIVISOR: u64 = 1193;

const PIT_CH0_DATA: u16 = 0x40;
const PIT_CH2_DATA: u16 = 0x42;
const PIT_CMD: u16 = 0x43;
/// Porta de controle do canal 2 (bit 0 = gate, bit 1 = speaker).
const PIT_CH2_CTRL: u16 = 0x61;

fn outb(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}

fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack, preserves_flags));
    }
    v
}

pub fn rdtsc() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        asm!("rdtsc", out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    }
    ((hi as u64) << 32) | lo as u64
}

/// TSC calibrado: frequencia (Hz), TSC na calibracao e ns da base.
/// TSC_HZ=0 = sem calibracao (now_ns cai p/ IRQ_TICKS).
static TSC_HZ: AtomicU64 = AtomicU64::new(0);
static TSC_BASE: AtomicU64 = AtomicU64::new(0);
static NS_BASE: AtomicU64 = AtomicU64::new(0);

pub fn tsc_hz() -> u64 {
    TSC_HZ.load(Ordering::Relaxed)
}

/// Le o contador do canal 2 (latch + lobyte/hibyte).
fn ch2_count() -> u16 {
    outb(PIT_CMD, 0x80); // latch canal 2
    let lo = inb(PIT_CH2_DATA) as u16;
    let hi = inb(PIT_CH2_DATA) as u16;
    (hi << 8) | lo
}

/// Calibra o TSC contra o canal 2 do PIT (modo 0, divisor
/// 0xFFFF = ~54,9 ms) por polling — nao depende de IRQ nenhum.
/// Mede ~20 ms de contagem. Chamar no boot com interrupcoes
/// desligadas (antes do primeiro processo). Devolve a frequencia
/// em Hz, ou 0 se a calibracao nao for plausivel (a saida fica o
/// relogio de IRQ_TICKS, como antes).
pub fn calibrate_tsc() -> u64 {
    // Speaker desligado (bit 1 = 0) e gate baixo p/ resetar.
    let ctrl = inb(PIT_CH2_CTRL) & !0x03;
    outb(PIT_CH2_CTRL, ctrl);
    // Canal 2, lobyte/hibyte, modo 0 (interrupt on terminal count).
    outb(PIT_CMD, 0xB0);
    outb(PIT_CH2_DATA, 0xFF);
    outb(PIT_CH2_DATA, 0xFF);
    // Gate alto: a contagem comeca.
    outb(PIT_CH2_CTRL, ctrl | 0x01);
    let c0 = ch2_count();
    let t0 = rdtsc();
    // Espera ~20 ms de PIT (23864 contagens a 1,193182 MHz).
    const WAIT_COUNTS: u32 = 23_864;
    let target = (c0 as u32).saturating_sub(WAIT_COUNTS);
    let mut c = c0 as u32;
    // Teto de giros: se o canal 2 nao contar (hardware estranho),
    // desiste em vez de travar o boot.
    for _ in 0..50_000_000u32 {
        c = ch2_count() as u32;
        if c <= target {
            break;
        }
    }
    let t1 = rdtsc();
    // Gate baixo + speaker desligado: canal 2 parado.
    outb(PIT_CH2_CTRL, ctrl);
    let elapsed_counts = (c0 as u32).saturating_sub(c) as u64;
    if elapsed_counts < WAIT_COUNTS as u64 / 2 || t1 <= t0 {
        return 0;
    }
    // hz = delta_tsc * PIT_FREQ / contagens.
    let hz = ((t1 - t0) as u128 * PIT_FREQ as u128 / elapsed_counts as u128) as u64;
    if !(100_000_000..=10_000_000_000).contains(&hz) {
        return 0;
    }
    NS_BASE.store(now_ns_ticks(), Ordering::Relaxed);
    TSC_BASE.store(t1, Ordering::Relaxed);
    TSC_HZ.store(hz, Ordering::Relaxed);
    hz
}

fn now_ns_ticks() -> u64 {
    let ns = (ticks() as u128) * (PIT_DIVISOR as u128) * 1_000_000_000u128 / (PIT_FREQ as u128);
    ns as u64
}

/// Programa o canal 0 (modo 3, onda quadrada) p/ PIT_HZ.
/// Chamar com o IRQ0 ainda mascarado; depois, `pic::unmask_timer()`.
pub fn init() {
    // 0x36 = canal 0, lobyte/hibyte, modo 3.
    outb(PIT_CMD, 0x36);
    outb(PIT_CH0_DATA, (PIT_DIVISOR & 0xFF) as u8);
    outb(PIT_CH0_DATA, ((PIT_DIVISOR >> 8) & 0xFF) as u8);
}

/// Ticks de IRQ0 desde o boot.
pub fn ticks() -> u64 {
    crate::drivers::pic::IRQ_TICKS.load(Ordering::Relaxed)
}

/// Nanosegundos desde o boot. Com TSC calibrado, e o TSC (anda
/// mesmo sem IRQ0 — o caso do PC real); sem calibracao, cai p/
/// IRQ_TICKS (comportamento antigo). u128 p/ nao estourar.
pub fn now_ns() -> u64 {
    let hz = TSC_HZ.load(Ordering::Relaxed);
    if hz == 0 {
        return now_ns_ticks();
    }
    let delta = rdtsc().wrapping_sub(TSC_BASE.load(Ordering::Relaxed));
    let ns = NS_BASE.load(Ordering::Relaxed) as u128
        + delta as u128 * 1_000_000_000u128 / hz as u128;
    ns as u64
}

/// Milissegundos desde o boot (o que o Xorg usa p/ os timestamps).
pub fn now_ms() -> u64 {
    now_ns() / 1_000_000
}
