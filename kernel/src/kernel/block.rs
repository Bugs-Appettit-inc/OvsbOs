// OvsbOS ORRA - Camada de bloco (Fase 3 item 11).
//
// API de disco p/ o resto do kernel (a camada de syscall e, na Fase 3
// item 12, o sistema de arquivos ext2). O desenho:
//   - Setor logico de 512 B (o endereco das requisicoes virtio-blk e
//     sempre em setores de 512 B, independente do blk_size fisico do
//     device — virtio spec);
//   - A camada trabalha com buffers DO KERNEL: o dispositivo faz DMA
//     com o endereco fisico (= VA do kernel, identity-mapped). Buffers
//     de usuario NUNCA vao direto p/ o descritor — passam pelo staging
//     estatico de 64 KiB abaixo (o espaco de endereco do processo nao
//     e visivel p/ o dispositivo);
//   - Uma requisicao ao device leva no maximo 128 setores (64 KiB,
//     o tamanho do staging); pedidos maiores sao fatiados aqui;
//   - Contrato de alinhamento (honesto, documentado): offset e
//     tamanho em bytes tem que ser multiplos de 512; fora disso,
//     -EINVAL — nao ha read-modify-write escondido. O ext2 (item 12)
//     le/escreve blocos inteiros (1024/4096), sempre alinhados.
//   - Limites conhecidos: antes o offset de arquivo do fd era u32
//     (FdEntry.off), entao read/write por fd iam ate 4 GiB; no
//     instalador (§2.5) o offset virou u64 e o pread/pwrite/lseek
//     alem de 4 GiB funciona no caminho de I/O cru.
//
// **Caminho do Codigo:** `src/kernel/block.rs`
// **Depende de:** [../drivers/virtio_blk.rs](../drivers/virtio_blk.rs),
//   [../drivers/xhci.rs](../drivers/xhci.rs) (Fase 11: backend USB)
// **E dependencia de:** [syscall.rs](syscall.rs) (/dev/vda),
//   [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs) (pread/pwrite/readv)

/// Tamanho do setor logico, em bytes.
pub const SECTOR_SIZE: usize = 512;

/// Maximo de setores por requisicao ao device (staging de 64 KiB).
pub const MAX_SECTORS_PER_IO: u32 = 128;

/// Staging de DMA: unico buffer que o dispositivo ve. A trava do
/// virtio-blk serializa as requisicoes, entao um buffer estatico
/// basta (o dono da trava e o unico que o usa por vez).
static mut STAGE: [u8; 65536] = [0; 65536];

// --- Backend selecionavel (Fase 11: persistencia no pendrive) ---
//
// O ext2 (read/write_sectors/flush) le do backend SELECIONADO; o
// /dev/vda cru (read_user/write_user/capacity/ready) continua sendo
// sempre o virtio-blk. A selecao e feita pelo mount (namespaces::
// mount_home_dev) e vale ate o proximo mount/umount:
//   - VirtioBlk: disco virtual do QEMU (`/dev/vda`), offset 0;
//   - UsbBlk: primeiro pendrive (`/dev/usbblk`), com o offset da
//     particao de dados (MBR, ver mbr.rs) somado a cada LBA.
// A origem persistente so pode ser USB (regra do usuario): o mount
// so aceita `/dev/vda` e `/dev/usbblk` (syscall 165) e nao existe
// driver AHCI/SATA — o disco interno nem e visivel.

/// Backend de bloco do ext2.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// Disco virtio-blk do QEMU (`/dev/vda`).
    VirtioBlk,
    /// Primeiro pendrive USB (`/dev/usbblk` + offset de particao).
    UsbBlk,
}

static mut BACKEND: Backend = Backend::VirtioBlk;
/// Offset da particao selecionada em setores (0 = disco inteiro).
/// Instalador §2.8: vale p/ os dois backends — montar uma particao
/// escolhida (/dev/usbblk1, /dev/vda2, ...) soma este LBA a cada
/// requisicao do ext2.
static mut PART_LBA: u64 = 0;

/// Seleciona o virtio-blk (`/dev/vda`), offset 0.
pub fn select_virtio() {
    unsafe {
        BACKEND = Backend::VirtioBlk;
        PART_LBA = 0;
    }
}

/// Seleciona uma particao do virtio-blk (`/dev/vdaN`, instalador
/// §2.8) com o offset `part_lba` (setores de 512 B).
pub fn select_virtio_part(part_lba: u64) {
    unsafe {
        BACKEND = Backend::VirtioBlk;
        PART_LBA = part_lba;
    }
}

/// Seleciona o pendrive (`/dev/usbblk`) com a particao de dados em
/// `part_lba` (setores de 512 B, devolvido por mbr::find_data_partition
/// ou pelo cache de particoes, mbr::partition).
pub fn select_usb(part_lba: u64) {
    unsafe {
        BACKEND = Backend::UsbBlk;
        PART_LBA = part_lba;
    }
}

/// Backend selecionado no momento.
pub fn backend() -> Backend {
    unsafe { BACKEND }
}

/// Offset da particao selecionada (0 = disco inteiro).
pub fn part_lba() -> u64 {
    unsafe { PART_LBA }
}

/// O backend selecionado esta pronto? (O ext2 usa este, nao o
/// ready() do /dev/vda — no pendrive nao ha virtio-blk.)
pub fn backend_ready() -> bool {
    match backend() {
        Backend::VirtioBlk => crate::drivers::virtio_blk::ready(),
        Backend::UsbBlk => crate::drivers::xhci::usbblk_ready(),
    }
}

/// O disco esta pronto (driver iniciou com capacidade > 0)?
pub fn ready() -> bool {
    crate::drivers::virtio_blk::ready()
}

/// Capacidade em setores de 512 B (0 sem disco).
pub fn capacity_sectors() -> u64 {
    crate::drivers::virtio_blk::capacity_sectors()
}

/// Capacidade em bytes (0 sem disco).
pub fn capacity_bytes() -> u64 {
    capacity_sectors() * SECTOR_SIZE as u64
}

/// FLUSH: pede ao device p/ descarregar o cache de escrita no
/// armazenamento estavel (no-op sem a feature negociada).
/// Retorna 0 ou -errno.
/// (Fase 11: no pendrive, SYNCHRONIZE CACHE via BOT. Nem todo
/// pendrive implementa — a falha e best-effort (so loga): os
/// WRITE(10) ja completaram no device, e um sync que falha por
/// falta de suporte nao pode quebrar o sync/umount/reboot.)
pub fn flush() -> i32 {
    if !backend_ready() {
        return -19; // ENODEV
    }
    match backend() {
        Backend::VirtioBlk => {
            if crate::drivers::virtio_blk::flush() < 0 {
                return -5; // EIO
            }
            0
        }
        Backend::UsbBlk => {
            if crate::drivers::xhci::usbblk_sync() < 0 {
                crate::serial_write_str("[BLOCK] usbblk SYNCHRONIZE CACHE falhou (best-effort)\n");
            }
            0
        }
    }
}

/// Le `nsec` setores a partir de `lba` para o buffer DO KERNEL
/// `dst` (DMA-direto). Retorna 0 ou -errno (ENODEV sem disco,
/// EIO fora do range/timeout/IOERR).
/// (Fase 11: o `lba` e relativo ao FS — o offset da particao
/// selecionada e somado aqui, entao o ext2 nao precisa saber de
/// MBR. Instalador §2.8: vale p/ os dois backends.)
pub fn read_sectors(lba: u64, nsec: u32, dst: *mut u8) -> i32 {
    if !backend_ready() {
        return -19; // ENODEV
    }
    if dst.is_null() {
        return -22; // EINVAL
    }
    let base = part_lba();
    let mut left = nsec;
    let mut cur_lba = lba;
    let mut cur_dst = dst;
    while left > 0 {
        let chunk = core::cmp::min(left, MAX_SECTORS_PER_IO);
        let r = match backend() {
            Backend::VirtioBlk => {
                crate::drivers::virtio_blk::read_sectors(cur_lba + base, chunk, cur_dst)
            }
            Backend::UsbBlk => {
                crate::drivers::xhci::usbblk_read_sectors(cur_lba + base, chunk, cur_dst)
            }
        };
        if r < 0 {
            return -5; // EIO
        }
        left -= chunk;
        cur_lba += chunk as u64;
        cur_dst = unsafe { cur_dst.add(chunk as usize * SECTOR_SIZE) };
    }
    0
}

/// Escreve `nsec` setores a partir de `lba` do buffer DO KERNEL
/// `src` (DMA-direto). Retorna 0 ou -errno.
pub fn write_sectors(lba: u64, nsec: u32, src: *const u8) -> i32 {
    if !backend_ready() {
        return -19; // ENODEV
    }
    if src.is_null() {
        return -22; // EINVAL
    }
    let base = part_lba();
    let mut left = nsec;
    let mut cur_lba = lba;
    let mut cur_src = src;
    while left > 0 {
        let chunk = core::cmp::min(left, MAX_SECTORS_PER_IO);
        let r = match backend() {
            Backend::VirtioBlk => {
                crate::drivers::virtio_blk::write_sectors(cur_lba + base, chunk, cur_src)
            }
            Backend::UsbBlk => {
                crate::drivers::xhci::usbblk_write_sectors(cur_lba + base, chunk, cur_src)
            }
        };
        if r < 0 {
            return -5; // EIO
        }
        left -= chunk;
        cur_lba += chunk as u64;
        cur_src = unsafe { cur_src.add(chunk as usize * SECTOR_SIZE) };
    }
    0
}

/// Le `nbytes` do disco (offset `byte_off`) para o buffer de
/// USUARIO `user_buf` (o chamador ja validou o range). Retorna
/// Ok(bytes lidos) — curto no EOF — ou Err(-errno).
/// (Fase 11: este e o /dev/vda CRU — vai sempre p/ o virtio-blk,
/// nunca p/ o backend selecionado do ext2. Um mount USB nao pode
/// desviar a leitura crua do disco virtual.)
pub fn read_user(byte_off: u64, user_buf: usize, nbytes: usize) -> Result<usize, i32> {
    if !ready() {
        return Err(-19); // ENODEV
    }
    if nbytes == 0 {
        return Ok(0);
    }
    if byte_off % SECTOR_SIZE as u64 != 0 || nbytes % SECTOR_SIZE != 0 {
        return Err(-22); // EINVAL: I/O de bloco e alinhado a setor
    }
    let cap = capacity_bytes();
    if byte_off >= cap {
        return Ok(0); // EOF
    }
    let mut n = core::cmp::min(nbytes as u64, cap - byte_off) as usize;
    // O clamp pode quebrar o multiplo de 512 (capacidade nem sempre
    // e multipla): arredonda p/ baixo p/ nao ler alem do disco.
    n &= !(SECTOR_SIZE - 1);
    if n == 0 {
        return Ok(0);
    }
    let mut lba = byte_off / SECTOR_SIZE as u64;
    let mut done = 0usize;
    while done < n {
        let chunk = core::cmp::min(n - done, MAX_SECTORS_PER_IO as usize * SECTOR_SIZE);
        let nsec = (chunk / SECTOR_SIZE) as u32;
        unsafe {
            // /dev/vda cru: direto no virtio-blk (ver o comentario
            // do read_user — nao passa pelo backend do ext2).
            if crate::drivers::virtio_blk::read_sectors(lba, nsec, STAGE.as_mut_ptr()) < 0 {
                return Err(-5);
            }
            core::ptr::copy_nonoverlapping(
                STAGE.as_ptr(),
                (user_buf + done) as *mut u8,
                chunk,
            );
        }
        done += chunk;
        lba += nsec as u64;
    }
    Ok(done)
}

/// Escreve `nbytes` do buffer de USUARIO `user_buf` no disco
/// (offset `byte_off`; o chamador ja validou o range). Retorna
/// Ok(bytes escritos) ou Err(-errno) — ENOSPC alem da capacidade.
/// (Fase 11: /dev/vda cru — sempre virtio-blk, ver read_user.)
pub fn write_user(byte_off: u64, user_buf: usize, nbytes: usize) -> Result<usize, i32> {
    if !ready() {
        return Err(-19); // ENODEV
    }
    if nbytes == 0 {
        return Ok(0);
    }
    if byte_off % SECTOR_SIZE as u64 != 0 || nbytes % SECTOR_SIZE != 0 {
        return Err(-22); // EINVAL: I/O de bloco e alinhado a setor
    }
    let cap = capacity_bytes();
    if byte_off >= cap {
        return Err(-28); // ENOSPC
    }
    if byte_off + nbytes as u64 > cap {
        return Err(-28); // ENOSPC: escrita parcial nao e feita
    }
    let mut lba = byte_off / SECTOR_SIZE as u64;
    let mut done = 0usize;
    while done < nbytes {
        let chunk = core::cmp::min(
            nbytes - done,
            MAX_SECTORS_PER_IO as usize * SECTOR_SIZE,
        );
        let nsec = (chunk / SECTOR_SIZE) as u32;
        unsafe {
            core::ptr::copy_nonoverlapping(
                (user_buf + done) as *const u8,
                STAGE.as_mut_ptr(),
                chunk,
            );
            // /dev/vda cru: direto no virtio-blk (ver read_user).
            if crate::drivers::virtio_blk::write_sectors(lba, nsec, STAGE.as_ptr()) < 0 {
                return Err(-5);
            }
        }
        done += chunk;
        lba += nsec as u64;
    }
    Ok(done)
}
