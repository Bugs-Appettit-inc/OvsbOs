// OvsbOS ORRA - Espacos de endereco por processo (Fase 1, item 1 do ROADMAP).
//
// Desenho (2026-12-06, roadmap/fase1-addrspace):
//
//   - Cada processo tem seu proprio PML4 (CR3 por processo). O fork COPIA
//     todas as paginas de usuario do pai para frames novos (COPIA TOTAL,
//     nao COW): simples e obviamente correto; o COW e o proximo passo e
//     se encaixa no handler de #PF de usuario (ver syscall::isr_default).
//     Threads (clone CLONE_VM) COMPARTILHAM o AddrSpace do lider (refcount).
//   - Metade do kernel compartilhada em todos os espacos: imagem do kernel
//     + heap, stacks de kernel, MMIO, VBE fb — paginas de 2 MB copiadas do
//     PD do bootstrap, com o bit USER LIMPO (0x83): o usuario nao le nem
//     escreve no kernel. Excecao explicita: o framebuffer (SCANOUT_PIXELS),
//     mapeado USER|SHARED no processo que faz mmap de /dev/fb0.
//   - Metade do usuario por processo (paginas de 4 KB, USER): segmentos ELF,
//     stack (VA fixa 0x04000000), arena mmap/brk (0x05000000, 48 MB),
//     slots ET_DYN + binarios altos (0x10000000..0x40000000).
//   - Physmap: toda a RAM fisica (0..1 GB) mapeada em VA alta
//     (0xFFFF800000000000 + PA, paginas de 2 MB, supervisor) em TODOS os
//     espacos. E como o kernel acessa frames arbitrarios (zerar, copiar no
//     fork, carregar ELF, acessar backing de memfd/BO) sem trocar de CR3.
//   - Alocador de frames: bitmap sobre a RAM (do mapa Multiboot2, tipo 1),
//     0..1 GB (limite do mapa identidade/physmap). Frames sao zerados na
//     alocacao quando vao para o usuario (mmap/brk sao zerados por definicao).
//   - A arena anonima (mmap/brk) e POR PROCESSO (bump + tabela de blocos no
//     AddrSpace). O que era global em anon.rs virou metodos aqui; anon.rs
//     guarda so os pools memfd (backing em frames, compartilhado por
//     mapeamento explicito).
//
// O que o fork copia vs compartilha: o bit PTE_SHARED (bit 9) nas PTEs de
// usuario marca paginas compartilhadas (fb, memfd, BO DRM). No fork elas
// sao mapeadas com os MESMOS frames no filho; as demais sao copiadas para
// frames novos. O passeio das tabelas (walk) e a fonte da verdade — nao ha
// lista separada de mapeamentos.
//
// Restricoes que este modulo assume (documentadas, nao verificadas em
// runtime): o PD do bootstrap so e modificado antes da criacao do primeiro
// AddrSpace (map_mmio_window/map_2mb_range rodam no init dos drivers);
// `with_space` nao pode ceder a CPU (o closure nao chama scheduler()).
//
// **Caminho do Codigo:** `src/kernel/addrspace.rs`
// **Depende de:** [paging.rs](paging.rs) (simbolos do bootstrap),
//   [memory.rs](memory.rs) (`__heap_end`, fim da imagem do kernel)
// **E dependencia de:** [process.rs](process.rs) (PCB.addrspace, fork,
//   scheduler), [syscall.rs](syscall.rs) (mmap/brk/munmap, execve,
//   user_range_ok, isr_default), [anon.rs](anon.rs) (arena/memfd),
//   [elf.rs](../../compat/linux/elf.rs) (load/spawn).

use alloc::boxed::Box;
use core::arch::asm;
use spin::Mutex;

// ---- Constantes de paginacao ----

pub const PAGE_SIZE: usize = 4096;
const PAGE_MASK: usize = PAGE_SIZE - 1;

/// Base do physmap: PA `p` <-> VA `PHYSMAP_BASE + p` (0..2 GB).
pub const PHYSMAP_BASE: usize = 0xFFFF_8000_0000_0000;

/// CR3 do bootstrap (PML4 montado pelo boot.asm). Guardado no init;
/// fallback p/ o execve falhado sem espaco antigo (nao acontece — todo
/// processo de usuario tem espaco — mas e o unico CR3 valido que o
/// kernel conhece alem dos espacos de processo).
static mut BOOTSTRAP_CR3: usize = 0;

/// CR3 do bootstrap (0 antes do physmap_init).
pub fn bootstrap_cr3() -> usize {
    unsafe { BOOTSTRAP_CR3 }
}
const PHYSMAP_PML4_IDX: usize = 256;

const PTE_PRESENT: u64 = 0x001;
const PTE_RW: u64 = 0x002;
const PTE_USER: u64 = 0x004;
const PTE_PS: u64 = 0x080;
/// Bit 9 (livre p/ o SO): pagina compartilhada entre processos (fb, memfd,
/// BO DRM). No fork, mapeia-se o MESMO frame no filho em vez de copiar.
pub const PTE_SHARED: u64 = 0x200;
/// Bit 63 (NX): pagina nao-executavel (EFER.NXE ligado em star::init).
pub const PTE_NX: u64 = 1u64 << 63;
/// Mascara do frame fisico numa PTE (bits 12..51). Extrair frame
/// com `& !0xFFF` inclui o NX (bit 63) e gera PA nao-canonico no
/// physmap — #GP no fork_copy_page (medido no boot com mprotect).
pub const PTE_FRAME_MASK: u64 = 0x000F_FFFF_FFFF_F000;
/// Flags p/ paginas de usuario comuns (presente, escrita, user).
pub const PTE_USER_FLAGS: u64 = PTE_PRESENT | PTE_RW | PTE_USER;
/// Flags p/ paginas de usuario compartilhadas (fb/memfd/BO).
pub const PTE_SHARED_FLAGS: u64 = PTE_USER_FLAGS | PTE_SHARED;
/// Flags p/ paginas de 2 MB do kernel (presente, escrita, PS, supervisor).
const PTE_KERNEL_2MB: u64 = PTE_PRESENT | PTE_RW | PTE_PS;
/// Flags p/ entrada intermediaria de tabela (presente, escrita, user —
/// o bit USER nas intermediarias precisa estar ligado p/ o acesso de
/// usuario chegar ate a PTE; a permissao final vem da PTE).
const PTE_TABLE_FLAGS: u64 = PTE_PRESENT | PTE_RW | PTE_USER;
/// Flags p/ entrada intermediaria do physmap (supervisor).
const PTE_TABLE_KERN: u64 = PTE_PRESENT | PTE_RW;

// ---- Layout do espaco de usuario (por processo, < 1 GB) ----

/// Stack de usuario: VA fixa, 8 MB, mesmos VAs em todos os processos.
/// 8 MB (padrao do Linux) — o compilador de shaders do Mesa usa
/// frames de ~72 KB (ex.: backward_inter_shader_code_motion), que
/// estouravam a stack antiga de 64 KB (segfault do egl-test em
/// 2026-12-06, rip 0x36573a17). A faixa 0x04000000-0x04800000 nao
/// colide com a arena mmap/brk (0x05000000).
pub const USER_STACK_VA: usize = 0x0400_0000;
pub const USER_STACK_SIZE: usize = 0x800000;
/// Arena mmap/brk por processo: 48 MB (mesma faixa da antiga arena global).
pub const USER_ARENA_BASE: usize = 0x0500_0000;
pub const USER_ARENA_SIZE: usize = 48 * 1024 * 1024;
/// Teto do VA de usuario: 2 GB. A arena escalavel (ver abaixo) usa a
/// faixa [1 GB, 2 GB); o loader de ELF continua limitado a < 1 GB
/// (elf.rs `vaddr_ok`) e o `user_range_ok` usa este teto.
pub const USER_VA_LIMIT: usize = 0x8000_0000;
/// Janelas de VA da arena mmap/brk por processo (arena escalavel,
/// docs/arena-escalavel.md). W0 e a janela historica [0x05000000,
/// 0x08000000) (48 MB); W1 e a extensao [0x40000000, 0x80000000)
/// (1 GB, segundo PD do espaco — PDP[1]). O espaco < 1 GB esta
/// LOTADO (stack, arena, imagem do kernel, 24 slots ET_DYN, arena
/// de kstacks, MMIO): nao ha como crescer a arena sem subir p/ 2 GB.
/// Frames so sao comprometidos sob demanda (map_anon por pagina):
/// reservar 1 GB de VA nao custa RAM; processo pequeno nao
/// desperdicia nada. O bump pula de janela quando a atual esgota.
pub const USER_ARENA_WINDOWS: [(usize, usize); 2] = [
    (USER_ARENA_BASE, USER_ARENA_BASE + USER_ARENA_SIZE),
    (0x4000_0000, 0x8000_0000),
];
/// Maximo de blocos da arena por processo. 1024 (era 256): o X
/// mapeia muitas fontes/pixmaps e a tabela cheia deixava blocos sem
/// rastreio (munmap virava no-op). Custo: o AddrSpace cresce ~18 KB
/// (e alocado no heap via Box::new_zeroed e liberado pelo reaper).
const MAX_ARENA_BLOCKS: usize = 1024;

// ---- Alocador de frames ----

/// RAM coberta pelo alocador: 2 GB (limite do mapa identidade/physmap).
/// 1 GB nao bastava: o Surf (~160 MB) + NetworkProcess (~170 MB) +
/// WebProcess (~180 MB) + desktop, com o fork do g_spawn copiando o
/// Surf inteiro (COPIA TOTAL, sem COW), esgotavam o pool de 1 GB —
/// o load do WebProcess falhava no ultimo segmento com free_frames=0
/// (run11, 2026-12-11). O QEMU do harness ja roda com -m 2048, entao
/// a RAM existe; o kernel e que nao a usava.
const FRAME_RAM_SIZE: usize = 0x8000_0000;
const FRAME_COUNT: usize = FRAME_RAM_SIZE / PAGE_SIZE; // 524288
const BITMAP_WORDS: usize = FRAME_COUNT / 64; // 8192

struct FrameAlloc {
    /// bit 1 = em uso/reservado, 0 = livre.
    bitmap: [u64; BITMAP_WORDS],
    total_free: usize,
    /// Cursor next-fit (evita revarrer o bitmap do zero a cada alloc).
    hint: usize,
}

static FRAMES: Mutex<FrameAlloc> = Mutex::new(FrameAlloc {
    bitmap: [u64::MAX; BITMAP_WORDS],
    total_free: 0,
    hint: 0,
});

/// Physmap instalado? Falso ate `physmap_init()` (o `range_mapped` cai
/// para a checagem antiga — mapa identidade — enquanto for falso).
static mut PHYSMAP_READY: bool = false;
/// PAs das tabelas do physmap (compartilhadas por todos os espacos).
static mut PHYSMAP_PDP_PA: usize = 0;
static mut PHYSMAP_PD_PA: usize = 0;

// Fim da imagem do kernel (fim do .heap): frames comecam depois daqui.
extern "C" {
    static __heap_end: u8;
}

pub(crate) fn kernel_end() -> usize {
    (core::ptr::addr_of!(__heap_end) as usize + PAGE_MASK) & !PAGE_MASK
}

fn align_up(v: usize, a: usize) -> usize {
    (v + a - 1) & !(a - 1)
}

/// Marca frames livres no bitmap para o intervalo [base, base+len).
fn mark_free(alloc: &mut FrameAlloc, base: usize, len: usize) {
    if len == 0 {
        return;
    }
    let first = base / PAGE_SIZE;
    let last = (base + len - 1) / PAGE_SIZE;
    let mut i = first;
    while i <= last && i < FRAME_COUNT {
        let w = i / 64;
        let b = i % 64;
        if alloc.bitmap[w] & (1u64 << b) != 0 {
            alloc.bitmap[w] &= !(1u64 << b);
            alloc.total_free += 1;
        }
        i += 1;
    }
}

/// Marca os frames de [base, base+len) como em uso (reservados),
/// tirando-os do pool livre se tiverem sido marcados livres.
fn mark_reserved(alloc: &mut FrameAlloc, base: usize, len: usize) {
    if len == 0 {
        return;
    }
    let first = base / PAGE_SIZE;
    let last = (base + len - 1) / PAGE_SIZE;
    let mut i = first;
    while i <= last && i < FRAME_COUNT {
        let w = i / 64;
        let b = i % 64;
        if alloc.bitmap[w] & (1u64 << b) == 0 {
            alloc.bitmap[w] |= 1u64 << b;
            alloc.total_free -= 1;
        }
        i += 1;
    }
}

/// Marca [lo, hi) como livre, exceto as regioes reservadas do kernel:
/// a imagem [0x08000000, kend) e a arena de stacks de kernel
/// [0x18000000, 0x18200000). (A heap esta dentro da imagem.) A arena
/// de stacks e mapeada identidade pelo bootstrap (VA == PA, paginas
/// de 2 MB — ver `is_kernel_pd_index`): sem o corte, o alocador
/// entregava frames da arena como paginas de usuario e a copia do
/// fork/execve zerava o topo da stack de kernel de outro processo
/// (FRAME-CORRUPT, bug 2026-12-06: pid 6 apos o xkbcomp, frame
/// [0x8001365, 0, 0x400c938, 0x246, 0x63020a] virando
/// [0x8000000, 0, 0, 0, 0] — o alocador tinha chegado a 0x0E000000
/// depois de ~148 MB alocados; a arena era 0x0E000000 na epoca, foi
/// para 0x18000000 em 2026-12-13, ver docs/i915-layout-fix.md).
fn mark_free_except(alloc: &mut FrameAlloc, lo: usize, hi: usize, kend: usize) {
    const STACK_LO: usize = 0x1800_0000;
    const STACK_HI: usize = 0x1820_0000;
    let mut cur = lo;
    // Intervalos reservados, em ordem crescente.
    let reserved = [(0x0800_0000usize, kend), (STACK_LO, STACK_HI)];
    for (s, e) in reserved {
        if cur < s && hi > s {
            mark_free(alloc, cur, s - cur);
            cur = e;
        } else if cur >= s && cur < e {
            cur = e;
        }
        if cur >= hi {
            return;
        }
    }
    if cur < hi {
        mark_free(alloc, cur, hi - cur);
    }
}

/// Inicializa o alocador a partir do mapa de memoria Multiboot2 (tag 6).
/// Intervalos usaveis: tipo 1, dentro de [1 MB, 2 GB), fora da imagem do
/// kernel [0x08000000, kernel_end) e fora da arena de stacks
/// [0x18000000, 0x18200000) (ver `mark_free_except`). Sem tag valida,
/// cai para o intervalo inteiro (com os mesmos cortes) e avisa no serial.
pub fn frame_init(mb_info: usize) {
    let mut alloc = FRAMES.lock();
    let kend = kernel_end();
    let mut found = false;
    if mb_info >= 4096 {
        let total = unsafe { *(mb_info as *const u32) } as usize;
        let mut off = 8usize;
        // Mesmo teto do vesa::multiboot_fb (a reserva abaixo aceita
        // ate 1 MiB; aqui 64 KiB): total
        // absurdo (info corrompida/GRUB diferente) nao pode fazer
        // o parser andar pela memoria ate achar um ty==0.
        while total >= 8 && total <= 65536 && off + 8 <= total {
            let ty = unsafe { *(mb_info as *const u32).add(off / 4) };
            let size = unsafe { *(mb_info as *const u32).add(off / 4 + 1) } as usize;
            if ty == 0 || size < 8 {
                break;
            }
            if ty == 6 && size >= 16 {
                let entry_size = unsafe { *(mb_info as *const u32).add(off / 4 + 2) } as usize;
                if entry_size >= 24 {
                    let n = (size - 16) / entry_size;
                    let mut i = 0;
                    while i < n {
                        let e = mb_info + off + 16 + i * entry_size;
                        let base = unsafe { *(e as *const u64) } as usize;
                        let len = unsafe { *(e as *const u64).add(1) } as usize;
                        let ety = unsafe { *(e as *const u32).add(4) };
                        if ety == 1 {
                            // Intersecta com [1 MB, 2 GB) e corta as
                            // regioes reservadas do kernel (imagem +
                            // arena de stacks — ver mark_free_except).
                            let lo = core::cmp::max(base, 0x10_0000);
                            let hi = core::cmp::min(
                                base.saturating_add(len),
                                FRAME_RAM_SIZE,
                            );
                            if lo < hi {
                                mark_free_except(&mut alloc, lo, hi, kend);
                                found = true;
                            }
                        }
                        i += 1;
                    }
                }
            }
            off += (size + 7) & !7;
        }
    }
    if !found {
        crate::serial_write_str("[ADDRSPACE] sem mapa Multiboot2: assumindo RAM [1MB,2GB)\n");
        mark_free_except(&mut alloc, 0x10_0000, 0x0800_0000, kend);
        mark_free_except(&mut alloc, kend, FRAME_RAM_SIZE, kend);
    }
    // Reserva as paginas da info Multiboot2: as tags (framebuffer,
    // mapa de memoria) sao lidas DEPOIS daqui (vesa::init roda apos
    // o spawn do PID 1), e o alocador entrega os frames mais baixos
    // primeiro — a info do GRUB vive em ~0x1389F0 no QEMU e era
    // zerada como tabela de paginas de um processo antes do
    // vesa::init le-la (`mb_info total=0`, sem tag fb: no QEMU std
    // o DISPI mascarava, no PC real nao havia fb nenhum e a tela
    // ficava no cursor do GRUB — bug 2026-12-13).
    if mb_info >= 4096 {
        let total = unsafe { *(mb_info as *const u32) } as usize;
        if (8..=1024 * 1024).contains(&total) {
            mark_reserved(&mut alloc, mb_info, total);
        }
    }
    crate::serial_write_str("[ADDRSPACE] frames livres: ");
    crate::serial_write_num(alloc.total_free);
    crate::serial_write_str(" (");
    crate::serial_write_num(alloc.total_free * PAGE_SIZE / (1024 * 1024));
    crate::serial_write_str(" MB)\n");
}

/// Aloca um frame. Retorna o PA ou 0.
pub fn frame_alloc() -> usize {
    let mut alloc = FRAMES.lock();
    let mut i = alloc.hint;
    let mut n = 0;
    while n < BITMAP_WORDS {
        let w = alloc.bitmap[i];
        if w != u64::MAX {
            let bit = (!w).trailing_zeros() as usize;
            alloc.bitmap[i] |= 1u64 << bit;
            alloc.hint = i;
            alloc.total_free -= 1;
            return (i * 64 + bit) * PAGE_SIZE;
        }
        i = (i + 1) % BITMAP_WORDS;
        n += 1;
    }
    0
}

/// Aloca `n` frames FISICAMENTE CONTIGUOS (p/ DMA: backing de BO virgl,
/// pools memfd). Retorna o PA do primeiro ou 0.
pub fn frame_alloc_contig(n: usize) -> usize {
    if n == 0 || n > FRAME_COUNT {
        return 0;
    }
    let mut alloc = FRAMES.lock();
    let mut run = 0usize;
    let mut run_start = 0usize;
    let mut i = 0usize;
    while i < FRAME_COUNT {
        if alloc.bitmap[i / 64] & (1u64 << (i % 64)) == 0 {
            if run == 0 {
                run_start = i;
            }
            run += 1;
            if run == n {
                let mut j = run_start;
                while j < run_start + n {
                    alloc.bitmap[j / 64] |= 1u64 << (j % 64);
                    j += 1;
                }
                alloc.total_free -= n;
                alloc.hint = run_start / 64;
                return run_start * PAGE_SIZE;
            }
        } else {
            run = 0;
        }
        i += 1;
    }
    0
}

/// Libera um frame.
pub fn frame_free(pa: usize) {
    if pa == 0 || pa >= FRAME_RAM_SIZE || pa & PAGE_MASK != 0 {
        return;
    }
    let mut alloc = FRAMES.lock();
    let i = pa / PAGE_SIZE;
    if alloc.bitmap[i / 64] & (1u64 << (i % 64)) != 0 {
        alloc.bitmap[i / 64] &= !(1u64 << (i % 64));
        alloc.total_free += 1;
    }
}

/// Libera `n` frames contiguos a partir de `pa`.
pub fn frame_free_contig(pa: usize, n: usize) {
    let mut i = 0;
    while i < n {
        frame_free(pa + i * PAGE_SIZE);
        i += 1;
    }
}

/// Frames livres (diagnostico).
pub fn frame_free_count() -> usize {
    FRAMES.lock().total_free
}

/// Total de frames da RAM gerenciada (p/ o MemTotal do /proc/meminfo,
/// Fase 6 item 29). E o FRAME_COUNT fixo (2 GiB) — o kernel assume
/// `-m 2048` no QEMU (ver elf.rs, ET_DYN); com menos RAM o total
/// mente (o alocador nao sabe o tamanho real — sem e820).
pub fn frame_total_count() -> usize {
    FRAME_COUNT
}

/// VA do physmap para o PA dado (so apos `physmap_init`).
pub fn phys_to_virt(pa: usize) -> usize {
    PHYSMAP_BASE + pa
}

/// Zera um frame (via physmap).
pub fn zero_frame(pa: usize) {
    unsafe {
        core::ptr::write_bytes(phys_to_virt(pa) as *mut u8, 0, PAGE_SIZE);
    }
}

/// Copia um frame (via physmap). Origem e destino sao PAs.
pub fn copy_frame(dst_pa: usize, src_pa: usize) {
    unsafe {
        core::ptr::copy_nonoverlapping(
            phys_to_virt(src_pa) as *const u8,
            phys_to_virt(dst_pa) as *mut u8,
            PAGE_SIZE,
        );
    }
}

/// True se o frame (4 KB) esta todo zerado (via physmap). Usado no fork:
/// pagina zerada nao precisa ser copiada (o frame novo ja vem zerado).
fn frame_is_zero(pa: usize) -> bool {
    let p = phys_to_virt(pa) as *const u64;
    let mut i = 0;
    while i < PAGE_SIZE / 8 {
        if unsafe { *p.add(i) } != 0 {
            return false;
        }
        i += 1;
    }
    true
}

// ---- CR3 ----

pub fn read_cr3() -> usize {
    let v: usize;
    unsafe {
        asm!("mov {}, cr3", out(reg) v, options(nomem, nostack, preserves_flags));
    }
    v
}

pub fn load_cr3(cr3: usize) {
    unsafe {
        asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
    }
}

fn invlpg(va: usize) {
    unsafe {
        asm!("invlpg [{}]", in(reg) va, options(nostack, preserves_flags));
    }
}

/// Aloca um frame p/ tabela de paginas (zerado via physmap).
fn alloc_table() -> usize {
    let pa = frame_alloc();
    if pa != 0 {
        zero_frame(pa);
    }
    pa
}

// ---- Physmap ----

/// Constroi o physmap (PDP + 2 PDs com paginas de 2 MB cobrindo 0..2 GB) e
/// instala a entrada PML4[256] no PML4 do bootstrap. Depois disso o
/// kernel pode acessar qualquer frame via `phys_to_virt`. Deve rodar
/// antes da criacao do primeiro AddrSpace (e antes de qualquer
/// `alloc_table`, que zera via physmap).
pub fn physmap_init() {
    let pdp_pa = frame_alloc();
    let pd_pa = frame_alloc();
    let pd2_pa = frame_alloc();
    if pdp_pa == 0 || pd_pa == 0 || pd2_pa == 0 {
        crate::serial_write_str("[ADDRSPACE] FALHA: sem frames p/ physmap\n");
        loop {
            unsafe {
                asm!("cli; hlt", options(nomem, nostack, preserves_flags));
            }
        }
    }
    // PD: 512 entradas de 2 MB (identidade, supervisor). Preenchido via
    // VA identidade (o mapa do bootstrap ainda esta ativo e cobre 0..1GB).
    let pd = pd_pa as *mut u64;
    let mut i = 0;
    while i < 512 {
        unsafe {
            *pd.add(i) = ((i * 0x20_0000) as u64) | PTE_KERNEL_2MB;
        }
        i += 1;
    }
    // PD2: segundo GB (1..2 GB). Os 3 frames (pdp, pd, pd2) estao
    // abaixo de 1 GB (o alocador entrega os frames mais baixos
    // primeiro), entao a escrita via VA identidade continua valendo.
    let pd2 = pd2_pa as *mut u64;
    let mut i = 0;
    while i < 512 {
        unsafe {
            *pd2.add(i) = ((0x4000_0000 + i * 0x20_0000) as u64) | PTE_KERNEL_2MB;
        }
        i += 1;
    }
    // PDP[0] = PD, PDP[1] = PD2 (supervisor).
    let pdp = pdp_pa as *mut u64;
    unsafe {
        *pdp.add(0) = (pd_pa as u64) | PTE_TABLE_KERN;
        *pdp.add(1) = (pd2_pa as u64) | PTE_TABLE_KERN;
    }
    unsafe {
        PHYSMAP_PDP_PA = pdp_pa;
        PHYSMAP_PD_PA = pd_pa;
    }
    // Instala PML4[256] no PML4 do bootstrap e recarrega o CR3.
    let pml4 = crate::paging::pml4_table_addr() as *mut u64;
    unsafe {
        *pml4.add(PHYSMAP_PML4_IDX) = (pdp_pa as u64) | PTE_TABLE_KERN;
        PHYSMAP_READY = true;
        BOOTSTRAP_CR3 = read_cr3();
    }
    load_cr3(read_cr3());
    // Sanidade: le o primeiro qword da RAM via physmap (deve ser o
    // comeco do mapa identidade — nao valida o conteudo, so que o
    // mapeamento nao faulta).
    let probe = unsafe { *(phys_to_virt(0) as *const u64) };
    let _ = probe;
    crate::serial_write_str("[ADDRSPACE] physmap OK (PML4[256], 2 GB)\n");
}

pub fn physmap_ready() -> bool {
    unsafe { PHYSMAP_READY }
}

// ---- Passeio e manipulacao de tabelas (via physmap) ----

fn table_at(pa: usize) -> *mut u64 {
    phys_to_virt(pa) as *mut u64
}

fn pd_index(va: usize) -> usize {
    (va >> 21) & 0x1FF
}

fn pt_index(va: usize) -> usize {
    (va >> 12) & 0x1FF
}

/// PD idx da arena de stacks de kernel (0x18000000, 2 MB): em vez de
/// copiar a pagina de 2 MB do bootstrap (como os outros indices do
/// kernel), o `addrspace_new` monta uma PT com paginas de guarda nao
/// mapeadas (item 7 do roadmap).
const KSTACK_PD_IDX: usize = 192;

/// Regioes de 2 MB do PD baixo que pertencem ao kernel (copiadas do PD do
/// bootstrap com o bit USER limpo): 0..4 MB (low mem), 0x08000000..0x09000000
/// (imagem do kernel + heap — mesma exclusao do `vaddr_ok` do elf.rs),
/// 0x18200000.. (RAM livre apos a arena) e 0x3FC00000.. (janela MMIO).
/// A arena de stacks (idx 192, 0x18000000) NAO esta aqui: ela vira uma
/// PT propria no `addrspace_new` (guardas nao mapeadas).
fn is_kernel_pd_index(idx: usize) -> bool {
    // Metade do kernel (copiada do PD do bootstrap, USER limpo):
    // idx 1 = low mem (2..4 MB); 64..=PD(kernel_end-1) = imagem do
    // kernel + heap (0x08000000..kernel_end — .text/.rodata com o
    // initramfs, .bss, heap) + RAM livre ate o fim da imagem;
    // 508,509 = janela MMIO do xHCI (0x3F800000, item 17);
    // 510,511 = janela MMIO do virtio-gpu (0x3FC00000).
    // idx 192 (arena de stacks, 0x18000000) NAO entra aqui — vira PT
    // propria no `addrspace_new` (guardas nao mapeadas, item 7).
    // idx 0 (0..2 MB) e USUARIO: o Xfbdev tem base 0x400000 (o loader
    // mapeia os segmentos dele como PTs — ver load_segments). O resto
    // (2..63 = binarios baixos/stack/arena; acima de kernel_end..507
    // = ET_DYN) tambem e usuario (PT sob demanda, no primeiro
    // map_page). BUG REAL 2026-12-06: a lista antiga era (64..72) e
    // o heap (idx 100) e o .bss (idx 97..100) ficavam FORA — qualquer
    // acesso do kernel ao heap sob o CR3 de um processo faultava
    // (EXC vec=14 cr2=0xc946078 em loop, 60 mil vezes, e o desktop
    // nunca subia).
    // BUG REAL 2026-12-06 (item 17, USB): 508,509 ficavam FORA — o
    // primeiro acesso MMIO ao xHCI sob o CR3 de um processo (o avanco
    // do ERDP ao tratar o 1o evento apos o boot) faultava com EXC
    // vec=14 err=0x2 cr2=0x3f9b1038 em Ring 0 e o kernel parava no
    // `cli; hlt` do isr_default: so 1 report HID chegava e o poll do
    // xhci morria junto. A janela so existia no PD do bootstrap.
    // BUG REAL 2026-12-13 (Geany): o teto era fixo (64..128,
    // 0x08000000..0x10000000) e o Geany levou a imagem+heap p/
    // ~0x1713f000 (PD 184): .data/.bss/heap acima de 0x10000000 nao
    // eram copiados e o primeiro acesso sob o CR3 do processo novo
    // dava #PF em ring 0 (triple fault, sem panic). O teto agora
    // segue o kernel_end() e e travado antes da arena de stacks
    // (idx 192) — se o kernel crescer ate la, o link ja trava no
    // ASSERT de __bss_end (ver docs/i915-layout-fix.md).
    // Com /bin/java embutido (feature java-jey) o heap (96 MB apos
    // o BSS) passa da arena de kstacks: as regioes acima dela
    // tambem sao kernel e precisam estar no PD do processo, senao
    // o 1o acesso ao heap sob o CR3 do processo faulta em ring 0
    // (medido: EXC cr2=0x18200008 no boot com java). So o idx 192
    // (arena) fica fora, com PT propria de guardas.
    let kend_pd = ((kernel_end().saturating_sub(1)) >> 21).min(507);
    idx == 1 || ((64..=kend_pd).contains(&idx) && idx != KSTACK_PD_IDX) || idx >= 508
}

/// Re-sincroniza as entradas MMIO (PD 508..512: xHCI 508/509,
/// virtio-gpu 510/511) do PD do bootstrap em todos os espacos de
/// endereco ja criados.
///
/// BUG REAL 2026-12-13 (Fase 11, persistencia no pendrive): o PID 1
/// nasce em `spawn_elf` ANTES de `vesa::init`/`xhci::init` instalarem
/// as janelas MMIO no PD do bootstrap (`map_mmio_window_slot`), e o
/// `addrspace_new` COPIA o PD do bootstrap no instante da criacao.
/// Resultado: o PD do PID 1 guardava as entradas 508/509 IDENTIDADE
/// (RAM, 0x3F800000->0x3F800000) em vez do BAR do xHCI — todo acesso
/// MMIO sob o CR3 dele lia lixo da RAM e o doorbell ia p/ a RAM:
/// o HC nunca processava o CBW do BOT e o mount de /home no pendrive
/// morria em `bulk timeout` (o `dump_state` provou: `v2p(mmio) =
/// 0x3f9b0000`, identidade; `out_trb[3]` correto; event ring vazio).
/// A enumeracao funcionava porque roda no kmain (CR3 do bootstrap,
/// janela ja instalada) e o `usbtest` porque o execve cria espaco
/// novo DEPOIS do init — so o PID 1 (que nunca faz execve de novo)
/// ficava com o snapshot velho. O fix e propagar a instalacao da
/// janela p/ os espacos existentes na hora em que ela acontece
/// (`map_mmio_window_slot` chama aqui); espacos criados depois ja
/// copiam o PD com a janela. Sem travas: o boot e single-thread
/// aqui (escalonador parado ate `enter_userland`); o `physmap_ready`
/// e necessario p/ alcancar os PDs dos processos.
pub fn sync_mmio_windows() {
    if !physmap_ready() {
        return;
    }
    let boot_pd = crate::paging::pd_table_addr() as *const u64;
    crate::process::for_each_addrspace(|space| {
        let pd_pa = unsafe { (*space).pd_pa };
        if pd_pa == 0 {
            return;
        }
        let pd = phys_to_virt(pd_pa) as *mut u64;
        // Copia SO as entradas que sao janelas MMIO (nao-identidade):
        // as entradas de RAM do topo do primeiro GB continuam com o
        // bit USER do espaco do processo — copiar uma entrada
        // identidade com `& !PTE_USER` tiraria o acesso do userspace
        // a essa RAM. Uma entrada identidade e `idx*2 MB | 0x87`
        // (mascarando Accessed/Dirty, que a CPU seta sozinha); uma
        // janela e `base >= 1 GB | 0x83`, nunca igual a identidade.
        for idx in crate::paging::MMIO_WINDOW_PD_FIRST..512usize {
            let entry = unsafe { *boot_pd.add(idx) };
            let identity = (idx as u64) * 0x20_0000 | 0x87;
            if entry & !0x60 != identity {
                unsafe {
                    *pd.add(idx) = entry & !PTE_USER;
                }
            }
        }
    });
}

/// Propaga o PDP[3] do bootstrap (janela fixa do framebuffer
/// VBE/DISPI, VA 0xC0000000 — ver `paging::map_framebuffer`) p/
/// todos os espacos ja criados. O PID 1 nasce antes do
/// `vesa::init` instalar a janela, entao o snapshot dele tem
/// PDP[3]=0; sem o sync, splash/X (filhos dele via fork, que cria
/// espaco novo ja com o PDP[3] certo) ate funcionariam, mas
/// qualquer acesso ao fb sob o CR3 de um espaco velho faultaria.
/// Espacos criados depois ja copiam o PDP[3] no `addrspace_new`.
pub fn sync_high_identity_windows() {
    if !physmap_ready() {
        return;
    }
    let boot_pdp = crate::paging::pdp_table_addr() as *const u64;
    let entry = unsafe { *boot_pdp.add(3) };
    crate::process::for_each_addrspace(|space| {
        let pdp_pa = unsafe { (*space).pdp_pa };
        if pdp_pa == 0 {
            return;
        }
        let pdp = phys_to_virt(pdp_pa) as *mut u64;
        unsafe {
            *pdp.add(3) = entry;
        }
    });
}

/// PTE (ou entrada 2 MB) -> (PA, flags). None se ausente.
fn lookup_va(va: usize) -> Option<(usize, u64)> {
    if !physmap_ready() {
        // Antes do physmap: mapa identidade do bootstrap cobre tudo < 1 GB.
        if va < 0x4000_0000 {
            return Some((va & !PAGE_MASK, PTE_PRESENT | PTE_RW | PTE_USER));
        }
        return None;
    }
    let pml4_idx = (va >> 39) & 0x1FF;
    if pml4_idx != 0 {
        return None;
    }
    let pml4 = table_at(read_cr3() & !0xFFFusize);
    let pdp_entry = unsafe { *pml4 };
    if pdp_entry & PTE_PRESENT == 0 {
        return None;
    }
    let pdp = table_at((pdp_entry & PTE_FRAME_MASK) as usize);
    let pdp_idx = (va >> 30) & 0x1FF;
    // PDP[0] = PD baixo (< 1 GB); PDP[1] = segundo PD ([1 GB, 2 GB),
    // extensao da arena); PDP[3] = janela fixa do framebuffer
    // VBE/DISPI ([3 GB, 4 GB), PD_HIGH compartilhada). PDP[2] nao
    // existe em nenhum espaco.
    if pdp_idx == 2 || pdp_idx > 3 {
        return None;
    }
    let pd_entry = unsafe { *pdp.add(pdp_idx) };
    if pd_entry & PTE_PRESENT == 0 {
        return None;
    }
    let pd = table_at((pd_entry & PTE_FRAME_MASK) as usize);
    let pde = unsafe { *pd.add(pd_index(va)) };
    if pde & PTE_PRESENT == 0 {
        return None;
    }
    if pde & PTE_PS != 0 {
        let base = (pde & PTE_FRAME_MASK) as usize;
        return Some((base + (va & 0x1F_FFFF), pde));
    }
    let pt = table_at((pde & PTE_FRAME_MASK) as usize);
    let pte = unsafe { *pt.add(pt_index(va)) };
    if pte & PTE_PRESENT == 0 {
        return None;
    }
    Some((((pte & PTE_FRAME_MASK) as usize) + (va & PAGE_MASK), pte))
}

/// PA fisico para um VA no espaco ATUAL (p/ DMA: backing de BO virgl).
/// None se nao mapeado.
pub fn virt_to_phys(va: usize) -> Option<usize> {
    lookup_va(va).map(|(pa, _)| pa)
}

/// True se o VA esta mapeado NO ESPACO ATUAL *para o usuario* (bit
/// USER ligado). Paginas do kernel (imagem, heap, stacks, .data) NAO
/// contam: o `user_range_ok` usa isto p/ validar buffers de syscall,
/// e sem o bit USER um programa de usuario passava um endereco do
/// kernel (ex.: 0x18000000, arena de stacks) como buffer e o kernel
/// lia/escrevia la — buraco fechado no item 7 do roadmap. (O
/// `lookup_va`/`virt_to_phys` continuam sem o filtro: o kernel precisa
/// resolver enderecos proprios p/ DMA.)
pub fn is_mapped(va: usize) -> bool {
    lookup_va(va)
        .map(|(_, flags)| flags & PTE_USER != 0)
        .unwrap_or(false)
}

/// True se TODO o intervalo [va, va+len) esta mapeado para o usuario
/// (por pagina — ver `is_mapped`).
pub fn range_mapped(va: usize, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    let mut p = va & !PAGE_MASK;
    let end = va.saturating_add(len);
    while p < end {
        if !is_mapped(p) {
            return false;
        }
        p += PAGE_SIZE;
        if p == 0 {
            break; // overflow
        }
    }
    true
}

// ---- Demand paging (stack + arena anonima) ----
//
// A stack de usuario (8 MB) e a arena mmap/brk NAO sao mapeadas
// eager: o AddrSpace guarda a promessa (faixa da stack + blocos da
// arena) e a pagina zerada nasce no primeiro toque. Sem isso cada
// processo custava 8 MB de stack + 4 MB de brk em frames reais
// (quase tudo zero) e o fork por copia total duplicava isso: o
// desktop com ~35 processos esgotava os frames de 1 GB no fork
// (medido 2026-12-13: fork copiando 2050 paginas, 2047 zeradas;
// livres caindo de 198419 p/ 169528 so ate o greeter).

/// Teto do heap brk por processo (o do_brk em syscall.rs usa o
/// mesmo valor p/ validar o crescimento).
pub const BRK_MAX: usize = 4 * 1024 * 1024;

/// True se `va` esta numa faixa demand-paged deste espaco: a stack
/// de usuario, a faixa do brk ou um bloco usado nao-compartilhado
/// da arena.

fn demand_eligible(space: &AddrSpace, va: usize) -> bool {
    if (USER_STACK_VA..USER_STACK_VA + USER_STACK_SIZE).contains(&va) {
        return true;
    }
    if space.brk_base != 0 && va >= space.brk_base && va < space.brk_base + BRK_MAX {
        return true;
    }
    // Fora das janelas da arena nao ha bloco (evita varrer a tabela
    // p/ VA de segmento/.bss no fork).
    let in_window = USER_ARENA_WINDOWS
        .iter()
        .any(|(lo, hi)| va >= *lo && va < *hi);
    if !in_window {
        return false;
    }
    space
        .arena_blocks
        .iter()
        .any(|b| b.used && !b.shared && b.addr != 0 && va >= b.addr && va < b.addr + b.size)
}

/// Mapeia a pagina zerada de `va` neste espaco se ela for
/// demand-paged e ainda nao estiver mapeada. True se ao sair a
/// pagina esta utilizavel pelo usuario.
fn demand_zero_page(space: &mut AddrSpace, va: usize) -> bool {
    let page = va & !PAGE_MASK;
    // PROT_NONE (mprotect/mmap): a pagina NAO nasce no toque — o
    // acesso tem que faultar de verdade (guard page, polling page
    // de safepoint do HotSpot). Sem isto o demand paging
    // ressuscitava a reserva como memoria RW comum.
    if space.prot_for(page) == Some(0) {
        return false;
    }
    if space.is_user_page_mapped(page) {
        return true;
    }
    if space.is_page_mapped(page) {
        return false; // pagina de kernel: colisao, nao demand
    }
    if !demand_eligible(space, page) {
        return false;
    }
    let pa = frame_alloc();
    if pa == 0 {
        return false;
    }
    zero_frame(pa);
    let flags = prot_flags(space.prot_for(page).unwrap_or(3));
    if !space.map_page(page, pa, flags) {
        frame_free(pa);
        return false;
    }
    true
}

/// Flags de PTE p/ um prot Linux (PROT_READ=1, WRITE=2, EXEC=4).
/// PROT_NONE vira pagina supervisor (presente, sem USER): o frame
/// e o conteudo sobrevivem a um mprotect de volta p/ RW, e o
/// acesso em ring 3 faulta com violacao de protecao (ACCERR).
pub fn prot_flags(prot: u8) -> u64 {
    if prot == 0 {
        return PTE_PRESENT | PTE_NX;
    }
    let mut f = PTE_PRESENT | PTE_USER;
    if prot & 2 != 0 {
        f |= PTE_RW;
    }
    if prot & 4 == 0 {
        f |= PTE_NX;
    }
    f
}

/// Espaco cujo CR3 esta carregado (o do processo atual, ou outro
/// achado na lista — execve/spawn trocam o CR3 antes do PCB
/// apontar p/ o espaco novo em alguns caminhos).
fn space_for_current_cr3() -> *mut AddrSpace {
    let cr3 = read_cr3();
    let cur = unsafe { crate::process::current_addrspace() };
    if !cur.is_null() && unsafe { (*cur).cr3 } == cr3 {
        return cur;
    }
    let mut found: *mut AddrSpace = core::ptr::null_mut();
    crate::process::for_each_addrspace(|sp| {
        if found.is_null() && unsafe { (*sp).cr3 } == cr3 {
            found = sp;
        }
    });
    found
}

/// #PF de pagina nao-presente em VA de usuario: se for demand
/// paging (stack/arena), mapeia a pagina zerada e o acesso repete.
/// Vale p/ Ring 3 e p/ o kernel acessando buffer do usuario
/// (copy_to/from_user sem ensure previo). False = falta de verdade
/// (segfault/bug), o chamador segue o caminho normal.
pub fn handle_demand_fault(va: usize) -> bool {
    if va >= USER_VA_LIMIT {
        return false;
    }
    let space = space_for_current_cr3();
    if space.is_null() || unsafe { (*space).legacy } {
        return false;
    }
    demand_zero_page(unsafe { &mut *space }, va)
}

/// Garante que [va, va+len) esta mapeado p/ o usuario no espaco
/// atual, faultando as paginas demand-paged que faltam. E o que o
/// `user_range_ok` usa antes de o kernel ler/escrever um buffer do
/// usuario (um malloc/brk ainda nao tocado e memoria valida).
pub fn ensure_user_range(va: usize, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    let space = space_for_current_cr3();
    if space.is_null() {
        return range_mapped(va, len);
    }
    let sp = unsafe { &mut *space };
    let mut p = va & !PAGE_MASK;
    let end = va.saturating_add(len);
    while p < end {
        if !demand_zero_page(sp, p) {
            return false;
        }
        p += PAGE_SIZE;
        if p == 0 {
            break;
        }
    }
    true
}

// ---- AddrSpace ----

/// Bloco da arena mmap/brk de UM processo.
#[derive(Clone, Copy)]
pub struct ArenaBlock {
    pub addr: usize,
    pub size: usize,
    pub used: bool,
    /// True: o bloco e so uma reserva de VA p/ paginas compartilhadas
    /// (memfd/BO/fb) — o munmap desmapeia sem liberar os frames.
    pub shared: bool,
}

/// Faixa com protecao explicita (mprotect/mmap prot). Subfaixa de
/// bloco da arena (guard page, commit parcial do heap, polling
/// page) — por isso nao mora no ArenaBlock.
#[derive(Clone, Copy)]
pub struct ProtRange {
    pub addr: usize,
    pub size: usize,
    pub prot: u8,
    pub used: bool,
}

/// Teto de faixas de protecao por processo. HotSpot usa dezenas
/// (guards de stack/heap/code-cache, commit/uncommit do G1).
pub const MAX_PROT_RANGES: usize = 256;

/// Espaco de endereco de um processo (ou grupo de threads, que o
/// compartilha via refcount). Alocado no heap do kernel (Box).
pub struct AddrSpace {
    /// CR3 (== PA do PML4).
    pub cr3: usize,
    pub pml4_pa: usize,
    pub pdp_pa: usize,
    pub pd_pa: usize,
    /// Segundo PD: faixa [1 GB, 2 GB) — extensao da arena (W1).
    /// 0 no espaco legado (nunca usa a extensao).
    pub pd2_pa: usize,
    /// True: espaco legado (mapa identidade, p/ o user_test, cujo codigo
    /// e stack vivem no kernel). Nunca destruido (refcount = MAX).
    pub legacy: bool,
    /// Threads do grupo compartilham; fork/execve tem o seu. MAX =
    /// imortal (legado).
    pub refcount: usize,
    /// Arena mmap/brk do processo (bump + tabela de blocos).
    pub arena_bump: usize,
    pub arena_blocks: [ArenaBlock; MAX_ARENA_BLOCKS],
    /// Base do heap brk (apos o .bss, alinhada a pagina; 0 = sem
    /// brk). A faixa [brk_base, brk_base+BRK_MAX) e demand-paged
    /// como a arena — o do_brk so move o ponteiro, a pagina nasce
    /// no toque. Registrado no execve/spawn (syscall.rs/elf.rs) e
    /// herdado no fork.
    pub brk_base: usize,
    /// Faixas de protecao (mprotect real; ver ProtRange).
    pub prot_ranges: [ProtRange; MAX_PROT_RANGES],
}

impl AddrSpace {
    /// PD (tabela) do VA dado: (PA do PD, indice) ou None (fora do
    /// espaco de usuario: < 1 GB usa o PD baixo; [1 GB, 2 GB) usa o
    /// segundo PD — extensao da arena; >= 2 GB nao existe).
    fn pd_for(&self, va: usize) -> Option<(usize, usize)> {
        if va < 0x4000_0000 {
            Some((self.pd_pa, pd_index(va)))
        } else if va < 0x8000_0000 && self.pd2_pa != 0 {
            Some((self.pd2_pa, pd_index(va)))
        } else {
            None
        }
    }

    /// PT da regiao do `va` (ou 0 se nao existir e `create` for falso).
    /// Le/escreve as tabelas via physmap (nao depende do CR3 atual).
    fn pt_for(&mut self, va: usize, create: bool) -> usize {
        let (pd_pa, pd_idx) = match self.pd_for(va) {
            Some(x) => x,
            None => return 0,
        };
        let pd = table_at(pd_pa);
        let entry = unsafe { *pd.add(pd_idx) };
        if entry != 0 {
            if entry & PTE_PS != 0 {
                return 0; // pagina de 2 MB (kernel) — sem PT
            }
            return (entry & PTE_FRAME_MASK) as usize;
        }
        if !create {
            return 0;
        }
        let pt_pa = alloc_table();
        if pt_pa == 0 {
            return 0;
        }
        unsafe {
            *pd.add(pd_idx) = (pt_pa as u64) | PTE_TABLE_FLAGS;
        }
        pt_pa
    }

    /// Mapeia UMA pagina (4 KB) em `va` -> `pa` com `flags`. False se a
    /// regiao for de kernel (pagina de 2 MB) ou sem memoria p/ a PT.
    /// A arena de stacks de kernel [0x18000000, 0x18200000) e recusada
    /// de proposito: sem isso, um `map_anon`/`load_segments` com VA
    /// errado sobrescrevia as pilhas do kernel — antes, a pagina de
    /// 2 MB da arena bloqueava por acidente (`pt_for` devolvia 0);
    /// com a PT da arena (item 7), o bloqueio tem de ser explicito.
    /// (A faixa e SO a arena: o fb do usuario vive em 0x0BB3E000+,
    /// dentro de [0x08000000, 0x10000000), e o fork copia essas
    /// paginas compartilhadas via `map_page` — excluir a faixa
    /// inteira quebrava o desktop, visto no teste do item 7. A
    /// imagem/heap do kernel continua protegida pelas paginas de
    /// 2 MB e pelo `vaddr_ok` do loader.)
    pub fn map_page(&mut self, va: usize, pa: usize, flags: u64) -> bool {
        if va & PAGE_MASK != 0 || pa & PAGE_MASK != 0 {
            return false;
        }
        if (crate::process::KERNEL_STACK_ARENA..crate::process::KERNEL_STACK_ARENA_END).contains(&va) {
            return false;
        }
        let pt_pa = self.pt_for(va, true);
        if pt_pa == 0 {
            return false;
        }
        let pt = table_at(pt_pa);
        unsafe {
            *pt.add(pt_index(va)) = (pa as u64) | flags;
        }
        invlpg(va);
        true
    }

    /// Desmapeia UMA pagina. Retorna (PA antigo, flags) ou None.
    /// A arena de stacks de kernel e recusada (mesmo motivo do
    /// `map_page` — item 7 do roadmap).
    pub fn unmap_page(&mut self, va: usize) -> Option<(usize, u64)> {
        if va & PAGE_MASK != 0 {
            return None;
        }
        if (crate::process::KERNEL_STACK_ARENA..crate::process::KERNEL_STACK_ARENA_END).contains(&va) {
            return None;
        }
        let pt_pa = self.pt_for(va, false);
        if pt_pa == 0 {
            return None;
        }
        let pt = table_at(pt_pa);
        let old = unsafe { *pt.add(pt_index(va)) };
        if old & PTE_PRESENT == 0 {
            return None;
        }
        unsafe {
            *pt.add(pt_index(va)) = 0;
        }
        invlpg(va);
        Some((((old & PTE_FRAME_MASK) as usize), old))
    }

    /// Mapeia `len` bytes a partir de `va` com frames NOVOS zerados.
    /// False (parcial) se faltar memoria.
    pub fn map_anon(&mut self, va: usize, len: usize, flags: u64) -> bool {
        let mut off = 0usize;
        while off < len {
            let pa = frame_alloc();
            if pa == 0 {
                return false;
            }
            zero_frame(pa);
            if !self.map_page(va + off, pa, flags) {
                frame_free(pa);
                return false;
            }
            off += PAGE_SIZE;
        }
        true
    }

    /// True se a pagina de `va` esta mapeada NESTE espaco (passeio das
    /// tabelas dele via physmap; nao depende do CR3 atual). Pagina de
    /// 2 MB de kernel conta como mapeada (nao e pagina de usuario).
    pub fn is_page_mapped(&self, va: usize) -> bool {
        let (pd_pa, idx) = match self.pd_for(va) {
            Some(x) => x,
            None => return false,
        };
        let pd = table_at(pd_pa);
        let entry = unsafe { *pd.add(idx) };
        if entry & PTE_PRESENT == 0 {
            return false;
        }
        if entry & PTE_PS != 0 {
            return true; // pagina de 2 MB (kernel) — presente
        }
        let pt = table_at((entry & PTE_FRAME_MASK) as usize);
        let pte = unsafe { *pt.add(pt_index(va)) };
        pte & PTE_PRESENT != 0
    }

    /// True se a pagina de `va` esta mapeada NESTE espaco COMO PAGINA
    /// DE USUARIO (bit USER ligado, 4 KB ou 2 MB). Uma pagina de 2 MB
    /// do kernel (janelas MMIO — xHCI 0x3F800000, virtio-gpu
    /// 0x3FC00000 — ou imagem/heap) tem o USER limpo: ela CONTA como
    /// mapeada p/ `is_page_mapped`, mas NAO e utilizavel por um
    /// programa. Sem este teste o `map_anon_keep` a preservava e o
    /// loader copiava o segmento POR CIMA da janela MMIO (as escritas
    /// do kernel passam — supervisor — e o processo morria depois em
    /// `__init_libc` com #PF de protecao ao escrever no .bss, 139;
    /// foi o crash do spdiag4 em 0x3f805f70, item 32, 2026-12-09).
    pub fn is_user_page_mapped(&self, va: usize) -> bool {
        let (pd_pa, idx) = match self.pd_for(va) {
            Some(x) => x,
            None => return false,
        };
        let pd = table_at(pd_pa);
        let entry = unsafe { *pd.add(idx) };
        if entry & PTE_PRESENT == 0 {
            return false;
        }
        if entry & PTE_PS != 0 {
            return entry & PTE_USER != 0; // 2 MB: so conta se for de usuario
        }
        let pt = table_at((entry & PTE_FRAME_MASK) as usize);
        let pte = unsafe { *pt.add(pt_index(va)) };
        (pte & PTE_PRESENT != 0) && (pte & PTE_USER != 0)
    }

    /// Como map_anon, mas PRESERVA paginas ja mapeadas (nao realoca nem
    /// zera). E o que o loader de ELF precisa: dois PT_LOAD podem
    /// compartilhar uma pagina (ex.: .rodata termina no meio da pagina
    /// e .data comeca nela — o shell: LOAD 1 [0x3000000,0x30021d3) e
    /// LOAD 2 [0x30021e0,0x30022a0) dividem a pagina 0x3002000). O
    /// map_anon comum realocaria a pagina com um frame zerado e
    /// apagaria o .rodata do segmento anterior (bug 2026-12-06:
    /// "-retro" lia como "" e o Xfbdev morria com "Unrecognized
    /// option: ", e o printargv via argc=0). As paginas preservadas ja
    /// sao RW (PTE_USER_FLAGS), entao a copia do segmento novo cai no
    /// frame certo. False (parcial) se faltar memoria — e false tambem
    /// se uma pagina da faixa JA ESTIVER mapeada como pagina de KERNEL
    /// (2 MB MMIO/imagem, USER limpo): preservar essa pagina deixaria
    /// o segmento sem memoria de usuario e a copia cairia na janela
    /// MMIO (spdiag4 0x3f805f70, item 32). Quem chama trata o false
    /// como falha (execve falha limpo; arena volta 0).
    pub fn map_anon_keep(&mut self, va: usize, len: usize, flags: u64) -> bool {
        let mut off = 0usize;
        while off < len {
            let p = va + off;
            if self.is_page_mapped(p) {
                // Ja mapeada: so preserva se for pagina de usuario.
                // Pagina de kernel (MMIO 2 MB) aqui e colisao, nao
                // compartilhamento — falha em vez de mapear por cima.
                if !self.is_user_page_mapped(p) {
                    return false;
                }
            } else {
                let pa = frame_alloc();
                if pa == 0 {
                    return false;
                }
                zero_frame(pa);
                if !self.map_page(p, pa, flags) {
                    frame_free(pa);
                    return false;
                }
            }
            off += PAGE_SIZE;
        }
        true
    }

    /// Mapeia `len` bytes de frames JA EXISTENTES (contiguos) em `va`
    /// com `flags` (p/ memfd/BO: SHARED). Nao aloca nem zera nada.
    pub fn map_shared_range(&mut self, va: usize, pa: usize, len: usize) -> bool {
        let mut off = 0usize;
        while off < len {
            if !self.map_page(va + off, pa + off, PTE_SHARED_FLAGS) {
                return false;
            }
            off += PAGE_SIZE;
        }
        true
    }

    /// Desmapeia `len` bytes a partir de `va`, liberando os frames das
    /// paginas PROPRIAS (SHARED nao libera — o dono e outro objeto).
    pub fn unmap_range_free(&mut self, va: usize, len: usize) {
        let mut off = 0usize;
        while off < len {
            if let Some((pa, flags)) = self.unmap_page(va + off) {
                if flags & PTE_SHARED == 0 {
                    frame_free(pa);
                }
            }
            off += PAGE_SIZE;
        }
    }

    // -- Protecao de paginas (mprotect/mmap prot) --

    /// Prot explicito da pagina `va`, ou None (padrao RW executavel
    /// historico do OVSB p/ quem nunca chamou mprotect).
    pub fn prot_for(&self, va: usize) -> Option<u8> {
        for r in self.prot_ranges.iter() {
            if r.used && va >= r.addr && va < r.addr + r.size {
                return Some(r.prot);
            }
        }
        None
    }

    /// Registra [addr, addr+len) com `prot`, aparando/divindo as
    /// faixas sobrepostas. False se a tabela encher (o chamador
    /// devolve ENOMEM em vez de fingir que protegeu).
    pub fn set_prot_range(&mut self, addr: usize, len: usize, prot: u8) -> bool {
        let end = match addr.checked_add(len) {
            Some(e) => e,
            None => return false,
        };
        // Apara sobreposicoes: coleta antes de mutar (divisao cria
        // entrada nova em slot vazio, nunca num indice coletado).
        let mut idxs = [0usize; MAX_PROT_RANGES];
        let mut n = 0usize;
        for (i, r) in self.prot_ranges.iter().enumerate() {
            if r.used && r.addr < end && addr < r.addr + r.size {
                idxs[n] = i;
                n += 1;
            }
        }
        let mut k = 0usize;
        while k < n {
            let i = idxs[k];
            let (ra, rs, rp) = {
                let r = self.prot_ranges[i];
                (r.addr, r.size, r.prot)
            };
            let rend = ra + rs;
            if ra >= addr && rend <= end {
                self.prot_ranges[i].used = false;
            } else if ra < addr && rend > end {
                // Meio: cabeca fica, cauda vira entrada nova.
                self.prot_ranges[i].size = addr - ra;
                if !self.add_prot_range(end, rend - end, rp) {
                    return false;
                }
            } else if ra < addr {
                self.prot_ranges[i].size = addr - ra;
            } else {
                self.prot_ranges[i].addr = end;
                self.prot_ranges[i].size = rend - end;
            }
            k += 1;
        }
        self.add_prot_range(addr, len, prot)
    }

    fn add_prot_range(&mut self, addr: usize, size: usize, prot: u8) -> bool {
        if size == 0 {
            return true;
        }
        for r in self.prot_ranges.iter_mut() {
            if !r.used {
                *r = ProtRange { addr, size, prot, used: true };
                return true;
            }
        }
        false
    }

    /// Esquece a protecao de [addr, addr+len) (munmap): sem isto um
    /// bloco reusado herdava o PROT_NONE do dono anterior.
    pub fn clear_prot_range(&mut self, addr: usize, len: usize) {
        // Reusa a aparagem do set_prot_range com um prot sentinela
        // removido em seguida.
        if self.set_prot_range(addr, len, 0xFF) {
            for r in self.prot_ranges.iter_mut() {
                if r.used && r.prot == 0xFF {
                    r.used = false;
                }
            }
        }
    }

    /// Aplica `prot` as PTEs ja presentes de [addr, addr+len) e
    /// registra a faixa p/ as paginas demand-paged futuras.
    /// Paginas de kernel (2 MB, MMIO/imagem) sao recusadas.
    pub fn mprotect_range(&mut self, addr: usize, len: usize, prot: u8) -> bool {
        if addr & PAGE_MASK != 0 || len == 0 {
            return false;
        }
        let len = align_up(len, PAGE_SIZE);
        let end = match addr.checked_add(len) {
            Some(e) if e <= USER_VA_LIMIT => e,
            _ => return false,
        };
        if (crate::process::KERNEL_STACK_ARENA..crate::process::KERNEL_STACK_ARENA_END)
            .contains(&addr)
            || (addr < crate::process::KERNEL_STACK_ARENA_END
                && end > crate::process::KERNEL_STACK_ARENA)
        {
            return false;
        }
        if !self.set_prot_range(addr, len, prot) {
            return false;
        }
        let flags = prot_flags(prot);
        let mut va = addr;
        while va < end {
            let pt_pa = self.pt_for(va, false);
            if pt_pa != 0 {
                let pt = table_at(pt_pa);
                let old = unsafe { *pt.add(pt_index(va)) };
                if old & PTE_PRESENT != 0 {
                    let shared = old & PTE_SHARED;
                    unsafe {
                        *pt.add(pt_index(va)) =
                            (old & PTE_FRAME_MASK) | flags | shared;
                    }
                    invlpg(va);
                }
            }
            va += PAGE_SIZE;
        }
        true
    }

    // -- Arena mmap/brk do processo --

    /// Avanca o bump da arena por `size` bytes, pulando de janela
    /// quando a atual esgota (W0 48 MB -> W1 1 GB). Retorna o VA base
    /// ou 0 (nenhuma janela cabe — ai o limite e a RAM, nao o VA).
    /// A tabela de blocos registra o endereco, entao o reuso
    /// first-fit funciona igual nas duas janelas.
    fn arena_bump_next(&mut self, size: usize) -> usize {
        let mut cur = self.arena_bump;
        for (wlo, whi) in USER_ARENA_WINDOWS {
            if cur < wlo {
                cur = wlo;
            }
            if cur >= whi {
                continue;
            }
            if cur.checked_add(size).map_or(false, |e| e <= whi) {
                self.arena_bump = cur + size;
                return cur;
            }
            cur = whi;
        }
        0
    }

    /// Aloca `size` bytes na arena do processo. Retorna o VA ou 0.
    /// Reusa bloco livre ou avanca o bump; as paginas sao frames novos
    /// zerados (mmap/brk sao zerados por definicao).
    pub fn arena_alloc(&mut self, size: usize) -> usize {
        if size == 0 {
            return 0;
        }
        let size = align_up(size, PAGE_SIZE);
        // Reuso: primeiro bloco livre grande o bastante (indice primeiro,
        // para nao segurar o borrow durante o map_anon).
        let mut reuse: Option<usize> = None;
        for (i, b) in self.arena_blocks.iter().enumerate() {
            if !b.used && !b.shared && b.size >= size && b.addr != 0 {
                reuse = Some(i);
                break;
            }
        }
        if let Some(i) = reuse {
            let addr = self.arena_blocks[i].addr;
            // Demand paging: NAO mapeia as paginas aqui. O bloco
            // registrado e a promessa; a pagina zerada nasce no
            // primeiro toque (#PF -> demand_zero_page) ou quando o
            // kernel precisa do buffer (ensure_user_range). Antes
            // cada arena_alloc mapeava tudo eager — o brk reservava
            // 4 MB por processo e cada mmap anonimo idem, e o fork
            // copiava essas paginas zeradas uma a uma: com ~35
            // processos do desktop os frames acabavam no fork
            // (regressao do desktop, 2026-12-13: fork copiando 2050
            // paginas, 2047 zeradas — a stack de 8 MB).
            self.arena_blocks[i].used = true;
            return addr;
        }
        // Bump (com janelas: se nao cabe na atual, pula p/ a proxima).
        // Restaura o cursor antigo se o mapa falhar: o bump pode ter
        // pulado de janela, e `bump - size` cairia no vao entre elas.
        let old_bump = self.arena_bump;
        let addr = self.arena_bump_next(size);
        if addr == 0 {
            return 0;
        }
        for b in self.arena_blocks.iter_mut() {
            if b.addr == 0 && !b.used {
                *b = ArenaBlock {
                    addr,
                    size,
                    used: true,
                    shared: false,
                };
                // Demand paging: paginas nascem no toque (ver reuse).
                return addr;
            }
        }
        // Sem entrada na tabela nao ha promessa p/ o demand paging
        // reconhecer: mapeia eager (comportamento antigo) p/ o VA
        // ser utilizavel; munmap dele vira no-op.
        if !self.map_anon_keep(addr, size, PTE_USER_FLAGS) {
            self.arena_bump = old_bump;
            return 0;
        }
        addr
    }

    /// Aloca em endereco fixo (MAP_FIXED anonimo): registra o bloco
    /// em `addr` se nao sobrepor bloco usado. Demand paging igual ao
    /// arena_alloc. False se fora das janelas ou ocupado.
    pub fn arena_alloc_fixed(&mut self, addr: usize, size: usize) -> bool {
        if addr & PAGE_MASK != 0 || size == 0 {
            return false;
        }
        let size = align_up(size, PAGE_SIZE);
        let end = match addr.checked_add(size) {
            Some(e) => e,
            None => return false,
        };
        if !USER_ARENA_WINDOWS
            .iter()
            .any(|(lo, hi)| addr >= *lo && end <= *hi)
        {
            return false;
        }
        for b in self.arena_blocks.iter() {
            if b.used && b.addr != 0 && b.addr < end && addr < b.addr + b.size {
                return false;
            }
        }
        // O bump nunca pode voltar p/ dentro do bloco fixo.
        if self.arena_bump > addr && self.arena_bump < end {
            self.arena_bump = end;
        }
        self.add_block(addr, size, true, false)
    }

    /// Libera um bloco da arena (munmap). Desmapeia as paginas; frames
    /// proprios sao liberados, compartilhados so desmapeados.
    pub fn arena_free(&mut self, addr: usize) -> bool {
        for b in self.arena_blocks.iter_mut() {
            if b.used && b.addr == addr {
                let (a, s, shared) = (b.addr, b.size, b.shared);
                b.used = false;
                if shared {
                    let mut off = 0usize;
                    while off < s {
                        self.unmap_page(a + off);
                        off += PAGE_SIZE;
                    }
                } else {
                    self.unmap_range_free(a, s);
                }
                return true;
            }
        }
        false
    }

    /// Registra uma entrada LIVRE (used=false) p/ uma faixa de VA ja
    /// desmapeada, p/ o `arena_alloc` reutilizar. False se a tabela
    /// esta cheia — nesse caso o VA vaza ate o exit (correto, so
    /// desperdicio; as paginas ja foram desmapeadas).
    fn add_free_block(&mut self, addr: usize, size: usize) -> bool {
        if size == 0 {
            return true;
        }
        for b in self.arena_blocks.iter_mut() {
            if b.addr == 0 && !b.used {
                *b = ArenaBlock {
                    addr,
                    size,
                    used: false,
                    shared: false,
                };
                return true;
            }
        }
        false
    }

    /// Registra uma entrada (usada ou livre) p/ uma faixa. False sem slot.
    fn add_block(&mut self, addr: usize, size: usize, used: bool, shared: bool) -> bool {
        if size == 0 {
            return true;
        }
        for b in self.arena_blocks.iter_mut() {
            if b.addr == 0 && !b.used {
                *b = ArenaBlock {
                    addr,
                    size,
                    used,
                    shared,
                };
                return true;
            }
        }
        false
    }

    /// Libera a faixa [addr, addr+len) da arena (munmap parcial).
    /// Ao contrario do `arena_free` (bloco inteiro), aqui so as paginas
    /// da faixa sao desmapeadas; o resto do bloco continua valido e a
    /// tabela e ajustada (encolhe / divide o bloco). Bloqueador 5 do
    /// Minecraft 1.7.10 (docs/minecraft-1.7.10-investigacao.md): o
    /// HotSpot e o malloc devolvem pedacos (o malloc do musl/Zig mapeia
    /// a mais e devolve p/ alinhar); liberar o bloco inteiro corrompia
    /// memoria ainda em uso (o bug do Toca era exatamente este — la o
    /// workaround foi IGNORAR o parcial; aqui ele e feito de verdade).
    /// A faixa pode cruzar varios blocos (dois mmaps adjacentes) — cada
    /// sobreposicao e tratada. Paginas fora de qualquer bloco sao
    /// tratadas como ja livres (fb/memfd fora da arena nao passam por
    /// aqui). `addr` nao alinhado a pagina => false sem desmapear nada
    /// (o Linux da EINVAL; alinhar p/ baixo liberaria uma pagina que o
    /// chamador ainda usa). False tambem em overflow do fim da faixa.
    /// Sem slot p/ registrar uma divisao, o VA vaza ate o exit — nunca
    /// ha double-free nem corrupcao: paginas desmapeadas nao sao
    /// liberadas duas vezes (o `unmap_page` so devolve o frame se a
    /// pagina estava mapeada) e entradas livres nunca sao reusadas como
    /// slot de divisao.
    pub fn arena_free_range(&mut self, addr: usize, len: usize) -> bool {
        self.clear_prot_range(addr, align_up(len, PAGE_SIZE));
        if len == 0 {
            return true;
        }
        if addr & PAGE_MASK != 0 {
            return false;
        }
        let len = align_up(len, PAGE_SIZE);
        let end = match addr.checked_add(len) {
            Some(e) => e,
            None => return false,
        };
        // Indices dos blocos usados que cruzam a faixa (coletados antes
        // de mutar: as divisoes criam entradas novas em slots vazios,
        // que nunca sao um destes indices).
        let mut idxs = [0usize; MAX_ARENA_BLOCKS];
        let mut n = 0usize;
        for (i, b) in self.arena_blocks.iter().enumerate() {
            if b.used && b.addr != 0 && b.addr < end && addr < b.addr + b.size {
                idxs[n] = i;
                n += 1;
            }
        }
        let mut k = 0usize;
        while k < n {
            let i = idxs[k];
            let (ba, bs, shared) = {
                let b = self.arena_blocks[i];
                (b.addr, b.size, b.shared)
            };
            let o_start = core::cmp::max(addr, ba);
            let o_end = core::cmp::min(end, ba + bs);
            // Desmapeia as paginas da sobreposicao (frames proprios
            // sao liberados; compartilhados so desmapeados).
            let mut p = o_start;
            while p < o_end {
                if let Some((pa, flags)) = self.unmap_page(p) {
                    if !shared && flags & PTE_SHARED == 0 {
                        frame_free(pa);
                    }
                }
                p += PAGE_SIZE;
            }
            if o_start == ba && o_end == ba + bs {
                // Bloco inteiro: libera.
                self.arena_blocks[i].used = false;
            } else if o_start == ba {
                // Cabeca: o bloco vira [o_end, ba+bs); o prefixo livre
                // vira entrada livre (se houver slot).
                self.arena_blocks[i].addr = o_end;
                self.arena_blocks[i].size = bs - (o_end - ba);
                self.add_free_block(ba, o_end - ba);
            } else if o_end == ba + bs {
                // Cauda: encolhe; o sufixo livre vira entrada livre.
                self.arena_blocks[i].size = o_start - ba;
                self.add_free_block(o_start, ba + bs - o_start);
            } else {
                // Meio: divide em cabeca (entrada original) + cauda
                // (entrada nova, usada) + meio livre. Sem slot p/ a
                // cauda ela fica mapeada mas sem rastreio (vaza ate o
                // exit); a cabeca esta certa e o meio ja foi
                // desmapeado — sem corrupcao.
                self.arena_blocks[i].size = o_start - ba;
                if self.add_block(o_end, ba + bs - o_end, true, shared) {
                    self.add_free_block(o_start, o_end - o_start);
                }
            }
            k += 1;
        }
        true
    }

    /// Reserva uma faixa de VA na arena p/ um mapeamento compartilhado
    /// (memfd/BO): registra o bloco (shared) sem mapear nada. O chamador
    /// mapeia os frames com `map_shared_range`. Retorna o VA ou 0.
    pub fn arena_reserve(&mut self, size: usize) -> usize {
        if size == 0 {
            return 0;
        }
        let size = align_up(size, PAGE_SIZE);
        for b in self.arena_blocks.iter_mut() {
            if !b.used && b.size >= size && b.addr != 0 {
                b.used = true;
                b.shared = true;
                return b.addr;
            }
        }
        // Bump com janelas (ver arena_bump_next). Reserva so VA: o
        // chamador mapeia os frames com `map_shared_range`.
        let addr = self.arena_bump_next(size);
        if addr == 0 {
            return 0;
        }
        for b in self.arena_blocks.iter_mut() {
            if b.addr == 0 && !b.used {
                *b = ArenaBlock {
                    addr,
                    size,
                    used: true,
                    shared: true,
                };
                return addr;
            }
        }
        addr
    }
}

/// Cria um AddrSpace vazio (metade do kernel compartilhada, metade do
/// usuario vazia). Retorna nulo em falta de memoria.
pub fn addrspace_new() -> *mut AddrSpace {
    let pml4_pa = alloc_table();
    let pdp_pa = alloc_table();
    let pd_pa = alloc_table();
    let pd2_pa = alloc_table();
    if pml4_pa == 0 || pdp_pa == 0 || pd_pa == 0 || pd2_pa == 0 {
        if pml4_pa != 0 {
            frame_free(pml4_pa);
        }
        if pdp_pa != 0 {
            frame_free(pdp_pa);
        }
        if pd_pa != 0 {
            frame_free(pd_pa);
        }
        if pd2_pa != 0 {
            frame_free(pd2_pa);
        }
        return core::ptr::null_mut();
    }
    let pml4 = table_at(pml4_pa);
    let pdp = table_at(pdp_pa);
    let pd = table_at(pd_pa);
    unsafe {
        *pml4.add(0) = (pdp_pa as u64) | PTE_TABLE_FLAGS;
        // Physmap (PML4[256], supervisor).
        *pml4.add(PHYSMAP_PML4_IDX) = (PHYSMAP_PDP_PA as u64) | PTE_TABLE_KERN;
        *pdp.add(0) = (pd_pa as u64) | PTE_TABLE_FLAGS;
        // Janela do framebuffer VBE/DISPI (PDP[3], VA 0xC0000000, se
        // o vesa::init ja a instalou): compartilha a PD_HIGH do
        // bootstrap. BUG REAL 2026-12-13: isto escrevia em pml4[3]
        // (VA 0x180000000000, nunca usada) em vez de pdp[3] — o fb
        // nao existia em nenhum processo e splash/X segfaultavam
        // no QEMU std / PC real (so o virtio-gpu, fb em BSS < 1 GB,
        // funcionava).
        let boot_pdp = crate::paging::pdp_table_addr() as *const u64;
        *pdp.add(3) = *boot_pdp.add(3);
        // Segundo PD ([1 GB, 2 GB), extensao da arena): comeca vazio
        // (alloc_table zera); as PTs nascem sob demanda no map_page.
        *pdp.add(1) = (pd2_pa as u64) | PTE_TABLE_FLAGS;
    }
    // PD baixo: regioes do kernel copiadas do bootstrap (USER limpo);
    // regioes do fb viram PTs (montadas abaixo); resto = 0 (PT sob
    // demanda, no primeiro map_page).
    let (fb_base, fb_len) = crate::drivers::virtio_gpu::scanout_range();
    let fb_first = pd_index(fb_base);
    let fb_last = pd_index(fb_base + fb_len - 1);
    let boot_pd = crate::paging::pd_table_addr() as *const u64;
    let mut idx = 0usize;
    while idx < 512 {
        if idx >= fb_first && idx <= fb_last {
            // PT do fb: paginas do kernel (supervisor) + paginas do fb
            // (supervisor por enquanto; o mmap de /dev/fb0 liga USER).
            let pt_pa = alloc_table();
            if pt_pa == 0 {
                // OOM no meio: destroi o que foi feito (sem vazar).
                unsafe {
                    addrspace_destroy_raw(pml4_pa, pdp_pa, pd_pa, pd2_pa);
                }
                return core::ptr::null_mut();
            }
            let pt = table_at(pt_pa);
            let region_base = idx * 0x20_0000;
            let mut j = 0usize;
            while j < 512 {
                let va = region_base + j * PAGE_SIZE;
                unsafe {
                    *pt.add(j) = (va as u64) | PTE_PRESENT | PTE_RW;
                }
                j += 1;
            }
            unsafe {
                *pd.add(idx) = (pt_pa as u64) | PTE_TABLE_FLAGS;
            }
        } else if idx == KSTACK_PD_IDX {
            // PT da arena de stacks de kernel (item 7 do roadmap):
            // cada slot de 20 KB tem 4 KB de guarda NAO MAPEADA no
            // inicio + 16 KB de stack mapeada identidade (supervisor,
            // sem USER). A PT e por espaco (como a do fb); as entradas
            // sao identicas em todos os espacos (o mapeamento e
            // estatico). O destroy libera a PT (os PTEs sao supervisor,
            // entao nenhum frame e liberado — as paginas sao a RAM
            // identidade do bootstrap, nao frames alocados).
            let pt_pa = alloc_table();
            if pt_pa == 0 {
                // OOM no meio: destroi o que foi feito (sem vazar).
                unsafe {
                    addrspace_destroy_raw(pml4_pa, pdp_pa, pd_pa, pd2_pa);
                }
                return core::ptr::null_mut();
            }
            let pt = table_at(pt_pa);
            let region_base = idx * 0x20_0000;
            let mut j = 0usize;
            while j < 512 {
                let va = region_base + j * PAGE_SIZE;
                let off = (va - crate::process::KERNEL_STACK_ARENA)
                    % crate::process::KERNEL_STACK_ARENA_SIZE;
                if off >= crate::process::KSTACK_GUARD_SIZE {
                    unsafe {
                        *pt.add(j) = (va as u64) | PTE_PRESENT | PTE_RW;
                    }
                }
                j += 1;
            }
            unsafe {
                *pd.add(idx) = (pt_pa as u64) | PTE_TABLE_FLAGS;
            }
        } else if is_kernel_pd_index(idx) {
            let entry = unsafe { *boot_pd.add(idx) };
            unsafe {
                *pd.add(idx) = entry & !PTE_USER;
            }
        }
        idx += 1;
    }
    alloc_addrspace(pml4_pa, pdp_pa, pd_pa, pd2_pa, false, 1)
}

/// Aloca um AddrSpace no heap e preenche os campos SEM temporario na
/// stack: `Box::new(AddrSpace {...})` constroi o struct (6,2 KB, por
/// causa de `arena_blocks: [ArenaBlock; 256]`) na stack antes de
/// move-lo p/ o heap — com a stack de kernel de 8 KB e a cadeia de
/// chamadas do execve (~2 KB), isso transbordava p/ a stack do
/// processo vizinho (FRAME-CORRUPT do pid 6, bug 2026-12-06: o
/// `addrspace_new` do pid 7, ao zerar o temporario, escrevia em
/// 0xe007fd8, topo da stack do pid 6 — o watchpoint DR0 pegou o
/// escritor em `addrspace_new+0x...`, `movw $0x0, 0x98(%rsp,%rax,1)`,
/// e o frame [0x8001365, 0, 0x400c938, 0x246, 0x63020a] virava
/// [0x8000000, 0, 0, 0, 0]). `new_zeroed` aloca zerado no heap e os
/// campos sao escritos la; `arena_blocks` ja nasce zerado (o estado
/// inicial desejado: addr=0, size=0, used=false, shared=false).
fn alloc_addrspace(
    pml4_pa: usize,
    pdp_pa: usize,
    pd_pa: usize,
    pd2_pa: usize,
    legacy: bool,
    refcount: usize,
) -> *mut AddrSpace {
    let mut space = Box::<AddrSpace>::new_zeroed();
    {
        let s = space.as_mut_ptr();
        unsafe {
            (*s).cr3 = pml4_pa;
            (*s).pml4_pa = pml4_pa;
            (*s).pdp_pa = pdp_pa;
            (*s).pd_pa = pd_pa;
            (*s).pd2_pa = pd2_pa;
            (*s).legacy = legacy;
            (*s).refcount = refcount;
            (*s).arena_bump = USER_ARENA_BASE;
        }
    }
    let space = unsafe { space.assume_init() };
    Box::into_raw(space)
}

/// Espaco legado (mapa identidade, p/ o user_test): copia o PD do
/// bootstrap inteiro (tudo USER, como antes). Imortal (nunca destruido).
/// Sem paginas de guarda na arena de stacks (o PD do bootstrap tem a
/// pagina de 2 MB — item 7 do roadmap): o espaco legado so existe p/
/// o user_test, que nao roda no boot normal.
static mut LEGACY_SPACE: *mut AddrSpace = core::ptr::null_mut();

pub fn legacy_space() -> *mut AddrSpace {
    unsafe {
        if !LEGACY_SPACE.is_null() {
            return LEGACY_SPACE;
        }
    }
    let pml4_pa = alloc_table();
    let pdp_pa = alloc_table();
    let pd_pa = alloc_table();
    if pml4_pa == 0 || pdp_pa == 0 || pd_pa == 0 {
        return core::ptr::null_mut();
    }
    let pml4 = table_at(pml4_pa);
    let pdp = table_at(pdp_pa);
    let pd = table_at(pd_pa);
    let boot_pdp = crate::paging::pdp_table_addr() as *const u64;
    let boot_pd = crate::paging::pd_table_addr() as *const u64;
    unsafe {
        *pml4.add(0) = (pdp_pa as u64) | PTE_TABLE_FLAGS;
        *pml4.add(PHYSMAP_PML4_IDX) = (PHYSMAP_PDP_PA as u64) | PTE_TABLE_KERN;
        *pdp.add(0) = (pd_pa as u64) | PTE_TABLE_FLAGS;
        // Janela do fb VBE/DISPI (PDP[3]) — ver addrspace_new.
        *pdp.add(3) = *boot_pdp.add(3);
        let mut i = 0;
        while i < 512 {
            *pd.add(i) = *boot_pd.add(i);
            i += 1;
        }
    }
    let raw = alloc_addrspace(pml4_pa, pdp_pa, pd_pa, 0, true, usize::MAX);
    unsafe {
        LEGACY_SPACE = raw;
    }
    raw
}

/// Destroi as tabelas (PML4/PDP/PD) sem tocar nas paginas de usuario.
/// Usado quando a criacao falha no meio (addrspace_new) — as paginas de
/// usuario ainda nao existem nesse ponto.
/// Libera as PTs de um PD (so as tabelas; as paginas nao sao frames
/// do espaco — p/ a falha de criacao, ver `addrspace_destroy_raw`).
unsafe fn destroy_pd_tables(pd_pa: usize) {
    let pd = table_at(pd_pa);
    let mut idx = 0usize;
    while idx < 512 {
        let entry = *pd.add(idx);
        if entry != 0 && entry & PTE_PS == 0 {
            frame_free((entry & PTE_FRAME_MASK) as usize);
        }
        idx += 1;
    }
}

/// Libera as paginas de usuario PROPRIAS de um PD e as suas PTs
/// (SHARED nao libera — o dono e o fb/memfd/BO).
unsafe fn destroy_pd_user(pd_pa: usize) {
    let pd = table_at(pd_pa);
    let mut idx = 0usize;
    while idx < 512 {
        let entry = *pd.add(idx);
        if entry != 0 && entry & PTE_PS == 0 {
            let pt_pa = (entry & PTE_FRAME_MASK) as usize;
            let pt = table_at(pt_pa);
            let mut j = 0usize;
            while j < 512 {
                let pte = *pt.add(j);
                if pte & PTE_PRESENT != 0
                    && pte & PTE_USER != 0
                    && pte & PTE_SHARED == 0
                {
                    frame_free((pte & PTE_FRAME_MASK) as usize);
                }
                j += 1;
            }
            frame_free(pt_pa);
        }
        idx += 1;
    }
}

unsafe fn addrspace_destroy_raw(
    pml4_pa: usize,
    pdp_pa: usize,
    pd_pa: usize,
    pd2_pa: usize,
) {
    // Libera as PTs de fb criadas (qualquer PD entry que aponte p/ PT).
    // O segundo PD nao tem PTs na criacao, mas libera igual (robustez).
    destroy_pd_tables(pd_pa);
    if pd2_pa != 0 {
        destroy_pd_tables(pd2_pa);
        frame_free(pd2_pa);
    }
    frame_free(pd_pa);
    frame_free(pdp_pa);
    frame_free(pml4_pa);
}

/// Destroi um AddrSpace por completo: libera as paginas de usuario
/// PROPRIAS (SHARED nao libera — o dono e o fb/memfd/BO), as PTs e as
/// tabelas de topo. O espaco NAO pode ser o CR3 atual (o chamador — o
/// execve — troca de CR3 antes). Espaco legado nunca e destruido.
pub unsafe fn addrspace_destroy(space: *mut AddrSpace) {
    if space.is_null() || (*space).legacy {
        return;
    }
    destroy_pd_user((*space).pd_pa);
    if (*space).pd2_pa != 0 {
        destroy_pd_user((*space).pd2_pa);
        frame_free((*space).pd2_pa);
    }
    frame_free((*space).pd_pa);
    frame_free((*space).pdp_pa);
    frame_free((*space).pml4_pa);
    drop(Box::from_raw(space));
}

/// Compartilha o espaco (thread): +1 ref. Nulo e aceito (sem espaco).
pub unsafe fn addrspace_share(space: *mut AddrSpace) -> *mut AddrSpace {
    if !space.is_null() && (*space).refcount != usize::MAX {
        (*space).refcount += 1;
    }
    space
}

/// Libera uma referencia ao espaco. Em falta de ref (0) o espaco e
/// ENFILEIRADO p/ o reaper destruir (ver `process::reaper_run`,
/// item 4 do roadmap): destruir o espaco do processo que esta
/// saindo, com o CR3 dele ainda carregado, e inseguro — o PML4
/// liberado poderia ser realocado e o proximo page walk (ex.: numa
/// IRQ) leria lixo como tabela. A destruicao acontece no scheduler,
/// ja sob o CR3 de outro processo. O execve usa `addrspace_destroy`
/// (ja trocou de CR3).
pub unsafe fn addrspace_release(space: *mut AddrSpace) {
    if space.is_null() || (*space).legacy || (*space).refcount == usize::MAX {
        return;
    }
    (*space).refcount = (*space).refcount.saturating_sub(1);
    if (*space).refcount == 0 {
        crate::process::reaper_enqueue(space);
    }
}

/// Copia de UMA pagina no fork: frame novo; se a origem for toda zero,
/// so zera o destino (o frame novo ja vem zerado pelo alocador? Nao —
/// `frame_alloc` nao zera; zera aqui); senao copia. Depois mapeia.
fn fork_copy_page(child: &mut AddrSpace, va: usize, src_pa: usize, flags: u64) {
    // Pagina zerada em faixa demand-paged (stack/arena): nao aloca
    // frame no filho — ela renasce zerada no primeiro toque. Era
    // aqui que o fork queimava ~2047 frames por processo (a stack
    // de 8 MB quase toda zero).
    if frame_is_zero(src_pa) && demand_eligible(child, va) {
        return;
    }
    let dst_pa = frame_alloc();
    if dst_pa == 0 {
        crate::serial_write_str("[ADDRSPACE] fork: sem frames p/ 0x");
        crate::serial_write_hex(va);
        crate::serial_write_str("\n");
        return;
    }
    if frame_is_zero(src_pa) {
        zero_frame(dst_pa);
    } else {
        copy_frame(dst_pa, src_pa);
    }
    if !child.map_page(va, dst_pa, flags) {
        frame_free(dst_pa);
    }
}

/// Fork por COPIA TOTAL: novo espaco com as mesmas VAs; paginas privadas
/// copiadas p/ frames novos, compartilhadas (SHARED) mapeadas com os
/// mesmos frames. O passeio das tabelas do pai e a fonte da verdade
/// (stack, brk, segmentos, mmaps — tudo que estiver mapeado como USER).
/// Pai nulo = sem espaco (thread de kernel) -> nulo.
/// Copia as paginas de usuario de UM PD do pai p/ o filho (fork).
/// `pd_base` e o VA inicial do PD (0 p/ o PD baixo, 0x40000000 p/
/// o segundo PD). Paginas SHARED sao remapeadas (mesmo frame); as
/// outras sao copiadas p/ frames novos. Entradas de 2 MB do kernel
/// pulam.
unsafe fn fork_copy_pd(child: &mut AddrSpace, parent_pd_pa: usize, pd_base: usize) {
    let pd = table_at(parent_pd_pa);
    let mut idx = 0usize;
    while idx < 512 {
        let entry = unsafe { *pd.add(idx) };
        if entry == 0 {
            idx += 1;
            continue;
        }
        if entry & PTE_PS != 0 {
            // Pagina de 2 MB: kernel (USER limpo) pula; usuario (so no
            // espaco legado) copia por pagina de 4 KB.
            if entry & PTE_USER != 0 {
                let base = (entry & PTE_FRAME_MASK) as usize;
                let va_base = pd_base + idx * 0x20_0000;
                let mut off = 0usize;
                while off < 0x20_0000 {
                    fork_copy_page(child, va_base + off, base + off, PTE_USER_FLAGS);
                    off += PAGE_SIZE;
                }
            }
            idx += 1;
            continue;
        }
        let pt_pa = (entry & PTE_FRAME_MASK) as usize;
        let pt = table_at(pt_pa);
        let mut j = 0usize;
        while j < 512 {
            let pte = unsafe { *pt.add(j) };
            if pte & PTE_PRESENT != 0 && pte & PTE_USER != 0 {
                let va = pd_base + idx * 0x20_0000 + j * PAGE_SIZE;
                let pa = (pte & PTE_FRAME_MASK) as usize;
                let flags = (pte & 0xFFF) | (pte & PTE_NX);
                if pte & PTE_SHARED != 0 {
                    if !child.map_page(va, pa, flags) {
                        crate::serial_write_str("[ADDRSPACE] fork: falha ao mapear shared 0x");
                        crate::serial_write_hex(va);
                        crate::serial_write_str("\n");
                    }
                } else {
                    fork_copy_page(child, va, pa, flags);
                }
            }
            j += 1;
        }
        idx += 1;
    }
}

pub unsafe fn addrspace_fork_copy(parent: *mut AddrSpace) -> *mut AddrSpace {
    if parent.is_null() {
        return core::ptr::null_mut();
    }
    let parent = &*parent;
    let child_raw = addrspace_new();
    if child_raw.is_null() {
        return core::ptr::null_mut();
    }
    let child = unsafe { &mut *child_raw };
    // Blocos da arena ANTES da copia: o fork_copy_page usa
    // demand_eligible(child, va) p/ pular pagina zerada da arena.
    child.arena_bump = parent.arena_bump;
    child.arena_blocks = parent.arena_blocks;
    child.brk_base = parent.brk_base;
    child.prot_ranges = parent.prot_ranges;
    fork_copy_pd(child, parent.pd_pa, 0);
    if parent.pd2_pa != 0 {
        fork_copy_pd(child, parent.pd2_pa, 0x4000_0000);
    }
    child_raw
}

// ---- Stack de usuario e framebuffer ----

/// Mapeia o topo da stack de usuario (VA fixa 0x04000000, 8 MB;
/// so USER_STACK_EAGER bytes — o resto e demand paging) no espaco dado.
/// Retorna (base, top) ou (0, 0) em falta de memoria.
/// Bytes do topo da stack mapeados eager: o build_stack escreve
/// argv/envp/auxv ali (max ~132 KB de strings) antes de o processo
/// rodar; o resto dos 8 MB e demand paging (ver demand_zero_page).
const USER_STACK_EAGER: usize = 256 * 1024;

pub fn map_user_stack(space: *mut AddrSpace) -> (usize, usize) {
    let sp = unsafe { &mut *space };
    let mut va = USER_STACK_VA + USER_STACK_SIZE - USER_STACK_EAGER;
    while va < USER_STACK_VA + USER_STACK_SIZE {
        let pa = frame_alloc();
        if pa == 0 {
            return (0, 0);
        }
        zero_frame(pa);
        if !sp.map_page(va, pa, PTE_USER_FLAGS) {
            frame_free(pa);
            return (0, 0);
        }
        va += PAGE_SIZE;
    }
    (USER_STACK_VA, USER_STACK_VA + USER_STACK_SIZE)
}

/// Liga o bit USER|SHARED nas paginas do framebuffer no espaco dado
/// (chamado pelo mmap de /dev/fb0). O framebuffer e memoria
/// compartilhada explicita: o mesmo frame fisico aparece no X, no
/// shell e no kernel (que o acessa pelo mapeamento supervisor).
pub fn map_fb_user(space: *mut AddrSpace) {
    let (fb_base, fb_len) = crate::drivers::virtio_gpu::scanout_range();
    let sp = unsafe { &mut *space };
    let mut va = fb_base & !PAGE_MASK;
    let end = fb_base + fb_len;
    while va < end {
        let pt_pa = sp.pt_for(va, false);
        if pt_pa != 0 {
            let pt = table_at(pt_pa);
            let pte = unsafe { *pt.add(pt_index(va)) };
            if pte & PTE_PRESENT != 0 {
                unsafe {
                    *pt.add(pt_index(va)) = (pte & PTE_FRAME_MASK) | PTE_SHARED_FLAGS;
                }
                invlpg(va);
            }
        }
        va += PAGE_SIZE;
    }
}

// ---- Troca de espaco ----

/// Ativa o espaco (carrega o CR3). Sem retorno ao anterior — p/ execve
/// e enter_userland.
pub unsafe fn activate(space: *mut AddrSpace) {
    if !space.is_null() {
        load_cr3((*space).cr3);
    }
}

/// Roda `f` com o CR3 do espaco dado e restaura o anterior. O closure
/// NAO pode ceder a CPU (nao chama scheduler()): o CR3 restaurado seria
/// o errado se o processo fosse trocado no meio.
pub unsafe fn with_space<R>(space: *mut AddrSpace, f: impl FnOnce() -> R) -> R {
    let prev = read_cr3();
    load_cr3((*space).cr3);
    let r = f();
    load_cr3(prev);
    r
}

/// CR3 do espaco (0 se nulo — thread de kernel, sem espaco de usuario).
pub fn space_cr3(space: *mut AddrSpace) -> usize {
    if space.is_null() {
        0
    } else {
        unsafe { (*space).cr3 }
    }
}
