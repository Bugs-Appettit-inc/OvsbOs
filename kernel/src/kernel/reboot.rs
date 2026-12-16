// OvsbOS ORRA - reboot/poweroff (Fase 6 item 28).
//
// Syscall Linux reboot(2) = 169: o init (PID 1) desliga/reinicia o
// sistema de forma limpa — o init ja matou os servicos e deu sync;
// aqui so falta a acao de hardware. O handler (compat/linux, 169)
// valida as magics e despacha p/ ca.
//
// Mecanismos (o ACPI de verdade e o item 18 do roadmap — aqui so o
// essencial p/ desligar no QEMU):
// - RB_AUTOBOOT: reset via controlador de teclado 8042 (outb 0x64,
//   0xFE — pulse reset). Funciona no QEMU e no hardware real.
// - RB_POWER_OFF: ACPI S5 via PM1a_CNT_BLK (0x4004 no QEMU pc,
//   valor (SLP_TYP=7 << 10) | SLP_EN = 0x3C00) e, como reserva, a
//   porta de shutdown do Bochs (0xB004, 0x2000). O endereco 0x4004
//   esta fixo p/ o QEMU pc — o item 18 (ACPI) vai ler o PM1a do
//   FADT. Empirico (2026-12-07): o QEMU 8.2.2 IGNOROU o 0xB004
//   (Boot C falhou, caiu no halt) — o S5 e o caminho que funciona.
// - RB_HALT_SYSTEM: para a CPU (cli + hlt em loop); o QEMU continua
//   rodando, o sistema so nao executa mais nada.

use core::arch::asm;

/// Comandos do reboot(2) (Linux, include/uapi/linux/reboot.h).
pub const RB_AUTOBOOT: u32 = 0x1234567;
pub const RB_HALT_SYSTEM: u32 = 0xcdef0123;
pub const RB_POWER_OFF: u32 = 0x4321fedc;
pub const RB_ENABLE_CAD: u32 = 0x89abcdef;
pub const RB_DISABLE_CAD: u32 = 0;

/// Magics do reboot(2) (Linux, include/uapi/linux/reboot.h — valores
/// do mainline; o glibc passa MAGIC2 = 0x67227496).
pub const LINUX_REBOOT_MAGIC1: u32 = 0xfee1dead;
pub const LINUX_REBOOT_MAGIC2: u32 = 0x67227496;
pub const LINUX_REBOOT_MAGIC2A: u32 = 0x85072211;
pub const LINUX_REBOOT_MAGIC2B: u32 = 0x16041998;
pub const LINUX_REBOOT_MAGIC2C: u32 = 0x20112000;
/// Magic2 extra: o musl que compila o BusyBox do initramfs passa
/// 0x28121969 (nascimento do Linus, DDMMYYYY) em vez do mainline
/// 0x67227496 — provado por objdump no reboot() do BusyBox
/// (mov $0x28121969,%esi antes do syscall 169). Aceito p/
/// compatibilidade: o `reboot -f` do st precisa funcionar.
pub const LINUX_REBOOT_MAGIC2D: u32 = 0x28121969;

#[inline]
unsafe fn outb(port: u16, value: u8) {
    asm!(
        "out dx, al",
        in("dx") port,
        in("al") value,
        options(nomem, nostack, preserves_flags)
    );
}

#[inline]
unsafe fn outw(port: u16, value: u16) {
    asm!(
        "out dx, ax",
        in("dx") port,
        in("ax") value,
        options(nomem, nostack, preserves_flags)
    );
}

#[inline]
unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    asm!(
        "in ax, dx",
        in("dx") port,
        out("ax") value,
        options(nomem, nostack, preserves_flags)
    );
    value
}

/// Para a CPU para sempre (halt). Usado como fim de linha quando o
/// mecanismo de desligamento nao surtiu efeito.
fn halt_forever() -> ! {
    loop {
        unsafe {
            asm!("cli; hlt", options(nomem, nostack, preserves_flags));
        }
    }
}

/// PM1a_CNT_BLK (ACPI) lido do PMBA do PIIX4/PIIX3 ACPI (PCI
/// 00:01.3, config 0x40). O QEMU pc usa 0x4004, mas ler do hardware
/// e o certo — o valor fixo 0x4004 nao desligava nada (Boot C).
/// Cai p/ 0x4004 se o dispositivo nao for achado.
fn pm1a_cnt_blk() -> Option<u16> {
    // PIIX4 ACPI = 0x8086:0x7113; PIIX3 ACPI = 0x8086:0x7000.
    // PMBA: config 0x40, 32 bits. (No QEMU o PMBA lido e 0x600 —
    // suspeito; o 0x4004 fixo tambem e tentado no poweroff.)
    let dev = crate::drivers::pci::find(0x8086, 0x7113)
        .or_else(|| crate::drivers::pci::find(0x8086, 0x7000));
    if let Some((bus, dev, func)) = dev {
        let pmba32 = crate::drivers::pci::read32(bus, dev, func, 0x40);
        let pmba = (pmba32 & 0xFFFE) as u16;
        if pmba != 0 {
            return Some(pmba + 4);
        }
    }
    // Sem PIIX (PC real Panther Point): NAO cair no 0x4004 fixo —
    // la essa porta e de outro dispositivo qualquer e o SLP_TYP=7
    // e do QEMU, nao do _S5 da maquina. Poweroff real precisa do
    // FADT/_S5 (item ACPI); ate la, halt honesto em vez de escrita
    // em porta arbitraria.
    None
}

/// Executa o desligamento/reinicio. NUNCA retorna.
///
/// Sincroniza o ext2 antes (best-effort: o init ja deu sync(), mas o
/// reboot direto pelo BusyBox nao passa pelo init).
pub(crate) fn reboot_hw(cmd: u32) -> ! {
    // O flush e global (Fase 8 item 34): o disco e um so, mesmo que
    // o processo que pediu o reboot tenha desmontado o /home no
    // namespace dele — outro namespace pode ainda ter o FS montado.
    if crate::ext2::mounted_global() {
        let _ = crate::ext2::sync();
    }
    crate::serial_write_str("[REBOOT] cmd=");
    crate::serial_write_num(cmd as usize);
    crate::serial_write_str("\n");
    match cmd {
        RB_AUTOBOOT => {
            // Reset via 8042 (pulse reset): o QEMU reinicia o guest
            // (SeaBIOS/GRUB rodam de novo e a ISO boota outra vez).
            unsafe {
                outb(0x64, 0xFE);
            }
            // Se o reset nao aconteceu (hardware estranho), nao volta:
            // para a CPU em vez de voltar p/ um sistema meio-morto.
            halt_forever();
        }
        RB_POWER_OFF => {
            // ACPI S5 (soft-off) via PM1a_CNT_BLK lido do PIIX
            // (QEMU pc). Read-modify-write p/ preservar SCI_EN.
            // Sem PIIX: pula p/ a reserva/halt (ver pm1a_cnt_blk).
            for pm1a in pm1a_cnt_blk().into_iter() {
                unsafe {
                    let cur = inw(pm1a);
                    let val = (cur & 0xC3FF) | (7 << 10) | (1 << 13);
                    outw(pm1a, val);
                }
                for _ in 0..500_000 {
                    core::hint::spin_loop();
                }
            }
            // Reserva: porta de shutdown do Bochs (QEMU). Empirico:
            // o QEMU 8.2.2 ignorou essa porta (2026-12-07), mas o
            // Bochs e alguns hosts a honram.
            unsafe {
                outw(0xB004, 0x2000);
            }
            for _ in 0..1_000_000 {
                core::hint::spin_loop();
            }
            crate::serial_write_str("[REBOOT] poweroff ignorado pelo host, halt\n");
            halt_forever();
        }
        RB_HALT_SYSTEM => halt_forever(),
        _ => halt_forever(),
    }
}
