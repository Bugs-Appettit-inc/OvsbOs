// OvsbOS ORRA - Sistema de arquivos ext2 gravavel (Fase 3 item 12).
//
// O primeiro FS persistente do ORRA: montado em `/home` (mount(2)), com
// leitura/escrita de inodes, diretorios e blocos sobre a camada de bloco
// (virtio-blk, item 11; Fase 11: tambem o pendrive USB, backend
// selecionavel em block.rs + offset da particao MBR).
//
// Desenho:
//   - Layout ext2 classico: superbloco em byte 1024, descritores de grupo,
//     bitmaps de blocos/inodes, tabela de inodes. Bloco de 1024/2048/4096
//     (o mke2fs usa 4096 num disco de 64 MiB); rev 0 (inode 128 B) e rev 1+
//     (inode_size, byte file_type no dirent) — o mke2fs 1.47 formata rev 1
//     com inode de 256 B e as features ext_attr/resize_inode/dir_index/
//     filetype/sparse_super/large_file. Features incompat aceitas: so
//     FILETYPE (0x0002); qualquer outra (extents, 64bit, ...) recusa o
//     mount com -EINVAL — o dir_index e compat e ignorado (diretorios
//     nunca sao marcados como indexados; a varredura e linear).
//   - Inode lido/escrito por bloco (read-modify-write do bloco da tabela;
//     com inode de 256 B os 128 bytes extras — xattr — sao preservados).
//   - Mapeamento de blocos: 12 diretos + indireto simples + indireto
//     duplo. O triplo nao e implementado: com bloco de 4K o duplo cobre
//     (12 + 1024 + 1024^2) blocos (~4,3 GiB) e o disco de teste tem 64 MiB
//     — alem do alcance do duplo volta -EFBIG (documentado, nao mentido).
//   - Bitmaps em RAM (cache): lidos no mount, escritos de volta a cada
//     alloc/free (o bitmap e a verdade da alocacao); superbloco e
//     descritores de grupo tem as contagens atualizadas junto e sao
//     escritos de volta no mesmo passo. sync()/fsync() descarrega tudo
//     e manda FLUSH no virtio-blk (feature negociada no item 12).
//   - Serializacao: `Ext2Guard` (AtomicBool + yield cooperativo, mesmo
//     padrao do BlkGuard): TODA operacao ext2 segura a guarda — nunca
//     um spin::Mutex, que deadlockaria (o kernel nao e preemptado em
//     Ring 0; um processo girando num spin::Mutex enquanto o dono cede
//     a CPU dentro do vq_wait nunca mais roda). A guarda e adquirida
//     nas funcoes publicas; os helpers `*_l` assumem que ela esta segura.
//   - Timestamps: segundos desde o boot (pit::now_ns) — sem RTC, os
//     tempos do inode sao relativos ao boot (documentado, igual ao
//     `time` do §8).
//   - Limites honestos: inode tem que caber em u16 (fd.sock) — o FS de
//     teste tem 16384 inodes; criar alem de 65535 inodes volta -ENOSPC;
//     offset de arquivo e u32 (FdEntry.off) — arquivos ate 4 GiB; nome
//     de arquivo ate 255 bytes; caminho ate 255 bytes (limite do VFS).
//   - Sem exec de binarios do /home (o loader ELF so le do initramfs —
//     ver elf.rs); o /home guarda dados. O exec a partir do ext2 fica
//     p/ depois do item 12 (precisa do loader lendo pelo VFS).
//
// **Caminho do Codigo:** `src/kernel/ext2.rs`
// **Depende de:** [block.rs](block.rs) (camada de bloco, backend
//   selecionavel — Fase 11), [../drivers/virtio_blk.rs](../drivers/virtio_blk.rs) (FLUSH),
//   [../drivers/xhci.rs](../drivers/xhci.rs) (Fase 11: SYNCHRONIZE CACHE no pendrive)
// **E dependencia de:** [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs) (mount, VFS /home)

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

/// Magic do ext2 (superbloco).
const EXT2_MAGIC: u16 = 0xEF53;
/// Inode da raiz.
const EXT2_ROOT_INO: u32 = 2;
/// Tipos de inode (i_mode, mascara S_IFMT = 0o170000).
const S_IFREG: u16 = 0o100000;
const S_IFDIR: u16 = 0o040000;
const S_IFLNK: u16 = 0o120000;
/// Tipos de entrada de diretorio (ext2 file_type / DT_* do Linux).
const FT_UNKNOWN: u8 = 0;
const FT_REG: u8 = 1;
const FT_DIR: u8 = 2;
const FT_SYMLINK: u8 = 7;
/// Feature incompat aceita: FILETYPE (byte de tipo no dirent).
const INCOMPAT_FILETYPE: u32 = 0x0002;
/// Feature do virtio-blk p/ FLUSH (bit 9).
const VIRTIO_BLK_F_FLUSH: u32 = 1 << 9;

/// Le u16 little-endian.
fn rd16(b: &[u8], off: usize) -> u16 {
    (b[off] as u16) | ((b[off + 1] as u16) << 8)
}
/// Le u32 little-endian.
fn rd32(b: &[u8], off: usize) -> u32 {
    (b[off] as u32)
        | ((b[off + 1] as u32) << 8)
        | ((b[off + 2] as u32) << 16)
        | ((b[off + 3] as u32) << 24)
}
/// Escreve u16 little-endian.
fn wr16(b: &mut [u8], off: usize, v: u16) {
    b[off] = (v & 0xFF) as u8;
    b[off + 1] = (v >> 8) as u8;
}
/// Escreve u32 little-endian.
fn wr32(b: &mut [u8], off: usize, v: u32) {
    b[off] = (v & 0xFF) as u8;
    b[off + 1] = ((v >> 8) & 0xFF) as u8;
    b[off + 2] = ((v >> 16) & 0xFF) as u8;
    b[off + 3] = ((v >> 24) & 0xFF) as u8;
}

/// Segundos desde o boot (sem RTC — tempos do inode sao boot-relativos).
fn now_secs() -> u32 {
    (crate::drivers::pit::now_ns() / 1_000_000_000) as u32
}

/// Inode ext2 (campos usados; o resto do inode no disco e preservado
/// na escrita por read-modify-write do bloco da tabela).
#[derive(Clone, Copy, Default)]
pub struct Inode {
    pub mode: u16,
    pub uid: u16,
    pub size: u32,
    pub atime: u32,
    pub ctime: u32,
    pub mtime: u32,
    pub dtime: u32,
    pub gid: u16,
    pub links: u16,
    pub blocks: u32, // em unidades de 512 B
    pub flags: u32,
    pub block: [u32; 15], // 12 diretos + ind. simples + duplo + triplo
}

/// Descritor de grupo (32 bytes no disco).
#[derive(Clone, Copy, Default)]
struct GroupDesc {
    block_bitmap: u32,
    inode_bitmap: u32,
    inode_table: u32,
    free_blocks: u16,
    free_inodes: u16,
    used_dirs: u16,
}

struct State {
    block_size: usize,
    blocks_count: u32,
    inodes_count: u32,
    groups: usize,
    blocks_per_group: u32,
    inodes_per_group: u32,
    inode_size: usize,
    first_ino: u32,
    has_filetype: bool,
    gds: Vec<GroupDesc>,
    block_bitmaps: Vec<Vec<u8>>,
    inode_bitmaps: Vec<Vec<u8>>,
    sb_free_blocks: u32,
    sb_free_inodes: u32,
}

/// Estado do FS montado (None = desmontado). Acesso so com a guarda.
static mut STATE: Option<State> = None;

/// De onde o FS montado veio ("/dev/vda" ou "/dev/usbblk") — p/ o
/// namespaces.rs recusar montar outra origem por cima (o STATE e
/// global e unico). None = desmontado.
static mut MOUNTED_FROM: Option<&'static str> = None;

/// De onde o FS montado veio (None = desmontado).
pub fn mounted_source() -> Option<&'static str> {
    unsafe { MOUNTED_FROM }
}

/// Registra a origem exata do mount (instalador §2.8: a particao
/// escolhida, "/dev/usbblk1", nao so o disco). O `mount()` grava o
/// disco pelo backend; o namespaces.rs refina p/ a origem pedida
/// logo apos o mount dar certo — e o que faz o EBUSY de montar
/// outra origem por cima ser preciso.
pub fn set_mounted_from(source: &'static str) {
    unsafe {
        MOUNTED_FROM = Some(source);
    }
}

/// Trava do ext2 (mesmo padrao do BlkGuard — ver o cabecalho).
static EXT2_BUSY: AtomicBool = AtomicBool::new(false);

/// Guarda de serializacao do ext2: adquirida com yield cooperativo
/// (nunca spin puro — o dono pode ceder a CPU dentro do vq_wait).
pub struct Ext2Guard;
impl Ext2Guard {
    fn acquire() -> Ext2Guard {
        loop {
            if EXT2_BUSY
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return Ext2Guard;
            }
            if crate::process::sched_active() {
                unsafe {
                    crate::process::scheduler();
                }
            } else {
                core::hint::spin_loop();
            }
        }
    }
}
impl Drop for Ext2Guard {
    fn drop(&mut self) {
        EXT2_BUSY.store(false, Ordering::Release);
    }
}

/// O FS esta montado no namespace de montagem do processo atual?
/// (Fase 8 item 34: a tabela de montagens e por namespace — um
/// umount em outro namespace nao desmonta aqui.) Sem PCB (contexto
/// de kernel, ex.: o flush do reboot): vale o estado global.
pub fn mounted() -> bool {
    // Leitura do flag sem a guarda: o ponteiro Option e escrito so no
    // mount/unmount (sob a guarda) e lido aqui; a corrida benigna (um
    // mount concorrente) so atrasa a resposta em uma chamada.
    if !unsafe { STATE.is_some() } {
        return false;
    }
    crate::namespaces::home_mounted()
}

/// O FS esta montado em ALGUM namespace (estado global, sem olhar
/// o namespace atual)? P/ o reboot (flush do disco) e p/ o
/// namespaces.rs decidir se precisa montar de verdade.
pub fn mounted_global() -> bool {
    unsafe { STATE.is_some() }
}

/// Tamanho do bloco do FS montado (0 se desmontado).
pub fn block_size() -> usize {
    unsafe {
        match &STATE {
            Some(s) => s.block_size,
            None => 0,
        }
    }
}

// --- I/O de blocos (guarda ja segura) ---

/// Le um bloco do FS (numero de bloco do FS) p/ `buf` (len == block_size).
fn read_block_l(blk: u32, buf: &mut [u8]) -> i32 {
    let st = unsafe { STATE.as_ref().unwrap() };
    let nsec = (st.block_size / 512) as u32;
    let lba = blk as u64 * nsec as u64;
    crate::block::read_sectors(lba, nsec, buf.as_mut_ptr())
}

/// Escreve um bloco do FS a partir de `buf` (len == block_size).
fn write_block_l(blk: u32, buf: &[u8]) -> i32 {
    let st = unsafe { STATE.as_ref().unwrap() };
    let nsec = (st.block_size / 512) as u32;
    let lba = blk as u64 * nsec as u64;
    crate::block::write_sectors(lba, nsec, buf.as_ptr())
}

/// Aloca um buffer de bloco (heap — NUNCA na stack do kernel, que tem
/// 8 KB; um bloco de 4K na stack ja estourou stacks vizinhas antes).
fn block_buf() -> Vec<u8> {
    let bs = block_size();
    alloc::vec![0u8; bs]
}

// --- Superbloco e descritores de grupo (guarda ja segura) ---

/// Le o superbloco (1024 bytes em byte 1024 do disco) e valida.
/// Retorna (block_size, blocks_count, inodes_count, blocks_per_group,
/// inodes_per_group, first_ino, inode_size, has_filetype, rev_level).
fn read_super_l() -> Result<(usize, u32, u32, u32, u32, u32, usize, bool, u32), i32> {
    // O superbloco ocupa os bytes 1024..2048 do disco = setores 2..3.
    // Le os 2 setores p/ b0[0..1024]; os campos do superbloco sao os
    // offsets diretos dentro de b0 (s_magic em 56, etc.).
    let mut b0 = alloc::vec![0u8; 1024];
    if crate::block::read_sectors(2, 2, b0.as_mut_ptr()) < 0 {
        crate::serial_write_str("[EXT2] mount: EIO lendo o superbloco\n");
        return Err(-5); // EIO
    }
    if rd16(&b0, 56) != EXT2_MAGIC {
        crate::serial_write_str("[EXT2] mount: magic invalido (nao e ext2)\n");
        return Err(-22); // EINVAL: nao e ext2
    }
    let log_bs = rd32(&b0, 24) as usize;
    if log_bs > 2 {
        crate::serial_write_str("[EXT2] mount: bloco > 4K nao suportado\n");
        return Err(-22); // bloco > 4K nao suportado
    }
    let bs = 1024usize << log_bs;
    let sb = &b0[..1024];
    let incompat = rd32(sb, 96);
    if incompat & !INCOMPAT_FILETYPE != 0 {
        crate::serial_write_str("[EXT2] mount: feature incompat nao suportada\n");
        return Err(-22); // feature incompat nao suportada (extents, 64bit...)
    }
    let rev = rd32(sb, 76);
    let inode_size = if rev >= 1 {
        // Layout real do superbloco rev 1 (e2fsprogs): s_first_ino em 84,
        // s_inode_size em 88, s_feature_compat em 92, s_feature_incompat
        // em 96, s_feature_ro_compat em 100, s_uuid em 104. (Os offsets
        // 88/92/100 estavam 4 bytes adiantados: 92 cai no block_group_nr
        // e 100 no ro_compat, e o mount falhava com -22.)
        let s = rd16(sb, 88) as usize;
        if s < 128 || s > 1024 || s % 8 != 0 {
            crate::serial_write_str("[EXT2] mount: inode_size invalido\n");
            return Err(-22);
        }
        s
    } else {
        128
    };
    let first_ino = if rev >= 1 { rd32(sb, 84) } else { 11 };
    // Validacao de sanidade (Fase 11, risco P2/P3): um superbloco
    // corrompido (desligamento brusco, pendrive removido) nao pode
    // passar e virar heap corrompido depois. Mount falho devolve
    // -EINVAL com o motivo na serial, nao monta silencioso.
    let blocks_count = rd32(sb, 4);
    let inodes_count = rd32(sb, 0);
    let bpg = rd32(sb, 32);
    let ipg = rd32(sb, 40);
    if blocks_count == 0 || inodes_count == 0 || bpg == 0 || ipg == 0 {
        crate::serial_write_str("[EXT2] mount: contagens zeradas no superbloco\n");
        return Err(-22);
    }
    // Bitmap de um grupo cabe em UM bloco: bpg/ipg > bs*8 e
    // superbloco corrompido. Sem o teto, bpg=0xFFFFFFFF com
    // blocks_count igual passava no teto de grupos (groups=1) e o
    // mount tentava alocar um bitmap de ~512 MiB — panic de OOM
    // em vez de -EINVAL.
    if bpg as usize > bs * 8 || ipg as usize > bs * 8 {
        crate::serial_write_str("[EXT2] mount: bpg/ipg maior que o bitmap\n");
        return Err(-22);
    }
    if first_ino == 0 || first_ino > inodes_count {
        crate::serial_write_str("[EXT2] mount: first_ino invalido\n");
        return Err(-22);
    }
    Ok((
        bs,
        blocks_count,
        inodes_count,
        bpg,
        ipg,
        first_ino,
        inode_size,
        incompat & INCOMPAT_FILETYPE != 0,
        rev,
    ))
}

/// Escreve o superbloco de volta (contagens livres + wtime). O resto
/// dos 1024 bytes e preservado (le-modifica-escreve).
fn write_super_l() -> i32 {
    let st = unsafe { STATE.as_ref().unwrap() };
    let mut b0 = alloc::vec![0u8; 1024];
    if crate::block::read_sectors(2, 2, b0.as_mut_ptr()) < 0 {
        return -5;
    }
    wr32(&mut b0, 12, st.sb_free_blocks);
    wr32(&mut b0, 16, st.sb_free_inodes);
    wr32(&mut b0, 48, now_secs()); // s_wtime
    if crate::block::write_sectors(2, 2, b0.as_ptr()) < 0 {
        return -5;
    }
    0
}

/// Bloco onde comeca a tabela de descritores de grupo.
fn gdt_block_l(bs: usize) -> u32 {
    if bs == 1024 {
        2
    } else {
        1
    }
}

/// Le a tabela de descritores de grupo.
fn read_gds_l(bs: usize, groups: usize) -> Result<Vec<GroupDesc>, i32> {
    let bytes = groups * 32;
    let nblocks = bytes.div_ceil(bs);
    let mut raw = alloc::vec![0u8; nblocks * bs];
    let first = gdt_block_l(bs);
    let nsec = (bs / 512) as u32;
    if crate::block::read_sectors(first as u64 * nsec as u64, nblocks as u32 * nsec, raw.as_mut_ptr()) < 0 {
        return Err(-5);
    }
    let mut gds = Vec::with_capacity(groups);
    for i in 0..groups {
        let o = i * 32;
        gds.push(GroupDesc {
            block_bitmap: rd32(&raw, o),
            inode_bitmap: rd32(&raw, o + 4),
            inode_table: rd32(&raw, o + 8),
            free_blocks: rd16(&raw, o + 12),
            free_inodes: rd16(&raw, o + 14),
            used_dirs: rd16(&raw, o + 16),
        });
    }
    Ok(gds)
}

/// Escreve a tabela de descritores de grupo de volta.
fn write_gds_l() -> i32 {
    let st = unsafe { STATE.as_ref().unwrap() };
    let bs = st.block_size;
    let bytes = st.groups * 32;
    let nblocks = bytes.div_ceil(bs);
    let mut raw = alloc::vec![0u8; nblocks * bs];
    for (i, g) in st.gds.iter().enumerate() {
        let o = i * 32;
        wr32(&mut raw, o, g.block_bitmap);
        wr32(&mut raw, o + 4, g.inode_bitmap);
        wr32(&mut raw, o + 8, g.inode_table);
        wr16(&mut raw, o + 12, g.free_blocks);
        wr16(&mut raw, o + 14, g.free_inodes);
        wr16(&mut raw, o + 16, g.used_dirs);
    }
    let first = gdt_block_l(bs);
    let nsec = (bs / 512) as u32;
    crate::block::write_sectors(first as u64 * nsec as u64, nblocks as u32 * nsec, raw.as_ptr())
}

/// Escreve um bitmap de volta no disco (grupo g, blocos ou inodes).
fn write_bitmap_l(is_block: bool, g: usize) -> i32 {
    let st = unsafe { STATE.as_ref().unwrap() };
    let (first_blk, map) = if is_block {
        (st.gds[g].block_bitmap, &st.block_bitmaps[g])
    } else {
        (st.gds[g].inode_bitmap, &st.inode_bitmaps[g])
    };
    let bs = st.block_size;
    let nblocks = map.len().div_ceil(bs);
    // O bitmap pode ser menor que um bloco: completa com zeros.
    let mut raw = alloc::vec![0u8; nblocks * bs];
    raw[..map.len()].copy_from_slice(map);
    let nsec = (bs / 512) as u32;
    crate::block::write_sectors(first_blk as u64 * nsec as u64, nblocks as u32 * nsec, raw.as_ptr())
}

/// Descarrega bitmaps + descritores + superbloco (guarda ja segura).
fn flush_meta_l() -> i32 {
    let ngroups = unsafe { STATE.as_ref().unwrap().groups };
    for g in 0..ngroups {
        if write_bitmap_l(true, g) < 0 {
            return -5;
        }
        if write_bitmap_l(false, g) < 0 {
            return -5;
        }
    }
    if write_gds_l() < 0 {
        return -5;
    }
    write_super_l()
}

/// Monta o ext2 do backend selecionado (block::select_virtio ou
/// select_usb — ver namespaces::mount_home_dev). Retorna 0 ou -errno.
/// (Fase 11: o superbloco e a GDT sao validados — um FS corrompido
/// nao monta; o motivo vai p/ a serial.)
pub fn mount() -> i32 {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_some() {
            return -16; // EBUSY: ja montado
        }
    }
    if !crate::block::backend_ready() {
        crate::serial_write_str("[EXT2] mount: backend sem disco\n");
        return -19; // ENODEV: sem disco
    }
    let (bs, blocks_count, inodes_count, bpg, ipg, first_ino, inode_size, has_filetype, _rev) =
        match read_super_l() {
            Ok(v) => v,
            Err(e) => return e,
        };
    let groups = (blocks_count as usize).div_ceil(bpg as usize);
    // Teto de sanidade (Fase 11): era 64 grupos (~8 GiB com blocos
    // de 4 KiB) — o pendrive do usuario tem 8 GB e a P2 (OVSB-DATA)
    // tem ~7,5 GiB, ou seja, ~60 grupos: cabia, mas com 4 grupos de
    // margem. 256 grupos cobre ate 32 GiB com blocos de 4 KiB; o
    // custo nao e o teto (bitmaps alocam por grupo REAL, ~8 KiB por
    // grupo), e o teto continua barrando superbloco corrompido que
    // alegue milhoes de grupos.
    if groups == 0 || groups > 256 {
        crate::serial_write_str("[EXT2] mount: numero de grupos invalido\n");
        return -22;
    }
    let gds = match read_gds_l(bs, groups) {
        Ok(g) => g,
        Err(e) => return e,
    };
    // Validacao da GDT (Fase 11): bitmaps e tabela de inodes tem que
    // apontar p/ dentro do FS — um descritor corrompido apontando p/
    // fora do disco faria o mount ler/escrever em bloco arbitrario.
    for (gi, gd) in gds.iter().enumerate() {
        if gd.block_bitmap >= blocks_count
            || gd.inode_bitmap >= blocks_count
            || gd.inode_table >= blocks_count
        {
            crate::serial_write_str("[EXT2] mount: GDT invalida (grupo ");
            crate::serial_write_num(gi);
            crate::serial_write_str(" aponta fora do FS)\n");
            return -22;
        }
    }
    // Bitmaps: o bitmap de blocos tem bpg/8 bytes e o de inodes ipg/8,
    // mas a leitura e feita em blocos inteiros (nblocks * bs bytes).
    // O buffer TEM que ter o tamanho arredondado p/ blocos: com blocos
    // de 4K, o bitmap de inodes tem 2048 bytes (16384 inodes) e a leitura
    // de 1 bloco (4096 B) num buffer de 2048 B esmagava o header do
    // proximo bloco do heap ([HEAP-CORRUPT] magic 0xffffffff) e o mount
    // morria em panico. O padding contem os bits reais do disco alem de
    // ipg/bpg; bitmap_alloc_l ignora (n >= total -> ENOSPC) e o
    // write_bitmap_l devolve o bloco inteiro como lido.
    let mut block_bitmaps = Vec::with_capacity(groups);
    let mut inode_bitmaps = Vec::with_capacity(groups);
    for g in 0..groups {
        let bb_bytes = (bpg as usize) / 8;
        let ib_bytes = (ipg as usize) / 8;
        let bb_nblocks = bb_bytes.div_ceil(bs);
        let ib_nblocks = ib_bytes.div_ceil(bs);
        let mut bb = alloc::vec![0u8; bb_nblocks * bs];
        let mut ib = alloc::vec![0u8; ib_nblocks * bs];
        let nsec = (bs / 512) as u32;
        if crate::block::read_sectors(gds[g].block_bitmap as u64 * nsec as u64, bb_nblocks as u32 * nsec, bb.as_mut_ptr()) < 0 {
            return -5;
        }
        if crate::block::read_sectors(gds[g].inode_bitmap as u64 * nsec as u64, ib_nblocks as u32 * nsec, ib.as_mut_ptr()) < 0 {
            return -5;
        }
        block_bitmaps.push(bb);
        inode_bitmaps.push(ib);
    }
    // Contagens livres do superbloco (rele o sb p/ os valores atuais).
    let mut sbraw = alloc::vec![0u8; 1024];
    if crate::block::read_sectors(2, 2, sbraw.as_mut_ptr()) < 0 {
        return -5;
    }
    let sb_free_blocks = rd32(&sbraw, 12);
    let sb_free_inodes = rd32(&sbraw, 16);
    // Contagens livres nao podem passar do total (superbloco sujo).
    if sb_free_blocks > blocks_count || sb_free_inodes > inodes_count {
        crate::serial_write_str("[EXT2] mount: contagens livres invalidas\n");
        return -22;
    }
    // s_state (offset 58, u16): 1 = limpo, 2 = com erro. Monta do
    // mesmo jeito (errors=continue), mas avisa: sem fsck no ORRA,
    // um FS marcado com erro e suspeito de desligamento brusco.
    if rd16(&sbraw, 58) == 2 {
        crate::serial_write_str("[EXT2] AVISO: FS marcado com erro (desligamento brusco?)\n");
    }
    unsafe {
        STATE = Some(State {
            block_size: bs,
            blocks_count,
            inodes_count,
            groups,
            blocks_per_group: bpg,
            inodes_per_group: ipg,
            inode_size,
            first_ino,
            has_filetype,
            gds,
            block_bitmaps,
            inode_bitmaps,
            sb_free_blocks,
            sb_free_inodes,
        });
        MOUNTED_FROM = Some(match crate::block::backend() {
            crate::block::Backend::VirtioBlk => "/dev/vda",
            crate::block::Backend::UsbBlk => "/dev/usbblk",
        });
    }
    crate::serial_write_str("[EXT2] mount OK bs=");
    crate::serial_write_num(bs);
    crate::serial_write_str(" blocos=");
    crate::serial_write_num(blocks_count as usize);
    crate::serial_write_str(" grupos=");
    crate::serial_write_num(groups);
    crate::serial_write_str(" de=");
    crate::serial_write_str(unsafe { MOUNTED_FROM.unwrap_or("?") });
    crate::serial_write_str("\n");
    0
}

/// Desmonta (descarrega metadados + FLUSH e solta o estado).
pub fn unmount() -> i32 {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return -22; // EINVAL: nada montado
        }
    }
    if flush_meta_l() < 0 {
        return -5;
    }
    if crate::block::flush() < 0 {
        return -5;
    }
    unsafe {
        STATE = None;
        MOUNTED_FROM = None;
    }
    // Volta o backend p/ o virtio-blk: o proximo mount escolhe de
    // novo (um backend USB pendurado contaminaria um mount de /dev/vda).
    crate::block::select_virtio();
    crate::serial_write_str("[EXT2] umount OK\n");
    0
}

/// Descarrega metadados + FLUSH (sync/fsync). Nao desmonta.
pub fn sync() -> i32 {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return 0; // nada montado: nada a sincronizar
        }
    }
    if flush_meta_l() < 0 {
        return -5;
    }
    crate::block::flush()
}

// --- Inodes (guarda ja segura) ---

/// Bloco da tabela de inodes que contem o inode `ino` + offset dentro dele.
fn inode_loc_l(ino: u32) -> Result<(u32, usize), i32> {
    let st = unsafe { STATE.as_ref().unwrap() };
    if ino == 0 || ino > st.inodes_count {
        return Err(-2); // ENOENT
    }
    let g = ((ino - 1) / st.inodes_per_group) as usize;
    let idx = (ino - 1) % st.inodes_per_group;
    let off = idx as usize * st.inode_size;
    let blk = st.gds[g].inode_table + (off / st.block_size) as u32;
    Ok((blk, off % st.block_size))
}

/// Le um inode do disco.
fn read_inode_l(ino: u32) -> Result<Inode, i32> {
    let (blk, off) = inode_loc_l(ino)?;
    let mut b = block_buf();
    if read_block_l(blk, &mut b) < 0 {
        return Err(-5);
    }
    let mut inode = Inode::default();
    inode.mode = rd16(&b, off);
    inode.uid = rd16(&b, off + 2);
    inode.size = rd32(&b, off + 4);
    inode.atime = rd32(&b, off + 8);
    inode.ctime = rd32(&b, off + 12);
    inode.mtime = rd32(&b, off + 16);
    inode.dtime = rd32(&b, off + 20);
    inode.gid = rd16(&b, off + 24);
    inode.links = rd16(&b, off + 26);
    inode.blocks = rd32(&b, off + 28);
    inode.flags = rd32(&b, off + 32);
    for i in 0..15 {
        inode.block[i] = rd32(&b, off + 40 + i * 4);
    }
    Ok(inode)
}

/// Escreve um inode (read-modify-write do bloco da tabela — preserva
/// os bytes extras do inode, ex.: xattr com inode de 256 B).
fn write_inode_l(ino: u32, inode: &Inode) -> i32 {
    let (blk, off) = match inode_loc_l(ino) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let mut b = block_buf();
    if read_block_l(blk, &mut b) < 0 {
        return -5;
    }
    wr16(&mut b, off, inode.mode);
    wr16(&mut b, off + 2, inode.uid);
    wr32(&mut b, off + 4, inode.size);
    wr32(&mut b, off + 8, inode.atime);
    wr32(&mut b, off + 12, inode.ctime);
    wr32(&mut b, off + 16, inode.mtime);
    wr32(&mut b, off + 20, inode.dtime);
    wr16(&mut b, off + 24, inode.gid);
    wr16(&mut b, off + 26, inode.links);
    wr32(&mut b, off + 28, inode.blocks);
    wr32(&mut b, off + 32, inode.flags);
    for i in 0..15 {
        wr32(&mut b, off + 40 + i * 4, inode.block[i]);
    }
    write_block_l(blk, &b)
}

/// Le um inode (publico, com guarda). Erro -2 se nao existe.
pub fn stat_ino(ino: u32) -> Result<Inode, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    read_inode_l(ino)
}

// --- Alocacao (guarda ja segura) ---

/// Procura um bit livre no bitmap (0 = livre), marca e escreve o bitmap.
/// Retorna o numero global (bloco ou inode).
fn bitmap_alloc_l(is_block: bool) -> Result<u32, i32> {
    let st = unsafe { STATE.as_ref().unwrap() };
    let (per_group, total) = if is_block {
        (st.blocks_per_group, st.blocks_count)
    } else {
        (st.inodes_per_group, st.inodes_count)
    };
    // 1. Acha um bit livre (borrow so de leitura, curto).
    let mut found: Option<(usize, usize, u32, u32)> = None;
    for g in 0..st.groups {
        let map = if is_block {
            &st.block_bitmaps[g]
        } else {
            &st.inode_bitmaps[g]
        };
        let mut done = false;
        for (bi, byte) in map.iter().enumerate() {
            if *byte == 0xFF {
                continue;
            }
            for bit in 0..8u32 {
                if *byte & (1u8 << bit) == 0 {
                    let n = g as u32 * per_group + bi as u32 * 8 + bit;
                    if n >= total {
                        return Err(-28); // ENOSPC
                    }
                    found = Some((g, bi, bit, n));
                    done = true;
                    break;
                }
            }
            if done {
                break;
            }
        }
        if done {
            break;
        }
    }
    let (g, bi, bit, n) = match found {
        Some(v) => v,
        None => return Err(-28), // ENOSPC
    };
    // 2. Marca o bit e atualiza as contagens (borrow mut curto).
    {
        let st = unsafe { STATE.as_mut().unwrap() };
        let map = if is_block {
            &mut st.block_bitmaps[g]
        } else {
            &mut st.inode_bitmaps[g]
        };
        map[bi] |= 1u8 << bit;
        if is_block {
            st.gds[g].free_blocks = st.gds[g].free_blocks.saturating_sub(1);
            st.sb_free_blocks = st.sb_free_blocks.saturating_sub(1);
        } else {
            st.gds[g].free_inodes = st.gds[g].free_inodes.saturating_sub(1);
            st.sb_free_inodes = st.sb_free_inodes.saturating_sub(1);
        }
    }
    // 3. Descarrega bitmap + descritores + superbloco agora (o bitmap
    // e a verdade da alocacao).
    if write_bitmap_l(is_block, g) < 0 {
        return Err(-5);
    }
    if write_gds_l() < 0 {
        return Err(-5);
    }
    if write_super_l() < 0 {
        return Err(-5);
    }
    // Blocos sao numerados a partir de 0; inodes a partir de 1.
    Ok(if is_block { n } else { n + 1 })
}

/// Libera um bit no bitmap (bloco ou inode) e descarrega.
fn bitmap_free_l(is_block: bool, n: u32) -> i32 {
    let (g, bi, bit) = {
        let st = unsafe { STATE.as_ref().unwrap() };
        let per_group = if is_block {
            st.blocks_per_group
        } else {
            st.inodes_per_group
        };
        let n0 = if is_block { n } else { n - 1 };
        let g = (n0 / per_group) as usize;
        if g >= st.groups {
            return -22;
        }
        let bit = n0 % per_group;
        (g, (bit / 8) as usize, bit % 8)
    };
    {
        let st = unsafe { STATE.as_mut().unwrap() };
        let map = if is_block {
            &mut st.block_bitmaps[g]
        } else {
            &mut st.inode_bitmaps[g]
        };
        map[bi] &= !(1u8 << bit);
        if is_block {
            st.gds[g].free_blocks += 1;
            st.sb_free_blocks += 1;
        } else {
            st.gds[g].free_inodes += 1;
            st.sb_free_inodes += 1;
        }
    }
    if write_bitmap_l(is_block, g) < 0 {
        return -5;
    }
    if write_gds_l() < 0 {
        return -5;
    }
    write_super_l()
}

/// Aloca um bloco de dados (zerado no disco antes de devolver).
fn alloc_block_l() -> Result<u32, i32> {
    let blk = bitmap_alloc_l(true)?;
    let zero = block_buf();
    if write_block_l(blk, &zero) < 0 {
        return Err(-5);
    }
    Ok(blk)
}

/// Libera um bloco de dados.
fn free_block_l(blk: u32) -> i32 {
    if blk == 0 {
        return 0;
    }
    bitmap_free_l(true, blk)
}

/// Aloca um inode livre (>= first_ino).
fn alloc_inode_l() -> Result<u32, i32> {
    let first = unsafe { STATE.as_ref().unwrap().first_ino };
    loop {
        let ino = bitmap_alloc_l(false)?;
        if ino >= first {
            return Ok(ino);
        }
        // Inode reservado (1..first_ino): marca como usado e tenta outro.
        // (O mke2fs ja os marca usados no bitmap; este ramo e defesa.)
    }
}

// --- Mapeamento de blocos (guarda ja segura) ---

/// Numero de ponteiros u32 por bloco indireto.
fn ptrs_per_block_l() -> usize {
    block_size() / 4
}

/// Mapeia o bloco logico `logical` do inode p/ bloco fisico.
/// Retorna Ok(0) p/ buraco (hole), sem alocar.
fn block_map_l(inode: &Inode, logical: u32) -> Result<u32, i32> {
    if logical < 12 {
        return Ok(inode.block[logical as usize]);
    }
    let ppb = ptrs_per_block_l() as u32;
    let l = logical - 12;
    if l < ppb {
        // Indireto simples.
        let ind = inode.block[12];
        if ind == 0 {
            return Ok(0);
        }
        let mut b = block_buf();
        if read_block_l(ind, &mut b) < 0 {
            return Err(-5);
        }
        return Ok(rd32(&b, (l as usize) * 4));
    }
    let l2 = l - ppb;
    if l2 < ppb * ppb {
        // Indireto duplo.
        let dind = inode.block[13];
        if dind == 0 {
            return Ok(0);
        }
        let mut b = block_buf();
        if read_block_l(dind, &mut b) < 0 {
            return Err(-5);
        }
        let ind = rd32(&b, ((l2 / ppb) as usize) * 4);
        if ind == 0 {
            return Ok(0);
        }
        if read_block_l(ind, &mut b) < 0 {
            return Err(-5);
        }
        return Ok(rd32(&b, ((l2 % ppb) as usize) * 4));
    }
    Err(-27) // EFBIG: triplo indireto nao implementado
}

/// Mapeia alocando (cria blocos indiretos se preciso). `inode` e
/// atualizado (i_blocks) — o chamador escreve o inode de volta.
fn block_map_alloc_l(inode: &mut Inode, logical: u32) -> Result<u32, i32> {
    let mapped = block_map_l(inode, logical)?;
    if mapped != 0 {
        return Ok(mapped);
    }
    let bs = block_size();
    if logical < 12 {
        let blk = alloc_block_l()?;
        inode.block[logical as usize] = blk;
        inode.blocks += (bs / 512) as u32;
        return Ok(blk);
    }
    let ppb = ptrs_per_block_l() as u32;
    let l = logical - 12;
    if l < ppb {
        if inode.block[12] == 0 {
            inode.block[12] = alloc_block_l()?;
            inode.blocks += (bs / 512) as u32;
        }
        let mut b = block_buf();
        if read_block_l(inode.block[12], &mut b) < 0 {
            return Err(-5);
        }
        let blk = alloc_block_l()?;
        wr32(&mut b, (l as usize) * 4, blk);
        if write_block_l(inode.block[12], &b) < 0 {
            return Err(-5);
        }
        inode.blocks += (bs / 512) as u32;
        return Ok(blk);
    }
    let l2 = l - ppb;
    if l2 < ppb * ppb {
        if inode.block[13] == 0 {
            inode.block[13] = alloc_block_l()?;
            inode.blocks += (bs / 512) as u32;
        }
        let mut b = block_buf();
        if read_block_l(inode.block[13], &mut b) < 0 {
            return Err(-5);
        }
        let idx1 = (l2 / ppb) as usize;
        let mut ind = rd32(&b, idx1 * 4);
        if ind == 0 {
            ind = alloc_block_l()?;
            wr32(&mut b, idx1 * 4, ind);
            if write_block_l(inode.block[13], &b) < 0 {
                return Err(-5);
            }
            inode.blocks += (bs / 512) as u32;
        }
        if read_block_l(ind, &mut b) < 0 {
            return Err(-5);
        }
        let blk = alloc_block_l()?;
        wr32(&mut b, ((l2 % ppb) as usize) * 4, blk);
        if write_block_l(ind, &b) < 0 {
            return Err(-5);
        }
        inode.blocks += (bs / 512) as u32;
        return Ok(blk);
    }
    Err(-27) // EFBIG: triplo indireto nao implementado
}

/// Libera todos os blocos de dados de um inode (p/ truncate/unlink).
fn free_data_blocks_l(inode: &mut Inode) -> i32 {
    let bs = block_size();
    let ppb = ptrs_per_block_l();
    // Diretos.
    for i in 0..12 {
        if inode.block[i] != 0 {
            free_block_l(inode.block[i]);
            inode.block[i] = 0;
        }
    }
    // Indireto simples.
    if inode.block[12] != 0 {
        let mut b = block_buf();
        if read_block_l(inode.block[12], &mut b) < 0 {
            return -5;
        }
        for i in 0..ppb {
            let blk = rd32(&b, i * 4);
            if blk != 0 {
                free_block_l(blk);
            }
        }
        free_block_l(inode.block[12]);
        inode.block[12] = 0;
    }
    // Indireto duplo.
    if inode.block[13] != 0 {
        let mut b = block_buf();
        let mut b2 = block_buf();
        if read_block_l(inode.block[13], &mut b) < 0 {
            return -5;
        }
        for i in 0..ppb {
            let ind = rd32(&b, i * 4);
            if ind == 0 {
                continue;
            }
            if read_block_l(ind, &mut b2) < 0 {
                return -5;
            }
            for j in 0..ppb {
                let blk = rd32(&b2, j * 4);
                if blk != 0 {
                    free_block_l(blk);
                }
            }
            free_block_l(ind);
        }
        free_block_l(inode.block[13]);
        inode.block[13] = 0;
    }
    // Triplo indireto: nunca alocado por nos (block_map_alloc_l recusa).
    inode.blocks = 0;
    let _ = bs;
    0
}

// --- Diretorios (guarda ja segura) ---

/// Tamanho minimo de uma entrada de diretorio (rec_len) p/ um nome.
fn dirent_min_len(name_len: usize) -> usize {
    (8 + name_len + 3) & !3
}

/// Tipo de arquivo (DT_*) a partir do modo do inode.
fn mode_to_ftype(mode: u16) -> u8 {
    match mode & 0o170000 {
        S_IFREG => FT_REG,
        S_IFDIR => FT_DIR,
        S_IFLNK => FT_SYMLINK,
        _ => FT_UNKNOWN,
    }
}

/// Le uma entrada de diretorio do buffer de bloco em `off`.
/// Retorna (ino, rec_len, name_len, file_type) ou None se invalido.
fn dirent_read(b: &[u8], off: usize) -> Option<(u32, usize, usize, u8)> {
    if off + 8 > b.len() {
        return None;
    }
    let ino = rd32(b, off);
    let rec_len = rd16(b, off + 4) as usize;
    if rec_len < 8 || rec_len % 4 != 0 || off + rec_len > b.len() {
        return None;
    }
    let name_len = b[off + 6] as usize;
    if name_len == 0 || name_len > 255 || 8 + name_len > rec_len {
        // name_len 0 com rec_len valido = fim do diretorio (entrada vazia).
        if ino == 0 && name_len == 0 {
            return Some((0, rec_len, 0, FT_UNKNOWN));
        }
        return None;
    }
    let ftype = b[off + 7];
    Some((ino, rec_len, name_len, ftype))
}

/// Procura `name` num diretorio. Retorna Ok(Some(ino)) / Ok(None).
fn dir_lookup_l(dir_ino: u32, name: &[u8]) -> Result<Option<u32>, i32> {
    let inode = read_inode_l(dir_ino)?;
    if inode.mode & 0o170000 != S_IFDIR {
        return Err(-20); // ENOTDIR
    }
    let bs = block_size();
    let nblocks = ((inode.size as usize) + bs - 1) / bs;
    let mut b = block_buf();
    for li in 0..nblocks as u32 {
        let phys = block_map_l(&inode, li)?;
        if phys == 0 {
            continue;
        }
        if read_block_l(phys, &mut b) < 0 {
            return Err(-5);
        }
        let mut off = 0usize;
        while off + 8 <= bs {
            let (ino, rec_len, name_len, _) = match dirent_read(&b, off) {
                Some(v) => v,
                None => break,
            };
            if ino != 0 && name_len == name.len() && &b[off + 8..off + 8 + name_len] == name {
                return Ok(Some(ino));
            }
            if rec_len == 0 {
                break;
            }
            off += rec_len;
        }
    }
    Ok(None)
}

/// Adiciona uma entrada (name -> child_ino) num diretorio.
fn dir_add_entry_l(dir_ino: u32, name: &[u8], child_ino: u32, ftype: u8) -> i32 {
    let mut inode = match read_inode_l(dir_ino) {
        Ok(i) => i,
        Err(e) => return e,
    };
    if inode.mode & 0o170000 != S_IFDIR {
        return -20;
    }
    let bs = block_size();
    let need = dirent_min_len(name.len());
    let mut b = block_buf();
    let nblocks = ((inode.size as usize) + bs - 1) / bs;
    for li in 0..nblocks as u32 {
        let phys = match block_map_l(&inode, li) {
            Ok(p) => p,
            Err(e) => return e,
        };
        if phys == 0 {
            continue;
        }
        if read_block_l(phys, &mut b) < 0 {
            return -5;
        }
        let mut off = 0usize;
        while off + 8 <= bs {
            let (ino, rec_len, name_len, _) = match dirent_read(&b, off) {
                Some(v) => v,
                None => break,
            };
            if rec_len == 0 {
                break;
            }
            // Entrada livre (ino 0) com espaco, ou folga na entrada atual.
            let min = dirent_min_len(name_len);
            if ino == 0 {
                if rec_len >= need {
                    wr32(&mut b, off, child_ino);
                    wr16(&mut b, off + 4, rec_len as u16);
                    b[off + 6] = name.len() as u8;
                    b[off + 7] = ftype;
                    b[off + 8..off + 8 + name.len()].copy_from_slice(name);
                    return write_block_l(phys, &b);
                }
            } else if rec_len - min >= need {
                // Divide a entrada: a atual fica com o minimo, a nova
                // ocupa o resto.
                wr16(&mut b, off + 4, min as u16);
                let noff = off + min;
                let nrec = rec_len - min;
                wr32(&mut b, noff, child_ino);
                wr16(&mut b, noff + 4, nrec as u16);
                b[noff + 6] = name.len() as u8;
                b[noff + 7] = ftype;
                b[noff + 8..noff + 8 + name.len()].copy_from_slice(name);
                return write_block_l(phys, &b);
            }
            off += rec_len;
        }
    }
    // Sem espaco: anexa um bloco novo ao diretorio.
    let new_blk = match block_map_alloc_l(&mut inode, nblocks as u32) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let mut nb = block_buf();
    wr32(&mut nb, 0, child_ino);
    wr16(&mut nb, 4, bs as u16);
    nb[6] = name.len() as u8;
    nb[7] = ftype;
    nb[8..8 + name.len()].copy_from_slice(name);
    if write_block_l(new_blk, &nb) < 0 {
        return -5;
    }
    let now = now_secs();
    inode.size += bs as u32;
    inode.mtime = now;
    inode.ctime = now;
    write_inode_l(dir_ino, &inode)
}

/// Remove uma entrada de um diretorio. Retorna o inode removido.
fn dir_remove_entry_l(dir_ino: u32, name: &[u8]) -> Result<u32, i32> {
    let inode = read_inode_l(dir_ino)?;
    if inode.mode & 0o170000 != S_IFDIR {
        return Err(-20);
    }
    let bs = block_size();
    let nblocks = ((inode.size as usize) + bs - 1) / bs;
    let mut b = block_buf();
    for li in 0..nblocks as u32 {
        let phys = block_map_l(&inode, li)?;
        if phys == 0 {
            continue;
        }
        if read_block_l(phys, &mut b) < 0 {
            return Err(-5);
        }
        let mut off = 0usize;
        let mut prev_off: Option<usize> = None;
        while off + 8 <= bs {
            let (ino, rec_len, name_len, _) = match dirent_read(&b, off) {
                Some(v) => v,
                None => break,
            };
            if rec_len == 0 {
                break;
            }
            if ino != 0 && name_len == name.len() && &b[off + 8..off + 8 + name_len] == name {
                if let Some(po) = prev_off {
                    // Funde o rec_len na entrada anterior.
                    let prev_len = rd16(&b, po + 4) as usize;
                    wr16(&mut b, po + 4, (prev_len + rec_len) as u16);
                } else {
                    // Primeira entrada do bloco: zera o inode.
                    wr32(&mut b, off, 0);
                }
                if write_block_l(phys, &b) < 0 {
                    return Err(-5);
                }
                return Ok(ino);
            }
            prev_off = Some(off);
            off += rec_len;
        }
    }
    Err(-2) // ENOENT
}

/// O diretorio so tem "." e ".."?
fn dir_is_empty_l(dir_ino: u32) -> Result<bool, i32> {
    let inode = read_inode_l(dir_ino)?;
    if inode.mode & 0o170000 != S_IFDIR {
        return Err(-20);
    }
    let bs = block_size();
    let nblocks = ((inode.size as usize) + bs - 1) / bs;
    let mut b = block_buf();
    for li in 0..nblocks as u32 {
        let phys = block_map_l(&inode, li)?;
        if phys == 0 {
            continue;
        }
        if read_block_l(phys, &mut b) < 0 {
            return Err(-5);
        }
        let mut off = 0usize;
        while off + 8 <= bs {
            let (ino, rec_len, name_len, _) = match dirent_read(&b, off) {
                Some(v) => v,
                None => break,
            };
            if rec_len == 0 {
                break;
            }
            if ino != 0 {
                let nm = &b[off + 8..off + 8 + name_len];
                if nm != b"." && nm != b".." {
                    return Ok(false);
                }
            }
            off += rec_len;
        }
    }
    Ok(true)
}

/// A entrada de diretorio de indice `index` (0-based, pulando as com
/// inode 0). Retorna (ino, file_type, nome, nome_len).
fn dir_entry_at_l(
    dir_ino: u32,
    index: usize,
    name_out: &mut [u8; 255],
) -> Option<(u32, u8, usize)> {
    let inode = read_inode_l(dir_ino).ok()?;
    if inode.mode & 0o170000 != S_IFDIR {
        return None;
    }
    let st = unsafe { STATE.as_ref().unwrap() };
    let has_ft = st.has_filetype;
    let bs = block_size();
    let nblocks = ((inode.size as usize) + bs - 1) / bs;
    let mut b = block_buf();
    let mut cur = 0usize;
    for li in 0..nblocks as u32 {
        let phys = block_map_l(&inode, li).ok()?;
        if phys == 0 {
            continue;
        }
        if read_block_l(phys, &mut b) < 0 {
            return None;
        }
        let mut off = 0usize;
        while off + 8 <= bs {
            let (ino, rec_len, name_len, ftype) = dirent_read(&b, off)?;
            if rec_len == 0 {
                break;
            }
            if ino != 0 {
                if cur == index {
                    name_out[..name_len].copy_from_slice(&b[off + 8..off + 8 + name_len]);
                    let ft = if has_ft {
                        if ftype == 0 {
                            FT_UNKNOWN
                        } else {
                            ftype
                        }
                    } else {
                        // rev 0: sem file_type — le o modo do inode.
                        match read_inode_l(ino) {
                            Ok(ci) => mode_to_ftype(ci.mode),
                            Err(_) => FT_UNKNOWN,
                        }
                    };
                    return Some((ino, ft, name_len));
                }
                cur += 1;
            }
            off += rec_len;
        }
    }
    None
}

// --- Resolucao de caminhos (guarda ja segura) ---

/// Caminha os componentes a partir de `ino` (".", ".." e nomes).
/// `comps` sao os componentes ja separados (sem vazio).
/// Caminha `path` (bytes, ex.: "a/b/c"; "/" sao separadores) a
/// partir de `start`. Segue symlinks intermediarios sempre; o
/// componente final so e seguido se `follow_final` (false =
/// lstat/readlink: devolve o proprio inode do link). Max 8 saltos
/// (ELOOP = -40). O alvo de um link relativo resolve contra o
/// diretorio do link; o absoluto, contra a raiz do FS.
/// (Item 32: sem isso o `ln -s` e o checkout do git com links nao
/// funcionam — antes nao havia symlink no ext2.)
fn walk_l(start: u32, path: &[u8], follow_final: bool) -> Result<u32, i32> {
    // Caminho de trabalho (max 255 bytes, como o VFS); o loop
    // reconstroi o caminho a cada link seguido e recomeca do zero.
    let mut work = [0u8; 256];
    let mut wlen = core::cmp::min(path.len(), 255);
    work[..wlen].copy_from_slice(&path[..wlen]);
    let mut base = start;
    let mut hops = 0usize;
    loop {
        let mut ino = base;
        let mut i = 0usize;
        // (inicio, fim, inode) do link encontrado nesta passada.
        let mut link: Option<(usize, usize, u32)> = None;
        while i < wlen {
            while i < wlen && work[i] == b'/' {
                i += 1;
            }
            if i >= wlen {
                break;
            }
            let cs = i;
            while i < wlen && work[i] != b'/' {
                i += 1;
            }
            let ce = i;
            let comp = &work[cs..ce];
            let mut j = i;
            while j < wlen && work[j] == b'/' {
                j += 1;
            }
            let last = j >= wlen;
            if comp == b"." {
                continue;
            }
            // "..": segue a entrada ".." do diretorio atual.
            if comp == b".." {
                match dir_lookup_l(ino, b"..")? {
                    Some(p) => ino = p,
                    None => return Err(-2),
                }
                continue;
            }
            let child = match dir_lookup_l(ino, comp)? {
                Some(c) => c,
                None => return Err(-2),
            };
            if !(last && !follow_final) {
                let mode = read_inode_l(child)?.mode;
                if mode & 0o170000 == S_IFLNK {
                    link = Some((cs, ce, child));
                    break;
                }
            }
            ino = child;
        }
        let Some((cs, ce, link_ino)) = link else {
            return Ok(ino);
        };
        if hops >= 8 {
            return Err(-40); // ELOOP
        }
        hops += 1;
        let mut tgt = [0u8; 256];
        let tlen = readlink_l(link_ino, &mut tgt)?;
        // Resto apos o componente do link (sem as '/' seguintes).
        let mut rest = ce;
        while rest < wlen && work[rest] == b'/' {
            rest += 1;
        }
        // Novo caminho: alvo absoluto -> alvo + resto (a partir da
        // raiz); relativo -> prefixo (diretorio do link) + alvo + resto.
        let mut nw = [0u8; 256];
        let mut n = 0usize;
        if !tgt.is_empty() && tgt[0] == b'/' {
            base = EXT2_ROOT_INO;
        } else {
            let mut p = cs;
            while p > 0 && work[p - 1] == b'/' {
                p -= 1;
            }
            nw[..p].copy_from_slice(&work[..p]);
            n = p;
            if n > 0 {
                nw[n] = b'/';
                n += 1;
            }
        }
        let take = core::cmp::min(tlen, 255 - n);
        nw[n..n + take].copy_from_slice(&tgt[..take]);
        n += take;
        if rest < wlen {
            if n > 0 && nw[n - 1] != b'/' {
                nw[n] = b'/';
                n += 1;
            }
            let rtake = core::cmp::min(wlen - rest, 255 - n);
            nw[n..n + rtake].copy_from_slice(&work[rest..rest + rtake]);
            n += rtake;
        }
        work[..n].copy_from_slice(&nw[..n]);
        wlen = n;
    }
}

/// Separa um caminho em componentes (sem alocar; max 32).
fn split_comps<'a>(path: &'a [u8], out: &mut [&'a [u8]; 32]) -> usize {
    let mut n = 0;
    for part in path.split(|&c| c == b'/') {
        if part.is_empty() {
            continue;
        }
        if n >= 32 {
            break;
        }
        out[n] = part;
        n += 1;
    }
    n
}

/// Resolve um caminho absoluto sob /home (ex.: "/home/a/b").
/// Segue symlinks (final e intermediarios).
pub fn lookup_path(path: &str) -> Result<u32, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let rest = match path.strip_prefix("/home") {
        Some(r) => r,
        None => return Err(-22),
    };
    if rest.is_empty() || rest == "/" {
        return Ok(EXT2_ROOT_INO);
    }
    walk_l(EXT2_ROOT_INO, rest.as_bytes(), true)
}

/// Como lookup_path, mas NAO segue o symlink final (lstat/readlink).
pub fn lookup_path_nofollow(path: &str) -> Result<u32, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let rest = match path.strip_prefix("/home") {
        Some(r) => r,
        None => return Err(-22),
    };
    if rest.is_empty() || rest == "/" {
        return Ok(EXT2_ROOT_INO);
    }
    walk_l(EXT2_ROOT_INO, rest.as_bytes(), false)
}

/// Resolve um caminho relativo a partir de um inode diretorio.
/// Segue symlinks.
pub fn lookup_from(ino: u32, rel: &str) -> Result<u32, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if rel.is_empty() || rel == "." {
        return Ok(ino);
    }
    walk_l(ino, rel.as_bytes(), true)
}

/// Divide um caminho absoluto em (inode do pai, nome, nome_len).
pub fn split_parent(path: &str) -> Result<(u32, [u8; 255], usize), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let rest = match path.strip_prefix("/home") {
        Some(r) => r,
        None => return Err(-22),
    };
    // Pai = tudo ate a ultima '/'; nome = o resto. O pai e caminhado
    // seguindo links (um link p/ diretorio no meio do caminho vale).
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let slash = match rest.as_bytes().iter().rposition(|&c| c == b'/') {
        Some(i) => i,
        None => {
            let name = rest.as_bytes();
            if name.is_empty() || name.len() > 255 {
                return Err(-22);
            }
            let mut buf = [0u8; 255];
            buf[..name.len()].copy_from_slice(name);
            return Ok((EXT2_ROOT_INO, buf, name.len()));
        }
    };
    let (parent_s, name) = (&rest[..slash], &rest[slash + 1..]);
    if name.is_empty() || name.len() > 255 {
        return Err(-22);
    }
    let parent = walk_l(EXT2_ROOT_INO, parent_s.as_bytes(), true)?;
    let mut buf = [0u8; 255];
    buf[..name.len()].copy_from_slice(name.as_bytes());
    Ok((parent, buf, name.len()))
}

/// Divide um caminho relativo (a partir de um inode) em (pai, nome).
pub fn split_parent_from(ino: u32, rel: &str) -> Result<(u32, [u8; 255], usize), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let mut comps: [&[u8]; 32] = [&[]; 32];
    let n = split_comps(rel.as_bytes(), &mut comps);
    if n == 0 {
        return Err(-22);
    }
    // Pai = componentes ate o penultimo, rejuntados com '/' (o walk
    // segue links intermediarios; o nome final nao e caminhado).
    let mut parent_s = [0u8; 256];
    let mut plen = 0usize;
    for c in &comps[..n - 1] {
        if plen > 0 {
            parent_s[plen] = b'/';
            plen += 1;
        }
        parent_s[plen..plen + c.len()].copy_from_slice(c);
        plen += c.len();
    }
    let parent = walk_l(ino, &parent_s[..plen], true)?;
    let name = comps[n - 1];
    if name.is_empty() || name.len() > 255 {
        return Err(-22);
    }
    let mut buf = [0u8; 255];
    buf[..name.len()].copy_from_slice(name);
    Ok((parent, buf, name.len()))
}

// --- Leitura / escrita de arquivos (guarda adquirida aqui) ---

/// Le `len` bytes do arquivo `ino` a partir de `off` p/ o buffer de
/// USUARIO `buf` (o chamador ja validou o range). Retorna bytes lidos
/// (0 no EOF) ou -errno. Buracos (holes) leem como zeros.
pub fn read(ino: u32, off: usize, buf: usize, len: usize) -> Result<usize, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if len == 0 {
        return Ok(0);
    }
    let inode = read_inode_l(ino)?;
    if inode.mode & 0o170000 == S_IFDIR {
        return Err(-21); // EISDIR
    }
    if inode.mode & 0o170000 != S_IFREG {
        return Err(-22);
    }
    if off >= inode.size as usize {
        return Ok(0);
    }
    let want = core::cmp::min(len, inode.size as usize - off);
    let bs = block_size();
    let mut b = block_buf();
    let mut done = 0usize;
    while done < want {
        let pos = off + done;
        let logical = (pos / bs) as u32;
        let blk_off = pos % bs;
        let chunk = core::cmp::min(bs - blk_off, want - done);
        let phys = block_map_l(&inode, logical)?;
        if phys == 0 {
            // Buraco: zeros.
            unsafe {
                core::ptr::write_bytes((buf + done) as *mut u8, 0, chunk);
            }
        } else {
            if read_block_l(phys, &mut b) < 0 {
                return Err(-5);
            }
            unsafe {
                core::ptr::copy_nonoverlapping(
                    b.as_ptr().add(blk_off),
                    (buf + done) as *mut u8,
                    chunk,
                );
            }
        }
        done += chunk;
    }
    Ok(done)
}

/// Escreve `len` bytes do buffer de USUARIO `buf` no arquivo `ino` a
/// partir de `off`. Estende o arquivo (aloca blocos); escrever alem
/// do fim deixa buraco (sparse — le como zero). Retorna bytes escritos.
pub fn write(ino: u32, off: usize, buf: usize, len: usize) -> Result<usize, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if len == 0 {
        return Ok(0);
    }
    let mut inode = read_inode_l(ino)?;
    if inode.mode & 0o170000 == S_IFDIR {
        return Err(-21); // EISDIR
    }
    if inode.mode & 0o170000 != S_IFREG {
        return Err(-22);
    }
    let bs = block_size();
    let mut b = block_buf();
    let mut done = 0usize;
    while done < len {
        let pos = off + done;
        let logical = (pos / bs) as u32;
        let blk_off = pos % bs;
        let chunk = core::cmp::min(bs - blk_off, len - done);
        let phys = block_map_alloc_l(&mut inode, logical)?;
        if blk_off == 0 && chunk == bs {
            // Bloco inteiro: copia do usuario p/ o staging e escreve.
            unsafe {
                core::ptr::copy_nonoverlapping((buf + done) as *const u8, b.as_mut_ptr(), bs);
            }
            if write_block_l(phys, &b) < 0 {
                return Err(-5);
            }
        } else {
            // Parcial: read-modify-write.
            if read_block_l(phys, &mut b) < 0 {
                return Err(-5);
            }
            unsafe {
                core::ptr::copy_nonoverlapping(
                    (buf + done) as *const u8,
                    b.as_mut_ptr().add(blk_off),
                    chunk,
                );
            }
            if write_block_l(phys, &b) < 0 {
                return Err(-5);
            }
        }
        done += chunk;
    }
    let now = now_secs();
    let end = off + done;
    if end > inode.size as usize {
        inode.size = end as u32;
    }
    inode.mtime = now;
    inode.ctime = now;
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    Ok(done)
}

// --- Criacao / remocao (guarda adquirida aqui) ---

/// Cria um arquivo regular vazio em `parent` com `name` e `mode`.
/// Retorna o inode novo.
pub fn create(parent: u32, name: &[u8], mode: u16) -> Result<u32, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if dir_lookup_l(parent, name)?.is_some() {
        return Err(-17); // EEXIST
    }
    let ino = alloc_inode_l()?;
    let now = now_secs();
    let inode = Inode {
        mode: S_IFREG | (mode & 0o7777),
        // Dono (Fase 8 item 23): quem esta criando (euid/egid). Antes
        // o Default zerava uid/gid e todo arquivo nascia como root
        // (0/0) — a VFS nao tinha como distinguir o dono de ninguem.
        uid: crate::process::current_euid() as u16,
        gid: crate::process::current_egid() as u16,
        size: 0,
        atime: now,
        ctime: now,
        mtime: now,
        links: 1,
        ..Default::default()
    };
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    if dir_add_entry_l(parent, name, ino, FT_REG) < 0 {
        // Desfaz: libera o inode.
        let _ = bitmap_free_l(false, ino);
        return Err(-5);
    }
    Ok(ino)
}

/// Cria um diretorio em `parent` com `name` e `mode`.
pub fn mkdir(parent: u32, name: &[u8], mode: u16) -> Result<u32, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if dir_lookup_l(parent, name)?.is_some() {
        return Err(-17); // EEXIST
    }
    let ino = alloc_inode_l()?;
    let blk = alloc_block_l()?;
    let now = now_secs();
    let bs = block_size();
    // Bloco do diretorio novo: "." e "..".
    let mut b = block_buf();
    wr32(&mut b, 0, ino);
    wr16(&mut b, 4, 12);
    b[6] = 1;
    b[7] = FT_DIR;
    b[8] = b'.';
    wr32(&mut b, 12, parent);
    wr16(&mut b, 16, (bs - 12) as u16);
    b[18] = 2;
    b[19] = FT_DIR;
    b[20] = b'.';
    b[21] = b'.';
    if write_block_l(blk, &b) < 0 {
        return Err(-5);
    }
    let inode = Inode {
        mode: S_IFDIR | (mode & 0o7777),
        // Dono (Fase 8 item 23): quem esta criando — ver create().
        uid: crate::process::current_euid() as u16,
        gid: crate::process::current_egid() as u16,
        size: bs as u32,
        atime: now,
        ctime: now,
        mtime: now,
        links: 2,
        blocks: (bs / 512) as u32,
        block: {
            let mut bl = [0u32; 15];
            bl[0] = blk;
            bl
        },
        ..Default::default()
    };
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    if dir_add_entry_l(parent, name, ino, FT_DIR) < 0 {
        let _ = bitmap_free_l(false, ino);
        let _ = bitmap_free_l(true, blk);
        return Err(-5);
    }
    // O pai ganha um link (".." do filho aponta p/ ele) e o grupo do
    // inode novo ganha um diretorio.
    let mut pinode = read_inode_l(parent)?;
    pinode.links += 1;
    pinode.mtime = now;
    pinode.ctime = now;
    if write_inode_l(parent, &pinode) < 0 {
        return Err(-5);
    }
    let st = unsafe { STATE.as_mut().unwrap() };
    let g = ((ino - 1) / st.inodes_per_group) as usize;
    st.gds[g].used_dirs += 1;
    if write_gds_l() < 0 {
        return Err(-5);
    }
    Ok(ino)
}

/// Remove um arquivo (nao diretorio) de `parent`.
pub fn unlink(parent: u32, name: &[u8]) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let ino = match dir_lookup_l(parent, name)? {
        Some(i) => i,
        None => return Err(-2),
    };
    let mut inode = read_inode_l(ino)?;
    if inode.mode & 0o170000 == S_IFDIR {
        return Err(-21); // EISDIR
    }
    dir_remove_entry_l(parent, name)?;
    let now = now_secs();
    inode.links -= 1;
    inode.ctime = now;
    if inode.links == 0 {
        inode.dtime = now;
        free_data_blocks_l(&mut inode);
        if write_inode_l(ino, &inode) < 0 {
            return Err(-5);
        }
        if bitmap_free_l(false, ino) < 0 {
            return Err(-5);
        }
    } else if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    let mut pinode = read_inode_l(parent)?;
    pinode.mtime = now;
    pinode.ctime = now;
    if write_inode_l(parent, &pinode) < 0 {
        return Err(-5);
    }
    Ok(())
}

/// Remove um diretorio vazio de `parent`.
pub fn rmdir(parent: u32, name: &[u8]) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let ino = match dir_lookup_l(parent, name)? {
        Some(i) => i,
        None => return Err(-2),
    };
    let mut inode = read_inode_l(ino)?;
    if inode.mode & 0o170000 != S_IFDIR {
        return Err(-20); // ENOTDIR
    }
    if !dir_is_empty_l(ino)? {
        return Err(-39); // ENOTEMPTY
    }
    dir_remove_entry_l(parent, name)?;
    let now = now_secs();
    inode.links = 0;
    inode.dtime = now;
    free_data_blocks_l(&mut inode);
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    if bitmap_free_l(false, ino) < 0 {
        return Err(-5);
    }
    let mut pinode = read_inode_l(parent)?;
    pinode.links -= 1;
    pinode.mtime = now;
    pinode.ctime = now;
    if write_inode_l(parent, &pinode) < 0 {
        return Err(-5);
    }
    let st = unsafe { STATE.as_mut().unwrap() };
    let g = ((ino - 1) / st.inodes_per_group) as usize;
    st.gds[g].used_dirs = st.gds[g].used_dirs.saturating_sub(1);
    if write_gds_l() < 0 {
        return Err(-5);
    }
    Ok(())
}

/// Renomeia/move `old_name` (em old_parent) p/ `new_name` (em new_parent).
pub fn rename(old_parent: u32, old_name: &[u8], new_parent: u32, new_name: &[u8]) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if old_parent == new_parent && old_name == new_name {
        return Ok(()); // no-op
    }
    let old_ino = match dir_lookup_l(old_parent, old_name)? {
        Some(i) => i,
        None => return Err(-2),
    };
    let old_inode = read_inode_l(old_ino)?;
    let is_dir = old_inode.mode & 0o170000 == S_IFDIR;
    // Alvo existente: remove (tem que ser compativel).
    if let Some(new_ino) = dir_lookup_l(new_parent, new_name)? {
        let new_inode = read_inode_l(new_ino)?;
        let new_is_dir = new_inode.mode & 0o170000 == S_IFDIR;
        if is_dir && !new_is_dir {
            return Err(-20); // ENOTDIR
        }
        if !is_dir && new_is_dir {
            return Err(-21); // EISDIR
        }
        if new_is_dir {
            if !dir_is_empty_l(new_ino)? {
                return Err(-39); // ENOTEMPTY
            }
            // rmdir do alvo (sem re-adquirir a guarda: versao interna).
            dir_remove_entry_l(new_parent, new_name)?;
            let mut ni = read_inode_l(new_ino)?;
            ni.links = 0;
            ni.dtime = now_secs();
            free_data_blocks_l(&mut ni);
            if write_inode_l(new_ino, &ni) < 0 {
                return Err(-5);
            }
            if bitmap_free_l(false, new_ino) < 0 {
                return Err(-5);
            }
            let mut pinode = read_inode_l(new_parent)?;
            pinode.links -= 1;
            if write_inode_l(new_parent, &pinode) < 0 {
                return Err(-5);
            }
            let st = unsafe { STATE.as_mut().unwrap() };
            let g = ((new_ino - 1) / st.inodes_per_group) as usize;
            st.gds[g].used_dirs = st.gds[g].used_dirs.saturating_sub(1);
            if write_gds_l() < 0 {
                return Err(-5);
            }
        } else {
            dir_remove_entry_l(new_parent, new_name)?;
            let mut ni = read_inode_l(new_ino)?;
            ni.links -= 1;
            ni.ctime = now_secs();
            if ni.links == 0 {
                ni.dtime = now_secs();
                free_data_blocks_l(&mut ni);
                if write_inode_l(new_ino, &ni) < 0 {
                    return Err(-5);
                }
                if bitmap_free_l(false, new_ino) < 0 {
                    return Err(-5);
                }
            } else if write_inode_l(new_ino, &ni) < 0 {
                return Err(-5);
            }
        }
    }
    // Move a entrada.
    dir_remove_entry_l(old_parent, old_name)?;
    let ftype = mode_to_ftype(old_inode.mode);
    if dir_add_entry_l(new_parent, new_name, old_ino, ftype) < 0 {
        return Err(-5);
    }
    // Diretorio mudando de pai: atualiza ".." e os links dos pais.
    if is_dir && old_parent != new_parent {
        let mut b = block_buf();
        let phys = block_map_l(&old_inode, 0)?;
        if phys != 0 {
            if read_block_l(phys, &mut b) < 0 {
                return Err(-5);
            }
            // ".." e a segunda entrada (offset 12).
            wr32(&mut b, 12, new_parent);
            if write_block_l(phys, &b) < 0 {
                return Err(-5);
            }
        }
        let mut opinode = read_inode_l(old_parent)?;
        opinode.links -= 1;
        if write_inode_l(old_parent, &opinode) < 0 {
            return Err(-5);
        }
        let mut npinode = read_inode_l(new_parent)?;
        npinode.links += 1;
        if write_inode_l(new_parent, &npinode) < 0 {
            return Err(-5);
        }
    }
    let mut moved = read_inode_l(old_ino)?;
    moved.ctime = now_secs();
    if write_inode_l(old_ino, &moved) < 0 {
        return Err(-5);
    }
    Ok(())
}

/// Cria um hard link `name` (em parent) p/ o inode `ino`.
pub fn link(parent: u32, name: &[u8], ino: u32) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if dir_lookup_l(parent, name)?.is_some() {
        return Err(-17); // EEXIST
    }
    let mut inode = read_inode_l(ino)?;
    if inode.mode & 0o170000 == S_IFDIR {
        return Err(-1); // EPERM: nao se linka diretorio
    }
    let ftype = mode_to_ftype(inode.mode);
    if dir_add_entry_l(parent, name, ino, ftype) < 0 {
        return Err(-5);
    }
    inode.links += 1;
    inode.ctime = now_secs();
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    Ok(())
}

/// Trunca o arquivo `ino` p/ `size` bytes.
/// Cria um symlink `name` em `parent` apontando p/ `target`
/// (Item 32: `ln -s`, checkout do git com links). Alvo curto
/// (<= 60 bytes) e "fast symlink" (bytes no i_block, blocks = 0);
/// maior vai p/ um bloco de dados. Teto: um bloco (ENAMETOOLONG
/// acima). O alvo NAO e validado (pode apontar p/ nada — POSIX).
pub fn symlink(parent: u32, name: &[u8], target: &[u8]) -> Result<u32, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if dir_lookup_l(parent, name)?.is_some() {
        return Err(-17); // EEXIST
    }
    if target.is_empty() || target.len() > block_size() {
        return Err(-36); // ENAMETOOLONG
    }
    let ino = alloc_inode_l()?;
    let now = now_secs();
    let mut inode = Inode {
        mode: S_IFLNK | 0o777,
        // Dono (Fase 8 item 23): quem esta criando — ver create().
        uid: crate::process::current_euid() as u16,
        gid: crate::process::current_egid() as u16,
        size: target.len() as u32,
        atime: now,
        ctime: now,
        mtime: now,
        links: 1,
        ..Default::default()
    };
    let mut blk = 0u32;
    if target.len() <= 60 {
        // Fast symlink: o alvo vive nos 60 bytes do i_block.
        unsafe {
            core::ptr::copy_nonoverlapping(
                target.as_ptr(),
                inode.block.as_mut_ptr() as *mut u8,
                target.len(),
            );
        }
        inode.blocks = 0;
    } else {
        blk = alloc_block_l()?;
        let mut b = block_buf();
        b[..target.len()].copy_from_slice(target);
        if write_block_l(blk, &b) < 0 {
            let _ = bitmap_free_l(true, blk);
            let _ = bitmap_free_l(false, ino);
            return Err(-5);
        }
        inode.block[0] = blk;
        inode.blocks = (block_size() / 512) as u32;
    }
    if write_inode_l(ino, &inode) < 0 {
        if blk != 0 {
            let _ = bitmap_free_l(true, blk);
        }
        let _ = bitmap_free_l(false, ino);
        return Err(-5);
    }
    if dir_add_entry_l(parent, name, ino, FT_SYMLINK) < 0 {
        if blk != 0 {
            let _ = bitmap_free_l(true, blk);
        }
        let _ = bitmap_free_l(false, ino);
        return Err(-5);
    }
    Ok(ino)
}

/// Le o alvo de um symlink p/ `out` (guarda ja segura).
/// Retorna o tamanho do alvo.
fn readlink_l(ino: u32, out: &mut [u8]) -> Result<usize, i32> {
    let inode = read_inode_l(ino)?;
    if inode.mode & 0o170000 != S_IFLNK {
        return Err(-22);
    }
    let len = inode.size as usize;
    if len > out.len() {
        return Err(-36);
    }
    if inode.blocks == 0 {
        // Fast symlink: alvo no i_block.
        unsafe {
            core::ptr::copy_nonoverlapping(
                inode.block.as_ptr() as *const u8,
                out.as_mut_ptr(),
                len,
            );
        }
        Ok(len)
    } else {
        let mut b = block_buf();
        if read_block_l(inode.block[0], &mut b) < 0 {
            return Err(-5);
        }
        out[..len].copy_from_slice(&b[..len]);
        Ok(len)
    }
}

/// Le o alvo de um symlink p/ `out`. Retorna o tamanho do alvo.
pub fn readlink(ino: u32, out: &mut [u8]) -> Result<usize, i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    readlink_l(ino, out)
}

/// Ajusta atime/mtime de um inode (utimensat/utime, item 32);
/// ctime vai p/ agora. Tempos em segundos desde o boot (o ORRA nao
/// tem RTC — o `now_secs` e o mesmo relogio do resto do FS).
pub fn set_times(ino: u32, atime: u32, mtime: u32) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let mut inode = read_inode_l(ino)?;
    inode.atime = atime;
    inode.mtime = mtime;
    inode.ctime = now_secs();
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    Ok(())
}

/// Reconstrói o caminho absoluto de um inode (p/ fchdir, item 32):
/// sobe via ".." e acha o nome do inode no pai com dir_entry_at.
/// Escreve em `out`, retorna o tamanho (0 = erro/muito longo).
/// Limitado a 32 níveis (ELOOP acima).
pub fn full_path(ino: u32, out: &mut [u8; 256]) -> usize {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return 0;
        }
    }
    if ino == EXT2_ROOT_INO {
        out[0] = b'/';
        return 1;
    }
    // Componentes de trás p/ frente, a partir do fim do buffer.
    let mut pos = 256usize;
    let mut cur = ino;
    let mut depth = 0usize;
    loop {
        if depth >= 32 {
            return 0;
        }
        depth += 1;
        let parent = match dir_lookup_l(cur, b"..") {
            Ok(Some(p)) => p,
            _ => return 0,
        };
        // Nome de `cur` dentro de `parent`.
        let mut name = [0u8; 255];
        let mut found: Option<usize> = None;
        let mut idx = 0usize;
        loop {
            match dir_entry_at_l(parent, idx, &mut name) {
                Some((eino, _, elen)) => {
                    if eino == cur {
                        found = Some(elen);
                        break;
                    }
                }
                None => break,
            }
            idx += 1;
            if idx > 1024 {
                break;
            }
        }
        let nlen = match found {
            Some(v) => v,
            None => return 0,
        };
        if pos < nlen + 1 {
            return 0;
        }
        pos -= nlen;
        out[pos..pos + nlen].copy_from_slice(&name[..nlen]);
        pos -= 1;
        out[pos] = b'/';
        if parent == EXT2_ROOT_INO {
            break;
        }
        cur = parent;
    }
    let len = 256 - pos;
    out.copy_within(pos..256, 0);
    len
}

/// Contadores do superbloco p/ statfs (item 32, `df`).
pub fn total_blocks() -> u32 {
    unsafe {
        match &STATE {
            Some(s) => s.blocks_count,
            None => 0,
        }
    }
}

/// Blocos livres (superbloco) p/ statfs.
pub fn free_blocks() -> u32 {
    unsafe {
        match &STATE {
            Some(s) => s.sb_free_blocks,
            None => 0,
        }
    }
}

/// Inodes totais p/ statfs (item 32, `df`).
pub fn total_inodes() -> u32 {
    unsafe {
        match &STATE {
            Some(s) => s.inodes_count,
            None => 0,
        }
    }
}

/// Inodes livres (superbloco) p/ statfs.
pub fn free_inodes() -> u32 {
    unsafe {
        match &STATE {
            Some(s) => s.sb_free_inodes,
            None => 0,
        }
    }
}

pub fn truncate(ino: u32, size: usize) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let mut inode = read_inode_l(ino)?;
    if inode.mode & 0o170000 == S_IFDIR {
        return Err(-21); // EISDIR
    }
    if inode.mode & 0o170000 != S_IFREG {
        return Err(-22);
    }
    let cur = inode.size as usize;
    if size == cur {
        return Ok(());
    }
    if size > cur {
        // Estender: buraco (sparse — le como zero). So o tamanho muda.
        inode.size = size as u32;
        inode.mtime = now_secs();
        inode.ctime = now_secs();
        if write_inode_l(ino, &inode) < 0 {
            return Err(-5);
        }
        return Ok(());
    }
    // Encolher.
    if size == 0 {
        free_data_blocks_l(&mut inode);
        inode.size = 0;
        inode.mtime = now_secs();
        inode.ctime = now_secs();
        if write_inode_l(ino, &inode) < 0 {
            return Err(-5);
        }
        return Ok(());
    }
    let bs = block_size();
    let ppb = ptrs_per_block_l() as u32;
    // Primeiro bloco logico a liberar.
    let keep = (size + bs - 1) as u32 / bs as u32; // blocos a manter
    let mut b = block_buf();
    let mut b2 = block_buf();
    // Diretos.
    for i in keep..12 {
        if inode.block[i as usize] != 0 {
            free_block_l(inode.block[i as usize]);
            inode.block[i as usize] = 0;
            inode.blocks -= (bs / 512) as u32;
        }
    }
    // Indireto simples.
    if keep < 12 + ppb && inode.block[12] != 0 {
        let start = keep.saturating_sub(12);
        if read_block_l(inode.block[12], &mut b) < 0 {
            return Err(-5);
        }
        let mut any = false;
        for j in start..ppb {
            let blk = rd32(&b, (j as usize) * 4);
            if blk != 0 {
                free_block_l(blk);
                wr32(&mut b, (j as usize) * 4, 0);
                inode.blocks -= (bs / 512) as u32;
            }
        }
        for j in 0..ppb {
            if rd32(&b, (j as usize) * 4) != 0 {
                any = true;
                break;
            }
        }
        if any {
            if write_block_l(inode.block[12], &b) < 0 {
                return Err(-5);
            }
        } else {
            free_block_l(inode.block[12]);
            inode.block[12] = 0;
            inode.blocks -= (bs / 512) as u32;
        }
    } else if keep >= 12 + ppb && inode.block[12] != 0 {
        // Mantem tudo do indireto simples (nada a liberar aqui).
    }
    // Indireto duplo.
    if keep < 12 + ppb + ppb * ppb && inode.block[13] != 0 {
        let l2keep = keep.saturating_sub(12 + ppb);
        if read_block_l(inode.block[13], &mut b) < 0 {
            return Err(-5);
        }
        let mut any_d = false;
        for i in 0..ppb {
            let ind = rd32(&b, (i as usize) * 4);
            if ind == 0 {
                continue;
            }
            // Blocos logicos deste indireto: [i*ppb, (i+1)*ppb).
            let first = i * ppb;
            if l2keep >= first + ppb {
                any_d = true; // mantem inteiro
                continue;
            }
            if read_block_l(ind, &mut b2) < 0 {
                return Err(-5);
            }
            let start = if l2keep > first { l2keep - first } else { 0 };
            let mut any = false;
            for j in start..ppb {
                let blk = rd32(&b2, (j as usize) * 4);
                if blk != 0 {
                    free_block_l(blk);
                    wr32(&mut b2, (j as usize) * 4, 0);
                    inode.blocks -= (bs / 512) as u32;
                }
            }
            for j in 0..ppb {
                if rd32(&b2, (j as usize) * 4) != 0 {
                    any = true;
                    break;
                }
            }
            if any {
                if write_block_l(ind, &b2) < 0 {
                    return Err(-5);
                }
                any_d = true;
            } else {
                free_block_l(ind);
                wr32(&mut b, (i as usize) * 4, 0);
                inode.blocks -= (bs / 512) as u32;
            }
        }
        if any_d {
            if write_block_l(inode.block[13], &b) < 0 {
                return Err(-5);
            }
        } else {
            free_block_l(inode.block[13]);
            inode.block[13] = 0;
            inode.blocks -= (bs / 512) as u32;
        }
    }
    inode.size = size as u32;
    inode.mtime = now_secs();
    inode.ctime = now_secs();
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    Ok(())
}

/// A entrada de diretorio de indice `index` de `ino`.
/// Retorna (ino_filho, file_type, nome_len) com o nome em `name_out`.
pub fn dir_entry_at(
    ino: u32,
    index: usize,
    name_out: &mut [u8; 255],
) -> Option<(u32, u8, usize)> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return None;
        }
    }
    dir_entry_at_l(ino, index, name_out)
}

/// Muda as permissoes de um inode (mantem o tipo).
pub fn chmod(ino: u32, mode: u16) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    let mut inode = read_inode_l(ino)?;
    inode.mode = (inode.mode & 0o170000) | (mode & 0o7777);
    inode.ctime = now_secs();
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    Ok(())
}

/// Muda o dono de um inode (Fase 8 item 23 — chown(2)). `uid`/`gid`
/// = u32::MAX significa "nao muda" (o -1 do chown). Uids acima de
/// 65535 nao cabem no inode ext2 (u16) e voltam -EINVAL. Quem chama
/// ja checou que e root (so o root pode chown — CAP_CHOWN).
pub fn chown(ino: u32, uid: u32, gid: u32) -> Result<(), i32> {
    let _g = Ext2Guard::acquire();
    unsafe {
        if STATE.is_none() {
            return Err(-22);
        }
    }
    if (uid != u32::MAX && uid > u16::MAX as u32)
        || (gid != u32::MAX && gid > u16::MAX as u32)
    {
        return Err(-22);
    }
    let mut inode = read_inode_l(ino)?;
    if uid != u32::MAX {
        inode.uid = uid as u16;
    }
    if gid != u32::MAX {
        inode.gid = gid as u16;
    }
    inode.ctime = now_secs();
    if write_inode_l(ino, &inode) < 0 {
        return Err(-5);
    }
    Ok(())
}
