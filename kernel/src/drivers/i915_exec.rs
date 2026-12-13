// OvsbOS ORRA - Ring do render (RCS) da HD 2500 (Gen7) — Fase 12,
// passo 4.
//
// O ring e um buffer circular na GGTT (32 paginas = 128 KiB),
// controlado por 4 registradores MMIO (base do RCS = 0x2000):
// RING_TAIL 0x2030, RING_HEAD 0x2034, RING_START 0x2038,
// RING_CTL 0x203c. O software escreve comandos no ring e avanca
// o TAIL; o hardware le a partir do HEAD.
//
// Sequencia: Linux v4.19 `intel_ringbuffer.c` (`init_ring_common`
// + `init_render_ring` + `stop_ring` + `intel_ring_setup_status_page`)
// usada como receita — ver `docs/i915-gen7-workarounds.md` §6.
//
// A prova do passo 4 e um batch vazio no proprio ring:
//   MI_BATCH_BUFFER_END
//   MI_STORE_DWORD_INDEX (seqno -> HWS page)
//   MI_USER_INTERRUPT
// e o poll no seqno na HWS page. Se o seqno avancar e o HEAD
// acompanhar o TAIL, a GPU executou — e a primeira prova de que
// a HD 2500 obedece o driver.
//
// Registradores aqui sao MMIO (ForceWake segurado pelo `i915::init`
// durante todo este init). A HWS page (hardware status page) e
// onde o breadcrumb escreve o seqno; o endereco GGTT dela vai
// para RENDER_HWS_PGA_GEN7 (0x04080) — atencao: o §6.2 do relatorio
// de workarounds cita 0x2080 (formula Gen5), mas o v4.19 usa o
// 0x04080 para o RCS Gen7 (== RING_HWS_PGA_GEN6(0x2000)).

use crate::drivers::i915;
use crate::{serial_write_str};

/// Base do RCS e registradores do ring.
pub const RENDER_RING_BASE: u32 = 0x2000;
pub const RING_TAIL: u32 = 0x2030;
pub const RING_HEAD: u32 = 0x2034;
pub const RING_START: u32 = 0x2038;
pub const RING_CTL: u32 = 0x203c;
pub const RING_MI_MODE: u32 = 0x209c;
pub const RING_INSTPM: u32 = 0x20c0;
pub const RING_HWSTAM: u32 = 0x20a8;
pub const RING_MODE_GEN7: u32 = 0x229c;
pub const RENDER_HWS_PGA_GEN7: u32 = 0x04080;

/// MI_MODE bits (`i915_reg.h` v4.19).
pub const MODE_IDLE: u32 = 1 << 9;
pub const STOP_RING: u32 = 1 << 8;
pub const ASYNC_FLIP_PERF_DISABLE: u32 = 1 << 14;
/// Masked-enable/masked-disable de um bit (16 altos = mascara).
fn masked_en(bit: u32) -> u32 {
    (bit << 16) | bit
}
fn masked_dis(bit: u32) -> u32 {
    bit << 16
}

/// INSTPM bits (0x20c0).
pub const INSTPM_TLB_INVALIDATE: u32 = 1 << 9;
pub const INSTPM_SYNC_FLUSH: u32 = 1 << 5;
pub const INSTPM_FORCE_ORDERING: u32 = 1 << 7;

/// GFX_MODE_GEN7 bits (0x229c) — WaBCSVCSTlbInvalidationMode.
pub const GFX_TLB_INVALIDATE_EXPLICIT: u32 = 1 << 13;
pub const GFX_REPLAY_MODE: u32 = 1 << 11;

/// RING_CTL: tamanho (size - PAGE_SIZE) + VALID.
pub const RING_VALID: u32 = 0x0000_0001;
pub const HEAD_ADDR: u32 = 0x001F_FFFC;

/// Comandos MI do batch vazio (`intel_gpu_commands.h` v4.19).
pub const MI_BATCH_BUFFER_END: u32 = 0x0500_0000; // MI_INSTR(0x0a, 0)
pub const MI_STORE_DWORD_INDEX: u32 = 0x1080_0001; // MI_INSTR(0x21, 1)
pub const MI_USER_INTERRUPT: u32 = 0x0100_0000; // MI_INSTR(0x02, 0)
/// Indice do seqno dentro da HWS page, em dwords (o valor do
/// `I915_GEM_HWS_INDEX` do Linux nao foi localizado nos headers
/// buscados — ver relatorio §9. O offset so precisa ser o mesmo
/// no breadcrumb (GPU) e na leitura (CPU); 0x20 e o slot que o
/// kernel usa para o seqno do RCS.
pub const HWS_SEQNO_INDEX: u32 = 0x20;

/// Ring: 32 paginas (128 KiB), como o Linux.
pub const RING_PAGES: usize = 32;
pub const RING_SIZE: usize = RING_PAGES * 4096;

static mut RING_PA: usize = 0;
static mut RING_VA: usize = 0;
static mut RING_GGTT: u64 = 0;
static mut HWS_PA: usize = 0;
static mut HWS_VA: usize = 0;
static mut HWS_GGTT: u64 = 0;
static mut SCRATCH_PA: usize = 0;
static mut SCRATCH_GGTT: u64 = 0;
static mut SEQNO: u32 = 0;
static mut RING_OK: bool = false;

/// true se o batch vazio executou (passo 4 provado).
pub fn ring_ok() -> bool {
    unsafe { RING_OK }
}

/// Ultimo seqno submetido (1 depois do batch vazio).
pub fn seqno() -> u32 {
    unsafe { SEQNO }
}

/// Seqno lido de volta da HWS page (o que a GPU escreveu).
pub fn seqno_done() -> u32 {
    unsafe {
        if HWS_VA == 0 {
            return 0;
        }
        core::ptr::read_volatile((HWS_VA as *const u32).add(HWS_SEQNO_INDEX as usize))
    }
}

/// HEAD atual do ring (registrador).
pub fn head() -> u32 {
    i915::mmio_read32(RING_HEAD)
}

/// TAIL atual do ring (registrador).
pub fn tail() -> u32 {
    i915::mmio_read32(RING_TAIL)
}

fn wait_bit(reg: u32, mask: u32, value: u32, max_polls: u32) -> bool {
    let mut i = 0u32;
    while i < max_polls {
        if i915::mmio_read32(reg) & mask == value {
            return true;
        }
        core::hint::spin_loop();
        i += 1;
    }
    false
}

/// Para o ring (`stop_ring` do v4.19): seta STOP_RING no MI_MODE,
/// espera MODE_IDLE, zera HEAD/TAIL/CTL. Retorna false se o HEAD
/// nao voltar a 0 com o ring nao-vazio.
fn stop_ring() -> bool {
    i915::mmio_write32(RING_MI_MODE, masked_en(STOP_RING));
    if !wait_bit(RING_MI_MODE, MODE_IDLE, MODE_IDLE, 1_000_000) {
        // O Linux desiste do idle se o HEAD ja alcancou o TAIL
        // (o flag as vezes nao seta com o ring vazio).
        if i915::mmio_read32(RING_HEAD) != i915::mmio_read32(RING_TAIL) {
            return false;
        }
    }
    let tail = i915::mmio_read32(RING_TAIL);
    i915::mmio_write32(RING_HEAD, tail);
    i915::mmio_write32(RING_HEAD, 0);
    i915::mmio_write32(RING_TAIL, 0);
    // O ring tem que estar vazio antes de desabilitar.
    i915::mmio_write32(RING_CTL, 0);
    i915::mmio_read32(RING_HEAD) & HEAD_ADDR == 0
}

/// Inicializa o ring RCS e prova a execucao com um batch vazio.
/// Codigos de erro: 1 = sem frames p/ ring, 2 = sem frames p/ HWS,
/// 3 = sem frames p/ scratch, 4 = sem GGTT, 5 = stop_ring falhou,
/// 6 = RING_VALID nao setou, 7 = batch vazio nao executou.
pub fn init() -> Result<(), i32> {
    // Ring (128 KiB contiguos), HWS (1 pagina) e scratch (1 pagina).
    let ring_pa = crate::addrspace::frame_alloc_contig(RING_PAGES);
    if ring_pa == 0 {
        return Err(1);
    }
    let hws_pa = crate::addrspace::frame_alloc_contig(1);
    if hws_pa == 0 {
        crate::addrspace::frame_free_contig(ring_pa, RING_PAGES);
        return Err(2);
    }
    let scratch_pa = crate::addrspace::frame_alloc_contig(1);
    if scratch_pa == 0 {
        crate::addrspace::frame_free_contig(ring_pa, RING_PAGES);
        crate::addrspace::frame_free_contig(hws_pa, 1);
        return Err(3);
    }
    for (pa, n) in [(ring_pa, RING_PAGES), (hws_pa, 1), (scratch_pa, 1)] {
        unsafe {
            core::ptr::write_bytes(crate::addrspace::phys_to_virt(pa) as *mut u8, 0, n * 4096);
        }
    }
    let ring_ggtt = match crate::drivers::i915_gtt::map_pages(ring_pa, RING_PAGES) {
        Some(g) => g,
        None => {
            crate::addrspace::frame_free_contig(ring_pa, RING_PAGES);
            crate::addrspace::frame_free_contig(hws_pa, 1);
            crate::addrspace::frame_free_contig(scratch_pa, 1);
            return Err(4);
        }
    };
    let hws_ggtt = match crate::drivers::i915_gtt::map_pages(hws_pa, 1) {
        Some(g) => g,
        None => {
            crate::drivers::i915_gtt::unmap(ring_ggtt, RING_PAGES);
            crate::addrspace::frame_free_contig(ring_pa, RING_PAGES);
            crate::addrspace::frame_free_contig(hws_pa, 1);
            crate::addrspace::frame_free_contig(scratch_pa, 1);
            return Err(4);
        }
    };
    let scratch_ggtt = match crate::drivers::i915_gtt::map_pages(scratch_pa, 1) {
        Some(g) => g,
        None => {
            crate::drivers::i915_gtt::unmap(ring_ggtt, RING_PAGES);
            crate::drivers::i915_gtt::unmap(hws_ggtt, 1);
            crate::addrspace::frame_free_contig(ring_pa, RING_PAGES);
            crate::addrspace::frame_free_contig(hws_pa, 1);
            crate::addrspace::frame_free_contig(scratch_pa, 1);
            return Err(4);
        }
    };
    unsafe {
        RING_PA = ring_pa;
        RING_VA = crate::addrspace::phys_to_virt(ring_pa);
        RING_GGTT = ring_ggtt;
        HWS_PA = hws_pa;
        HWS_VA = crate::addrspace::phys_to_virt(hws_pa);
        HWS_GGTT = hws_ggtt;
        SCRATCH_PA = scratch_pa;
        SCRATCH_GGTT = scratch_ggtt;
    }

    // init_ring_common (v4.19): para o ring, programa a HWS page,
    // invalida a TLB, programa START/HEAD/TAIL/CTL.
    if !stop_ring() {
        serial_write_str("Fase 12 - i915: stop_ring falhou\n");
        return Err(5);
    }
    // HWS page: desmascara so o bit 0 (user interrupt do RCS) no
    // HWSTAM, programa o endereco GGTT, posting read, e invalida
    // a TLB via INSTPM (SYNC_FLUSH tem que limpar).
    i915::mmio_write32(RING_HWSTAM, 0xFFFF_FFFE);
    i915::mmio_write32(RENDER_HWS_PGA_GEN7, hws_ggtt as u32);
    let _ = i915::mmio_read32(RENDER_HWS_PGA_GEN7);
    i915::mmio_write32(
        RING_INSTPM,
        masked_en(INSTPM_TLB_INVALIDATE | INSTPM_SYNC_FLUSH),
    );
    if !wait_bit(RING_INSTPM, INSTPM_SYNC_FLUSH, 0, 1_000_000) {
        serial_write_str("Fase 12 - i915: aviso: SyncFlush da TLB nao limpou\n");
    }
    // START/HEAD/TAIL/CTL (o readback do TAIL impoe ordenacao).
    i915::mmio_write32(RING_START, ring_ggtt as u32);
    i915::mmio_write32(RING_HEAD, 0);
    i915::mmio_write32(RING_TAIL, 0);
    let _ = i915::mmio_read32(RING_TAIL);
    i915::mmio_write32(RING_CTL, (RING_SIZE as u32 - 4096) | RING_VALID);
    if !wait_bit(RING_CTL, RING_VALID, RING_VALID, 50_000) {
        serial_write_str("Fase 12 - i915: RING_VALID nao setou\n");
        return Err(6);
    }
    i915::mmio_write32(RING_MI_MODE, masked_dis(STOP_RING));

    // init_render_ring (v4.19, Gen7): os 3 writes de init do engine
    // (E6 = ASYNC_FLIP_PERF_DISABLE, E4 = TLB explicita + replay,
    // C1 = force ordering). Os outros WAs (G1-G4, E1-E3, E5, C2-C3)
    // sao o passo 5.
    i915::mmio_write32(RING_MI_MODE, masked_en(ASYNC_FLIP_PERF_DISABLE));
    i915::mmio_write32(
        RING_MODE_GEN7,
        masked_en(GFX_TLB_INVALIDATE_EXPLICIT | GFX_REPLAY_MODE),
    );
    i915::mmio_write32(RING_INSTPM, masked_en(INSTPM_FORCE_ORDERING));

    // Prova do passo 4: batch vazio direto no ring.
    let seq = 1u32;
    unsafe {
        let ring = RING_VA as *mut u32;
        core::ptr::write_volatile(ring.add(0), MI_BATCH_BUFFER_END);
        core::ptr::write_volatile(ring.add(1), MI_STORE_DWORD_INDEX);
        core::ptr::write_volatile(ring.add(2), HWS_SEQNO_INDEX << 2);
        core::ptr::write_volatile(ring.add(3), seq);
        core::ptr::write_volatile(ring.add(4), MI_USER_INTERRUPT);
        SEQNO = seq;
    }
    i915::mmio_write32(RING_TAIL, 5 * 4);
    // Poll no seqno da HWS page (a GPU escreve la quando termina).
    let mut done = false;
    let mut i = 0u32;
    while i < 2_000_000 {
        if seqno_done() == seq {
            done = true;
            break;
        }
        core::hint::spin_loop();
        i += 1;
    }
    if !done {
        serial_write_str("Fase 12 - i915: batch vazio TIMEOUT (seqno nao avancou)\n");
        i915::mmio_write32(RING_CTL, 0);
        return Err(7);
    }
    unsafe { RING_OK = true; }
    Ok(())
}
