// OvsbOS ORRA - Kernel Rust - Paging (paginação).
//
// As tabelas de paginação 4 níveis são montadas pelo `boot.asm` na seção
// `.paging` (PML4 -> PDP -> PD, identidade de 1 GB com páginas de 2 MB) e a
// paginação já vem ativa (`CR0.PG = 1`, `CR3` = PML4). Este módulo não cria
// nem recarrega tabelas: ele **verifica** a cadeia montada pelo bootstrap e
// responde se um endereço está coberto pelo mapeamento identidade.
//
// **Caminho do Código:** `src/kernel/paging.rs`
// **Depende de:** [main.rs](main.rs), `boot.asm` (símbolos `pml4_table` etc.)
// **É dependência de:** [memory.rs](memory.rs) (o heap precisa estar mapeado)

use core::arch::asm;

/// Tamanho de uma entrada de tabela de página (8 bytes).
pub const ENTRY_SIZE: usize = 8;

/// Flags de uma entrada de página 2 MB:
/// `present | read/write | user | page-size (PS)`.
pub const PTE_PRESENT: u64 = 0x0001;
pub const PTE_RW: u64 = 0x0002;
pub const PTE_USER: u64 = 0x0004;
/// Bit PS de uma **PDE** que mapeia página de 2 MB: é o bit 7 (0x80), não o
/// bit 11 — o `boot.asm` monta as entradas da PD com `0x87`.
pub const PTE_PS: u64 = 0x0080;

/// Tamanho de uma tabela de página completa (512 entradas × 8 bytes).
pub const TABLE_SIZE: usize = 512 * ENTRY_SIZE;

/// Tamanho do mapeamento identidade (1 GB, 512 páginas de 2 MB).
pub const IDENTITY_SIZE: usize = 0x4000_0000;

// Tabelas montadas pelo `boot.asm` (seção `.paging`). Os endereços NÃO são
// fixos: o linker posiciona `.paging` conforme o layout, então são lidos dos
// símbolos exportados pelo assembly em vez de constantes hardcoded.
extern "C" {
    pub static pml4_table: u64;
    pub static pdp_table: u64;
    pub static pd_table: u64;
}

/// Endereço da PML4 (símbolo do `boot.asm`).
pub fn pml4_table_addr() -> usize {
    core::ptr::addr_of!(pml4_table) as usize
}

/// Endereço da PDP (símbolo do `boot.asm`).
pub fn pdp_table_addr() -> usize {
    core::ptr::addr_of!(pdp_table) as usize
}

/// Endereço da PD (símbolo do `boot.asm`).
pub fn pd_table_addr() -> usize {
    core::ptr::addr_of!(pd_table) as usize
}

/// Lê o endereço físico da PML4 ativa (CR3).
pub fn pml4_address() -> u64 {
    let value: u64;
    unsafe {
        asm!("mov {0}, cr3", out(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}

/// Verifica se um endereço está alinhado a página de 4 KB.
pub fn is_page_aligned(addr: usize) -> bool {
    addr & 0xFFF == 0
}

/// Verifica se um endereço está dentro do mapeamento identidade (1 GB).
pub fn is_in_identity_map(addr: usize) -> bool {
    addr < IDENTITY_SIZE
}

/// Confere a cadeia PML4 -> PDP -> PD montada pelo `boot.asm`.
///
/// Retorna `false` se o CR3 não apontar para a PML4 esperada, se alguma
/// entrada de topo estiver ausente/incorreta, ou se a PD não cobrir a
/// identidade com páginas de 2 MB e flags `0x87`. Só leitura.
pub fn verify_page_tables() -> bool {
    if pml4_address() as usize != pml4_table_addr() {
        return false;
    }

    // Entradas de topo da cadeia (identity map cobre os primeiros 512 blocos
    // de 2 MB, indexados a partir da entrada 0 de cada tabela).
    let pml4 = pml4_table_addr() as *const u64;
    let pdp_entry = unsafe { *pml4 };
    if pdp_entry & PTE_PRESENT == 0 || (pdp_entry & !0xFFF) as usize != pdp_table_addr() {
        return false;
    }

    let pdp = pdp_table_addr() as *const u64;
    let pd_entry = unsafe { *pdp };
    if pd_entry & PTE_PRESENT == 0 || (pd_entry & !0xFFF) as usize != pd_table_addr() {
        return false;
    }

    // PD: 512 entradas de 2 MB cobrindo 0..IDENTITY_SIZE com flags 0x87
    // (Present | R/W | User | PS). A CPU seta Accessed (0x20) e Dirty (0x40)
    // nas entradas já usadas — mascarar esses dois bits na comparação.
    let pd = pd_table_addr() as *const u64;
    for i in 0..TABLE_SIZE / ENTRY_SIZE {
        let entry = unsafe { *pd.add(i) };
        let expected = (i as u64) * 0x20_0000 | PTE_PRESENT | PTE_RW | PTE_USER | PTE_PS;
        if entry & !0x60 != expected {
            return false;
        }
    }
    true
}

/// Verifica se o intervalo `start..end` está integralmente coberto pelo
/// mapeamento identidade. É a checagem que garante que o alocador de heap
/// pode escrever na região `.heap`.
pub fn range_is_mapped(start: usize, end: usize) -> bool {
    start < end && is_page_aligned(start) && is_in_identity_map(end)
}

/// Tabela PD extra (4 KiB, alinhada) do bloco [3 GB, 4 GB) (PDP
/// indice 3). E a janela fixa do framebuffer VBE/DISPI: o endereco
/// FISICO do fb varia por hardware (QEMU std 0xFD000000, HD 2500
/// depende da aperture/stolen memory), entao ele e mapeado sempre
/// na VA `FB_WINDOW_VA`, com paginas de 2 MB USER — kernel e
/// userspace (splash/X) enxergam o mesmo endereco em qualquer
/// maquina, e todos os AddrSpaces compartilham esta PD via PDP[3]
/// (ver `addrspace::sync_high_identity_windows`).
#[repr(C, align(4096))]
struct AlignedTable([u64; 512]);

static mut PD_HIGH: AlignedTable = AlignedTable([0; 512]);

/// VA fixa da janela do framebuffer VBE/DISPI (PDP indice 3).
pub const FB_WINDOW_VA: usize = 0xC000_0000;
/// Tamanho da janela do fb (32 MB: cobre 1920x1080x4 com folga de
/// pitch; o teto do mmap de /dev/fb0 continua sendo o do virtio).
pub const FB_WINDOW_SIZE: usize = 32 * 1024 * 1024;

fn invlpg(va: usize) {
    unsafe {
        asm!("invlpg [{}]", in(reg) va, options(nostack, preserves_flags));
    }
}

fn reload_cr3() {
    unsafe {
        let cr3: u64;
        asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags));
        asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
    }
}

/// Mapeia `len` bytes a partir de `va_start` (identidade, VA==PA), em
/// paginas de 2 MB com flags Present|RW|User|PS (0x87). Retorna false
/// se o intervalo nao estiver alinhado a 2 MB ou precisar de um bloco
/// de 1 GB sem PD (so o PDP indice 3 tem PD_HIGH; o indice 0 ja existe
/// no bootstrap). O framebuffer nao usa mais isto — ele vai p/ a
/// janela fixa de `map_framebuffer` (o endereco fisico varia).
pub fn map_2mb_range(va_start: usize, len: usize) -> bool {
    const PAGE_2MB: usize = 0x20_0000;
    if va_start & (PAGE_2MB - 1) != 0 || len == 0 || len & (PAGE_2MB - 1) != 0 {
        return false;
    }
    let pdp_idx = (va_start >> 30) & 0x1FF;
    if pdp_idx != 0 && pdp_idx != 3 {
        return false;
    }
    if pdp_idx == 3 {
        let pdp = pdp_table_addr() as *mut u64;
        let pd_high = core::ptr::addr_of!(PD_HIGH) as usize;
        unsafe {
            if *pdp.add(3) == 0 {
                *pdp.add(3) = (pd_high as u64) | 0x07;
            }
        }
    }
    let mut va = va_start;
    let end = va_start + len;
    while va < end {
        let pd_idx = (va >> 21) & 0x1FF;
        let entry = (va as u64) | PTE_PRESENT | PTE_RW | PTE_USER | PTE_PS;
        unsafe {
            if pdp_idx == 0 {
                let pd = pd_table_addr() as *mut u64;
                *pd.add(pd_idx) = entry;
            } else {
                PD_HIGH.0[pd_idx] = entry;
            }
        }
        invlpg(va);
        va += PAGE_2MB;
    }
    reload_cr3();
    true
}

/// Mapeia o framebuffer fisico (`phys`, `len` bytes) na janela fixa
/// `FB_WINDOW_VA` e devolve a VA do primeiro byte do fb (com o
/// offset dentro da pagina de 2 MB preservado), ou None se nao
/// couber na janela. Paginas de 2 MB Present|RW|User|PS: o fb e a
/// excecao explicita de memoria compartilhada com o userspace.
///
/// BUG REAL 2026-12-13 (PC real + QEMU `-vga std`): o fb era mapeado
/// identidade no endereco fisico (0xFD000000 no QEMU) so no PD do
/// bootstrap, e o `addrspace_new` copiava o ponteiro da PD_HIGH p/
/// `pml4[3]` em vez de `pdp[3]` — nenhum processo enxergava o fb:
/// splash e Xfbdev morriam com SIGSEGV escrevendo em 0xFD000000 e a
/// tela ficava no padrao de teste/cursor. Com a janela fixa +
/// PDP[3] compartilhado (sync abaixo), o fb aparece em todos os
/// espacos, inclusive nos criados antes do `vesa::init` (PID 1).
pub fn map_framebuffer(phys: u64, len: usize) -> Option<usize> {
    const PAGE_2MB: u64 = 0x20_0000;
    if phys == 0 || len == 0 {
        return None;
    }
    let base = phys & !(PAGE_2MB - 1);
    let offset = (phys - base) as usize;
    let mapped_len = (offset + len + (PAGE_2MB as usize) - 1) & !((PAGE_2MB as usize) - 1);
    if mapped_len > FB_WINDOW_SIZE {
        return None;
    }
    let pdp = pdp_table_addr() as *mut u64;
    let pd_high = core::ptr::addr_of!(PD_HIGH) as usize;
    unsafe {
        let cur = *pdp.add(3);
        if cur == 0 {
            *pdp.add(3) = (pd_high as u64) | 0x07;
        } else if (cur & !0xFFF) as usize != pd_high {
            return None; // PDP[3] ja e de outra tabela: nao sobrescrever
        }
        let mut i = 0usize;
        while i * (PAGE_2MB as usize) < mapped_len {
            PD_HIGH.0[i] = (base + (i as u64) * PAGE_2MB)
                | PTE_PRESENT
                | PTE_RW
                | PTE_USER
                | PTE_PS;
            invlpg(FB_WINDOW_VA + i * (PAGE_2MB as usize));
            i += 1;
        }
    }
    reload_cr3();
    // Propaga o PDP[3] p/ os espacos ja criados (PID 1 nasce antes
    // dos drivers — mesmo padrao do sync_mmio_windows).
    crate::addrspace::sync_high_identity_windows();
    Some(FB_WINDOW_VA + offset)
}

/// Numero maximo de janelas MMIO de 4 MB (slots 0..7): entradas da PD
/// 496..511, VA 0x3E000000..0x40000000. Cada janela sacrifica 4 MB do
/// topo do mapa identidade de 1 GB; os frames continuam acessiveis
/// via physmap (ver `addrspace::sync_mmio_windows`).
pub const MMIO_WINDOW_SLOTS: usize = 8;
/// Primeira entrada da PD usada por janelas MMIO (slot 7).
pub const MMIO_WINDOW_PD_FIRST: usize = 496;

/// Janela MMIO do Redondo (virtio_gpu.c `map_mmio`): mapeia 4 MB de MMIO
/// fisico (ex.: BAR do virtio-gpu, acima de 1 GB) nas entradas 510/511 da
/// PD do primeiro GB, VA 0x3FC00000. Retorna a VA correspondente a `phys`,
/// ou `phys` direto se ele ja estiver abaixo de 1 GB (identidade).
pub fn map_mmio_window(phys: u64) -> u64 {
    map_mmio_window_slot(phys, 0)
}

/// Segunda janela MMIO (Fase 5 item 17, xHCI): mesmas regras da
/// primeira, mas nas entradas 508/509 da PD, VA 0x3F800000. A primeira
/// janela ja pertence ao virtio-gpu (o driver guarda a VA no init e
/// usa depois — remapear a janela por baixo dele apontaria o GPU p/
/// a BAR do xHCI). As duas janelas sacrificam 4 MB do topo da RAM
/// no mapa identidade (0x3F800000..0x40000000); os frames continuam
/// acessiveis via physmap e pelas tabelas dos processos.
pub fn map_mmio_window2(phys: u64) -> u64 {
    map_mmio_window_slot(phys, 1)
}

/// Janela MMIO generica (Fase 12, driver i915): mapeia 4 MB de MMIO
/// fisico no slot `slot` (0..MMIO_WINDOW_SLOTS) e devolve a VA
/// correspondente a `phys` (ou `phys` direto se < 1 GB). Slots 0 e 1
/// sao os de cima (virtio-gpu, xHCI); o i915 usa 2 = BAR 0 (MMIO),
/// 3 = tabela GTT e 4 = fatia da aperture (BAR 2). Retorna 0 se o
/// slot nao existe ou `phys` == 0.
pub fn map_mmio_window_n(phys: u64, slot: usize) -> u64 {
    map_mmio_window_slot(phys, slot)
}

fn map_mmio_window_slot(phys: u64, slot: usize) -> u64 {
    if slot >= MMIO_WINDOW_SLOTS {
        return 0;
    }
    // slot N: entradas (510 - 2N)/(511 - 2N), VA 0x3FC00000 - N*4 MB.
    // (slot 0 -> 510/511, 0x3FC00000; slot 1 -> 508/509, 0x3F800000.)
    let entry = 510usize - 2 * slot;
    let window_va = 0x3FC0_0000u64 - (slot as u64) * 0x40_0000;
    if phys == 0 {
        return 0;
    }
    if phys < 0x4000_0000 {
        return phys;
    }
    let base = phys & !0x1F_FFFFu64;
    unsafe {
        let pd = pd_table_addr() as *mut u64;
        *pd.add(entry) = base | 0x83; // Present|RW|PS, kernel-only
        *pd.add(entry + 1) = (base + 0x20_0000) | 0x83;
    }
    // Propaga p/ os espacos ja criados (o PID 1 nasce antes dos
    // drivers — ver `addrspace::sync_mmio_windows`): sem isso o
    // espaco velho guarda a entrada identidade (RAM) e o MMIO some.
    crate::addrspace::sync_mmio_windows();
    invlpg((window_va + (phys - base)) as usize);
    // Invalida as duas bases da janela no TLB do espaco atual
    // (o sync pode ter remapado um espaco que esta rodando agora).
    invlpg(window_va as usize);
    invlpg((window_va + 0x20_0000) as usize);
    window_va + (phys & 0x1F_FFFF)
}
