// OvsbOS ORRA - Arena anonima + memfd (Fase 5, reescrito na Fase 1 do roadmap).
//
// Antes, uma arena GLOBAL (0x05000000, 48 MB) servia a todos os processos
// (espaco de endereco compartilhado). Agora a arena e POR PROCESSO
// (AddrSpace::arena_alloc/free em addrspace.rs); este modulo so guarda
// os wrappers (p/ os chamadores existentes) e os pools memfd.
//
// memfd: o backing de cada pool sao frames FISICAMENTE CONTIGUOS (o
// pool e compartilhado por mapeamento explicito: cada processo que faz
// mmap recebe os MESMOS frames nas suas tabelas, com o bit SHARED).
// O kernel acessa o backing pelo physmap (base_pa + offset), nunca por
// um VA global — nao existe mais "base VA do pool".
//
// **Caminho do Codigo:** `src/kernel/anon.rs`
// **Depende de:** [addrspace.rs](addrspace.rs) (arena por processo, frames)
// **E dependencia de:** [syscall.rs](syscall.rs) (mmap anonimo, memfd,
//   brk), [drm.rs](drm.rs) (backing de BO — ver la, nao aqui)

use spin::Mutex;

/// Aloca `size` bytes na arena do processo ATUAL. Retorna o VA ou 0.
pub fn alloc(size: usize) -> usize {
    let space = unsafe { crate::process::current_addrspace() };
    if space.is_null() {
        return 0;
    }
    unsafe { (*space).arena_alloc(size) }
}

/// Libera a faixa [addr, addr+len) da arena do processo atual
/// (munmap parcial — ver AddrSpace::arena_free_range). False se a
/// faixa nao pode ser liberada.
pub fn free_range(addr: usize, len: usize) -> bool {
    let space = unsafe { crate::process::current_addrspace() };
    if space.is_null() {
        return false;
    }
    unsafe { (*space).arena_free_range(addr, len) }
}

/// Libera um bloco da arena do processo atual (munmap). False se o
/// endereco nao for um bloco conhecido.
pub fn free(addr: usize) -> bool {
    let space = unsafe { crate::process::current_addrspace() };
    if space.is_null() {
        return false;
    }
    unsafe { (*space).arena_free(addr) }
}

// --- memfd: pools de memoria compartilhada (zero-copy, Reboot §2.7) ---

const MAX_POOLS: usize = 8;

/// Pool memfd: backing em frames contiguos (PA), tamanho logico.
/// `used` = slot ocupado. O pool nao tem VA proprio: o kernel o acessa
/// pelo physmap e cada processo o mapeia no seu espaco (SHARED).
#[derive(Clone, Copy)]
struct Pool {
    base_pa: usize,
    size: usize,
    used: bool,
}

static POOLS: Mutex<[Pool; MAX_POOLS]> = Mutex::new([Pool {
    base_pa: 0,
    size: 0,
    used: false,
}; MAX_POOLS]);

/// Cria um pool memfd vazio. Retorna o indice do pool ou None.
pub fn memfd_create() -> Option<usize> {
    let mut pools = POOLS.lock();
    for (i, p) in pools.iter_mut().enumerate() {
        if !p.used {
            p.used = true;
            p.base_pa = 0;
            p.size = 0;
            return Some(i);
        }
    }
    None
}

/// Define/redimensiona um pool (ftruncate): aloca `size` bytes em frames
/// contiguos (zerados), copiando o conteudo antigo. Retorna false se nao
/// houver memoria.
pub fn memfd_resize(idx: usize, size: usize) -> bool {
    use crate::addrspace;
    let mut pools = POOLS.lock();
    if idx >= MAX_POOLS || !pools[idx].used {
        return false;
    }
    if pools[idx].base_pa != 0 && pools[idx].size >= size {
        pools[idx].size = size;
        return true;
    }
    if size == 0 {
        if pools[idx].base_pa != 0 {
            let npages = (pools[idx].size + 4095) / 4096;
            addrspace::frame_free_contig(pools[idx].base_pa, npages);
            pools[idx].base_pa = 0;
        }
        pools[idx].size = 0;
        return true;
    }
    let npages = (size + 4095) / 4096;
    let new_pa = addrspace::frame_alloc_contig(npages);
    if new_pa == 0 {
        return false;
    }
    // Zera o run novo (mmap/memfd sao zerados por definicao) e copia o
    // conteudo antigo (via physmap).
    unsafe {
        core::ptr::write_bytes(addrspace::phys_to_virt(new_pa) as *mut u8, 0, npages * 4096);
        if pools[idx].base_pa != 0 {
            let copy = core::cmp::min(pools[idx].size, size);
            core::ptr::copy_nonoverlapping(
                addrspace::phys_to_virt(pools[idx].base_pa) as *const u8,
                addrspace::phys_to_virt(new_pa) as *mut u8,
                copy,
            );
            let old_pages = (pools[idx].size + 4095) / 4096;
            addrspace::frame_free_contig(pools[idx].base_pa, old_pages);
        }
    }
    pools[idx].base_pa = new_pa;
    pools[idx].size = size;
    true
}

/// VA (physmap, p/ acesso do kernel) + tamanho de um pool, ou None.
pub fn memfd_info(idx: usize) -> Option<(usize, usize)> {
    let pools = POOLS.lock();
    if idx >= MAX_POOLS || !pools[idx].used {
        return None;
    }
    Some((
        crate::addrspace::phys_to_virt(pools[idx].base_pa),
        pools[idx].size,
    ))
}

/// Garante que o pool tenha pelo menos `size` bytes. Retorna a VA do
/// kernel (physmap) do backing, ou None.
pub fn memfd_ensure(idx: usize, size: usize) -> Option<usize> {
    if !memfd_resize(idx, size) {
        return None;
    }
    memfd_info(idx).map(|(base, _)| base)
}

/// Mapeia o pool no espaco do processo ATUAL (p/ o mmap de memfd):
/// garante o tamanho, reserva uma faixa de VA na arena do processo e
/// mapeia os frames do pool la (SHARED). Retorna o VA ou 0.
pub fn memfd_map_current(idx: usize, size: usize) -> usize {
    if !memfd_resize(idx, size) {
        return 0;
    }
    let pa = {
        let pools = POOLS.lock();
        if idx >= MAX_POOLS || !pools[idx].used {
            return 0;
        }
        pools[idx].base_pa
    };
    if pa == 0 {
        return 0;
    }
    let space = unsafe { crate::process::current_addrspace() };
    if space.is_null() {
        return 0;
    }
    let va = unsafe { (*space).arena_reserve(size) };
    if va == 0 {
        return 0;
    }
    if !unsafe { (*space).map_shared_range(va, pa, size) } {
        unsafe {
            (*space).arena_free(va);
        }
        return 0;
    }
    va
}
