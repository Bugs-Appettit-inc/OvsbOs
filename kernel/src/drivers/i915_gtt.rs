// OvsbOS ORRA - GTT/GGTT da HD 2500 (Gen7) — Fase 12, passo 2.
//
// A GGTT e uma tabela unica de PTEs de 32 bits em RAM (endereco
// fisico em PGTBL_CTL, bits [31:12]); cada PTE traduz 1 pagina de
// 4 KB do espaco virtual da GPU (a aperture, BAR 2) para 1 pagina
// fisica de RAM (memoria UMA — a GPU nao tem VRAM propria).
//
// Formato do PTE Gen6/7 (`i915_reg.h` v4.19):
//   bit 0     = VALID
//   bits 2:1  = cache: 01 = UNCACHED, 10 = CACHE_LLC, 11 = CACHE_L3_LLC
//   bits 31:12 = endereco fisico da pagina (ADDR_ENCODE)
// O MVP mapeia tudo UNCACHED: mais lento, mas sem risco de
// incoerencia de cache entre CPU e GPU (o LLC-cached e trabalho
// do passo 6+, com flush certo).
//
// O BIOS ja programa a tabela e usa o comeco da aperture para o
// display (stolen memory + framebuffer VESA). O alocador de GGTT
// comeca acima do maior PTE usado pelo BIOS (varredura da tabela
// no `init()`), para nunca pisar no display.
//
// **TLB da GTT:** a GPU guarda traducoes em cache; reutilizar um
// endereco GGTT com outro PA exige invalidar a TLB (INSTPM /
// GFX_TLB_INVALIDATE_EXPLICIT). O MVP nao precisa disso nos
// passos 1-4: a TLB e invalidada no init do ring (passo 4) e a
// GPU so le PTEs quando executa (passo 6, que invalida antes de
// cada submit). Mapear/desmapear fora de submit nao exige
// invalidacao — ver `docs/i915-hd2500-pesquisa.md` §2.2.

use crate::{serial_write_num, serial_write_str};

/// PTE Gen6/7.
pub const PTE_VALID: u32 = 0x0000_0001;
pub const PTE_UNCACHED: u32 = 0x0000_0002;
pub const PTE_CACHE_LLC: u32 = 0x0000_0004;
pub const PTE_CACHE_L3_LLC: u32 = 0x0000_0006;
pub const PTE_ADDR_MASK: u32 = 0xFFFF_F000;

/// Numero maximo de faixas livres do alocador de GGTT.
const MAX_FREE: usize = 32;

static mut TABLE_VA: u64 = 0;
static mut TABLE_PHYS: u64 = 0;
static mut APERTURE: u64 = 0;
static mut NPTE: usize = 0;
static mut ALLOC_BASE: u64 = 0;
/// Faixas livres (inicio GGTT, tamanho), em bytes.
static mut FREE: [(u64, u64); MAX_FREE] = [(0, 0); MAX_FREE];
static mut FREE_N: usize = 0;

/// Tamanho da aperture em bytes (0 antes do init).
pub fn aperture() -> u64 {
    unsafe { APERTURE }
}

/// Endereco fisico da tabela GTT (PGTBL_CTL).
pub fn table_phys() -> u64 {
    unsafe { TABLE_PHYS }
}

/// Base GGTT do alocador (primeiro endereco livre p/ BOs).
pub fn alloc_base() -> u64 {
    unsafe { ALLOC_BASE }
}

/// Bytes livres na aperture (p/ GEM_GET_APERTURE).
pub fn free_total() -> u64 {
    unsafe {
        let mut total = 0u64;
        for i in 0..FREE_N {
            total += FREE[i].1;
        }
        total
    }
}

fn pte_read(idx: usize) -> u32 {
    unsafe { core::ptr::read_volatile((TABLE_VA as *const u32).add(idx)) }
}

fn pte_write(idx: usize, v: u32) {
    unsafe { core::ptr::write_volatile((TABLE_VA as *mut u32).add(idx), v) }
}

/// Inicializa a GTT: guarda a tabela, varre os PTEs para achar o
/// maior endereco usado pelo BIOS e arma o alocador acima dele.
/// Devolve a base GGTT do alocador.
pub fn init(table_va: u64, table_phys: u64, aperture_size: u64) -> u64 {
    unsafe {
        TABLE_VA = table_va;
        TABLE_PHYS = table_phys;
        APERTURE = aperture_size;
        NPTE = (aperture_size / 4096) as usize;
        // Varre a tabela: o BIOS deixa os PTEs do display/stolen
        // no comeco da aperture; o maior usado marca o fim dele.
        let mut highest: u64 = 0;
        for i in 0..NPTE {
            if pte_read(i) & PTE_VALID != 0 {
                highest = i as u64;
            }
        }
        // Base do alocador: 1 MB acima do fim do uso do BIOS,
        // com piso de 16 MB (o display VESA usa no max ~3 MB).
        let mut base = (highest + 1) * 4096;
        base = (base + 0xF_FFFF) & !0xF_FFFF;
        if base < 0x100_0000 {
            base = 0x100_0000;
        }
        ALLOC_BASE = base;
        FREE[0] = (base, aperture_size - base);
        FREE_N = 1;
        serial_write_str("Fase 12 - i915: GTT BIOS usa ate GGTT 0x");
        // log_hex local (sem depender do i915.rs).
        log_hex((highest + 1) * 4096);
        serial_write_str(", ");
        serial_write_num(NPTE);
        serial_write_str(" PTEs\n");
        base
    }
}

/// Aloca `npages` paginas contiguas de GGTT (first-fit) e escreve
/// os PTEs apontando para `pa_base` (fisicamente contiguo).
/// Devolve o offset GGTT, ou None se nao houver espaco.
pub fn map_pages(pa_base: usize, npages: usize) -> Option<u64> {
    if npages == 0 {
        return None;
    }
    let bytes = (npages as u64) * 4096;
    unsafe {
        for i in 0..FREE_N {
            let (start, len) = FREE[i];
            if len >= bytes {
                let ggtt = start;
                // Escreve os PTEs (UNCACHED | VALID).
                let mut pa = pa_base as u32;
                let mut idx = (ggtt / 4096) as usize;
                for _ in 0..npages {
                    pte_write(idx, (pa & PTE_ADDR_MASK) | PTE_UNCACHED | PTE_VALID);
                    pa = pa.wrapping_add(4096);
                    idx += 1;
                }
                // Consome a faixa (split).
                if len == bytes {
                    for j in i..FREE_N - 1 {
                        FREE[j] = FREE[j + 1];
                    }
                    FREE_N -= 1;
                } else {
                    FREE[i] = (start + bytes, len - bytes);
                }
                return Some(ggtt);
            }
        }
    }
    None
}

/// Desmapeia `npages` paginas a partir de `ggtt` (zera os PTEs) e
/// devolve a faixa para o alocador. Sem coalescing (o MVP cria
/// poucos BOs; fragmentacao e aceitavel ate o passo 6).
pub fn unmap(ggtt: u64, npages: usize) {
    if npages == 0 {
        return;
    }
    unsafe {
        let mut idx = (ggtt / 4096) as usize;
        for _ in 0..npages {
            pte_write(idx, 0);
            idx += 1;
        }
        let bytes = (npages as u64) * 4096;
        if FREE_N < MAX_FREE {
            FREE[FREE_N] = (ggtt, bytes);
            FREE_N += 1;
        }
        // Se a lista lotou, a faixa vaza (o espaco GGTT nao volta)
        // — so acontece com > 32 faixas livres simultaneas.
    }
}

/// Prova do passo 2: escrever um valor via GTTADR (a janela da
/// aperture, BAR 2) e ler de volta pela RAM. Aloca 1 pagina de
/// backing, mapeia na GGTT, escreve 4 dwords pela aperture e
/// confere na RAM. Devolve true se a traducao GTT funciona.
/// `bar2_phys` e o endereco fisico da BAR 2.
pub fn test_aperture(bar2_phys: u64) -> bool {
    let pa = crate::addrspace::frame_alloc_contig(1);
    if pa == 0 {
        return false;
    }
    let ggtt = match map_pages(pa, 1) {
        Some(g) => g,
        None => {
            crate::addrspace::frame_free_contig(pa, 1);
            return false;
        }
    };
    // Mapeia uma fatia de 4 MB da aperture contendo o GGTT (janela 4).
    let aper_phys = bar2_phys + ggtt;
    let va = crate::paging::map_mmio_window_n(
        aper_phys,
        crate::drivers::i915::MMIO_SLOT_APERTURE,
    );
    let mut ok = va != 0;
    if ok {
        // Escreve pela aperture...
        unsafe {
            core::ptr::write_volatile(va as *mut u32, 0xDEAD_BEEF);
            core::ptr::write_volatile((va + 4) as *mut u32, 0x1234_5678);
            core::ptr::write_volatile((va + 4092) as *mut u32, 0xA5A5_A5A5);
        }
        // ...e le de volta pela RAM (backing).
        let ram = crate::addrspace::phys_to_virt(pa) as *const u32;
        unsafe {
            let a = core::ptr::read_volatile(ram);
            let b = core::ptr::read_volatile(ram.add(1));
            let c = core::ptr::read_volatile(ram.add(1023));
            ok = a == 0xDEAD_BEEF && b == 0x1234_5678 && c == 0xA5A5_A5A5;
            if !ok {
                serial_write_str("Fase 12 - i915: GTTADR leu 0x");
                log_hex(a as u64);
                serial_write_str(" 0x");
                log_hex(b as u64);
                serial_write_str(" 0x");
                log_hex(c as u64);
                serial_write_str(" (esperado deadbeef 12345678 a5a5a5a5)\n");
            }
        }
    }
    unmap(ggtt, 1);
    crate::addrspace::frame_free_contig(pa, 1);
    ok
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
