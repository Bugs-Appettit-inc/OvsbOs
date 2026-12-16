// OvsbOS ORRA - PCI (Fase 4).
//
// Acesso ao espaco de configuracao PCI via portas 0xCF8/0xCFC
// (mecanismo #1), porte de virtio_gpu.c do Redondo. Usado pelo
// driver virtio-gpu para encontrar o dispositivo e ler as BARs e a
// lista de capabilities do transporte VirtIO-PCI moderno.

use core::arch::asm;

fn outl(port: u16, value: u32) {
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
    }
}

fn inl(port: u16) -> u32 {
    let value: u32;
    unsafe {
        asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags));
    }
    value
}

pub fn read32(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    let addr: u32 = 0x8000_0000
        | ((bus as u32) << 16)
        | ((dev as u32) << 11)
        | ((func as u32) << 8)
        | ((reg & 0xFC) as u32);
    outl(0xCF8, addr);
    inl(0xCFC)
}

pub fn read8(bus: u8, dev: u8, func: u8, reg: u8) -> u8 {
    let v = read32(bus, dev, func, reg & 0xFC);
    (v >> ((reg & 3) * 8)) as u8
}

pub fn read16(bus: u8, dev: u8, func: u8, reg: u8) -> u16 {
    let v = read32(bus, dev, func, reg & 0xFC);
    (v >> ((reg & 2) * 8)) as u16
}

pub fn write32(bus: u8, dev: u8, func: u8, reg: u8, value: u32) {
    let addr: u32 = 0x8000_0000
        | ((bus as u32) << 16)
        | ((dev as u32) << 11)
        | ((func as u32) << 8)
        | ((reg & 0xFC) as u32);
    outl(0xCF8, addr);
    outl(0xCFC, value);
}

/// Escreve 16 bits no espaco de configuracao (read-modify-write do
/// dword, para nao tocar no registrador vizinho — ex.: escrever so
/// o command (0x04) sem limpar bits do status (0x06)).
pub fn write16(bus: u8, dev: u8, func: u8, reg: u8, value: u16) {
    let aligned = reg & 0xFC;
    let cur = read32(bus, dev, func, aligned);
    let shift = (reg & 2) * 8;
    let mask = !(0xFFFFu32 << shift);
    let new = (cur & mask) | ((value as u32) << shift);
    write32(bus, dev, func, aligned, new);
}

/// Um dispositivo PCI presente (p/ o /sys, Fase 6 item 29).
#[derive(Clone, Copy)]
pub struct PciDev {
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
    pub vendor: u16,
    pub device: u16,
    /// Classe (base<<16 | sub<<8 | prog-if), do reg 0x08.
    pub class: u32,
}

/// Varre o barramento 0 (funcao 0 de cada device — os dispositivos
/// do QEMU sao funcao unica; multifuncao nao e enumerado) e copia
/// os presentes p/ `out` (ate out.len()). Devolve quantos foram
/// copiados. Ordem crescente de device (estavel entre boots com o
/// mesmo QEMU).
pub fn scan_bus0(out: &mut [PciDev]) -> usize {
    let mut n = 0usize;
    for dev in 0..32u8 {
        if n >= out.len() {
            break;
        }
        let id = read32(0, dev, 0, 0);
        if (id & 0xFFFF) == 0xFFFF {
            continue;
        }
        let class = read32(0, dev, 0, 0x08);
        out[n] = PciDev {
            bus: 0,
            dev,
            func: 0,
            vendor: (id & 0xFFFF) as u16,
            device: (id >> 16) as u16,
            class,
        };
        n += 1;
    }
    n
}

/// Procura um dispositivo por vendor/device. Retorna (bus, dev, func).
pub fn find(vendor: u16, device: u16) -> Option<(u8, u8, u8)> {
    for bus in 0..256u32 {
        for dev in 0..32u32 {
            for func in 0..8u32 {
                let id = read32(bus as u8, dev as u8, func as u8, 0);
                if (id & 0xFFFF) == 0xFFFF {
                    continue;
                }
                if (id & 0xFFFF) as u16 == vendor && (id >> 16) as u16 == device {
                    return Some((bus as u8, dev as u8, func as u8));
                }
            }
        }
    }
    None
}

/// Procura um dispositivo por classe (base/subclasse/prog-if, do
/// registrador de classe em 0x08: bits 31:24 classe base, 23:16
/// subclasse, 15:8 prog-if). Retorna (bus, dev, func) do primeiro.
/// Fase 5 item 17: o xHCI e achado por classe 0x0C0330 (USB/xHCI)
/// em vez de vendor/device — vale p/ qemu-xhci (1b36:000d), NEC
/// (1033:0194) e Intel PCH (8086:1e31) sem listar cada um.
pub fn find_by_class(base: u8, sub: u8, prog_if: u8) -> Option<(u8, u8, u8)> {
    for bus in 0..256u32 {
        for dev in 0..32u32 {
            for func in 0..8u32 {
                let id = read32(bus as u8, dev as u8, func as u8, 0);
                if (id & 0xFFFF) == 0xFFFF {
                    continue;
                }
                let class = read32(bus as u8, dev as u8, func as u8, 0x08);
                if ((class >> 24) & 0xFF) as u8 == base
                    && ((class >> 16) & 0xFF) as u8 == sub
                    && ((class >> 8) & 0xFF) as u8 == prog_if
                {
                    return Some((bus as u8, dev as u8, func as u8));
                }
            }
        }
    }
    None
}

/// Endereco base de uma BAR (idx 0..5), com a parte alta se for 64-bit.
pub fn bar_address(bus: u8, dev: u8, func: u8, idx: u8) -> u64 {
    let reg = 0x10 + idx * 4;
    let low = read32(bus, dev, func, reg);
    let mut bar = (low & 0xFFFF_FFF0) as u64;
    if (low & 4) != 0 && idx < 5 {
        let high = read32(bus, dev, func, reg + 4);
        bar |= (high as u64) << 32;
    }
    bar
}
