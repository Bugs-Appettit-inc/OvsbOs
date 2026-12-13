// OvsbOS ORRA - Driver i915 (Intel HD Graphics 2500, Ivy Bridge GT1,
// Gen7) — Fase 12, passos 1-4.
//
// Render-only, sem KMS e sem power management: o display continua no
// VESA 2D. Este arquivo e o nucleo do driver (passo 1): probe PCI,
// MMIO (BAR 0), ForceWake e leitura da tabela GTT (PGTBL_CTL). A GTT
// vive em `i915_gtt.rs`, o GEM minimo em `i915_gem.rs` e o ring do
// render (RCS) em `i915_exec.rs`.
//
// Numeros e sequencias: PRM da Intel (Gen7) + driver i915 do Linux
// v4.19 (`intel_uncore.c`, `intel_ringbuffer.c`, `i915_reg.h`) usados
// como especificacao/receita — ver `docs/i915-hd2500-pesquisa.md` e
// `docs/i915-gen7-workarounds.md`. Nada do codigo do Linux foi copiado.
//
// **O que so prova no PC real:** o QEMU nao emula a HD 2500 — sem
// `8086:0152` no PCI, `init()` devolve -1 ("ausente") e o resto do
// sistema segue normal (virtio-gpu). Toda a prova de GPU (passos
// 1-4) acontece no gabicnt-2, pelo pendrive.

use crate::drivers::pci;
use crate::{serial_write_num, serial_write_str};

/// Vendor/device da HD 2500 (Ivy Bridge GT1 desktop).
pub const PCI_VENDOR_INTEL: u16 = 0x8086;
pub const PCI_DEVICE_HD2500: u16 = 0x0152;

/// Slots das janelas MMIO (ver `paging::map_mmio_window_n`):
/// 0 = virtio-gpu, 1 = xHCI (ja usados).
pub const MMIO_SLOT_BAR0: usize = 2;
pub const MMIO_SLOT_GTT_TABLE: usize = 3;
pub const MMIO_SLOT_APERTURE: usize = 4;

/// Registradores de ForceWake (Gen7, `i915_reg.h` v4.19).
/// Sequencia do Linux v4.19 (`intel_uncore_fw_domains_init`, IVB):
/// zera FORCEWAKE, faz posting-read do ECOBUS, tenta o MT
/// (FORCEWAKE_MT + ack); se o ECOBUS nao tiver o bit MT_ENABLE,
/// cai para o FORCEWAKE simples. O valor escrito e sempre o
/// masked-enable do bit do kernel: `(1<<16)|1 = 0x00010001`.
pub const FORCEWAKE: u32 = 0xA18C;
pub const FORCEWAKE_MT: u32 = 0xA188;
pub const FORCEWAKE_ACK: u32 = 0x130090;
pub const FORCEWAKE_MT_ACK: u32 = 0x130040;
pub const ECOBUS: u32 = 0xA180;
pub const FORCEWAKE_MT_ENABLE: u32 = 1 << 5;
pub const FORCEWAKE_KERNEL: u32 = 1 << 0;
/// `WaRsForcewakeWaitTC0`: esperar o GT thread entrar em C0.
pub const GEN6_GT_THREAD_STATUS_REG: u32 = 0x13805c;
pub const GEN6_GT_THREAD_STATUS_CORE_MASK: u32 = 0x7;

/// GTT: o registrador PGTBL_CTL traz o endereco fisico da tabela
/// global nos bits [31:12] (`PGTBL_ADDRESS_LO_MASK 0xfffff000`).
pub const PGTBL_CTL: u32 = 0x02020;
pub const PGTBL_ER: u32 = 0x02024;

/// Tamanho da BAR 0 (MMIO) esperado: 4 MB.
pub const BAR0_SIZE: u64 = 0x40_0000;

/// Estado global do driver (escrito so no `init()`, single-thread).
static mut PRESENT: bool = false;
static mut MMIO_VA: u64 = 0;
static mut BAR0_PHYS: u64 = 0;
static mut BAR2_PHYS: u64 = 0;
static mut APERTURE_SIZE: u64 = 0;
static mut GTT_TABLE_VA: u64 = 0;
static mut GTT_TABLE_PHYS: u64 = 0;
static mut DEVICE_ID: u16 = 0;
static mut DEVICE_REV: u8 = 0;
static mut MT_FORCEWAKE: bool = false;

/// true depois de `init()` com sucesso (probe + GTT + ring OK).
pub fn present() -> bool {
    unsafe { PRESENT }
}

/// VA base da BAR 0 (MMIO). 0 se o driver nao subiu.
pub fn mmio_va() -> u64 {
    unsafe { MMIO_VA }
}

/// Tamanho da aperture (BAR 2), em bytes. 0 se o driver nao subiu.
pub fn aperture_size() -> u64 {
    unsafe { APERTURE_SIZE }
}

/// Endereco fisico da BAR 2 (aperture/GTTADR). 0 se nao subiu.
pub fn bar2_phys() -> u64 {
    unsafe { BAR2_PHYS }
}

/// VA da tabela GTT (PTEs). 0 se o driver nao subiu.
pub fn gtt_table_va() -> u64 {
    unsafe { GTT_TABLE_VA }
}

/// Device ID PCI lido (0x0152 esperado).
pub fn device_id() -> u16 {
    unsafe { DEVICE_ID }
}

/// Revisao PCI lida (reg 0x08).
pub fn device_rev() -> u8 {
    unsafe { DEVICE_REV }
}

/// Leitura/escrita MMIO (32 bits, volatil). So chamar com o driver
/// presente e o ForceWake segurado (no init) — fora do init, os
/// registradores do GT podem nao responder.
pub fn mmio_read32(off: u32) -> u32 {
    unsafe { core::ptr::read_volatile((MMIO_VA + off as u64) as *const u32) }
}

pub fn mmio_write32(off: u32, v: u32) {
    unsafe { core::ptr::write_volatile((MMIO_VA + off as u64) as *mut u32, v) }
}

/// Escreve um registrador "masked" (16 bits altos = mascara):
/// o valor ja vem calculado (ex.: tabelas de WA), escrita direta.
pub fn mmio_write_masked(off: u32, v: u32) {
    mmio_write32(off, v);
}

/// Espera `(read32(reg) & mask) == value`, ate `max_polls` leituras.
/// O teto e em polls, nao em ms (mesmo padrao do xHCI: o PIT pode
/// ainda nao estar contando no init). Retorna true se a condicao
/// foi satisfeita.
fn wait_bit(reg: u32, mask: u32, value: u32, max_polls: u32) -> bool {
    let mut i = 0u32;
    while i < max_polls {
        if mmio_read32(reg) & mask == value {
            return true;
        }
        core::hint::spin_loop();
        i += 1;
    }
    false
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

/// Tamanho de uma BAR (probe padrao PCI: salva, escreve 0xFFFFFFFF,
/// le a mascara, restaura). Retorna 0 se a BAR nao existe.
fn bar_size(bus: u8, dev: u8, func: u8, idx: u8) -> u64 {
    let reg = 0x10 + idx * 4;
    let orig_lo = pci::read32(bus, dev, func, reg);
    let is64 = orig_lo & 4 != 0;
    let orig_hi = if is64 && idx < 5 {
        pci::read32(bus, dev, func, reg + 4)
    } else {
        0
    };
    pci::write32(bus, dev, func, reg, 0xFFFF_FFFF);
    let mask_lo = pci::read32(bus, dev, func, reg);
    let size = if is64 && idx < 5 {
        pci::write32(bus, dev, func, reg + 4, 0xFFFF_FFFF);
        let mask_hi = pci::read32(bus, dev, func, reg + 4);
        pci::write32(bus, dev, func, reg + 4, orig_hi);
        let mask64 = ((mask_hi as u64) << 32) | ((mask_lo & 0xFFFF_FFF0) as u64);
        0u64.wrapping_sub(mask64)
    } else {
        let mask32 = mask_lo & 0xFFFF_FFF0;
        0u32.wrapping_sub(mask32) as u64
    };
    pci::write32(bus, dev, func, reg, orig_lo);
    size
}

/// Acorda o GT (ForceWake). Segue o Linux v4.19 para IVB (ver
/// consts acima). Retorna true se o GT respondeu (MT ou simples).
/// So chamar no init (single-thread, sem preempcao aqui).
fn forcewake_get() -> bool {
    // Reseta os registradores de forcewake Gen6 e faz o posting-read
    // do ECOBUS antes de decidir o modo (o ECOBUS so responde certo
    // com o GT acordado — por isso o Linux tenta o MT primeiro).
    mmio_write32(FORCEWAKE, 0);
    let _ = mmio_read32(ECOBUS);
    mmio_write32(FORCEWAKE_MT, (FORCEWAKE_KERNEL << 16) | FORCEWAKE_KERNEL);
    if wait_bit(FORCEWAKE_MT_ACK, FORCEWAKE_KERNEL, FORCEWAKE_KERNEL, 1_000_000)
    {
        let ecobus = mmio_read32(ECOBUS);
        if ecobus & FORCEWAKE_MT_ENABLE != 0 {
            unsafe { MT_FORCEWAKE = true; }
        }
    }
    if !unsafe { MT_FORCEWAKE } {
        mmio_write32(FORCEWAKE, (FORCEWAKE_KERNEL << 16) | FORCEWAKE_KERNEL);
        if !wait_bit(FORCEWAKE_ACK, FORCEWAKE_KERNEL, FORCEWAKE_KERNEL, 1_000_000)
        {
            return false;
        }
    }
    // WaRsForcewakeWaitTC0 (snb,ivb,hsw,bdw,vlv): esperar o GT
    // thread entrar em C0 — sem isso leituras esporadicas voltam 0.
    let _ = wait_bit(
        GEN6_GT_THREAD_STATUS_REG,
        GEN6_GT_THREAD_STATUS_CORE_MASK,
        0,
        1_000_000,
    );
    true
}

/// Solta o ForceWake (masked-disable do bit do kernel).
fn forcewake_put() {
    let reg = if unsafe { MT_FORCEWAKE } {
        FORCEWAKE_MT
    } else {
        FORCEWAKE
    };
    mmio_write32(reg, FORCEWAKE_KERNEL << 16);
}

/// Inicializa o driver i915 (passos 1-4).
///
/// Retorna 0 = tudo OK (probe + GTT + ring + batch vazio),
/// -1 = GPU ausente (sem `8086:0152` no PCI — esperado no QEMU),
/// -2 = GPU presente mas algum passo falhou (ver log serial).
/// Nunca trava o boot: todo wait tem teto e o erro so desliga o
/// driver (o VESA 2D continua).
pub fn init() -> i32 {
    serial_write_str("Fase 12 - i915: ");
    let (bus, dev, func) = match pci::find(PCI_VENDOR_INTEL, PCI_DEVICE_HD2500) {
        Some(bdf) => bdf,
        None => {
            serial_write_str("ausente\n");
            return -1;
        }
    };
    let id = pci::read32(bus, dev, func, 0);
    let dev_id = (id >> 16) as u16;
    let rev = pci::read8(bus, dev, func, 0x08);
    unsafe {
        DEVICE_ID = dev_id;
        DEVICE_REV = rev;
    }
    // Liga MEM + BUS_MASTER no command (0x04) se o BIOS nao ligou.
    let cmd = pci::read16(bus, dev, func, 0x04);
    if cmd & 0x0006 != 0x0006 {
        pci::write16(bus, dev, func, 0x04, cmd | 0x0006);
    }
    let bar0 = pci::bar_address(bus, dev, func, 0);
    let bar2 = pci::bar_address(bus, dev, func, 2);
    let bar0_size = bar_size(bus, dev, func, 0);
    let mut aper = bar_size(bus, dev, func, 2);
    // Sanidade da aperture: potencia de 2 entre 64 MB e 512 MB.
    // Fora disso, cai para 256 MB (o valor da HD 2500) e avisa.
    if aper < 0x0400_0000 || aper > 0x2000_0000 || aper & (aper - 1) != 0 {
        serial_write_str("aperture estranha (0x");
        log_hex(aper);
        serial_write_str("), usando 256 MB\nFase 12 - i915: ");
        aper = 0x1000_0000;
    }
    unsafe {
        BAR0_PHYS = bar0;
        BAR2_PHYS = bar2;
        APERTURE_SIZE = aper;
    }
    serial_write_str("HD 2500 8086:0152 rev ");
    serial_write_num(rev as usize);
    serial_write_str(" BAR0=0x");
    log_hex(bar0);
    serial_write_str(" (");
    serial_write_num((bar0_size / 0x100000) as usize);
    serial_write_str(" MB) BAR2=0x");
    log_hex(bar2);
    serial_write_str(" (");
    serial_write_num((aper / 0x100000) as usize);
    serial_write_str(" MB)\n");

    // Mapeia a BAR 0 (MMIO, 4 MB) na janela 2.
    let mmio = crate::paging::map_mmio_window_n(bar0, MMIO_SLOT_BAR0);
    if mmio == 0 {
        serial_write_str("Fase 12 - i915: sem janela MMIO p/ BAR0\n");
        return -2;
    }
    unsafe { MMIO_VA = mmio; }

    // Passo 1: ForceWake do GT.
    if !forcewake_get() {
        serial_write_str("Fase 12 - i915: ForceWake TIMEOUT\n");
        return -2;
    }
    serial_write_str("Fase 12 - i915: ForceWake OK (");
    serial_write_str(if unsafe { MT_FORCEWAKE } { "MT" } else { "simples" });
    serial_write_str(")\n");

    // Passo 2: GTT — le o PGTBL_CTL (tabela programada pelo BIOS)
    // e mapeia a tabela na janela 3.
    let pgtbl = mmio_read32(PGTBL_CTL);
    let table_phys = (pgtbl & 0xFFFF_F000) as u64;
    let pgtbl_er = mmio_read32(PGTBL_ER);
    if table_phys == 0 {
        serial_write_str("Fase 12 - i915: PGTBL_CTL sem tabela\n");
        forcewake_put();
        return -2;
    }
    let table_va = crate::paging::map_mmio_window_n(table_phys, MMIO_SLOT_GTT_TABLE);
    if table_va == 0 {
        serial_write_str("Fase 12 - i915: sem janela MMIO p/ tabela GTT\n");
        forcewake_put();
        return -2;
    }
    unsafe {
        GTT_TABLE_PHYS = table_phys;
        GTT_TABLE_VA = table_va;
    }
    serial_write_str("Fase 12 - i915: GTT tabela=0x");
    log_hex(table_phys);
    serial_write_str(" PGTBL_ER=0x");
    log_hex(pgtbl_er as u64);
    serial_write_str("\n");
    let alloc_base = crate::drivers::i915_gtt::init(table_va, table_phys, aper);
    serial_write_str("Fase 12 - i915: GTT pronta, alocador a partir de GGTT 0x");
    log_hex(alloc_base);
    serial_write_str("\n");

    // Prova do passo 2: escrever um valor via GTTADR (BAR 2) e ler
    // de volta pela RAM — prova que a traducao GTT funciona.
    if !crate::drivers::i915_gtt::test_aperture(bar2) {
        serial_write_str("Fase 12 - i915: prova GTTADR FALHOU\n");
        forcewake_put();
        return -2;
    }
    serial_write_str("Fase 12 - i915: prova GTTADR OK\n");

    // Passo 3: GEM minimo (tabela de BOs; os ioctls vivem no drm.rs).
    crate::drivers::i915_gem::init();

    // Passo 4: ring RCS + batch vazio (primeira prova de execucao).
    match crate::drivers::i915_exec::init() {
        Ok(()) => {
            serial_write_str("Fase 12 - i915: RCS executou batch vazio (seqno ");
            serial_write_num(crate::drivers::i915_exec::seqno() as usize);
            serial_write_str(", head 0x");
            log_hex(crate::drivers::i915_exec::head() as u64);
            serial_write_str(")\n");
        }
        Err(e) => {
            serial_write_str("Fase 12 - i915: ring RCS FALHOU (");
            serial_write_num(e as usize);
            serial_write_str(")\n");
            forcewake_put();
            return -2;
        }
    }

    forcewake_put();
    unsafe { PRESENT = true; }
    serial_write_str("Fase 12 - i915: OK\n");
    0
}
