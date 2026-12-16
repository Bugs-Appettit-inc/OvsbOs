// OvsbOS ORRA - LAPIC em modo virtual-wire (PC real, 2026-12-16).
//
// Sintoma no gabicnt-2 (i3-3220/Panther Point): o X sobe, pinta o
// stipple cinza (-retro) e para — sem cursor, sem greeter. No QEMU
// o mesmo kernel chega ao greeter. Hipotese nº1 da caca-bugs da
// noite (docs em ~/workspace/proactivity/ovsb-noite-2026-12-16.md):
// o firmware deixa a maquina em modo IOAPIC (LAPIC ligado, LINT0
// mascarado) e o kernel so tinha o PIC 8259 — nenhum IRQ do PIC
// (timer/teclado/mouse) e entregue a CPU. Sem IRQ0, IRQ_TICKS
// congela, now_ms() congela e X/XDM param nos timeouts (o
// openDelay do xdm e os timestamps do X dependem do relogio).
//
// Fix classico (virtual wire mode, Intel MP spec): habilitar o
// LAPIC, programar LINT0 como ExtINT (o PIC entrega via INTA pelo
// LINT0), LINT1 como NMI, TPR=0, SVR ligado; IMCR (se existir)
// p/ modo PIC; e mascarar as entradas do IOAPIC (se presente no
// endereco padrao) p/ nao duplicar entrega com vetor sem gate na
// IDT. Sem ACPI/MADT ainda: IOAPIC so no endereco padrao
// 0xFEC00000 e so se a versao lida for plausivel.
//
// Cinto de seguranca independente: o relogio vira TSC calibrado
// pelo PIT (pit::calibrate_tsc), entao mesmo se o IRQ0 seguir sem
// chegar, clock_gettime/nanosleep andam e o greeter sobe (a
// entrada ja e por polling na kpoll).

use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Estado p/ a faixa de diagnostico: 0=ausente, 1=virtual-wire ok.
pub static APIC_STATE: AtomicU32 = AtomicU32::new(0);
/// LINT0 antes/depois (diagnostico: mascarado pelo firmware?).
pub static LINT0_BEFORE: AtomicU32 = AtomicU32::new(0xFFFF_FFFF);
pub static LINT0_AFTER: AtomicU32 = AtomicU32::new(0xFFFF_FFFF);
/// Entradas do IOAPIC mascaradas (0 = IOAPIC ausente/nao plausivel).
pub static IOAPIC_MASKED: AtomicU64 = AtomicU64::new(0);

const MSR_APIC_BASE: u32 = 0x1B;

fn outb(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}

fn cpuid_edx(leaf: u32) -> u32 {
    let edx: u32;
    unsafe {
        asm!(
            "push rbx",
            "cpuid",
            "pop rbx",
            inout("eax") leaf => _,
            out("ecx") _,
            out("edx") edx,
            options(nomem, nostack),
        );
    }
    edx
}

fn rdmsr(msr: u32) -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    }
    ((hi as u64) << 32) | lo as u64
}

fn wrmsr(msr: u32, v: u64) {
    unsafe {
        asm!(
            "wrmsr",
            in("ecx") msr,
            in("eax") (v & 0xFFFF_FFFF) as u32,
            in("edx") (v >> 32) as u32,
            options(nomem, nostack, preserves_flags),
        );
    }
}

unsafe fn mmio_r32(base: usize, off: usize) -> u32 {
    core::ptr::read_volatile((base + off) as *const u32)
}

unsafe fn mmio_w32(base: usize, off: usize, v: u32) {
    core::ptr::write_volatile((base + off) as *mut u32, v);
}

/// Mascara todas as entradas de redirecionamento do IOAPIC no
/// endereco padrao, se ele responder com versao plausivel. Sem
/// isso, um IRQ roteado pelo firmware via IOAPIC chegaria com
/// vetor arbitrario (sem gate na IDT = #GP) ou duplicado com o
/// caminho ExtINT do PIC.
fn mask_ioapic() {
    // Slot 6 das janelas MMIO (0=virtio-gpu, 1=xHCI, 2..4=i915,
    // 5=LAPIC abaixo).
    let va = crate::paging::map_mmio_window_n(0xFEC0_0000, 6) as usize;
    if va == 0 {
        return;
    }
    unsafe {
        // IOAPICVER (reg 0x01): bits 0..7 versao, 16..23 max redir.
        mmio_w32(va, 0x00, 0x01);
        let ver = mmio_r32(va, 0x10);
        let version = ver & 0xFF;
        let max_redir = ((ver >> 16) & 0xFF) as usize;
        if !(0x10..=0x30).contains(&version) || max_redir > 48 {
            return; // sem IOAPIC aqui (leitura flutuante)
        }
        let mut masked = 0u64;
        for i in 0..=max_redir {
            let reg = 0x10 + i * 2;
            mmio_w32(va, 0x00, reg as u32);
            let lo = mmio_r32(va, 0x10);
            if lo & (1 << 16) == 0 {
                mmio_w32(va, 0x00, reg as u32);
                mmio_w32(va, 0x10, lo | (1 << 16)); // mask bit
                masked += 1;
            }
        }
        IOAPIC_MASKED.store(masked, Ordering::Relaxed);
    }
}

/// Habilita o LAPIC em virtual-wire: IRQs do PIC 8259 chegam via
/// LINT0/ExtINT. Chamar depois de pic::init() e antes de
/// pic::unmask_timer(). Devolve true se o LAPIC foi programado.
pub fn init_virtual_wire() -> bool {
    // CPUID.1:EDX bit 9 = APIC on-chip.
    if cpuid_edx(1) & (1 << 9) == 0 {
        return false;
    }
    // IMCR -> modo PIC (sistemas antigos com IMCR; sem IMCR as
    // escritas sao ignoradas). 0x70 seleciona o registrador.
    outb(0x22, 0x70);
    outb(0x23, 0x00);

    let msr = rdmsr(MSR_APIC_BASE);
    let base_phys = msr & 0xFFFF_F000;
    if base_phys == 0 {
        return false;
    }
    // Liga o LAPIC (bit 11); sai do x2APIC (bit 10) se o firmware
    // o deixou la — em x2APIC o MMIO nao responde.
    wrmsr(MSR_APIC_BASE, (msr & !(1 << 10)) | (1 << 11));

    // Slot 5 das janelas MMIO.
    let va = crate::paging::map_mmio_window_n(base_phys, 5) as usize;
    if va == 0 {
        return false;
    }
    unsafe {
        LINT0_BEFORE.store(mmio_r32(va, 0x350), Ordering::Relaxed);
        // TPR=0: aceita qualquer prioridade (ExtINT nao passa pelo
        // TPR, mas um TPR alto do firmware travaria o resto).
        mmio_w32(va, 0x80, 0);
        // DFR flat + LDR=1 (inofensivo, p/ entrega logica futura).
        mmio_w32(va, 0xE0, 0xFFFF_FFFF);
        mmio_w32(va, 0xD0, 1 << 24);
        // LVT timer/erro mascarados (nao usamos o timer do LAPIC).
        mmio_w32(va, 0x320, 1 << 16);
        mmio_w32(va, 0x370, 1 << 16);
        // ESR: limpa erros pendentes (escrever 0 duas vezes).
        mmio_w32(va, 0x280, 0);
        mmio_w32(va, 0x280, 0);
        // LINT0 = ExtINT (delivery mode 111), edge, desmascarado:
        // e por aqui que o PIC entrega IRQ0/1/12.
        mmio_w32(va, 0x350, 0x700);
        // LINT1 = NMI (delivery mode 100), desmascarado.
        mmio_w32(va, 0x360, 0x400);
        // SVR: LAPIC habilitado (bit 8), vetor spurious 0x27 — o
        // gate do spurious IRQ7, cujo handler confere o ISR do PIC
        // e retorna sem EOI (spurious do LAPIC tambem nao leva
        // EOI). Vetor sem gate viraria #GP/triple fault.
        mmio_w32(va, 0xF0, 0x100 | 0x27);
        // EOI p/ limpar qualquer IRR/ISR herdado do firmware.
        mmio_w32(va, 0xB0, 0);
        LINT0_AFTER.store(mmio_r32(va, 0x350), Ordering::Relaxed);
    }
    mask_ioapic();
    APIC_STATE.store(1, Ordering::Relaxed);
    true
}
