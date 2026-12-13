// OvsbOS ORRA - GEM minimo da HD 2500 (Gen7) — Fase 12, passo 3.
//
// CREATE/CLOSE + tabela de BOs por arquivo DRM. O backing sao
// frames FISICAMENTE CONTIGUOS (frame_alloc_contig, mesmo padrao
// do GEM do virgl), mapeados na GGTT por `i915_gtt::map_pages`.
// O mmap do BO e o mmap generico do DRM: o
// `DRM_IOCTL_I915_GEM_MMAP_OFFSET` devolve o offset codificado
// `((slot+1)<<32) | (handle<<12)` e o `drm::mmap_lookup` resolve
// (virgl primeiro, i915 depois) e mapeia os MESMOS frames no
// espaco do processo (SHARED).
//
// O que NAO tem neste passo (passos 6-7): relocations, EXECBUFFER2,
// BUSY/WAIT, contextos, SET_DOMAIN/SET_CACHING/SET_TILING (o
// tiling X da Gen7 e o fence register — sem ele, superficies
// renderizadas sairiam embaralhadas; o crocus so precisa dele
// no passo 7).

/// Maximo de BOs i915 simultaneos (mesmo teto do GEM do virgl).
const MAX_BOS: usize = 32;
/// Maximo de arquivos DRM (mesmo teto do `drm::MAX_FILES`).
const MAX_FILES: usize = 8;

/// Um GEM buffer object i915.
#[derive(Clone, Copy)]
struct I915Bo {
    used: bool,
    file: usize, // slot do DrmFile dono
    handle: u32, // handle GEM (por arquivo, a partir de 1)
    pa_base: usize, // backing em frames contiguos (PA)
    size: usize, // bytes, arredondado para pagina
    npages: usize,
    ggtt: u64, // offset GGTT do BO
    tiling: u32, // 0 = sem tiling (SET_TILING e passo 7)
    caching: u32, // 0 = uncached (SET_CACHING e passo 7)
}

static mut BOS: [I915Bo; MAX_BOS] = [I915Bo {
    used: false,
    file: 0,
    handle: 0,
    pa_base: 0,
    size: 0,
    npages: 0,
    ggtt: 0,
    tiling: 0,
    caching: 0,
}; MAX_BOS];
static mut NEXT_HANDLE: [u32; MAX_FILES] = [1; MAX_FILES];

/// Zera a tabela (chamado no init do driver).
pub fn init() {
    unsafe {
        for bo in BOS.iter_mut() {
            *bo = I915Bo {
                used: false,
                file: 0,
                handle: 0,
                pa_base: 0,
                size: 0,
                npages: 0,
                ggtt: 0,
                tiling: 0,
                caching: 0,
            };
        }
        for h in NEXT_HANDLE.iter_mut() {
            *h = 1;
        }
    }
}

fn find_bo(file: usize, handle: u32) -> Option<usize> {
    unsafe {
        for (i, bo) in BOS.iter().enumerate() {
            if bo.used && bo.file == file && bo.handle == handle {
                return Some(i);
            }
        }
    }
    None
}

/// Cria um BO: aloca o backing (zerado), mapeia na GGTT e devolve
/// (handle, tamanho arredondado para pagina). Errnos: -22 (EINVAL,
/// tamanho 0), -12 (ENOMEM, sem frames ou sem GGTT), -24 (EMFILE,
/// tabela cheia).
pub fn create(file: usize, size: usize) -> Result<(u32, usize), i32> {
    if file >= MAX_FILES || size == 0 {
        return Err(-22);
    }
    let size = (size + 4095) & !4095;
    let npages = size / 4096;
    let pa = crate::addrspace::frame_alloc_contig(npages);
    if pa == 0 {
        return Err(-12);
    }
    unsafe {
        core::ptr::write_bytes(crate::addrspace::phys_to_virt(pa) as *mut u8, 0, size);
    }
    let ggtt = match crate::drivers::i915_gtt::map_pages(pa, npages) {
        Some(g) => g,
        None => {
            crate::addrspace::frame_free_contig(pa, npages);
            return Err(-12);
        }
    };
    unsafe {
        for bo in BOS.iter_mut() {
            if !bo.used {
                let handle = NEXT_HANDLE[file];
                NEXT_HANDLE[file] += 1;
                *bo = I915Bo {
                    used: true,
                    file,
                    handle,
                    pa_base: pa,
                    size,
                    npages,
                    ggtt,
                    tiling: 0,
                    caching: 0,
                };
                return Ok((handle, size));
            }
        }
    }
    crate::drivers::i915_gtt::unmap(ggtt, npages);
    crate::addrspace::frame_free_contig(pa, npages);
    Err(-24)
}

/// Destroi um BO: desmapeia da GGTT e libera os frames.
/// Errnos: -2 (ENOENT, handle inexistente).
pub fn close(file: usize, handle: u32) -> Result<(), i32> {
    let bi = match find_bo(file, handle) {
        Some(i) => i,
        None => return Err(-2),
    };
    unsafe {
        let (pa, npages, ggtt) = (BOS[bi].pa_base, BOS[bi].npages, BOS[bi].ggtt);
        crate::drivers::i915_gtt::unmap(ggtt, npages);
        crate::addrspace::frame_free_contig(pa, npages);
        BOS[bi].used = false;
        BOS[bi].pa_base = 0;
    }
    Ok(())
}

/// Destroi todos os BOs de um arquivo (no `drm::file_close`).
pub fn close_all_for_file(file: usize) {
    unsafe {
        for bi in 0..MAX_BOS {
            if BOS[bi].used && BOS[bi].file == file {
                let (pa, npages, ggtt) =
                    (BOS[bi].pa_base, BOS[bi].npages, BOS[bi].ggtt);
                crate::drivers::i915_gtt::unmap(ggtt, npages);
                crate::addrspace::frame_free_contig(pa, npages);
                BOS[bi].used = false;
                BOS[bi].pa_base = 0;
            }
        }
    }
}

/// Resolve um BO para o mmap do DRM: (PA do backing, tamanho).
/// None se o handle nao existe neste arquivo.
pub fn lookup(file: usize, handle: u32) -> Option<(usize, usize)> {
    find_bo(file, handle).map(|bi| unsafe { (BOS[bi].pa_base, BOS[bi].size) })
}

/// Offset GGTT de um BO (para o EXECBUFFER2 do passo 6).
/// None se o handle nao existe.
pub fn ggtt_of(file: usize, handle: u32) -> Option<u64> {
    find_bo(file, handle).map(|bi| unsafe { BOS[bi].ggtt })
}
