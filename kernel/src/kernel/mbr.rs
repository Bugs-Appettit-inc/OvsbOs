// OvsbOS ORRA - Parser de MBR (Fase 11: persistencia no pendrive).
//
// Le o setor 0 do primeiro pendrive (`/dev/usbblk`) e acha a particao
// de dados ext2. Sem isso o mount leria o superbloco no offset errado:
// o ext2 espera o superbloco no byte 1024 **do FS**, e numa particao o
// FS comeca no LBA inicial da particao, nao no setor 0 do disco.
//
// Regra de seguranca (ordem do usuario, 2026-12-12): persistencia SO
// no pendrive. Este parser so le do `/dev/usbblk` — nunca de outro
// disco. Nao existe driver AHCI/SATA no kernel, entao o disco interno
// nem aparece; mesmo que um dia apareca, o mount so aceita as origens
// `/dev/vda` (QEMU) e `/dev/usbblk` (ver syscalls.rs, syscall 165).
//
// Selecao da particao:
//   - So particoes primarias do MBR (4 entradas, sem estendida/GPT —
//     GPT e extra, o MBR basta pro pendrive);
//   - Tipo `0x83` (Linux nativa); a primeira `0x83` e o fallback;
//   - Preferencia p/ a particao cujo superbloco ext2 tem o volume
//     label `OVSB-DATA` (o layout da imagem `.img` do pendrive, ver
//     docs/pendrive-boot-plano.md §3.2): se houver mais de uma 0x83
//     (ex.: a P1 de boot for ext2), o label desempata.
//   - A particao de boot (FAT32, tipo 0x0c) nunca e escolhida.
//
// Erros: -19 (ENODEV) sem pendrive ou sem particao Linux; -22
// (EINVAL) sem assinatura MBR; -5 (EIO) se a leitura do setor falhar.
// Tudo e logado na serial com o motivo (mount falho nao pode ser
// silencioso — risco P3 do plano).
//
// **Caminho do Codigo:** `src/kernel/mbr.rs`
// **Depende de:** [../drivers/xhci.rs](../drivers/xhci.rs)
//   (`usbblk_read_sectors`, `usbblk_ready`),
//   [../drivers/virtio_blk.rs](../drivers/virtio_blk.rs)
//   (`read_sectors`, `ready` — o /dev/vda por simetria)
// **E dependencia de:** [namespaces.rs](namespaces.rs)
//   (`mount_home_dev`), [syscall.rs](syscall.rs) e
//   [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs)
//   (nos de particao /dev/usbblkN e /dev/vdaN, ioctl BLKRRPART)

use alloc::vec::Vec;

/// Tipo de particao Linux nativa (ext2/ext3/ext4).
pub const PART_TYPE_LINUX: u8 = 0x83;
/// Label da particao de dados do pendrive (imagem `.img`, P2).
pub const DATA_LABEL: &[u8; 9] = b"OVSB-DATA";

/// Uma particao primaria do MBR (entrada nao vazia da tabela).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Partition {
    /// LBA inicial (setores de 512 B).
    pub start_lba: u64,
    /// Tamanho em setores de 512 B.
    pub sectors: u64,
    /// Tipo MBR (0x83 = Linux, 0x0c = FAT32 LBA, ...).
    pub ptype: u8,
    /// Flag de boot (0x80 no byte 0 da entrada).
    pub boot: bool,
}

impl Partition {
    /// Tamanho em bytes.
    pub fn size_bytes(&self) -> u64 {
        self.sectors * 512
    }
    /// Offset em bytes do inicio da particao no disco.
    pub fn offset_bytes(&self) -> u64 {
        self.start_lba * 512
    }
}

/// Disco com tabela de particoes em cache (instalador §2.8).
/// O alvo do instalador e sempre o pendrive; o /dev/vda entra por
/// simetria (e p/ o teste no QEMU sem pendrive fisico).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Disk {
    Usb,
    Vda,
}

impl Disk {
    /// Nome do dispositivo (p/ log e p/ os nos /dev/<nome>N).
    pub fn name(&self) -> &'static str {
        match self {
            Disk::Usb => "usbblk",
            Disk::Vda => "vda",
        }
    }
    /// O dispositivo esta presente/pronto?
    pub fn ready(&self) -> bool {
        match self {
            Disk::Usb => crate::drivers::xhci::usbblk_ready(),
            Disk::Vda => crate::drivers::virtio_blk::ready(),
        }
    }
    /// Capacidade em bytes (0 sem disco).
    pub fn capacity_bytes(&self) -> u64 {
        match self {
            Disk::Usb => crate::drivers::xhci::usbblk_capacity_bytes(),
            Disk::Vda => crate::block::capacity_bytes(),
        }
    }
}

// --- Cache de particoes (instalador §2.8: o `partprobe`) ---
//
// A tabela e lida uma vez (preguicoso, na primeira consulta) e
// relida sob demanda pelo ioctl BLKRRPART — e assim que o
// instalador enxerga as particoes que acabou de escrever, sem
// reboot. Os nos /dev/usbblk1..4 e /dev/vda1..4 existem conforme
// o cache (devtmpfs): entrada vazia (tipo 0 ou tamanho 0) nao vira
// no. A leitura do setor 0 acontece FORA da trava; a trava so
// protege a copia do array (leitores concorrentes nao veem uma
// tabela pela metade).

#[derive(Clone, Copy)]
struct Cache {
    loaded: bool,
    parts: [Option<Partition>; 4],
}

impl Cache {
    const fn new() -> Self {
        Cache {
            loaded: false,
            parts: [None; 4],
        }
    }
}

static CACHE_USB: spin::Mutex<Cache> = spin::Mutex::new(Cache::new());
static CACHE_VDA: spin::Mutex<Cache> = spin::Mutex::new(Cache::new());

fn cache_of(disk: Disk) -> &'static spin::Mutex<Cache> {
    match disk {
        Disk::Usb => &CACHE_USB,
        Disk::Vda => &CACHE_VDA,
    }
}

/// Le o setor 0 (MBR) do disco p/ `buf`. 0 ou -errno.
fn read_sector0(disk: Disk, buf: &mut [u8; 512]) -> i32 {
    match disk {
        Disk::Usb => {
            if !crate::drivers::xhci::usbblk_ready() {
                return -19; // ENODEV
            }
            crate::drivers::xhci::usbblk_read_sectors(0, 1, buf.as_mut_ptr())
        }
        Disk::Vda => {
            if !crate::drivers::virtio_blk::ready() {
                return -19; // ENODEV
            }
            crate::drivers::virtio_blk::read_sectors(0, 1, buf.as_mut_ptr())
        }
    }
}

/// Parseia a tabela de particoes de um setor MBR. Sem assinatura
/// 55AA devolve None (disco sem tabela — nao e erro p/ o cache:
/// o pendrive em branco do instalador comeca assim).
fn parse_table(mbr: &[u8; 512]) -> Option<[Option<Partition>; 4]> {
    if mbr[510] != 0x55 || mbr[511] != 0xAA {
        return None;
    }
    let mut parts = [None; 4];
    for i in 0..4 {
        let o = 446 + i * 16;
        let ptype = mbr[o + 4];
        let lba = rd32(mbr, o + 8) as u64;
        let nsec = rd32(mbr, o + 12) as u64;
        if ptype == 0 || lba == 0 || nsec == 0 {
            continue; // entrada vazia: nao vira no /dev/<disco>N
        }
        parts[i] = Some(Partition {
            start_lba: lba,
            sectors: nsec,
            ptype,
            boot: mbr[o] == 0x80,
        });
    }
    Some(parts)
}

/// Loga a tabela (serial) — o partprobe nao pode ser silencioso.
fn log_table(disk: Disk, parts: &[Option<Partition>; 4]) {
    crate::serial_write_str("[MBR] /dev/");
    crate::serial_write_str(disk.name());
    crate::serial_write_str(" tabela:");
    let mut any = false;
    for (i, p) in parts.iter().enumerate() {
        if let Some(p) = p {
            any = true;
            crate::serial_write_str(" #");
            crate::serial_write_num(i + 1);
            crate::serial_write_str(" tipo=0x");
            crate::serial_write_hex(p.ptype as usize);
            crate::serial_write_str(" lba=");
            crate::serial_write_num(p.start_lba as usize);
            crate::serial_write_str(" setores=");
            crate::serial_write_num(p.sectors as usize);
            if p.boot {
                crate::serial_write_str(" boot");
            }
            crate::serial_write_str(";");
        }
    }
    if !any {
        crate::serial_write_str(" (sem particoes)");
    }
    crate::serial_write_str("\n");
}

/// Relê o MBR do disco e atualiza o cache (o passo `partprobe` do
/// instalador, ioctl BLKRRPART). Devolve o numero de particoes
/// enxergadas ou -errno (ENODEV sem disco, EIO se a leitura
/// falhar). Disco sem assinatura 55AA: cache vazio, devolve 0 —
/// nao e erro (o instalador escreve o MBR depois).
pub fn reread(disk: Disk) -> i32 {
    let mut buf = [0u8; 512];
    let r = read_sector0(disk, &mut buf);
    if r < 0 {
        return r;
    }
    let parts = parse_table(&buf).unwrap_or([None; 4]);
    {
        let mut c = cache_of(disk).lock();
        c.loaded = true;
        c.parts = parts;
    }
    log_table(disk, &parts);
    parts.iter().filter(|p| p.is_some()).count() as i32
}

/// Particoes do disco (cache; carrega na primeira consulta se o
/// disco estiver presente). Disco ausente: tudo None e o cache
/// continua nao carregado (a proxima consulta tenta de novo —
/// o pendrive pode ser espetado depois do boot).
pub fn partitions(disk: Disk) -> [Option<Partition>; 4] {
    {
        let c = cache_of(disk).lock();
        if c.loaded {
            return c.parts;
        }
    }
    if !disk.ready() {
        return [None; 4];
    }
    // Primeira leitura: carrega (sem travar quem so quer ler).
    let mut buf = [0u8; 512];
    if read_sector0(disk, &mut buf) < 0 {
        return [None; 4];
    }
    let parts = parse_table(&buf).unwrap_or([None; 4]);
    {
        let mut c = cache_of(disk).lock();
        if !c.loaded {
            c.loaded = true;
            c.parts = parts;
            log_table(disk, &parts);
            return parts;
        }
        c.parts
    }
}

/// A particao `n` (1..=4) do disco, se existir no cache.
pub fn partition(disk: Disk, n: u8) -> Option<Partition> {
    if n == 0 || n > 4 {
        return None;
    }
    partitions(disk)[(n - 1) as usize]
}

/// Le u32 little-endian.
fn rd32(b: &[u8], off: usize) -> u32 {
    (b[off] as u32)
        | ((b[off + 1] as u32) << 8)
        | ((b[off + 2] as u32) << 16)
        | ((b[off + 3] as u32) << 24)
}

/// Le o setor 0 do pendrive (MBR) p/ um buffer de 512 B.
fn read_mbr_sector() -> Result<Vec<u8>, i32> {
    if !crate::drivers::xhci::usbblk_ready() {
        crate::serial_write_str("[MBR] sem pendrive (/dev/usbblk)\n");
        return Err(-19); // ENODEV
    }
    let mut buf = alloc::vec![0u8; 512];
    let r = crate::drivers::xhci::usbblk_read_sectors(0, 1, buf.as_mut_ptr());
    if r < 0 {
        crate::serial_write_str("[MBR] leitura do setor 0 falhou\n");
        return Err(r);
    }
    Ok(buf)
}

/// A particao ext2 em `part_lba` tem o volume label OVSB-DATA?
/// Le o superbloco (setores part_lba+2..3) e confere o magic ext2
/// (0xEF53 em 56) e o label (s_volume_name, offset 120, 16 bytes).
fn has_data_label(part_lba: u64) -> bool {
    let mut sb = alloc::vec![0u8; 1024];
    if crate::drivers::xhci::usbblk_read_sectors(part_lba + 2, 2, sb.as_mut_ptr()) < 0 {
        return false;
    }
    if sb[56] != 0x53 || sb[57] != 0xEF {
        return false; // nao e ext2
    }
    sb[120..129] == DATA_LABEL[..]
}

/// Acha a particao de dados no pendrive e devolve o LBA inicial
/// (setores de 512 B). Preferencia: particao 0x83 com label
/// OVSB-DATA; senao, a primeira particao 0x83.
pub fn find_data_partition() -> Result<u64, i32> {
    let mbr = read_mbr_sector()?;
    // Alimenta o cache de particoes (§2.8) com o setor ja lido:
    // depois do mount do boot, /dev/usbblk1..4 ja refletem a
    // tabela sem precisar de partprobe. Marca carregado mesmo sem
    // assinatura (disco em branco = tabela vazia conhecida), senao
    // toda consulta ao cache relê o setor 0; o partprobe (BLKRRPART)
    // atualiza quando o instalador escrever o MBR.
    {
        let mut sector = [0u8; 512];
        sector.copy_from_slice(&mbr[..512]);
        let parts = parse_table(&sector).unwrap_or([None; 4]);
        let mut c = cache_of(Disk::Usb).lock();
        c.loaded = true;
        c.parts = parts;
    }
    // Assinatura de boot 55AA nos bytes 510..512.
    if mbr[510] != 0x55 || mbr[511] != 0xAA {
        crate::serial_write_str("[MBR] sem assinatura 55AA — sem tabela de particoes\n");
        return Err(-22); // EINVAL
    }
    let mut first_linux: Option<u64> = None;
    for i in 0..4 {
        let o = 446 + i * 16;
        let ptype = mbr[o + 4];
        if ptype != PART_TYPE_LINUX {
            continue;
        }
        let lba = rd32(&mbr, o + 8) as u64;
        let nsec = rd32(&mbr, o + 12);
        if lba == 0 || nsec == 0 {
            continue; // entrada vazia
        }
        crate::serial_write_str("[MBR] particao Linux #");
        crate::serial_write_num(i);
        crate::serial_write_str(" lba=");
        crate::serial_write_num(lba as usize);
        crate::serial_write_str(" setores=");
        crate::serial_write_num(nsec as usize);
        crate::serial_write_str("\n");
        if first_linux.is_none() {
            first_linux = Some(lba);
        }
        if has_data_label(lba) {
            crate::serial_write_str("[MBR] OVSB-DATA em lba=");
            crate::serial_write_num(lba as usize);
            crate::serial_write_str("\n");
            return Ok(lba);
        }
    }
    match first_linux {
        Some(lba) => {
            crate::serial_write_str("[MBR] sem label OVSB-DATA, usando a primeira 0x83 (lba=");
            crate::serial_write_num(lba as usize);
            crate::serial_write_str(")\n");
            Ok(lba)
        }
        None => {
            crate::serial_write_str("[MBR] sem particao Linux (0x83) no pendrive\n");
            Err(-19) // ENODEV
        }
    }
}
