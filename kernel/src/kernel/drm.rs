//! DRM minimo para o virtio-gpu virgl — Fase 7 — e para o i915
//! (HD 2500) — Fase 12, passos 1-4.
//!
//! `/dev/dri/card0` expõe os ioctls que o driver virgl do Mesa
//! (Gallium `virgl`, winsys `virgl/drm`) realmente usa:
//! genericos `VERSION`, `GET_CAP`, `GEM_CLOSE`, `SET_CLIENT_CAP` e
//! os especificos `DRM_IOCTL_VIRTGPU_*` (base `DRM_COMMAND_BASE =
//! 0x40`). Nao ha `GEM_CREATE` generico no DRM — a criacao de
//! buffers e `VIRTGPU_RESOURCE_CREATE` e o mapeamento e
//! `VIRTGPU_MAP` + `mmap(2)` comum.
//!
//! Fase 12: quando o i915 esta presente (HD 2500 no PCI), o mesmo
//! no vira o i915: o `VERSION` devolve "i915"/"20180719"/"Intel
//! Graphics" (1.6.0) e os ioctls `DRM_IOCTL_I915_*` (base 0x40)
//! passam a ser despachados para o GEM/GTT/ring do i915 — ver
//! `drivers/i915.rs`. Os numeros 0x40+ COLIDEM com os do virgl
//! (ex.: 0x46 = GETPARAM do i915 e TRANSFER_FROM_HOST do virgl):
//! o roteamento e por presenca do dispositivo, nao pelo numero.
//! Com i915 presente, o virgl nao existe (a HD 2500 so existe no
//! PC real, sem virtio-gpu); sem i915, o comportamento e o de
//! sempre (QEMU). O `GEM_CLOSE` (0x09) e generico e tenta os dois.
//!
//! Modelo de execucao sincrono: o transporte virtio do ORRA ja e
//! sincrono (`vg_cmd` -> `vq_wait`), entao o `EXECBUFFER` submete e
//! espera dentro do ioctl; o `WAIT` e trivial e nao ha fences
//! assincronos (nao existe `eventfd`/`futex` aqui).
//!
//! IDs sao escolhidos pelo kernel (o userspace nunca ve um
//! `resource_id` virtio nem um `ctx_id`): o contexto e um por
//! arquivo DRM aberto e o recurso e um contador global a partir de
//! 1000 (o scanout 2D usa rid 1 e o cursor rid 2). Os handles GEM
//! sao por arquivo (a partir de 1), como no Linux.
//!
//! O que NAO tem nesta v1 (retorna `-ENOTTY`/`-ENOSYS`): KMS
//! (`MODE_*`), PRIME (dma-buf), `RESOURCE_CREATE_BLOB` e
//! `CONTEXT_INIT` — esses dois ultimos so com as features
//! `RESOURCE_BLOB`/`CONTEXT_INIT` negociadas, que a Fase 7 v1
//! deliberadamente nao negocia (virgl classico).

use crate::drivers::i915;
use crate::drivers::virtio_gpu;
use crate::syscall;

/// Numero dos ioctls (byte baixo de `cmd`; o dispatch ignora o
/// campo de tamanho do `_IOC`, porque as versoes do Mesa divergem
/// no tamanho de algumas structs — ex.: transfer 40 vs 48 bytes).
mod nr {
    pub const VERSION: usize = 0x00;
    pub const GEM_CLOSE: usize = 0x09;
    pub const GET_CAP: usize = 0x0C;
    pub const SET_CLIENT_CAP: usize = 0x0D;
    pub const PRIME_HANDLE_TO_FD: usize = 0x2D;
    pub const PRIME_FD_TO_HANDLE: usize = 0x2E;
    pub const VIRTGPU_MAP: usize = 0x41;
    pub const VIRTGPU_EXECBUFFER: usize = 0x42;
    pub const VIRTGPU_GETPARAM: usize = 0x43;
    pub const VIRTGPU_RESOURCE_CREATE: usize = 0x44;
    pub const VIRTGPU_RESOURCE_INFO: usize = 0x45;
    pub const VIRTGPU_TRANSFER_FROM_HOST: usize = 0x46;
    pub const VIRTGPU_TRANSFER_TO_HOST: usize = 0x47;
    pub const VIRTGPU_WAIT: usize = 0x48;
    pub const VIRTGPU_GET_CAPS: usize = 0x49;
    pub const VIRTGPU_RESOURCE_CREATE_BLOB: usize = 0x4A;
    pub const VIRTGPU_CONTEXT_INIT: usize = 0x4B;
}

/// Numeros dos ioctls i915 (base `DRM_COMMAND_BASE = 0x40`, header
/// UAPI `i915_drm.h` do Mesa 25.2.8 — o que o crocus usa).
/// Atencao: colidem com os do virgl (0x40+); o roteamento e por
/// presenca do dispositivo (ver `ioctl_drm`).
mod i915_nr {
    pub const GETPARAM: usize = 0x46;
    pub const GEM_MMAP: usize = 0x5E;
    pub const GEM_CREATE: usize = 0x5B;
    pub const GEM_MMAP_OFFSET: usize = 0x64;
    pub const GEM_GET_APERTURE: usize = 0x63;
    pub const GEM_EXECBUFFER2: usize = 0x69;
    pub const GEM_BUSY: usize = 0x57;
    pub const GEM_THROTTLE: usize = 0x58;
    pub const GEM_SET_DOMAIN: usize = 0x5F;
    pub const GEM_SET_TILING: usize = 0x61;
    pub const GEM_GET_TILING: usize = 0x62;
    pub const GEM_WAIT: usize = 0x6C;
    pub const GEM_CONTEXT_CREATE: usize = 0x6D;
    pub const GEM_SET_CACHING: usize = 0x6F;
}

/// Parametros do I915_GETPARAM (`i915_drm.h` do Mesa 25.2.8).
mod i915_param {
    pub const CHIPSET_ID: i32 = 4;
    pub const HAS_GEM: i32 = 5;
    pub const NUM_FENCES_AVAIL: i32 = 6;
    pub const HAS_OVERLAY: i32 = 7;
    pub const HAS_PAGEFLIPPING: i32 = 8;
    pub const HAS_EXECBUF2: i32 = 9;
    pub const HAS_BSD: i32 = 10;
    pub const HAS_BLT: i32 = 11;
    pub const HAS_RELAXED_FENCING: i32 = 12;
    pub const HAS_COHERENT_RINGS: i32 = 13;
    pub const HAS_EXEC_CONSTANTS: i32 = 14;
    pub const HAS_RELAXED_DELTA: i32 = 15;
    pub const HAS_GEN7_SOL_RESET: i32 = 16;
    pub const HAS_LLC: i32 = 17;
    pub const HAS_ALIASING_PPGTT: i32 = 18;
    pub const HAS_WAIT_TIMEOUT: i32 = 19;
    pub const HAS_SEMAPHORES: i32 = 20;
    pub const HAS_PRIME_VMAP_FLUSH: i32 = 21;
    pub const HAS_VEBOX: i32 = 22;
    pub const HAS_SECURE_BATCHES: i32 = 23;
    pub const HAS_PINNED_BATCHES: i32 = 24;
    pub const HAS_EXEC_NO_RELOC: i32 = 25;
    pub const HAS_EXEC_HANDLE_LUT: i32 = 26;
    pub const HAS_WT: i32 = 27;
    pub const CMD_PARSER_VERSION: i32 = 28;
    pub const HAS_COHERENT_PHYS_GTT: i32 = 29;
    pub const MMAP_VERSION: i32 = 30;
    pub const HAS_BSD2: i32 = 31;
    pub const REVISION: i32 = 32;
    pub const SUBSLICE_TOTAL: i32 = 33;
    pub const EU_TOTAL: i32 = 34;
    pub const HAS_GPU_RESET: i32 = 35;
    pub const HAS_RESOURCE_STREAMER: i32 = 36;
    pub const HAS_EXEC_SOFTPIN: i32 = 37;
    pub const HAS_POOLED_EU: i32 = 38;
    pub const MIN_EU_IN_POOL: i32 = 39;
    pub const MMAP_GTT_VERSION: i32 = 40;
    pub const HAS_SCHEDULER: i32 = 41;
}

/// Parametros do GETPARAM (virtgpu_drm.h).
mod param {
    pub const P_3D_FEATURES: u64 = 1;
    pub const CAPSET_QUERY_FIX: u64 = 2;
    pub const RESOURCE_BLOB: u64 = 3;
    pub const HOST_VISIBLE: u64 = 4;
    pub const CROSS_DEVICE: u64 = 5;
    pub const CONTEXT_INIT: u64 = 6;
    pub const SUPPORTED_CAPSET_IDS: u64 = 7;
    pub const EXPLICIT_DEBUG_NAME: u64 = 8;
}

/// Capacidades do GET_CAP (drm.h).
mod cap {
    pub const DUMB_BUFFER: u64 = 1;
    pub const PRIME: u64 = 5;
    pub const TIMESTAMP_MONOTONIC: u64 = 6;
    pub const SYNCOBJ: u64 = 13;
}

const MAX_FILES: usize = 8;
const MAX_BOS: usize = 32;
const MAX_BO_HANDLES: usize = 16;
const MAX_CMD_STREAM: usize = 65536;
const FIRST_RES_ID: u32 = 1000;

/// Um arquivo /dev/dri/card0 aberto: um contexto virgl por arquivo.
#[derive(Clone, Copy)]
struct DrmFile {
    used: bool,
    ctx_id: u32, // 0 = contexto ainda nao criado
    next_handle: u32,
    /// true = aberto via /dev/dri/renderD128 (no de render); false =
    /// /dev/dri/card0 (no primario). O fstat devolve o rdev certo
    /// (226:128 vs 226:0); os ioctls sao os mesmos.
    render: bool,
}

/// Um GEM buffer object (recurso 3D). O backing sao frames FISICOS
/// contiguos (PA) — o dispositivo faz DMA p/ o PA (a VA antiga era ==
/// PA por identidade; com espacos de endereco por processo nao ha mais
/// VA global do backing). Cada processo que faz mmap do BO recebe os
/// MESMOS frames nas suas tabelas (SHARED — ver mmap_lookup).
#[derive(Clone, Copy)]
struct GemBo {
    used: bool,
    file: usize, // slot do DrmFile dono
    handle: u32, // handle GEM (por arquivo)
    res_id: u32, // resource_id virtio (global)
    pa_base: usize, // backing em frames contiguos (PA)
    size: usize, // bytes, arredondado para pagina
    stride: u32, // bytes por linha (w * 4)
    attached: bool, // ja anexado ao contexto do arquivo
}

static mut FILES: [DrmFile; MAX_FILES] = [DrmFile {
    used: false,
    ctx_id: 0,
    next_handle: 1,
    render: false,
}; MAX_FILES];
static mut BOS: [GemBo; MAX_BOS] = [GemBo {
    used: false,
    file: 0,
    handle: 0,
    res_id: 0,
    pa_base: 0,
    size: 0,
    stride: 0,
    attached: false,
}; MAX_BOS];
static mut NEXT_CTX_ID: u32 = 1;
static mut NEXT_RES_ID: u32 = FIRST_RES_ID;

/// Buffer de staging do stream de comandos virgl (EXECBUFFER).
/// Estatico, nunca na stack: o dispositivo le via DMA enquanto o
/// `vq_wait` cede a CPU (mesma regra do scanout_flush).
static mut EXEC_BUF: [u8; MAX_CMD_STREAM] = [0; MAX_CMD_STREAM];
static mut EXEC_HANDLES: [u32; MAX_BO_HANDLES] = [0; MAX_BO_HANDLES];

/// Erro de syscall: recebe o errno JA NEGATIVO (ex.: -22) e devolve
/// o u64 correspondente (0xFFFF...FFEA), como os helpers de
/// syscalls.rs/syscall.rs. O helper anterior fazia `(-e)` — todos os
/// call sites passam o valor negativo, entao todo erro do DRM voltava
/// POSITIVO (+22, +14...): o musl ioctl() devolvia o valor cru, o
/// libdrm nao via -1 e o winsys nao fazia o fallback do GET_CAPS
/// (capset 2 -> 22 em vez de -EINVAL -> sem capset 1 -> caps zeradas).
fn errno(e: i32) -> u64 {
    e as i64 as u64
}

// --- leitura/escrita de memoria do usuario (validada) ---

fn r32(addr: usize, off: usize) -> u32 {
    unsafe { core::ptr::read((addr + off) as *const u32) }
}
fn r64(addr: usize, off: usize) -> u64 {
    unsafe { core::ptr::read((addr + off) as *const u64) }
}
fn w32(addr: usize, off: usize, v: u32) {
    unsafe { core::ptr::write((addr + off) as *mut u32, v) }
}
fn w64(addr: usize, off: usize, v: u64) {
    unsafe { core::ptr::write((addr + off) as *mut u64, v) }
}

// --- ciclo de vida do arquivo ---

/// Abre um /dev/dri/card0: aloca um slot de arquivo. O contexto
/// virgl e criado sob demanda no primeiro RESOURCE_CREATE ou
/// EXECBUFFER (se o host nao oferece virgl, o open ainda funciona
/// e os ioctls 3D devolvem -ENODEV; o GETPARAM reporta 0).
pub fn file_open() -> Option<usize> {
    file_open_node(false)
}

/// Abre /dev/dri/renderD128 (no de render, minor 128).
pub fn file_open_render() -> Option<usize> {
    file_open_node(true)
}

/// true se o arquivo DRM foi aberto via renderD128.
pub fn file_is_render(slot: usize) -> bool {
    unsafe { slot < MAX_FILES && FILES[slot].used && FILES[slot].render }
}

fn file_open_node(render: bool) -> Option<usize> {
    unsafe {
        for (i, f) in FILES.iter_mut().enumerate() {
            if !f.used {
                f.used = true;
                f.ctx_id = 0;
                f.next_handle = 1;
                f.render = render;
                return Some(i);
            }
        }
    }
    None
}

/// Destroi um BO: desanexa do dispositivo e libera os frames do
/// backing. Chamado pelo GEM_CLOSE e pelo file_close. (Antes o backing
/// era um bloco da arena anonima e nunca era liberado — vazava; agora
/// os frames voltam p/ o alocador. O contrato e o do DRM: o cliente
/// faz munmap ANTES do GEM_CLOSE — o munmap libera a reserva de VA na
/// arena do processo, e aqui se liberam os frames.)
fn bo_destroy(bi: usize) {
    unsafe {
        if !BOS[bi].used {
            return;
        }
        let _ = virtio_gpu::resource_unref(BOS[bi].res_id);
        if BOS[bi].pa_base != 0 {
            let npages = (BOS[bi].size + 4095) / 4096;
            crate::addrspace::frame_free_contig(BOS[bi].pa_base, npages);
        }
        BOS[bi].used = false;
        BOS[bi].pa_base = 0;
    }
}

/// Fecha um arquivo DRM: destroi o contexto e libera os recursos
/// 3D dele (o `do_exit` ja fecha todos os fds, entao um cliente
/// Mesa que morre nao vaza contexto).
pub fn file_close(slot: usize) {
    unsafe {
        if slot >= MAX_FILES || !FILES[slot].used {
            return;
        }
        for bi in 0..MAX_BOS {
            if BOS[bi].used && BOS[bi].file == slot {
                bo_destroy(bi);
            }
        }
        // Fase 12: BOs i915 do arquivo (se o driver esta presente).
        crate::drivers::i915_gem::close_all_for_file(slot);
        let ctx = FILES[slot].ctx_id;
        if ctx != 0 {
            let _ = virtio_gpu::ctx_destroy(ctx);
        }
        FILES[slot].used = false;
        FILES[slot].ctx_id = 0;
        FILES[slot].render = false;
    }
}

/// Garante um contexto virgl para o arquivo (cria na primeira vez).
/// Retorna o ctx_id ou um errno negativo.
fn ensure_ctx(slot: usize) -> Result<u32, i32> {
    unsafe {
        if !virtio_gpu::virgl_offered() {
            return Err(-19); // ENODEV: host sem virgl
        }
        if FILES[slot].ctx_id != 0 {
            return Ok(FILES[slot].ctx_id);
        }
        let ctx = NEXT_CTX_ID;
        NEXT_CTX_ID += 1;
        if virtio_gpu::ctx_create(ctx) < 0 {
            return Err(-5); // EIO
        }
        FILES[slot].ctx_id = ctx;
        Ok(ctx)
    }
}

fn find_bo(slot: usize, handle: u32) -> Option<usize> {
    unsafe {
        for (i, bo) in BOS.iter().enumerate() {
            if bo.used && bo.file == slot && bo.handle == handle {
                return Some(i);
            }
        }
    }
    None
}

/// Resolve um offset de mmap (devolvido pelo VIRTGPU_MAP) e mapeia o
/// BO no espaco do processo CHAMADOR (SHARED), devolvendo o VA.
/// Offset = ((slot+1) << 32) | (handle << 12): o slot vive nos bits
/// 32+ e o handle nos bits 12..31, entao o handle se le dos 32 bits
/// baixos (>>12 apos mascarar), nao do offset inteiro deslocado — o
/// deslocamento traria os bits do slot para dentro do handle (bug
/// visto em 2026-12-04: handle 1 virava 0x100001 e o mmap devolvia 0).
/// Cada processo que faz mmap recebe os MESMOS frames nas suas
/// tabelas (o dispositivo DMA p/ o PA) — e o mapeamento explicito de
/// memoria compartilhada do DRM (Fase 1 do roadmap).
pub fn mmap_lookup(off: usize, len: usize) -> usize {
    let slot = ((off >> 32) as usize).wrapping_sub(1);
    let handle = ((off & 0xFFFF_FFFF) >> 12) as u32;
    if slot >= MAX_FILES {
        return 0;
    }
    let bi = match find_bo(slot, handle) {
        Some(i) => i,
        None => {
            // Fase 12: sem BO virgl — tenta o BO i915 (mesmo
            // esquema de offset: ((slot+1)<<32)|(handle<<12)).
            return match crate::drivers::i915_gem::lookup(slot, handle) {
                Some((pa, size)) => map_shared(pa, size, len),
                None => 0,
            };
        }
    };
    let (pa, size) = unsafe { (BOS[bi].pa_base, BOS[bi].size) };
    map_shared(pa, size, len)
}

/// Mapeia `len` bytes do backing em `pa` (SHARED) no espaco do
/// processo chamador e devolve o VA (0 em erro). Trecho comum do
/// mmap_lookup (virgl e i915 usam o mesmo backing contiguo).
fn map_shared(pa: usize, size: usize, len: usize) -> usize {
    if pa == 0 || len > size {
        return 0;
    }
    let space = unsafe { crate::process::current_addrspace() };
    if space.is_null() {
        return 0;
    }
    let va = unsafe { (*space).arena_reserve(len) };
    if va == 0 {
        return 0;
    }
    if !unsafe { (*space).map_shared_range(va, pa, len) } {
        unsafe {
            (*space).arena_free(va);
        }
        return 0;
    }
    va
}

// --- ioctls ---

/// Dispatch de ioctl do /dev/dri/card0. `slot` e o indice do
/// arquivo DRM (guardado no `fd.sock`). Retorna 0 ou `-errno`
/// (codificado como u64, mesma convencao do resto da camada Linux).
pub fn ioctl_drm(slot: usize, cmd: usize, arg: usize) -> u64 {
    if slot >= MAX_FILES || unsafe { !FILES[slot].used } {
        return errno(-9); // EBADF
    }
    // Fase 12: com o i915 presente, os numeros 0x40+ sao do i915
    // (colidem com os do virgl — ver o cabecalho do arquivo). O
    // braco com guarda vem ANTES dos bracos virgl; os genericos
    // (VERSION, GEM_CLOSE) sao despachados abaixo com o driver
    // certo dentro de cada handler.
    if i915::present() {
        match cmd & 0xFF {
            i915_nr::GETPARAM => return ioctl_i915_getparam(arg),
            i915_nr::GEM_CREATE => return ioctl_i915_gem_create(slot, arg),
            i915_nr::GEM_MMAP_OFFSET => return ioctl_i915_gem_mmap_offset(slot, arg),
            i915_nr::GEM_GET_APERTURE => return ioctl_i915_gem_get_aperture(arg),
            // Passos 6-7 (ainda nao existem): ENOTTY honesto.
            i915_nr::GEM_MMAP
            | i915_nr::GEM_SET_DOMAIN
            | i915_nr::GEM_SET_TILING
            | i915_nr::GEM_GET_TILING
            | i915_nr::GEM_EXECBUFFER2
            | i915_nr::GEM_BUSY
            | i915_nr::GEM_WAIT
            | i915_nr::GEM_THROTTLE
            | i915_nr::GEM_CONTEXT_CREATE
            | i915_nr::GEM_SET_CACHING => return errno(-25),
            _ => {}
        }
    }
    match cmd & 0xFF {
        nr::VERSION => ioctl_version(arg),
        nr::GET_CAP => ioctl_get_cap(arg),
        nr::SET_CLIENT_CAP => ioctl_set_client_cap(arg),
        nr::GEM_CLOSE => ioctl_gem_close(slot, arg),
        nr::PRIME_HANDLE_TO_FD | nr::PRIME_FD_TO_HANDLE => errno(-38), // ENOSYS (v1)
        nr::VIRTGPU_GETPARAM => ioctl_getparam(arg),
        nr::VIRTGPU_GET_CAPS => ioctl_get_caps(arg),
        nr::VIRTGPU_RESOURCE_CREATE => ioctl_resource_create(slot, arg),
        nr::VIRTGPU_RESOURCE_INFO => ioctl_resource_info(slot, arg),
        nr::VIRTGPU_MAP => ioctl_map(slot, arg),
        nr::VIRTGPU_EXECBUFFER => ioctl_execbuffer(slot, arg),
        nr::VIRTGPU_TRANSFER_TO_HOST => ioctl_transfer(slot, arg, true),
        nr::VIRTGPU_TRANSFER_FROM_HOST => ioctl_transfer(slot, arg, false),
        nr::VIRTGPU_WAIT => ioctl_wait(slot, arg),
        nr::VIRTGPU_RESOURCE_CREATE_BLOB | nr::VIRTGPU_CONTEXT_INIT => {
            errno(-38) // ENOSYS: so com RESOURCE_BLOB/CONTEXT_INIT
        }
        _ => errno(-25), // ENOTTY (inclui todo o KMS nesta v1)
    }
}

/// struct drm_version (64 bytes): major/minor/patchlevel, depois
/// name_len/name, date_len/date, desc_len/desc.
fn ioctl_version(arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 64) {
        return errno(-14); // EFAULT
    }
    let (name, date, desc, major, minor, patch) = if i915::present() {
        // Fase 12: o no e o i915 — o libdrm/crocus identifica o
        // driver pelo nome e pela versao (1.6.0 = 20180719, o
        // kernel que o crocus do Mesa 25.2.8 espera p/ Gen7).
        (
            b"i915".as_slice(),
            b"20180719".as_slice(),
            b"Intel Graphics".as_slice(),
            1u32,
            6u32,
            0u32,
        )
    } else {
        (b"virtio_gpu".as_slice(), b"20201211".as_slice(), b"Virtio GPU".as_slice(), 0u32, 0u32, 0u32)
    };
    let name_len = r32(arg, 16) as usize; // name_len
    let name_ptr = r64(arg, 24) as usize;
    let date_len = r32(arg, 32) as usize;
    let date_ptr = r64(arg, 40) as usize;
    let desc_len = r32(arg, 48) as usize;
    let desc_ptr = r64(arg, 56) as usize;
    w32(arg, 0, major); // version_major
    // version_minor = 0 no virgl (nao 1): o Mesa usa minor >= 1 para
    // pedir fence_fd no EXECBUFFER (VIRGL_DRM_VERSION_FENCE_FD =
    // (0,1)) e o ORRA nao tem sync_file/eventfd para entregar um
    // fence fd. Com minor 0 o virgl usa o caminho legado (fence =
    // recurso de 8 bytes + DRM_IOCTL_VIRTGPU_WAIT), que o modelo
    // sincrono ja cobre. No i915 o minor e 6 (1.6.0, sem fence_fd
    // envolvido — o EXECBUFFER2 so existe no passo 6).
    w32(arg, 4, minor); // version_minor
    w32(arg, 8, patch); // version_patchlevel
    // O libdrm faz o ioctl DUAS vezes: na primeira, name_len/date_len/
    // desc_len veem zerados (ou lixo) e o kernel deve DEVOLVER os
    // comprimentos necessarios — sem isso o drmGetVersion aloca um
    // buffer de tamanho errado e o nome volta lixo ("S" com lixo).
    w64(arg, 16, name.len() as u64); // name_len
    w64(arg, 32, date.len() as u64); // date_len
    w64(arg, 48, desc.len() as u64); // desc_len
    if name_ptr != 0 && name_len > 0 && syscall::user_range_ok(name_ptr, name_len) {
        let n = core::cmp::min(name_len, name.len());
        unsafe {
            core::ptr::copy_nonoverlapping(name.as_ptr(), name_ptr as *mut u8, n);
        }
    }
    if date_ptr != 0 && date_len > 0 && syscall::user_range_ok(date_ptr, date_len) {
        let n = core::cmp::min(date_len, date.len());
        unsafe {
            core::ptr::copy_nonoverlapping(date.as_ptr(), date_ptr as *mut u8, n);
        }
    }
    if desc_ptr != 0 && desc_len > 0 && syscall::user_range_ok(desc_ptr, desc_len) {
        let n = core::cmp::min(desc_len, desc.len());
        unsafe {
            core::ptr::copy_nonoverlapping(desc.as_ptr(), desc_ptr as *mut u8, n);
        }
    }
    0
}

fn ioctl_get_cap(arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    let capability = r64(arg, 0);
    let value: u64 = match capability {
        cap::DUMB_BUFFER => 0,         // sem MODE_CREATE_DUMB na v1
        cap::PRIME => 0,               // sem PRIME na v1
        cap::TIMESTAMP_MONOTONIC => 0, // sem relogio real
        cap::SYNCOBJ => 0,             // sem syncobj
        _ => 0,
    };
    w64(arg, 8, value);
    0
}

fn ioctl_set_client_cap(arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    // STEREO_3D(1), UNIVERSAL_PLANES(2), ASPECT_RATIO(4): aceita e
    // ignora. ATOMIC(3): -EINVAL, para o Mesa cair para o KMS legado.
    match r64(arg, 0) {
        3 => errno(-22),
        _ => 0,
    }
}

fn ioctl_getparam(arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    let param = r64(arg, 0);
    // ATENCAO: o campo `value` do drm_virtgpu_getparam NAO e o valor
    // — e um PONTEIRO p/ onde o kernel escreve o valor (o driver real
    // faz copy_to_user(u64_to_user_ptr(param->value), &value,
    // sizeof(int))). O winsys do Mesa passa &value e le a variavel
    // local depois do ioctl; escrever o valor no struct (offset 8)
    // deixa a variavel em 0 e o winsys conclui "sem 3D" (bug que
    // travou o egl-test: params todos 0). Escreve 4 bytes, como o
    // kernel (sizeof(int)); o chamador zera o u64 antes.
    let out_ptr = r64(arg, 8) as usize;
    let value: u64 = match param {
        param::P_3D_FEATURES => {
            if virtio_gpu::virgl_offered() {
                1
            } else {
                0
            }
        }
        param::CAPSET_QUERY_FIX => 1,
        param::RESOURCE_BLOB => 0,
        param::HOST_VISIBLE => 0,
        param::CROSS_DEVICE => 0,
        param::CONTEXT_INIT => 0,
        param::SUPPORTED_CAPSET_IDS => {
            if virtio_gpu::virgl_offered() {
                1 << 1 // bit do capset virgl (id 1)
            } else {
                0
            }
        }
        param::EXPLICIT_DEBUG_NAME => 0,
        _ => return errno(-22),
    };
    if out_ptr == 0 || !syscall::user_range_ok(out_ptr, 4) {
        return errno(-14);
    }
    w32(out_ptr, 0, value as u32);
    0
}

fn ioctl_get_caps(arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 24) {
        return errno(-14);
    }
    let cap_set_id = r32(arg, 0);
    let size = r32(arg, 16) as usize;
    let addr = r64(arg, 8) as usize;
    let data = match virtio_gpu::capset(cap_set_id) {
        Some(d) => d,
        None => return errno(-22),
    };
    let n = core::cmp::min(size, data.len());
    if addr != 0 && n > 0 {
        if !syscall::user_range_ok(addr, n) {
            return errno(-14);
        }
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), addr as *mut u8, n);
        }
    }
    0
}

fn ioctl_resource_create(slot: usize, arg: usize) -> u64 {
    // struct drm_virtgpu_resource_create (56 bytes: 13 u32 + size u32
    // em 48 + stride u32 em 52).
    if arg == 0 || !syscall::user_range_ok(arg, 56) {
        return errno(-14);
    }
    let target = r32(arg, 0);
    let format = r32(arg, 4);
    let bind = r32(arg, 8);
    let width = r32(arg, 12);
    let height = r32(arg, 16);
    let depth = r32(arg, 20);
    let array_size = r32(arg, 24);
    let last_level = r32(arg, 28);
    let nr_samples = r32(arg, 32);
    let flags = r32(arg, 36);
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return errno(-22);
    }
    let depth = if depth == 0 { 1 } else { depth };
    let array_size = if array_size == 0 { 1 } else { array_size };
    // v1: 4 bytes por pixel (formatos de render target do virgl).
    // Tamanho arredondado para pagina, minimo uma pagina.
    let mut size = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(depth as usize)
        .saturating_mul(array_size as usize)
        .saturating_mul(4);
    size = (size + 4095) & !4095;
    if size == 0 {
        size = 4096;
    }
    let ctx = match ensure_ctx(slot) {
        Ok(c) => c,
        Err(e) => return errno(e),
    };
    // Backing em frames FISICAMENTE CONTIGUOS (o dispositivo faz DMA
    // p/ o PA — a VA antiga era == PA por identidade; com espacos por
    // processo nao ha mais VA global do backing). Zerado (mmap/memfd
    // sao zerados por definicao).
    let npages = (size + 4095) / 4096;
    let pa = crate::addrspace::frame_alloc_contig(npages);
    if pa == 0 {
        return errno(-12); // ENOMEM
    }
    unsafe {
        core::ptr::write_bytes(crate::addrspace::phys_to_virt(pa) as *mut u8, 0, size);
    }
    let res_id = unsafe {
        let r = NEXT_RES_ID;
        NEXT_RES_ID += 1;
        r
    };
    if virtio_gpu::resource_create_3d(
        res_id, target, format, bind, width, height, depth, array_size,
        last_level, nr_samples, flags,
    ) < 0
    {
        crate::addrspace::frame_free_contig(pa, npages);
        return errno(-5);
    }
    if virtio_gpu::resource_attach_backing(res_id, pa as u64, size as u32) < 0 {
        crate::addrspace::frame_free_contig(pa, npages);
        let _ = virtio_gpu::resource_unref(res_id);
        return errno(-5);
    }
    unsafe {
        for bo in BOS.iter_mut() {
            if !bo.used {
                let handle = FILES[slot].next_handle;
                FILES[slot].next_handle += 1;
                *bo = GemBo {
                    used: true,
                    file: slot,
                    handle,
                    res_id,
                    pa_base: pa,
                    size,
                    stride: width * 4,
                    attached: false,
                };
                // bo_handle (in/out), res_handle, size, stride.
                // Layout REAL do struct (virtgpu_drm.h): 13 u32; size e
                // u32 em 48 e stride u32 em 52 (o codigo antigo escrevia
                // size como u64 em 48 e stride em 56 — fora do struct).
                w32(arg, 40, handle);
                w32(arg, 44, res_id);
                w32(arg, 48, size as u32);
                w32(arg, 52, width * 4);
                let _ = ctx;
                return 0;
            }
        }
    }
    let _ = virtio_gpu::resource_unref(res_id);
    errno(-24) // EMFILE: tabela de BOs cheia
}

fn ioctl_resource_info(slot: usize, arg: usize) -> u64 {
    // struct drm_virtgpu_resource_info (16 bytes): bo_handle @0,
    // res_handle @4, size u32 @8, stride u32 @12. (O codigo antigo
    // lia/escrevia como se size fosse u64 em 8 e escrevia em 16 — fora
    // do struct de 16 bytes.)
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    let handle = r32(arg, 0);
    let i = match find_bo(slot, handle) {
        Some(i) => i,
        None => return errno(-2),
    };
    unsafe {
        w32(arg, 4, BOS[i].res_id);
        w32(arg, 8, BOS[i].size as u32);
        w32(arg, 12, BOS[i].stride);
    }
    0
}

fn ioctl_map(slot: usize, arg: usize) -> u64 {
    // struct drm_virtgpu_map (16 bytes) REAL (virtgpu_drm.h):
    // u64 offset @0 (saida), u32 handle @8 (entrada), u32 pad @12.
    // O codigo antigo lia handle em 0 e escrevia offset em 8 — o
    // inverso; o Mesa passava handle=1 e o kernel lia 0 (os 32 bits
    // baixos do offset zerado) e devolvia -ENOENT.
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    let handle = r32(arg, 8);
    if find_bo(slot, handle).is_none() {
        return errno(-2);
    }
    let off: u64 = (((slot as u64) + 1) << 32) | ((handle as u64) << 12);
    w64(arg, 0, off);
    0
}

fn ioctl_execbuffer(slot: usize, arg: usize) -> u64 {
    // struct drm_virtgpu_execbuffer (32 bytes).
    if arg == 0 || !syscall::user_range_ok(arg, 32) {
        return errno(-14);
    }
    let flags = r32(arg, 0);
    let size = r32(arg, 4) as usize;
    let command = r64(arg, 8) as usize;
    let bo_handles = r64(arg, 16) as usize;
    let num_bo_handles = r32(arg, 24) as usize;
    let fence_fd = r32(arg, 28) as i32;
    // v1: sem fence_fd de saida (nao ha sync_file/eventfd).
    if flags != 0 || fence_fd != -1 {
        return errno(-22);
    }
    if size == 0 || size > MAX_CMD_STREAM || command == 0 {
        return errno(-22);
    }
    if num_bo_handles > MAX_BO_HANDLES {
        return errno(-22);
    }
    if !syscall::user_range_ok(command, size) {
        return errno(-14);
    }
    if num_bo_handles > 0 {
        if bo_handles == 0
            || !syscall::user_range_ok(bo_handles, num_bo_handles * 4)
        {
            return errno(-14);
        }
    }
    // Copia o stream e os handles para staging do kernel (nunca
    // passa ponteiro de usuario ao dispositivo: outro processo pode
    // sobrescrever o buffer enquanto o vq_wait cede a CPU).
    unsafe {
        core::ptr::copy_nonoverlapping(
            command as *const u8,
            EXEC_BUF.as_mut_ptr(),
            size,
        );
        for i in 0..num_bo_handles {
            EXEC_HANDLES[i] =
                core::ptr::read((bo_handles + i * 4) as *const u32);
        }
    }
    let ctx = match ensure_ctx(slot) {
        Ok(c) => c,
        Err(e) => return errno(e),
    };
    for i in 0..num_bo_handles {
        let h = unsafe { EXEC_HANDLES[i] };
        let bi = match find_bo(slot, h) {
            Some(bi) => bi,
            None => return errno(-2),
        };
        unsafe {
            if !BOS[bi].attached {
                if virtio_gpu::ctx_attach_resource(ctx, BOS[bi].res_id) < 0 {
                    return errno(-5);
                }
                BOS[bi].attached = true;
            }
        }
    }
    let rc = unsafe {
        virtio_gpu::submit_3d(ctx, EXEC_BUF.as_mut_ptr(), size as u32)
    };
    if rc < 0 {
        return errno(-5);
    }
    0
}

fn ioctl_transfer(slot: usize, arg: usize, to_host: bool) -> u64 {
    // struct drm_virtgpu_3d_transfer_{to,from}_host: 48 bytes na
    // versao nova, 40 na antiga (sem stride/layer_stride).
    if arg == 0 || !syscall::user_range_ok(arg, 40) {
        return errno(-14);
    }
    let handle = r32(arg, 0);
    let bx = r32(arg, 4);
    let by = r32(arg, 8);
    let bz = r32(arg, 12);
    let bw = r32(arg, 16);
    let bh = r32(arg, 20);
    let bd = r32(arg, 24);
    let level = r32(arg, 28);
    let offset = r32(arg, 32) as u64; // u32 no struct real (36/48 bytes)
    let (stride, layer_stride) = if syscall::user_range_ok(arg, 48) {
        (r32(arg, 40), r32(arg, 44))
    } else {
        (0, 0)
    };
    let bi = match find_bo(slot, handle) {
        Some(bi) => bi,
        None => return errno(-2),
    };
    let (res_id, bo_stride) = unsafe { (BOS[bi].res_id, BOS[bi].stride) };
    let stride = if stride == 0 { bo_stride } else { stride };
    let rc = if to_host {
        virtio_gpu::transfer_to_host_3d(
            res_id, bx, by, bz, bw, bh, bd, offset, level, stride,
            layer_stride,
        )
    } else {
        virtio_gpu::transfer_from_host_3d(
            res_id, bx, by, bz, bw, bh, bd, offset, level, stride,
            layer_stride,
        )
    };
    if rc < 0 {
        return errno(-5);
    }
    0
}

fn ioctl_wait(slot: usize, arg: usize) -> u64 {
    // struct drm_virtgpu_3d_wait (8 bytes). Modelo sincrono: todo
    // submit ja completou no vq_wait, entao o WAIT sempre retorna 0
    // (a menos que o handle nao exista).
    if arg == 0 || !syscall::user_range_ok(arg, 8) {
        return errno(-14);
    }
    let handle = r32(arg, 0);
    if find_bo(slot, handle).is_none() {
        return errno(-2);
    }
    0
}

fn ioctl_gem_close(slot: usize, arg: usize) -> u64 {
    // struct drm_gem_close (8 bytes).
    if arg == 0 || !syscall::user_range_ok(arg, 8) {
        return errno(-14);
    }
    let handle = r32(arg, 0);
    let bi = match find_bo(slot, handle) {
        Some(bi) => bi,
        // Fase 12: sem BO virgl — tenta o BO i915.
        None => {
            return match crate::drivers::i915_gem::close(slot, handle) {
                Ok(()) => 0,
                Err(e) => errno(e),
            };
        }
    };
    bo_destroy(bi);
    0
}

// --- ioctls i915 (Fase 12, passos 1-4) ---

/// `DRM_IOCTL_I915_GETPARAM`: struct drm_i915_getparam (16 bytes):
/// param (s32 @0), value (int* @8 — o kernel escreve um u32 no
/// destino, como o virgl faz no GETPARAM). Parametro desconhecido
/// devolve -EINVAL. Valores honestos p/ os passos 1-4: HAS_EXECBUF2
/// e 0 (ainda nao existe — vira 1 no passo 6), HAS_ALIASING_PPGTT
/// 0, HAS_EXEC_SOFTPIN 0 (relocations no MVP), HAS_WAIT_TIMEOUT 0,
/// MMAP_VERSION/MMAP_GTT_VERSION 0.
fn ioctl_i915_getparam(arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    let param = r32(arg, 0) as i32;
    let value_ptr = r64(arg, 8) as usize;
    if value_ptr == 0 || !syscall::user_range_ok(value_ptr, 4) {
        return errno(-14);
    }
    let value: u32 = match param {
        i915_param::CHIPSET_ID => i915::device_id() as u32,
        i915_param::HAS_GEM => 1,
        i915_param::NUM_FENCES_AVAIL => 0,
        i915_param::HAS_OVERLAY => 0,
        i915_param::HAS_PAGEFLIPPING => 0,
        i915_param::HAS_EXECBUF2 => 0,
        i915_param::HAS_BSD => 0,
        i915_param::HAS_BLT => 0,
        i915_param::HAS_RELAXED_FENCING => 1,
        i915_param::HAS_COHERENT_RINGS => 0,
        i915_param::HAS_EXEC_CONSTANTS => 0,
        i915_param::HAS_RELAXED_DELTA => 0,
        i915_param::HAS_GEN7_SOL_RESET => 0,
        i915_param::HAS_LLC => 1,
        i915_param::HAS_ALIASING_PPGTT => 0,
        i915_param::HAS_WAIT_TIMEOUT => 0,
        i915_param::HAS_SEMAPHORES => 0,
        i915_param::HAS_PRIME_VMAP_FLUSH => 0,
        i915_param::HAS_VEBOX => 0,
        i915_param::HAS_SECURE_BATCHES => 0,
        i915_param::HAS_PINNED_BATCHES => 0,
        i915_param::HAS_EXEC_NO_RELOC => 0,
        i915_param::HAS_EXEC_HANDLE_LUT => 0,
        i915_param::HAS_WT => 0,
        i915_param::CMD_PARSER_VERSION => 0,
        i915_param::HAS_COHERENT_PHYS_GTT => 0,
        i915_param::MMAP_VERSION => 0,
        i915_param::HAS_BSD2 => 0,
        i915_param::REVISION => i915::device_rev() as u32,
        i915_param::SUBSLICE_TOTAL => 1,
        i915_param::EU_TOTAL => 6,
        i915_param::HAS_GPU_RESET => 0,
        i915_param::HAS_RESOURCE_STREAMER => 0,
        i915_param::HAS_EXEC_SOFTPIN => 0,
        i915_param::HAS_POOLED_EU => 0,
        i915_param::MIN_EU_IN_POOL => 0,
        i915_param::MMAP_GTT_VERSION => 0,
        i915_param::HAS_SCHEDULER => 0,
        _ => return errno(-22),
    };
    w32(value_ptr, 0, value);
    0
}

/// `DRM_IOCTL_I915_GEM_CREATE`: struct drm_i915_gem_create
/// (16 bytes): size (u64 @0, in — devolve o tamanho arredondado),
/// handle (u32 @8, out).
fn ioctl_i915_gem_create(slot: usize, arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    let size = r64(arg, 0) as usize;
    match crate::drivers::i915_gem::create(slot, size) {
        Ok((handle, rounded)) => {
            w64(arg, 0, rounded as u64);
            w32(arg, 8, handle);
            0
        }
        Err(e) => errno(e),
    }
}

/// `DRM_IOCTL_I915_GEM_MMAP_OFFSET`: struct drm_i915_gem_mmap_offset
/// (24 bytes): handle (u32 @0), offset (u64 @8, out), flags (u64
/// @16 — I915_MMAP_OFFSET_GTT = 0). O offset codificado e o mesmo
/// do `mmap_lookup`: ((slot+1)<<32)|(handle<<12).
fn ioctl_i915_gem_mmap_offset(slot: usize, arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 24) {
        return errno(-14);
    }
    let handle = r32(arg, 0);
    match crate::drivers::i915_gem::lookup(slot, handle) {
        Some(_) => {
            let off = (((slot as u64) + 1) << 32) | ((handle as u64) << 12);
            w64(arg, 8, off);
            0
        }
        None => errno(-2),
    }
}

/// `DRM_IOCTL_I915_GEM_GET_APERTURE`: struct
/// drm_i915_gem_get_aperture (16 bytes): aper_size (u64 @0),
/// aper_available (u64 @8 — GGTT livre, ver `i915_gtt::free_total`).
fn ioctl_i915_gem_get_aperture(arg: usize) -> u64 {
    if arg == 0 || !syscall::user_range_ok(arg, 16) {
        return errno(-14);
    }
    w64(arg, 0, crate::drivers::i915_gtt::aperture());
    w64(arg, 8, crate::drivers::i915_gtt::free_total());
    0
}
