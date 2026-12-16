// OvsbOS ORRA - Traducao de syscalls Linux -> nativas + VFS minimo (Fase 5).
//
// O BusyBox (musl estatico) e qualquer ELF Linux falam a ABI Linux
// (`syscall`, numeros x86-64); o kernel ORRA fala a ABI nativa
// (`int 0x80`, numeros do Redondo). Este modulo e a ponte entre os
// dois mundos (Reboot.md §8): traduz cada numero Linux para a funcao
// nativa equivalente e emula o que nao existe no kernel (VFS sobre o
// initramfs, struct stat, getdents64, termios fake, uname, ...).
//
// O que existe aqui:
//   - VFS somente-leitura sobre o initramfs: /bin (ELFs + symlinks dos
//     applets do BusyBox), /dev/null, /dev/fb0, /proc/self/exe,
//     /hello.txt, /etc (vazio). Sem disco real, sem escrita: open com
//     O_CREAT/O_WRONLY/O_TRUNC retorna -EROFS.
//   - stat/fstat/newfstatat/statx, getdents64, readlink, access.
//   - mmap/mprotect/munmap/brk, poll/select, dup/dup2, pipe (sobre o
//     transporte AF_UNIX), lseek, readv/writev, pread/pwrite.
//   - fork/clone/vfork (via process::fork_current, com o frame salvo
//     pelo stub em star::linux_frame), execve (via syscall::execve_load
//     + star::set_execve_target), wait4, exit/exit_group.
//   - arch_prctl SET_FS/GET_FS (TLS do musl — ver star.rs),
//     rt_sigaction/rt_sigprocmask (aceitos, sem entrega de sinais),
//     futex (aceito, sem espera real), set_tid_address, clock_gettime
//     (zeros — sem RTC), getrandom (xorshift), uname, getcwd/chdir.
//   - sockets AF_UNIX (41..55) para o servidor X falar com os clientes.
//   - ioctl: TCGETS (termios — o `sh` do BusyBox precisa dele para
//     o modo interativo; o lflag é o atual, ver tty.rs), TIOCGWINSZ
//     (80x25), TCSETS/TCSETSW/TCSETSF (aplicam o lflag no TTY — modo
//     raw p/ o line editing do ash), TIOCGPGRP/TIOCSPGRP/TIOCSCTTY
//     (controle de job: grupo em primeiro plano por terminal, ver
//     tty.rs/pty.rs), FB_INFO/FB_FLUSH (via do_ioctl).
//   - epoll (213/232/233/291, Fase 6) — ver kernel/epoll.rs.
//     O DSR `ESC[6n` do ash é respondido pelo TTY (tty.rs).
//
// O que NAO existe (retorna -ENOSYS, documentado em Reboot.md §8):
//   threads (clone com CLONE_VM), escrita em arquivos, /proc alem de
//   self/exe, sinais de verdade.
//
// **Caminho do Codigo:** `src/compat/linux/syscalls.rs`
// **Depende de:** [star.rs](star.rs.md) (frame/alvo do execve, FS_BASE),
//   [elf.rs](elf.rs.md) (carregador), [../../kernel/syscall.rs](../../kernel/syscall.rs.md)
//   (syscalls nativas), [../../kernel/process.rs](../../kernel/process.rs.md),
//   [../../kernel/initramfs.rs](../../kernel/initramfs.rs.md) (VFS)
// **E dependencia de:** [star.rs](star.rs.md) (linux_syscall_dispatch)

use crate::compat::linux::star;
use crate::initramfs;
use crate::keyboard;
use crate::procfs; // Fase 6 item 29: /proc
use crate::process;
use crate::syscall;
use crate::sysfs; // Fase 6 item 29: /sys dinamico

fn errno(e: i64) -> u64 {
    e as u64
}

// --- Constantes Linux (x86-64, unistd_64.h) ---

const AT_FDCWD: usize = (-100isize) as usize;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;

const O_ACCMODE: usize = 0o3;
const O_WRONLY: usize = 0o1;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const O_EXCL: usize = 0o200;
const O_TRUNC: usize = 0o1000;
const O_APPEND: usize = 0o2000;
const O_DIRECTORY: usize = 0o200000;
const O_NOFOLLOW: usize = 0o400000;

const DT_DIR: u8 = 4;
const DT_REG: u8 = 8;
const DT_LNK: u8 = 10;
const DT_CHR: u8 = 2;
const DT_BLK: u8 = 6; // dispositivo de bloco (/dev/vda, Fase 3 item 11)

const ARCH_SET_FS: usize = 0x1002;
const ARCH_GET_FS: usize = 0x1003;

// --- Permissoes POSIX (Fase 8 item 23) ---
//
// Bits de `want` p/ `process::perm_ok`: R=4, W=2, X=1.
// `want_for_access(flags)`: o que um open(flags) exige do arquivo
// (O_RDONLY -> R, O_WRONLY -> W, O_RDWR -> R|W; diretorio aberto p/
// leitura exige R, p/ escrita ja era EISDIR antes de chegar aqui).
fn want_for_access(flags: usize) -> u32 {
    match flags & O_ACCMODE {
        O_WRONLY => 0o2,
        O_RDWR => 0o6,
        _ => 0o4,
    }
}

/// Regra do sticky bit p/ unlink/rmdir (Fase 8 item 23): num diretorio
/// com sticky (o /tmp e 01777), so o dono do arquivo, o dono do
/// diretorio ou o root pode apagar/renomear. `file_uid` = dono do
/// arquivo a apagar. O W|X no diretorio pai e checado a parte.
fn sticky_ok(parent_mode: u32, parent_uid: u32, file_uid: u32) -> bool {
    if parent_mode & 0o1000 == 0 {
        return true;
    }
    let euid = process::current_euid();
    euid == 0 || euid == file_uid || euid == parent_uid
}

/// true se o processo pode mudar o modo/dono de um no (Fase 8
/// item 23): root ou o dono do no (chmod/chown/fchmod).
fn owner_ok(uid: u32) -> bool {
    let euid = process::current_euid();
    euid == 0 || euid == uid
}

/// Relativo ao tmpfs p/ um caminho absoluto: "/tmp/x" -> "x",
/// "/var/x" -> "var/x" (o /var vive no tmpfs — ver `tmpfs_rel_len`).
/// Devolve o tamanho escrito em `out` ou 0 se o caminho nao e do
/// tmpfs. "/tmp" -> "" (a raiz); "/var" -> "var".
fn tmpfs_rel(path: &str, out: &mut [u8; 256]) -> usize {
    if path == "/tmp" {
        return 0;
    }
    if let Some(r) = path.strip_prefix("/tmp/") {
        let b = r.as_bytes();
        let n = core::cmp::min(b.len(), 255);
        out[..n].copy_from_slice(&b[..n]);
        return n;
    }
    if path == "/var" {
        out[..3].copy_from_slice(b"var");
        return 3;
    }
    if let Some(r) = path.strip_prefix("/var/") {
        let b = r.as_bytes();
        let n = core::cmp::min(b.len(), 251);
        out[..4].copy_from_slice(b"var/");
        out[4..4 + n].copy_from_slice(&b[..n]);
        return 4 + n;
    }
    0
}

/// Relativo ao tmpfs p/ um caminho "/var/x": "var/x" escrito em
/// `out` (o /var vive no tmpfs — ver `tmpfs_rel`). None se nao
/// couber no buffer.
fn var_rel<'a>(name: &str, out: &'a mut [u8; 256]) -> Option<&'a str> {
    let nb = name.as_bytes();
    if nb.len() > 251 {
        return None;
    }
    out[..4].copy_from_slice(b"var/");
    out[4..4 + nb.len()].copy_from_slice(nb);
    core::str::from_utf8(&out[..4 + nb.len()]).ok()
}

/// true se o caminho absoluto esta no tmpfs (/tmp ou /var).
fn is_tmpfs_path(path: &str) -> bool {
    path == "/tmp" || path.starts_with("/tmp/") || path == "/var" || path.starts_with("/var/")
}

// --- Escritas no userland (sempre apos user_range_ok) ---

fn w8(buf: usize, off: usize, v: u8) {
    unsafe {
        *((buf + off) as *mut u8) = v;
    }
}
fn w16(buf: usize, off: usize, v: u16) {
    unsafe {
        *((buf + off) as *mut u16) = v;
    }
}
fn w32(buf: usize, off: usize, v: u32) {
    unsafe {
        *((buf + off) as *mut u32) = v;
    }
}
fn w64(buf: usize, off: usize, v: u64) {
    unsafe {
        *((buf + off) as *mut u64) = v;
    }
}
fn r16(buf: usize, off: usize) -> u16 {
    unsafe { *((buf + off) as *const u16) }
}
fn r32(buf: usize, off: usize) -> u32 {
    unsafe { *((buf + off) as *const u32) }
}
fn r64(buf: usize, off: usize) -> u64 {
    unsafe { *((buf + off) as *const u64) }
}

/// Le um `struct timespec` do userland e devolve os nanosegundos.
/// None se o ponteiro for invalido ou o valor for invalido
/// (seg < 0 ou nsec fora de [0, 1e9)) — o chamador vira EINVAL.
fn read_timespec_ns(ptr: usize) -> Option<u64> {
    if ptr == 0 || !syscall::user_range_ok(ptr, 16) {
        return None;
    }
    let sec = unsafe { *(ptr as *const i64) };
    let nsec = unsafe { *((ptr + 8) as *const i64) };
    if sec < 0 || nsec < 0 || nsec >= 1_000_000_000 {
        return None;
    }
    Some((sec as u128 * 1_000_000_000u128 + nsec as u128).min(u64::MAX as u128) as u64)
}

/// Escreve um `struct timespec` (sec, nsec) no userland a partir
/// de nanosegundos. Usado p/ o `rem` do nanosleep/clock_nanosleep
/// quando a espera e interrompida por um sinal.
fn write_timespec_ns(ptr: usize, ns: u64) {
    if ptr == 0 || !syscall::user_range_ok(ptr, 16) {
        return;
    }
    unsafe {
        *(ptr as *mut i64) = (ns / 1_000_000_000) as i64;
        *((ptr + 8) as *mut i64) = (ns % 1_000_000_000) as i64;
    }
}

/// Espera (cedendo a CPU ao escalonador) ate o relogio chegar ao
/// deadline (ns desde o boot). Os IRQs do PIT continuam chegando
/// durante a syscall (IF=1 no caminho `syscall`), entao os ticks
/// avancam mesmo quando so este processo esta rodando.
/// Interrompivel por sinal (POSIX): a cada iteracao consulta
/// check_blocked() — PendAct::Die mata o processo (nao retorna);
/// PendAct::Deliver (sinal com handler) devolve true p/ o
/// chamador retornar -EINTR (o handler roda no retorno p/ Ring 3
/// via deliver_pending_linux). Sem isso um `sleep 60` ignorava o
/// SIGINT do VINTR/Ctrl-C ate o deadline expirar (o vintrtest do
/// item 32 falhava: o filho nao morria em 5 s apesar do 0x03 ter
/// gerado o sinal — o nanosleep nunca consultava sig_pending).
/// Devolve true se foi interrompido por um sinal, false se o
/// deadline expirou.
fn sleep_until_ns(deadline: u64) -> bool {
    loop {
        if crate::drivers::pit::now_ns() >= deadline {
            return false;
        }
        unsafe {
            if crate::syscall::check_blocked() {
                return true;
            }
            crate::process::scheduler();
        }
    }
}
fn w_bytes(buf: usize, off: usize, data: &[u8]) {
    unsafe {
        core::ptr::copy_nonoverlapping(data.as_ptr(), (buf + off) as *mut u8, data.len());
    }
}

// --- VFS minimo sobre o initramfs ---

#[derive(Clone, Copy, PartialEq)]
enum VfsNode {
    File(usize),
    Dir(u8), // 0=/, 1=/bin, 2=/dev, 3=/proc, 4=/etc, 5=/usr, 6=/usr/share, 7=/usr/share/X11, 8=/usr/share/X11/xkb, 9..14=xkb/{compat,geometry,keycodes,rules,symbols,types}, 15=/usr/share/fonts, 16=/usr/share/fonts/X11, 17=.../misc, 18=/tmp, 19=/dev/dri
    DevNull,
    DevUrandom,
    DevRandom,
    DevFb0,
    /// /dev/tty0: terminal virtual. O Xfbdev abre p/ VT switching;
    /// ioctls VT_* sao no-op de sucesso (so ha um VT, o nosso).
    DevTty0,
    /// /dev/input/event0: teclado evdev (struct input_event).
    /// Adicionado 2026-12-04 p/ o emulador Game Boy (§8): a camada
    /// Linux nao tinha esse no — so a syscall nativa (syscall.rs)
    /// abria event0. Leitura nao-bloqueante via syscall::do_read.
    DevInputEvent0,
    /// /dev/input/event1: mouse evdev (struct input_event) — o
    /// KDrive (evdev.c) abre p/ o ponteiro. Antes nem existia:
    /// o mouse tentava o event1 e caia no fallback /dev/input/mice,
    /// que nao move o cursor. Leitura via syscall::do_read.
    DevInputEvent1,
    /// /dev/ptmx: master do pty (open cria um par pty novo).
    DevPtmx,
    /// /dev/dri/card0: DRM do virtio-gpu virgl (Fase 7).
    DevDri,
    /// /dev/dri/renderD128: no de render do mesmo DRM (Fase 7). O
    /// EGL surfaceless do Mesa exige um render node p/ o caminho HW
    /// (o card0 so e usado p/ swrast); sem ele o probe nao acha device.
    DevDriRender,
    /// /dev/vda: disco virtio-blk (Fase 3 item 11). Leitura/escrita
    /// via syscall::do_read/do_write (FD_BLK).
    DevBlk,
    /// /dev/dsp: som AC97 (Fase 4 item 16). So escrita (playback)
    /// via syscall::do_write (FD_SND).
    DevSnd,
    /// /dev/usbhid: teclado USB HID via xHCI (Fase 5 item 17). So
    /// leitura (reports de 8 B) via syscall::do_read (FD_USB).
    DevUsb,
    /// /dev/usbblk: pendrive USB (BOT+SCSI via xHCI, Fase 5 item 17).
    /// Leitura/escrita via syscall::do_read/do_write (FD_USBBLK).
    DevUsbBlk,
    /// /dev/kernel: a propria imagem do kernel como ELF sintetizado
    /// (instalador §2.2). So leitura, so root (0600), via
    /// syscall::do_read (FD_KERNEL).
    DevKernel,
    /// /dev/usbblk1..4: particao do pendrive (instalador §2.8).
    /// Existe conforme o cache de particoes (devtmpfs); o I/O cru
    /// ja vem com o offset da particao (FD_USBBLK, sock = numero).
    DevUsbPart(u8),
    /// /dev/vda1..4: particao do virtio-blk (simetria, §2.8).
    DevBlkPart(u8),
    /// Arquivo/diretorio do ext2 montado em /home (Fase 3 item 12):
    /// numero do inode.
    Ext2(u32),
    /// Arquivo do /sys minimo (Fase 7, libdrm): indice em SYS_FILES.
    SysFile(u8),
    /// /dev/pts/N: slave do pty N (criado pelo open de /dev/ptmx).
    DevPts(u8),
    ProcSelfExe,
    /// Arquivo gerado da raiz do /proc (Fase 6 item 29): kind =
    /// procfs::PF_* (meminfo, cpuinfo, ...). Conteudo gerado a cada
    /// read; st_size 0 (como no Linux).
    ProcFile(u8),
    /// No de /proc/<pid>/ (Fase 6 item 29): (pid, kind = procfs::PP_*;
    /// 0 = o diretorio, 6 = exe, 7 = cwd, 8 = o diretorio fd/).
    ProcPid(u16, u8),
    /// Link /proc/<pid>/fd/N (Fase 6 item 29): (pid, fd). O readlink
    /// devolve o alvo (procfs::fd_target); o open da ELOOP (o alvo
    /// nao e reaberto — ver open_node).
    ProcPidFd(u16, u8),
    /// /proc/self sem follow (lstat/readlink): link p/
    /// /proc/<pid do chamador>. Com follow resolve p/ ProcPid.
    ProcSelf,
    /// Diretorio dinamico do /sys (Fase 6 item 29, sysfs.rs):
    /// (kind = sysfs::SD_*, a = devfn/minor/porta).
    SysDynDir(u8, u16),
    /// Arquivo gerado do /sys dinamico (Fase 6 item 29): id =
    /// sysfs::sys_file_id (area/filekind/a). st_size 4096
    /// (convencao do sysfs).
    SysDynFile(u16),
    Link(usize), // indice em LINKS (lstat: nao segue)
    NotFound,
}

/// /sys minimo para o libdrm (Fase 7).
///
/// A enumeracao de devices do libdrm (drmGetDevices2 / drmGetDevice2)
/// le, para o card0 (rdev 226:0):
///   /sys/dev/char/226:0/device/{uevent,vendor,device,
///     subsystem_vendor,subsystem_device,revision,subsystem}
/// e faz stat de /sys/dev/char/226:0/device/drm. Sem isso o
/// drmGetDevices2 volta 0 devices e o EGL surfaceless do Mesa nao
/// encontra a GPU (eglInitialize falha). O `subsystem` e um symlink
/// (ver initramfs::LINKS) apontando para um caminho terminado em
/// "/pci"; os demais sao arquivos regulares somente-leitura.
///
/// O uevent carrega o slot PCI real do virtio-gpu (preenchido no boot
/// por sysfs_set_gpu_slot(), chamado de virtio_gpu::init); o valor
/// inicial e um default plausivel caso a GPU nao seja encontrada.
static mut SYS_UEVENT_BUF: [u8; 40] = *b"PCI_SLOT_NAME=0000:00:04.0\n             ";
static mut SYS_UEVENT_LEN: usize = 27; // len de "PCI_SLOT_NAME=0000:00:04.0\n"

/// Conteudos fixos do /sys (indices 1..=5). O indice 0 e o uevent.
const SYS_FIXED: [&[u8]; 5] = [
    b"0x1af4\n", // vendor (Red Hat / virtio)
    b"0x1050\n", // device (virtio-gpu)
    b"0x1af4\n", // subsystem_vendor
    b"0x1100\n", // subsystem_device
    b"0x01\n",   // revision
];

/// Caminhos absolutos dos arquivos do /sys (mesma ordem de SYS_FILES).
const SYS_PATHS: [&str; 6] = [
    "/sys/dev/char/226:0/device/uevent",
    "/sys/dev/char/226:0/device/vendor",
    "/sys/dev/char/226:0/device/device",
    "/sys/dev/char/226:0/device/subsystem_vendor",
    "/sys/dev/char/226:0/device/subsystem_device",
    "/sys/dev/char/226:0/device/revision",
];

/// Conteudo de um arquivo do /sys pelo indice (0=uevent, 1..=5 fixos).
pub(crate) fn sys_content(idx: u8) -> &'static [u8] {
    match idx {
        0 => unsafe { &SYS_UEVENT_BUF[..SYS_UEVENT_LEN] },
        1..=5 => SYS_FIXED[(idx - 1) as usize],
        _ => b"",
    }
}

/// Preenche o uevent com o slot PCI real do virtio-gpu
/// ("PCI_SLOT_NAME=0000:BB:DD.F\n"). Chamado uma vez no boot, antes
/// do userland subir; depois disso o buffer nunca mais muda.
pub(crate) fn sysfs_set_gpu_slot(bus: u8, dev: u8, func: u8) {
    let mut buf = [0u8; 40];
    let pre = b"PCI_SLOT_NAME=0000:";
    buf[..pre.len()].copy_from_slice(pre);
    let mut n = pre.len();
    let hex = b"0123456789abcdef";
    buf[n] = hex[(bus >> 4) as usize];
    buf[n + 1] = hex[(bus & 15) as usize];
    n += 2;
    buf[n] = b':';
    n += 1;
    buf[n] = hex[(dev >> 4) as usize];
    buf[n + 1] = hex[(dev & 15) as usize];
    n += 2;
    buf[n] = b'.';
    n += 1;
    buf[n] = hex[(func & 15) as usize];
    n += 1;
    buf[n] = b'\n';
    n += 1;
    unsafe {
        SYS_UEVENT_BUF[..n].copy_from_slice(&buf[..n]);
        SYS_UEVENT_LEN = n;
    }
}

fn dir_path(idx: u8) -> &'static str {
    match idx {
        0 => "/",
        1 => "/bin",
        2 => "/dev",
        3 => "/proc",
        4 => "/etc",
        5 => "/usr",
        6 => "/usr/share",
        7 => "/usr/share/X11",
        8 => "/usr/share/X11/xkb",
        9 => "/usr/share/X11/xkb/compat",
        10 => "/usr/share/X11/xkb/geometry",
        11 => "/usr/share/X11/xkb/keycodes",
        12 => "/usr/share/X11/xkb/rules",
        13 => "/usr/share/X11/xkb/symbols",
        14 => "/usr/share/X11/xkb/types",
        15 => "/usr/share/fonts",
        16 => "/usr/share/fonts/X11",
        17 => "/usr/share/fonts/X11/misc",
        18 => "/tmp",
        19 => "/dev/dri",
        // /sys minimo (Fase 7, libdrm).
        20 => "/sys",
        21 => "/sys/dev",
        22 => "/sys/dev/char",
        23 => "/sys/dev/char/226:0",
        24 => "/sys/dev/char/226:0/device",
        25 => "/sys/dev/char/226:0/device/drm",
        // /sys do render node (mesmo GPU, minor 128).
        26 => "/sys/dev/char/226:128",
        27 => "/sys/dev/char/226:128/device",
        28 => "/sys/dev/char/226:128/device/drm",
        // /sys dinamico (Fase 6 item 29, sysfs.rs): os filhos destes
        // diretorios sao dinamicos (slots PCI, vda/sdb) e listados
        // por sysfs.rs — aqui so o caminho estatico do diretorio.
        29 => "/sys/devices",
        30 => "/sys/devices/pci0000:00",
        31 => "/sys/dev/block",
        32 => "/sys/block",
        33 => "/sys/class",
        34 => "/sys/class/block",
        35 => "/sys/class/net",
        // Man pages (Fase 7 item 32): /usr/share/man/man1/*.1 em
        // texto pre-formatado (o `man` proprio as le).
        36 => "/usr/share/man",
        37 => "/usr/share/man/man1",
        _ => "/etc",
    }
}

/// Caminho de um diretorio estatico, visivel p/ o procfs (alvo de
/// fd /proc/<pid>/fd/N quando o fd e um diretorio do VFS).
pub(crate) fn dir_path_pub(d: u8) -> &'static str {
    dir_path(d)
}

/// Caminho absoluto de um diretorio aberto (FD_DIR `sock`), visivel
/// p/ o procfs (alvo de fd /proc/<pid>/fd/N). Ver dir_key_path.
pub(crate) fn dir_key_path_pub(sock: u16, out: &mut [u8; 256]) -> usize {
    dir_key_path(sock, out)
}

/// Caminho absoluto de um diretorio aberto (FD_DIR `sock`):
/// estatico (< 256), /proc/<pid> (1000+), /proc/<pid>/fd (2000+)
/// ou /sys dinamico (3000+, sysfs::dir_sock). Escreve em `out` e
/// devolve o tamanho (0 = sock desconhecido). Usado pelo openat/
/// execveat relativo a um dirfd (antes era dir_path(sock as u8),
/// que truncava os socks >= 256).
pub(crate) fn dir_key_path(sock: u16, out: &mut [u8; 256]) -> usize {
    if sock < 256 {
        let p = dir_path(sock as u8);
        let b = p.as_bytes();
        out[..b.len()].copy_from_slice(b);
        return b.len();
    }
    if (1000..2000).contains(&sock) {
        let pid = sock - 1000;
        let mut n = 0usize;
        out[..6].copy_from_slice(b"/proc/");
        n += 6;
        n += itoa_into(pid as usize, &mut out[n..]);
        return n;
    }
    if (2000..3000).contains(&sock) {
        let pid = sock - 2000;
        let mut n = 0usize;
        out[..6].copy_from_slice(b"/proc/");
        n += 6;
        n += itoa_into(pid as usize, &mut out[n..]);
        out[n..n + 3].copy_from_slice(b"/fd");
        n += 3;
        return n;
    }
    if let Some((kind, a)) = crate::sysfs::dir_sock_decode(sock) {
        return crate::sysfs::dir_path(kind, a, out);
    }
    0
}

/// Decimal sem alocacao em `out`; devolve o tamanho.
fn itoa_into(mut v: usize, out: &mut [u8]) -> usize {
    let mut rev = [0u8; 6];
    let mut n = 0usize;
    if v == 0 {
        if !out.is_empty() {
            out[0] = b'0';
            return 1;
        }
        return 0;
    }
    while v > 0 && n < 6 {
        rev[n] = b'0' + (v % 10) as u8;
        v /= 10;
        n += 1;
    }
    for i in 0..n {
        if i >= out.len() {
            break;
        }
        out[i] = rev[n - 1 - i];
    }
    n
}

/// Normaliza um caminho absoluto em `out` (resolve "." e "..").
/// Retorna o tamanho, ou 0 se nao couber (max 255).
fn normalize_path(abs: &[u8], out: &mut [u8; 256]) -> usize {
    let mut comps: [&[u8]; 32] = [&[]; 32];
    let mut n = 0;
    for part in abs.split(|&b| b == b'/') {
        if part.is_empty() || part == b"." {
            continue;
        }
        if part == b".." {
            if n > 0 {
                n -= 1;
            }
            continue;
        }
        if n >= 32 {
            return 0;
        }
        comps[n] = part;
        n += 1;
    }
    let mut len = 0;
    out[len] = b'/';
    len += 1;
    for i in 0..n {
        if i > 0 {
            out[len] = b'/';
            len += 1;
        }
        if len + comps[i].len() > 255 {
            return 0;
        }
        out[len..len + comps[i].len()].copy_from_slice(comps[i]);
        len += comps[i].len();
    }
    len
}

/// Resolve um caminho (absoluto ou relativo ao cwd) para um no do VFS.
/// Segue symlinks (max 8 saltos), salvo se `follow` for false — nesse
/// caso o componente final, se for link, volta como Link(idx).
fn resolve_path(path: &str, follow: bool) -> VfsNode {
    let mut abs = [0u8; 256];
    let abs_len;
    if path.as_bytes().first() == Some(&b'/') {
        let b = path.as_bytes();
        let n = core::cmp::min(b.len(), 255);
        abs[..n].copy_from_slice(&b[..n]);
        abs_len = n;
    } else {
        // Relativo: cwd + '/' + path.
        unsafe {
            let pcb = process::current_pcb_pub();
            if pcb.is_null() {
                return VfsNode::NotFound;
            }
            let cwd = core::slice::from_raw_parts((*pcb).cwd.as_ptr(), (*pcb).cwd_len);
            let mut n = 0;
            abs[..cwd.len()].copy_from_slice(cwd);
            n += cwd.len();
            if n == 0 || abs[n - 1] != b'/' {
                abs[n] = b'/';
                n += 1;
            }
            let b = path.as_bytes();
            let take = core::cmp::min(b.len(), 255 - n);
            abs[n..n + take].copy_from_slice(&b[..take]);
            abs_len = n + take;
        }
    }
    let mut norm = [0u8; 256];
    let nlen = normalize_path(&abs[..abs_len], &mut norm);
    if nlen == 0 && abs_len > 1 {
        return VfsNode::NotFound;
    }
    let mut cur = [0u8; 256];
    cur[..nlen].copy_from_slice(&norm[..nlen]);
    let mut cur_len = nlen;
    // Segue links (o alvo pode ser absoluto).
    for _ in 0..8 {
        let cur_str = match core::str::from_utf8(&cur[..cur_len]) {
            Ok(s) => s,
            Err(_) => return VfsNode::NotFound,
        };
        let mut is_link = None;
        for (i, (link, target)) in initramfs::LINKS.iter().enumerate() {
            if *link == cur_str {
                is_link = Some((i, *target));
                break;
            }
        }
        match is_link {
            Some((i, target)) => {
                if !follow {
                    return VfsNode::Link(i);
                }
                let t = target.as_bytes();
                let n = core::cmp::min(t.len(), 255);
                cur[..n].copy_from_slice(&t[..n]);
                cur_len = n;
                // O alvo ja e absoluto; normaliza de novo (sem "..").
                let mut norm2 = [0u8; 256];
                let nl = normalize_path(&cur[..cur_len], &mut norm2);
                cur[..nl].copy_from_slice(&norm2[..nl]);
                cur_len = nl;
            }
            None => break,
        }
    }
    let s = match core::str::from_utf8(&cur[..cur_len]) {
        Ok(s) => s,
        Err(_) => return VfsNode::NotFound,
    };
    // /home: ponto de montagem do ext2 (Fase 3 item 12). Montado,
    // resolve dentro do FS; desmontado, o caminho nao existe.
    if s == "/home" || s.starts_with("/home/") {
        if !crate::ext2::mounted() {
            return VfsNode::NotFound;
        }
        // Item 32: sem follow, o lstat/readlink ve o proprio link.
        let r = if follow {
            crate::ext2::lookup_path(s)
        } else {
            crate::ext2::lookup_path_nofollow(s)
        };
        return match r {
            Ok(ino) => VfsNode::Ext2(ino),
            Err(_) => VfsNode::NotFound,
        };
    }
    // /proc dinamico (Fase 6 item 29): arquivos de sistema, `self`
    // e /proc/<pid>/... — tudo passa por resolve_proc (o match
    // estatico abaixo so conhece /proc como diretorio).
    if s.starts_with("/proc/") {
        return resolve_proc(s, follow).unwrap_or(VfsNode::NotFound);
    }
    // /sys dinamico (Fase 6 item 29): devices/block/class — o match
    // estatico abaixo so conhece /sys/dev/char (libdrm, intacto).
    if s == "/sys/devices"
        || s.starts_with("/sys/devices/")
        || s == "/sys/dev/block"
        || s.starts_with("/sys/dev/block/")
        || s == "/sys/block"
        || s.starts_with("/sys/block/")
        || s == "/sys/class"
        || s.starts_with("/sys/class/")
    {
        return match crate::sysfs::resolve(s) {
            Some(crate::sysfs::SysNode::Dir(d)) => VfsNode::Dir(d),
            Some(crate::sysfs::SysNode::DynDir(k, a)) => VfsNode::SysDynDir(k, a),
            Some(crate::sysfs::SysNode::DynFile(id)) => VfsNode::SysDynFile(id),
            None => VfsNode::NotFound,
        };
    }
    match s {
        "/" => VfsNode::Dir(0),
        "/bin" => VfsNode::Dir(1),
        "/dev" => VfsNode::Dir(2),
        "/proc" => VfsNode::Dir(3),
        "/etc" => VfsNode::Dir(4),
        // Diretorios do X11/XKB e de fontes (2026-12-04): o xkbcomp
        // faz chdir("/usr/share/X11/xkb") e o X le as fontes PCF em
        // /usr/share/fonts/X11/misc. Sem estes Dirs, o chdir dava
        // -ENOENT e o xkbcomp ignorava o -R ("Failed to compile
        // keymap"). Os arquivos em si ja estao no initramfs; so
        // faltava o diretorio ser reconhecivel.
        "/usr" => VfsNode::Dir(5),
        "/usr/share" => VfsNode::Dir(6),
        "/usr/share/X11" => VfsNode::Dir(7),
        "/usr/share/X11/xkb" => VfsNode::Dir(8),
        "/usr/share/X11/xkb/compat" => VfsNode::Dir(9),
        "/usr/share/X11/xkb/geometry" => VfsNode::Dir(10),
        "/usr/share/X11/xkb/keycodes" => VfsNode::Dir(11),
        "/usr/share/X11/xkb/rules" => VfsNode::Dir(12),
        "/usr/share/X11/xkb/symbols" => VfsNode::Dir(13),
        "/usr/share/X11/xkb/types" => VfsNode::Dir(14),
        "/usr/share/fonts" => VfsNode::Dir(15),
        "/usr/share/fonts/X11" => VfsNode::Dir(16),
        "/usr/share/fonts/X11/misc" => VfsNode::Dir(17),
        "/usr/share/man" => VfsNode::Dir(36),
        "/usr/share/man/man1" => VfsNode::Dir(37),
        "/tmp" => VfsNode::Dir(18),
        "/dev/dri" => VfsNode::Dir(19),
        // /sys minimo (Fase 7, libdrm).
        "/sys" => VfsNode::Dir(20),
        "/sys/dev" => VfsNode::Dir(21),
        "/sys/dev/char" => VfsNode::Dir(22),
        "/sys/dev/char/226:0" => VfsNode::Dir(23),
        "/sys/dev/char/226:0/device" => VfsNode::Dir(24),
        "/sys/dev/char/226:0/device/drm" => VfsNode::Dir(25),
        "/sys/dev/char/226:0/device/uevent" => VfsNode::SysFile(0),
        "/sys/dev/char/226:0/device/vendor" => VfsNode::SysFile(1),
        "/sys/dev/char/226:0/device/device" => VfsNode::SysFile(2),
        "/sys/dev/char/226:0/device/subsystem_vendor" => VfsNode::SysFile(3),
        "/sys/dev/char/226:0/device/subsystem_device" => VfsNode::SysFile(4),
        "/sys/dev/char/226:0/device/revision" => VfsNode::SysFile(5),
        // Render node (mesmo GPU; os arquivos do /sys tem o mesmo
        // conteudo — o slot PCI e o mesmo).
        "/sys/dev/char/226:128" => VfsNode::Dir(26),
        "/sys/dev/char/226:128/device" => VfsNode::Dir(27),
        "/sys/dev/char/226:128/device/drm" => VfsNode::Dir(28),
        "/sys/dev/char/226:128/device/uevent" => VfsNode::SysFile(0),
        "/sys/dev/char/226:128/device/vendor" => VfsNode::SysFile(1),
        "/sys/dev/char/226:128/device/device" => VfsNode::SysFile(2),
        "/sys/dev/char/226:128/device/subsystem_vendor" => VfsNode::SysFile(3),
        "/sys/dev/char/226:128/device/subsystem_device" => VfsNode::SysFile(4),
        "/sys/dev/char/226:128/device/revision" => VfsNode::SysFile(5),
        "/dev/null" => VfsNode::DevNull,
        "/dev/urandom" => VfsNode::DevUrandom,
        "/dev/random" => VfsNode::DevRandom,
        "/dev/fb0" => VfsNode::DevFb0,
        "/dev/vda" => VfsNode::DevBlk,
        "/dev/dsp" => VfsNode::DevSnd,
        // devtmpfs (Fase 6 item 29): /dev/usbhid e /dev/usbblk so
        // existem com o dispositivo conectado (teclado USB HID /
        // pendrive). Sem ele, ENOENT — o no some junto com o
        // hardware, como no devtmpfs do Linux.
        "/dev/usbhid" => {
            if crate::drivers::xhci::has_hid_keyboard() {
                VfsNode::DevUsb
            } else {
                VfsNode::NotFound
            }
        }
        "/dev/usbblk" => {
            if crate::drivers::xhci::usbblk_ready() {
                VfsNode::DevUsbBlk
            } else {
                VfsNode::NotFound
            }
        }
        // /dev/kernel (instalador §2.2): sempre existe (o kernel
        // em execucao) — sem depender de hardware.
        "/dev/kernel" => VfsNode::DevKernel,
        "/dev/dri/card0" => VfsNode::DevDri,
        "/dev/dri/renderD128" => VfsNode::DevDriRender,
        "/dev/input/event0" => VfsNode::DevInputEvent0,
        "/dev/input/event1" => VfsNode::DevInputEvent1,
        _ => {
            // /dev/ttyN (N = 0..63): todos mapeiam para o unico VT.
            if let Some(rest) = s.strip_prefix("/dev/tty") {
                if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                    return VfsNode::DevTty0;
                }
            }
            // /dev/ptmx (master) e /dev/pts/N (slave) — pty p/ o st.
            if s == "/dev/ptmx" {
                return VfsNode::DevPtmx;
            }
            if let Some(rest) = s.strip_prefix("/dev/pts/") {
                if !rest.is_empty()
                    && rest.bytes().all(|b| b.is_ascii_digit())
                    && rest.len() <= 2
                {
                    if let Ok(n) = rest.parse::<u8>() {
                        return VfsNode::DevPts(n);
                    }
                }
            }
            // Nos de particao (instalador §2.8): /dev/usbblk1..4 e
            // /dev/vda1..4 — existem conforme o cache de particoes
            // (devtmpfs: depois do partprobe os nos novos aparecem
            // sem reboot; particao que nao existe = ENOENT).
            if let Some(rest) = s.strip_prefix("/dev/usbblk") {
                if let Ok(n) = rest.parse::<u8>() {
                    if (1..=4).contains(&n)
                        && crate::mbr::partition(crate::mbr::Disk::Usb, n).is_some()
                    {
                        return VfsNode::DevUsbPart(n);
                    }
                    return VfsNode::NotFound;
                }
            }
            if let Some(rest) = s.strip_prefix("/dev/vda") {
                if let Ok(n) = rest.parse::<u8>() {
                    if (1..=4).contains(&n)
                        && crate::mbr::partition(crate::mbr::Disk::Vda, n).is_some()
                    {
                        return VfsNode::DevBlkPart(n);
                    }
                    return VfsNode::NotFound;
                }
            }
            for (i, f) in initramfs::FILES.iter().enumerate() {
                if f.path == s {
                    return VfsNode::File(i);
                }
            }
            VfsNode::NotFound
        }
    }
}

/// Caminho absoluto canonico de um no (para execveat / readlink).
fn node_abs_path(node: VfsNode, out: &mut [u8; 256]) -> usize {
    let s: &str = match node {
        VfsNode::File(i) => initramfs::FILES[i].path,
        VfsNode::Dir(d) => dir_path(d),
        VfsNode::DevNull => "/dev/null",
        VfsNode::DevUrandom => "/dev/urandom",
        VfsNode::DevRandom => "/dev/random",
        VfsNode::DevFb0 => "/dev/fb0",
        VfsNode::DevBlk => "/dev/vda",
        VfsNode::DevSnd => "/dev/dsp",
        VfsNode::DevUsb => "/dev/usbhid",
        VfsNode::DevUsbBlk => "/dev/usbblk",
        VfsNode::DevKernel => "/dev/kernel",
        VfsNode::DevUsbPart(n) => {
            out[..11].copy_from_slice(b"/dev/usbblk");
            out[11] = b'0' + n;
            return 12;
        }
        VfsNode::DevBlkPart(n) => {
            out[..8].copy_from_slice(b"/dev/vda");
            out[8] = b'0' + n;
            return 9;
        }
        VfsNode::Ext2(_) => {
            // O ext2 nao tem caminho reverso (o inode nao guarda o
            // nome; o full_path so funciona p/ diretorio — o
            // dir_lookup_l de ".." num arquivo da ENOTDIR): o
            // execve usa o proprio caminho dado pelo usuario (ver
            // do_execve_linux / do_execveat_linux).
            return 0;
        }
        VfsNode::DevDri => "/dev/dri/card0",
        VfsNode::DevDriRender => "/dev/dri/renderD128",
        VfsNode::SysFile(i) => SYS_PATHS[i as usize],
        VfsNode::DevTty0 => "/dev/tty0",
        VfsNode::DevInputEvent0 => "/dev/input/event0",
        VfsNode::DevInputEvent1 => "/dev/input/event1",
        VfsNode::DevPtmx => "/dev/ptmx",
        VfsNode::DevPts(_) => "/dev/pts/0",
        VfsNode::ProcSelfExe => {
            // O executavel do processo atual (PCB.name).
            unsafe {
                let pcb = process::current_pcb_pub();
                if pcb.is_null() {
                    return 0;
                }
                let name = &(*pcb).name;
                let mut n = 0;
                while n < 64 && name[n] != 0 {
                    n += 1;
                }
                let b = &name[..n];
                let m = core::cmp::min(b.len(), 255);
                out[..m].copy_from_slice(&b[..m]);
                return m;
            }
        }
        VfsNode::ProcFile(k) => {
            let name = procfs::PROC_ROOT_NAMES[k as usize];
            out[..6].copy_from_slice(b"/proc/");
            out[6..6 + name.len()].copy_from_slice(name.as_bytes());
            return 6 + name.len();
        }
        VfsNode::ProcPid(pid, kind) => {
            let mut n = 0usize;
            out[..6].copy_from_slice(b"/proc/");
            n += 6;
            n += itoa_into(pid as usize, &mut out[n..]);
            return match kind {
                procfs::PP_DIR => n,
                procfs::PP_FD => {
                    out[n..n + 3].copy_from_slice(b"/fd");
                    n + 3
                }
                _ => {
                    let name = procfs::PP_FILE_NAMES[kind as usize];
                    out[n] = b'/';
                    n += 1;
                    out[n..n + name.len()].copy_from_slice(name.as_bytes());
                    n + name.len()
                }
            };
        }
        VfsNode::ProcPidFd(pid, fd) => {
            let mut n = 0usize;
            out[..6].copy_from_slice(b"/proc/");
            n += 6;
            n += itoa_into(pid as usize, &mut out[n..]);
            out[n..n + 4].copy_from_slice(b"/fd/");
            n += 4;
            n += itoa_into(fd as usize, &mut out[n..]);
            return n;
        }
        VfsNode::ProcSelf => {
            out[..10].copy_from_slice(b"/proc/self");
            return 10;
        }
        VfsNode::SysDynDir(..) | VfsNode::SysDynFile(..) => return 0,
        VfsNode::Link(i) => initramfs::LINKS[i].1,
        VfsNode::NotFound => return 0,
    };
    let b = s.as_bytes();
    let n = core::cmp::min(b.len(), 255);
    out[..n].copy_from_slice(&b[..n]);
    n
}

/// Lista de entradas de um diretorio: (nome, tipo, ino).
fn dir_entries(
    dir: u8,
    names: &mut [&'static str; 128],
    types: &mut [u8; 128],
    inos: &mut [u64; 128],
) -> usize {
    let mut n = 0;
    match dir {
        0 => {
            let e: [(&str, u8, u64); 6] = [
                ("bin", DT_DIR, 101),
                ("dev", DT_DIR, 102),
                ("proc", DT_DIR, 103),
                ("etc", DT_DIR, 104),
                ("sys", DT_DIR, 105),
                ("hello.txt", DT_REG, 2),
            ];
            for (name, ty, ino) in e {
                names[n] = name;
                types[n] = ty;
                inos[n] = ino;
                n += 1;
            }
            // /home: aparece no `ls /` quando o ext2 esta montado
            // (Fase 3 item 12; o d_ino 1000 e arbitrario — o musl so
            // usa p/ readdir).
            if crate::ext2::mounted() {
                names[n] = "home";
                types[n] = DT_DIR;
                inos[n] = 1000;
                n += 1;
            }
        }
        1 => {
            let mut files: [&'static str; 32] = [""; 32];
            let nf = initramfs::list_dir("/bin", &mut files);
            for i in 0..nf {
                if n >= names.len() {
                    break; // /bin cresceu alem da tabela: trunca, nao panica
                }
                names[n] = files[i];
                types[n] = DT_REG;
                // ino = indice do arquivo + 1.
                for (j, f) in initramfs::FILES.iter().enumerate() {
                    if f.path.strip_prefix("/bin/") == Some(files[i]) {
                        inos[n] = (j + 1) as u64;
                        break;
                    }
                }
                n += 1;
            }
            let mut links: [&'static str; 128] = [""; 128];
            let nl = initramfs::list_links("/bin", &mut links);
            for i in 0..nl {
                if n >= names.len() {
                    break; // idem: trunca em vez de panicar
                }
                names[n] = links[i];
                types[n] = DT_LNK;
                inos[n] = 200 + i as u64;
                n += 1;
            }
        }
        2 => {
            names[n] = "null";
            types[n] = DT_CHR;
            inos[n] = 300;
            n += 1;
            names[n] = "fb0";
            types[n] = DT_CHR;
            inos[n] = 301;
            n += 1;
            names[n] = "vda";
            types[n] = DT_BLK;
            inos[n] = 302;
            n += 1;
            names[n] = "dsp";
            types[n] = DT_CHR;
            inos[n] = 303;
            n += 1;
            names[n] = "urandom";
            types[n] = DT_CHR;
            inos[n] = 309;
            n += 1;
            names[n] = "random";
            types[n] = DT_CHR;
            inos[n] = 310;
            n += 1;
            // devtmpfs (Fase 6 item 29): usbhid/usbblk so aparecem
            // com o dispositivo conectado (mesma regra do resolve).
            if crate::drivers::xhci::has_hid_keyboard() {
                names[n] = "usbhid";
                types[n] = DT_CHR;
                inos[n] = 307;
                n += 1;
            }
            if crate::drivers::xhci::usbblk_ready() {
                names[n] = "usbblk";
                types[n] = DT_BLK;
                inos[n] = 308;
                n += 1;
            }
            // /dev/kernel (instalador §2.2): sempre listado (o
            // kernel em execucao) — char device 0600 root.
            names[n] = "kernel";
            types[n] = DT_CHR;
            inos[n] = 311;
            n += 1;
            // Nos de particao (instalador §2.8): aparecem/somem
            // conforme o cache (devtmpfs) — depois do partprobe os
            // nos novos estao aqui sem reboot.
            if crate::drivers::xhci::usbblk_ready() {
                for (i, p) in crate::mbr::partitions(crate::mbr::Disk::Usb)
                    .iter()
                    .enumerate()
                {
                    if p.is_some() {
                        names[n] = ["usbblk1", "usbblk2", "usbblk3", "usbblk4"][i];
                        types[n] = DT_BLK;
                        inos[n] = 321 + i as u64;
                        n += 1;
                    }
                }
            }
            if crate::block::ready() {
                for (i, p) in crate::mbr::partitions(crate::mbr::Disk::Vda)
                    .iter()
                    .enumerate()
                {
                    if p.is_some() {
                        names[n] = ["vda1", "vda2", "vda3", "vda4"][i];
                        types[n] = DT_BLK;
                        inos[n] = 331 + i as u64;
                        n += 1;
                    }
                }
            }
            names[n] = "dri";
            types[n] = DT_DIR;
            inos[n] = 305;
            n += 1;
        }
        19 => {
            // /dev/dri: card0 (primario) + renderD128 (no de render;
            // o EGL surfaceless exige o render node p/ o caminho HW).
            names[n] = "card0";
            types[n] = DT_CHR;
            inos[n] = 305;
            n += 1;
            names[n] = "renderD128";
            types[n] = DT_CHR;
            inos[n] = 306;
            n += 1;
        }
        // /sys minimo (Fase 7, libdrm): o libdrm varre /dev/dri e
        // le os arquivos do device PCI do card0.
        // /sys dinamico (Fase 6 item 29): devices/block/class sao os
        // diretorios novos do sysfs.rs.
        20 => {
            let e: [(&str, u8, u64); 4] = [
                ("dev", DT_DIR, 120),
                ("devices", DT_DIR, 129),
                ("block", DT_DIR, 132),
                ("class", DT_DIR, 133),
            ];
            for (name, ty, ino) in e {
                names[n] = name;
                types[n] = ty;
                inos[n] = ino;
                n += 1;
            }
        }
        21 => {
            names[n] = "char";
            types[n] = DT_DIR;
            inos[n] = 121;
            n += 1;
            names[n] = "block";
            types[n] = DT_DIR;
            inos[n] = 131;
            n += 1;
        }
        22 => {
            names[n] = "226:0";
            types[n] = DT_DIR;
            inos[n] = 122;
            n += 1;
            names[n] = "226:128";
            types[n] = DT_DIR;
            inos[n] = 126;
            n += 1;
        }
        23 => {
            names[n] = "device";
            types[n] = DT_DIR;
            inos[n] = 123;
            n += 1;
        }
        24 => {
            let e: [(&str, u8, u64); 8] = [
                ("uevent", DT_REG, 600),
                ("vendor", DT_REG, 601),
                ("device", DT_REG, 602),
                ("subsystem_vendor", DT_REG, 603),
                ("subsystem_device", DT_REG, 604),
                ("revision", DT_REG, 605),
                ("subsystem", DT_LNK, 606),
                ("drm", DT_DIR, 125),
            ];
            for (name, ty, ino) in e {
                names[n] = name;
                types[n] = ty;
                inos[n] = ino;
                n += 1;
            }
        }
        25 => {
            names[n] = "card0";
            types[n] = DT_DIR;
            inos[n] = 305;
            n += 1;
        }
        // /sys do render node (mesmo GPU, minor 128).
        26 => {
            names[n] = "device";
            types[n] = DT_DIR;
            inos[n] = 127;
            n += 1;
        }
        27 => {
            let e: [(&str, u8, u64); 8] = [
                ("uevent", DT_REG, 600),
                ("vendor", DT_REG, 601),
                ("device", DT_REG, 602),
                ("subsystem_vendor", DT_REG, 603),
                ("subsystem_device", DT_REG, 604),
                ("revision", DT_REG, 605),
                ("subsystem", DT_LNK, 606),
                ("drm", DT_DIR, 128),
            ];
            for (name, ty, ino) in e {
                names[n] = name;
                types[n] = ty;
                inos[n] = ino;
                n += 1;
            }
        }
        28 => {
            names[n] = "card0";
            types[n] = DT_DIR;
            inos[n] = 305;
            n += 1;
        }
        // /sys dinamico (Fase 6 item 29): diretorios estaticos da
        // arvore nova — os filhos (slots PCI, vda/sdb, eth0) sao
        // dinamicos e listados no do_getdents64 (sysfs.rs).
        29 => {
            names[n] = "pci0000:00";
            types[n] = DT_DIR;
            inos[n] = 130;
            n += 1;
        }
        33 => {
            names[n] = "block";
            types[n] = DT_DIR;
            inos[n] = 134;
            n += 1;
            names[n] = "net";
            types[n] = DT_DIR;
            inos[n] = 135;
            n += 1;
        }
        35 => {
            names[n] = "eth0";
            types[n] = DT_DIR;
            inos[n] = 136;
            n += 1;
        }
        // /proc raiz (dir 3): nao vem por aqui — o do_getdents64
        // lista as entradas dinamicas (procfs::root_entry_at).
        // Diretorios do X11/XKB/fontes (idx 5..=17) e /tmp (18):
        // lista os filhos imediatos (arquivos e subdiretorios)
        // varrendo o initramfs. Sem isso, o getdents do xkbcomp e do
        // X nestes diretorios voltava vazio.
        // Item 32: /usr/share/man (36) lista "man1"; man1 (37) tem
        // ~140 paginas e e paginada no do_getdents64.
        5..=17 | 36 => {
            let prefix = dir_path(dir);
            let mut seen: [&'static str; 64] = [""; 64];
            let mut nseen = 0usize;
            for f in initramfs::FILES {
                let Some(rest) = f.path.strip_prefix(prefix) else {
                    continue;
                };
                let rest = rest.strip_prefix('/').unwrap_or(rest);
                if rest.is_empty() {
                    continue;
                }
                // Primeiro componente: o filho imediato.
                let (child, is_dir) = match rest.find('/') {
                    Some(i) => (&rest[..i], true),
                    None => (rest, false),
                };
                // Deduplica (varios arquivos no mesmo subdir).
                let mut dup = false;
                for i in 0..nseen {
                    if seen[i] == child {
                        dup = true;
                        break;
                    }
                }
                if dup || n >= names.len() || nseen >= seen.len() {
                    continue;
                }
                seen[nseen] = child;
                nseen += 1;
                names[n] = child;
                types[n] = if is_dir { DT_DIR } else { DT_REG };
                inos[n] = 500 + n as u64;
                n += 1;
            }
        }
        _ => {}
    }
    n
}

// --- struct stat (144 bytes, x86-64) ---

/// Modo de um arquivo do initramfs: executavel (0755) se for um ELF,
/// senao 0644. O teste e pelo MAGIC do arquivo, nao pelo nome — os
/// binarios em /bin (egl-test, drm-test, st, ...) nao tem sufixo .elf
/// e o teste antigo pelo nome devolvia 0644 p/ eles; o ash (que checa
/// a executabilidade via stat/statx antes do execve) dizia
/// "not found" sem nem chamar o execve (bug 2026-12-06, item 1b).
/// Excecao (Fase 8 item 30): o /bin/sudo e o /bin/su sao setuid root
/// (04755) — o bit e o que faz o execve subir o euid p/ 0; sem ele no
/// stat o `ls -l` mentiria e o proprio sudo nao saberia que e setuid.
/// Correcao do item 30 (2026-12-08): o /bin/su estava 0755 — um
/// processo nao-root nao conseguia `setuid()` p/ outro usuario
/// (EPERM) e o su executava o comando como o chamador, em silencio.
/// Scripts `#!` (Fase 8 item 23, fix do item 36): um script com
/// shebang tambem e 0755 — os hooks do XDM (Xsetup_0, Xstartup,
/// Xsession, Xreset) chegavam 0644 e o backstop do execve_load os
/// rejeitava com ENOENT, matando o greeter apos o login; sem o bit X
/// o proprio `#!` do kernel (elf::load via execve_load) nem seria
/// tentado.
fn initramfs_file_mode(path: &str, data: &[u8]) -> u32 {
    if path == "/bin/sudo" || path == "/bin/su" || path == "/bin/sectest-suid" {
        return 0o104755;
    }
    // /etc/shadow 0600 (Fase 8 item 23): os hashes de senha do
    // build vivem la — com 0644 qualquer usuario os lia (o
    // overlay /home/etc/shadow ja nasce 0600 pelo passwd).
    if path == "/etc/shadow" {
        return 0o100600;
    }
    if data.len() >= 4 && &data[..4] == b"\x7fELF" {
        0o100755
    } else if data.len() >= 2 && &data[..2] == b"#!" {
        0o100755
    } else {
        0o100644
    }
}

/// (mode, uid, gid) do arquivo a executar — p/ o bit setuid/setgid
/// do execve (Fase 8 item 30). Initramfs: tudo pertence a root
/// (0/0); o modo vem de `initramfs_file_mode` (o /bin/sudo e 04755).
/// Ext2: modo e dono do inode de verdade. Qualquer outro no (device,
/// /proc, link quebrado): modo 0755 sem dono especial — so os bits
/// 04000/02000 sao lidos pelo execve, e um arquivo sem dono definido
/// nao pode ganhar privilegio.
pub(crate) fn file_owner_ids(path: &str) -> (u32, u32, u32) {
    // Symlink do initramfs (ex.: /bin/sh -> /bin/busybox): o execve
    // ja resolveu o caminho antes de chegar aqui (do_execve_linux
    // usa node_abs_path com follow=true), mas o execve nativo passa
    // o caminho cru — resolve aqui tambem (max 8, como o elf::load).
    // O caminho vive num buffer proprio (o borrow de `cur` termina
    // antes de cada escrita no buffer — sem isso o borrow checker
    // barra o loop).
    let mut buf = [0u8; 256];
    let mut cur_len = core::cmp::min(path.len(), 255);
    buf[..cur_len].copy_from_slice(&path.as_bytes()[..cur_len]);
    for _ in 0..8 {
        let cur = match core::str::from_utf8(&buf[..cur_len]) {
            Ok(s) => s,
            Err(_) => break,
        };
        match crate::initramfs::readlink(cur) {
            Some(t) => {
                if !t.starts_with('/') {
                    break;
                }
                let n = core::cmp::min(t.len(), 255);
                buf[..n].copy_from_slice(&t.as_bytes()[..n]);
                cur_len = n;
            }
            None => break,
        }
    }
    let cur = match core::str::from_utf8(&buf[..cur_len]) {
        Ok(s) => s,
        Err(_) => path,
    };
    if let Some(data) = crate::initramfs::find(cur) {
        return (initramfs_file_mode(cur, data), 0, 0);
    }
    // Tmpfs (/tmp e /var — Fase 8 item 23): o resolve_path nao conhece
    // subcaminhos do tmpfs; o dono/modo vem do no (p/ o execve nao
    // deixar um 0644 do /tmp rodar como executavel).
    if is_tmpfs_path(cur) {
        let mut rbuf = [0u8; 256];
        let rlen = tmpfs_rel(cur, &mut rbuf);
        if let Ok(rel) = core::str::from_utf8(&rbuf[..rlen]) {
            if let Some(idx) = crate::tmpfs::tmp_lookup(rel.as_bytes(), false) {
                if idx != usize::MAX {
                    if let Some((_, mode, _, _, _, _)) =
                        crate::tmpfs::tmp_node_info(idx)
                    {
                        let (uid, gid) =
                            crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0));
                        return (mode, uid, gid);
                    }
                }
            }
        }
        return (0o100755, 0, 0);
    }
    match resolve_path(cur, true) {
        VfsNode::Ext2(ino) => match crate::ext2::stat_ino(ino) {
            Ok(i) => (i.mode as u32, i.uid as u32, i.gid as u32),
            Err(_) => (0o100755, 0, 0),
        },
        _ => (0o100755, 0, 0),
    }
}

/// Escreve um `struct stat` no userland. `ino` = numero do inode.
fn write_stat(buf: usize, size: usize, mode: u32, is_dir: bool, ino: u64) -> u64 {
    write_stat_ids(buf, size, mode, is_dir, ino, 0, 0)
}

/// Como `write_stat`, com uid/gid reais (Fase 8 item 23 — o tmpfs
/// agora tem dono por no; o stat de /tmp/x mostra o criador em vez
/// de 0/0 fixos).
fn write_stat_ids(
    buf: usize,
    size: usize,
    mode: u32,
    is_dir: bool,
    ino: u64,
    uid: u32,
    gid: u32,
) -> u64 {
    if !syscall::user_range_ok(buf, 144) {
        return errno(-14);
    }
    let nlink: u64 = if is_dir { 2 } else { 1 };
    let blocks: u64 = ((size + 511) / 512) as u64;
    w64(buf, 0, 1); // st_dev
    w64(buf, 8, ino);
    w64(buf, 16, nlink);
    w32(buf, 24, mode);
    w32(buf, 28, uid); // st_uid
    w32(buf, 32, gid); // st_gid
    w32(buf, 36, 0); // __pad0
    w64(buf, 40, 0); // rdev (0; /dev/null usa write_stat_rdev)
    w64(buf, 48, size as u64);
    w64(buf, 56, 4096); // blksize
    w64(buf, 64, blocks);
    // atim/mtim/ctim (timespec, 16 bytes cada) = zeros.
    for off in [72, 88, 104] {
        w64(buf, off, 0);
        w64(buf, off + 8, 0);
    }
    0
}

fn write_stat_rdev(buf: usize, size: usize, mode: u32, ino: u64, rdev: u64) -> u64 {
    let r = write_stat(buf, size, mode, false, ino);
    if r == 0 {
        w64(buf, 40, rdev);
    }
    r
}

/// Preenche um `struct stat` (144 bytes, mesmo layout do write_stat)
/// com os metadados de um inode ext2 (Fase 3 item 12): modo, nlink,
/// uid/gid, tempos e blocos reais.
fn write_stat_ext2(buf: usize, inode: &crate::ext2::Inode, ino: u64) -> u64 {
    if !syscall::user_range_ok(buf, 144) {
        return errno(-14);
    }
    let size = inode.size as u64;
    w64(buf, 0, 0x0800); // st_dev = /dev/vda (major 8, minor 0): o
    // `df` casa o arquivo com a entrada de montagem comparando o
    // st_dev com o st_rdev do dispositivo (item 32; antes era 2 e
    // o df nao achava a entrada — imprimia "-" no lugar de ext2).
    w64(buf, 8, ino); // st_ino
    w64(buf, 16, inode.links as u64); // st_nlink
    w32(buf, 24, inode.mode as u32); // st_mode
    w32(buf, 28, inode.uid as u32); // st_uid
    w32(buf, 32, inode.gid as u32); // st_gid
    w32(buf, 36, 0); // __pad0
    w64(buf, 40, 0); // st_rdev
    w64(buf, 48, size); // st_size
    w64(buf, 56, 4096); // st_blksize
    w64(buf, 64, inode.blocks as u64); // st_blocks (512 B)
    w64(buf, 72, inode.atime as u64); // st_atim.sec
    w64(buf, 80, 0); // st_atim.nsec
    w64(buf, 88, inode.mtime as u64); // st_mtim.sec
    w64(buf, 96, 0); // st_mtim.nsec
    w64(buf, 104, inode.ctime as u64); // st_ctim.sec
    w64(buf, 112, 0); // st_ctim.nsec
    0
}

/// stat de um caminho (follow = segue link final).
fn stat_path(path: &str, buf: usize, follow: bool) -> u64 {
    // Relativo: absolutiza contra o cwd (item 32) — os bracos de
    // /tmp/ e /home/ so casam absolutos.
    let mut abuf = [0u8; 256];
    let path = match abs_str(path, &mut abuf) {
        Some(s) => s,
        None => return errno(-2),
    };
    // /tmp/ e /var/ (tmpfs, item 13 / item 23): arvore de arquivos e
    // diretorios. O /var vive no tmpfs como "var/..." (ver tmpfs_rel).
    if is_tmpfs_path(path) {
        let mut rbuf = [0u8; 256];
        let rlen = tmpfs_rel(path, &mut rbuf);
        let rel = match core::str::from_utf8(&rbuf[..rlen]) {
            Ok(s) => s,
            Err(_) => return errno(-2),
        };
        return match stat_tmp_info(rel, follow) {
            Some((size, mode, is_dir, ino, atime, mtime)) => {
                // Dono de verdade (Fase 8 item 23): o idx vem do
                // lookup (o stat_tmp_info nao o devolve).
                let (uid, gid) = match crate::tmpfs::tmp_lookup(rel.as_bytes(), false) {
                    Some(idx) if idx != usize::MAX => {
                        crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0))
                    }
                    _ => (0, 0), // a raiz /tmp (ou /var): root
                };
                let r = write_stat_ids(buf, size, mode, is_dir, ino, uid, gid);
                if r == 0 {
                    // atim/mtim/ctim (ctime = mtime no tmpfs).
                    w64(buf, 72, atime as u64);
                    w64(buf, 88, mtime as u64);
                    w64(buf, 104, mtime as u64);
                }
                r
            }
            None => errno(-2),
        };
    }
    let node = resolve_path(path, follow);
    match node {
        VfsNode::File(i) => {
            let f = &initramfs::FILES[i];
            let mode = initramfs_file_mode(f.path, f.data);
            write_stat(buf, f.data.len(), mode, false, (i + 1) as u64)
        }
        VfsNode::Dir(d) => write_stat(buf, 4096, 0o040755, true, 100 + d as u64),
        VfsNode::DevNull => write_stat_rdev(buf, 0, 0o020666, 300, 0x0103),
        VfsNode::DevUrandom => write_stat_rdev(buf, 0, 0o020666, 309, 0x0109),
        VfsNode::DevRandom => write_stat_rdev(buf, 0, 0o020666, 310, 0x0108),
        VfsNode::DevFb0 => write_stat_rdev(buf, 0, 0o020600, 301, 0),
        VfsNode::DevBlk => write_stat_rdev(
            buf,
            crate::block::capacity_bytes() as usize,
            0o060600,
            302,
            0x0800, // major 8 (sd), minor 0
        ),
        VfsNode::DevSnd => write_stat_rdev(buf, 0, 0o020666, 303, 0x0E03), // char major 14 (som), minor 3 (dsp) — 0666 (item 23): o audiod da sessao (usuario logado, nao root) abre o /dev/dsp
        VfsNode::DevUsb => write_stat_rdev(buf, 0, 0o020666, 307, 0xB400), // char major 180 (usb), minor 0 (usbhid) — 0666 (item 23): HID legivel p/ qualquer usuario local (um so assento)
        VfsNode::DevUsbBlk => write_stat_rdev(
            buf,
            crate::drivers::xhci::usbblk_capacity_bytes() as usize,
            0o060600,
            308,
            0x0810, // major 8 (sd), minor 16 (sdb = 2o disco)
        ),
        VfsNode::DevKernel => write_stat_rdev(
            buf,
            crate::kernelimg::total_size() as usize,
            0o020600,
            311,
            0x0107, // char major 1 (mem), minor 7 — sem major proprio
        ),
        VfsNode::DevUsbPart(n) => write_stat_rdev(
            buf,
            crate::mbr::partition(crate::mbr::Disk::Usb, n)
                .map(|p| p.size_bytes() as usize)
                .unwrap_or(0),
            0o060600,
            320 + n as u64,
            0x0810 + n as u64, // major 8 (sd), minor 16+N (sdbN)
        ),
        VfsNode::DevBlkPart(n) => write_stat_rdev(
            buf,
            crate::mbr::partition(crate::mbr::Disk::Vda, n)
                .map(|p| p.size_bytes() as usize)
                .unwrap_or(0),
            0o060600,
            330 + n as u64,
            0x0800 + n as u64, // major 8 (sd), minor N (sdaN)
        ),
        VfsNode::DevDri => write_stat_rdev(buf, 0, 0o020660, 305, 0xE200), // DRM major 226, minor 0
        VfsNode::DevDriRender => write_stat_rdev(buf, 0, 0o020666, 306, 0xE280), // DRM major 226, minor 128 — 0666 (item 23): o no de render e do usuario logado
        VfsNode::SysFile(i) => {
            let data = sys_content(i);
            write_stat(buf, data.len(), 0o100444, false, 600 + i as u64)
        }
        VfsNode::DevTty0 => write_stat_rdev(buf, 0, 0o020600, 302, 0x0400),
        VfsNode::DevInputEvent0 => write_stat_rdev(buf, 0, 0o020600, 303, 0),
        VfsNode::DevInputEvent1 => write_stat_rdev(buf, 0, 0o020600, 307, 0),
        VfsNode::DevPtmx => write_stat_rdev(buf, 0, 0o020666, 304, 0x0502),
        VfsNode::DevPts(n) => write_stat_rdev(buf, 0, 0o020666, 310 + n as u64, 0x0503), // 0666 (item 23): relaxado — no Linux o slave e 0600 do dono do pty; aqui o kernel nao guarda o criador do pty, entao o slave fica aberto (o pty e um canal privado entre o st e o shell da sessao)
        VfsNode::ProcSelfExe => {
            // stat do executavel do processo atual.
            let mut p = [0u8; 256];
            let n = node_abs_path(node, &mut p);
            if n == 0 {
                return errno(-2);
            }
            let s = match core::str::from_utf8(&p[..n]) {
                Ok(s) => s,
                Err(_) => return errno(-2),
            };
            match initramfs::find(s) {
                Some(data) => {
                    let mode = initramfs_file_mode(s, data);
                    let mut ino = 1u64;
                    for (i, f) in initramfs::FILES.iter().enumerate() {
                        if f.path == s {
                            ino = (i + 1) as u64;
                            break;
                        }
                    }
                    write_stat(buf, data.len(), mode, false, ino)
                }
                None => errno(-2),
            }
        }
        VfsNode::ProcFile(k) => {
            write_stat(buf, 0, 0o100444, false, procfs::root_file_ino(k))
        }
        VfsNode::ProcPid(pid, kind) => {
            let pid = pid as usize;
            match kind {
                procfs::PP_DIR => write_stat(
                    buf,
                    4096,
                    0o040555,
                    true,
                    procfs::pid_dir_ino(pid),
                ),
                procfs::PP_FD => write_stat(
                    buf,
                    4096,
                    0o040555,
                    true,
                    procfs::pid_fd_dir_ino(pid),
                ),
                procfs::PP_EXE | procfs::PP_CWD => {
                    if !follow {
                        // lstat: o link; st_size = tamanho do alvo.
                        let mut t = [0u8; 128];
                        let n = procfs::readlink_pid(pid, kind, &mut t);
                        write_stat(buf, n, 0o120777, false, procfs::pid_file_ino(pid, kind))
                    } else {
                        // stat: o alvo (exe = arquivo do initramfs;
                        // cwd = diretorio real).
                        let mut t = [0u8; 128];
                        let n = procfs::readlink_pid(pid, kind, &mut t);
                        if n == 0 {
                            return errno(-2);
                        }
                        let s = match core::str::from_utf8(&t[..n]) {
                            Ok(s) => s,
                            Err(_) => return errno(-2),
                        };
                        if kind == procfs::PP_EXE {
                            match initramfs::find(s) {
                                Some(data) => {
                                    let mode = initramfs_file_mode(s, data);
                                    let mut ino = 1u64;
                                    for (i, f) in initramfs::FILES.iter().enumerate() {
                                        if f.path == s {
                                            ino = (i + 1) as u64;
                                            break;
                                        }
                                    }
                                    write_stat(buf, data.len(), mode, false, ino)
                                }
                                None => errno(-2),
                            }
                        } else {
                            stat_path(s, buf, true)
                        }
                    }
                }
                _ => write_stat(buf, 0, 0o100444, false, procfs::pid_file_ino(pid, kind)),
            }
        }
        VfsNode::ProcPidFd(pid, fd) => {
            let pid = pid as usize;
            let fd = fd as usize;
            if !follow {
                let mut t = [0u8; 128];
                let n = procfs::fd_target(pid, fd, &mut t);
                write_stat(buf, n, 0o120777, false, procfs::pid_fd_ino(pid, fd))
            } else {
                // stat do alvo: se for caminho, stat dele; senao
                // (socket:, memfd:, ...) fica o proprio link.
                let mut t = [0u8; 128];
                let n = procfs::fd_target(pid, fd, &mut t);
                if n > 0 && t[0] == b'/' {
                    match core::str::from_utf8(&t[..n]) {
                        Ok(s) => stat_path(s, buf, true),
                        Err(_) => {
                            write_stat(buf, n, 0o120777, false, procfs::pid_fd_ino(pid, fd))
                        }
                    }
                } else {
                    write_stat(buf, n, 0o120777, false, procfs::pid_fd_ino(pid, fd))
                }
            }
        }
        VfsNode::ProcSelf => {
            if !follow {
                let mut t = [0u8; 32];
                t[..6].copy_from_slice(b"/proc/");
                let n = 6 + itoa_into(process::current_pid(), &mut t[6..]);
                write_stat(buf, n, 0o120777, false, 7999)
            } else {
                write_stat(
                    buf,
                    4096,
                    0o040555,
                    true,
                    procfs::pid_dir_ino(process::current_pid()),
                )
            }
        }
        VfsNode::SysDynDir(k, a) => {
            write_stat(buf, 4096, 0o040555, true, sysfs::sys_dir_ino(k, a))
        }
        VfsNode::SysDynFile(id) => {
            write_stat(buf, 4096, 0o100444, false, sysfs::sys_file_ino(id))
        }
        VfsNode::Link(i) => {
            let target = initramfs::LINKS[i].1;
            write_stat(buf, target.len(), 0o120777, false, 200 + i as u64)
        }
        VfsNode::Ext2(ino) => match crate::ext2::stat_ino(ino) {
            Ok(inode) => write_stat_ext2(buf, &inode, ino as u64),
            Err(e) => errno(e as i64),
        },
        VfsNode::NotFound => errno(-2),
    }
}

/// (tamanho, modo, is_dir, ino, atime, mtime) de um caminho sob
/// /tmp (relativo, sem o prefixo). Raiz: diretorio virtual 01777,
/// ino 2. None = nao existe. Usado por stat_path e do_statx.
/// `follow` = false p/ lstat (o link em si, item 32).
fn stat_tmp_info(rel: &str, follow: bool) -> Option<(usize, u32, bool, u64, u32, u32)> {
    if rel.is_empty() {
        return Some((4096, 0o041777, true, 2, 0, 0));
    }
    let idx = if follow {
        crate::tmpfs::tmp_lookup(rel.as_bytes(), false)
    } else {
        crate::tmpfs::tmp_lookup_nofollow(rel.as_bytes(), false)
    };
    match idx {
        Some(usize::MAX) => Some((4096, 0o041777, true, 2, 0, 0)),
        Some(idx) => crate::tmpfs::tmp_node_info(idx).map(
            |(size, mode, is_dir, ino, atime, mtime)| {
                // Diretorio: garante o sticky bit no modo (o X exige
                // 01777 em /tmp/.X11-unix).
                (
                    size,
                    if is_dir { mode | 0o1000 } else { mode },
                    is_dir,
                    ino,
                    atime,
                    mtime,
                )
            },
        ),
        None => None,
    }
}

/// stat de um fd (fstat).
fn stat_fd(fd: usize, buf: usize) -> u64 {
    // Despacho por KIND (nao por numero): com o close real + o
    // fd_alloc a partir de 0, um arquivo pode estar no fd 0/1/2.
    // Antes era `if fd <= 2 { char device }` — um arquivo no fd 0
    // voltava como char device.
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9),
    };
    match entry.kind as usize {
        k if k == process::FD_STD => write_stat(buf, 0, 0o020666, false, 500 + fd as u64),
        k if k == process::FD_NONE => errno(-9), // fd fechado (close real)
        k if k == process::FD_FILE => {
            let idx = entry.sock as usize;
            if idx >= initramfs::FILES.len() {
                return errno(-9);
            }
            let f = &initramfs::FILES[idx];
            let mode = initramfs_file_mode(f.path, f.data);
            write_stat(buf, f.data.len(), mode, false, (idx + 1) as u64)
        }
        k if k == process::FD_SYS => {
            let data = sys_content(entry.sock as u8);
            write_stat(buf, data.len(), 0o100444, false, 600 + entry.sock as u64)
        }
        // /proc e /sys dinamico (Fase 6 item 29): arquivo gerado,
        // tamanho 0 no /proc e 4096 no /sys (convencao do sysfs).
        k if k == process::FD_PROC => {
            let pid = entry.sock as usize;
            let kind = (entry.spare >> process::FD_ID_SHIFT) & 0xF;
            let ino = if pid == 0 {
                procfs::root_file_ino(kind)
            } else {
                procfs::pid_file_ino(pid, kind)
            };
            write_stat(buf, 0, 0o100444, false, ino)
        }
        k if k == process::FD_SYSDYN => {
            write_stat(buf, 4096, 0o100444, false, sysfs::sys_file_ino(entry.sock))
        }
        k if k == process::FD_DIR => {
            write_stat(buf, 4096, 0o040755, true, 100 + entry.sock as u64)
        }
        k if k == process::FD_FB0 => write_stat(buf, 0, 0o020600, false, 301),
        k if k == process::FD_DRI => {
            // fstat do card0/renderD128: rdev certo p/ cada no
            // (226:0 vs 226:128) — o libdrm usa o rdev p/ achar o device.
            if crate::drm::file_is_render(entry.sock as usize) {
                write_stat_rdev(buf, 0, 0o020660, 306, 0xE280)
            } else {
                write_stat_rdev(buf, 0, 0o020660, 305, 0xE200)
            }
        }
        k if k == process::FD_TTY => write_stat(buf, 0, 0o020600, false, 302),
        k if k == process::FD_INPUT_EVENT0 => write_stat(buf, 0, 0o020600, false, 303),
        k if k == process::FD_INPUT_EVENT2 => write_stat(buf, 0, 0o020600, false, 307),
        k if k == process::FD_PTY_MASTER => write_stat_rdev(buf, 0, 0o020666, 304, 0x0502),
        k if k == process::FD_PTY_SLAVE => write_stat_rdev(buf, 0, 0o020600, 310, 0x0503),
        k if k == process::FD_SOCKET => write_stat(buf, 0, 0o140777, false, 600),
        k if k == process::FD_MEMPOOL => {
            let sz = match crate::anon::memfd_info(entry.sock as usize) {
                Some((_, s)) => s,
                None => return errno(-9),
            };
            write_stat(buf, sz, 0o100644, false, 700)
        }
        k if k == process::FD_TMP => {
            let idx = entry.sock as usize;
            match crate::tmpfs::tmp_node_info(idx) {
                Some((size, mode, _, ino, atime, mtime)) => {
                    let (uid, gid) =
                        crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0));
                    let r = write_stat_ids(buf, size, mode, false, ino, uid, gid);
                    if r == 0 {
                        w64(buf, 72, atime as u64);
                        w64(buf, 88, mtime as u64);
                        w64(buf, 104, mtime as u64);
                    }
                    r
                }
                None => errno(-9),
            }
        }
        k if k == process::FD_TMPDIR => {
            // Diretorio do tmpfs (item 13): `sock` = indice do no.
            let idx = entry.sock as usize;
            match crate::tmpfs::tmp_node_info(idx) {
                Some((_, mode, _, ino, atime, mtime)) => {
                    let (uid, gid) =
                        crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0));
                    let r =
                        write_stat_ids(buf, 4096, mode | 0o1000, true, ino, uid, gid);
                    if r == 0 {
                        w64(buf, 72, atime as u64);
                        w64(buf, 88, mtime as u64);
                        w64(buf, 104, mtime as u64);
                    }
                    r
                }
                None => errno(-9),
            }
        }
        k if k == process::FD_NULL => write_stat_rdev(buf, 0, 0o020666, 300, 0x0103),
        k if k == process::FD_URANDOM => write_stat_rdev(buf, 0, 0o020666, 309, 0x0109),
        k if k == process::FD_EVENTFD
            || k == process::FD_TIMERFD
            || k == process::FD_SIGNALFD
            || k == process::FD_INOTIFY =>
        {
            // eventfd/timerfd/signalfd/inotify: S_IFIFO (anon_inodefs).
            write_stat(buf, 0, 0o010600, false, 800 + entry.sock as u64)
        }
        k if k == process::FD_EXT2 => match crate::ext2::stat_ino(entry.sock as u32) {
            Ok(inode) => write_stat_ext2(buf, &inode, entry.sock as u64),
            Err(e) => errno(e as i64),
        },
        _ => write_stat(buf, 0, 0o020600, false, 800),
    }
}

// --- openat ---

/// Abre um no do VFS (openat). `flags` no formato Linux.
/// Abre um inode ext2 ja resolvido (arquivo ou diretorio).
/// O `sock` do fd e o numero do inode (Fase 3 item 12).
fn open_ext2_ino(ino: u32, flags: usize) -> u64 {
    if ino > u16::MAX as u32 {
        return errno(-28); // ENOSPC: inode nao cabe no fd
    }
    let inode = match crate::ext2::stat_ino(ino) {
        Ok(i) => i,
        Err(e) => return errno(e as i64),
    };
    let is_dir = inode.mode & 0o170000 == 0o040000;
    let acc = flags & O_ACCMODE;
    let want_write = acc == O_WRONLY || acc == O_RDWR;
    if flags & O_DIRECTORY != 0 && !is_dir {
        return errno(-20); // ENOTDIR
    }
    if is_dir && want_write {
        return errno(-21); // EISDIR
    }
    // Permissao (Fase 8 item 23): R p/ leitura, W p/ escrita
    // (RDWR = R|W). O root passa sempre (perm_ok).
    if !process::perm_ok(
        inode.mode as u32,
        inode.uid as u32,
        inode.gid as u32,
        want_for_access(flags),
    ) {
        return errno(-13); // EACCES
    }
    if !is_dir && flags & O_TRUNC != 0 && want_write {
        if let Err(e) = crate::ext2::truncate(ino, 0) {
            return errno(e as i64);
        }
    }
    // O_APPEND vai no spare do fd (FD_APPEND) — o do_write resolve
    // o offset p/ o fim do arquivo a cada escrita (ver syscall.rs).
    let spare = if flags & O_APPEND != 0 {
        process::FD_APPEND
    } else {
        0
    };
    match unsafe { process::fd_alloc_spare(process::FD_EXT2 as u8, ino as u16, spare) } {
        Some(fd) => fd as u64,
        None => errno(-24),
    }
}

/// Checa W|X no diretorio pai (ext2) antes de criar/apagar/renomear
/// dentro dele (Fase 8 item 23). `parent` = inode do pai.
fn ext2_parent_writable(parent: u32) -> Result<(), i64> {
    let pinode = match crate::ext2::stat_ino(parent) {
        Ok(i) => i,
        Err(e) => return Err(e as i64),
    };
    if pinode.mode & 0o170000 != 0o040000 {
        return Err(-20); // ENOTDIR
    }
    if !process::perm_ok(
        pinode.mode as u32,
        pinode.uid as u32,
        pinode.gid as u32,
        0o3, // W|X
    ) {
        return Err(-13); // EACCES
    }
    Ok(())
}

/// Cria e abre um arquivo no ext2 (caminho absoluto sob /home).
/// `mode` = modo do openat (so vale com O_CREAT; 0 = padrao 0644
/// com a umask 022 do kernel).
fn open_ext2_create(abs: &str, flags: usize, mode: u32) -> u64 {
    if flags & O_DIRECTORY != 0 {
        return errno(-20); // ENOTDIR: diretorio nao se cria com open()
    }
    let (parent, name, nlen) = match crate::ext2::split_parent(abs) {
        Ok(v) => v,
        Err(e) => return errno(e as i64),
    };
    if let Err(e) = ext2_parent_writable(parent) {
        return errno(e);
    }
    let cmode = if mode == 0 {
        0o644
    } else {
        (mode & 0o777) & !0o022
    };
    match crate::ext2::create(parent, &name[..nlen], cmode as u16) {
        Ok(ino) => open_ext2_ino(ino, flags),
        Err(-17) => {
            // Ja existe: O_EXCL -> EEXIST; senao abre o existente.
            if flags & O_EXCL != 0 {
                return errno(-17);
            }
            match crate::ext2::lookup_path(abs) {
                Ok(ino) => open_ext2_ino(ino, flags),
                Err(e) => errno(e as i64),
            }
        }
        Err(e) => errno(e as i64),
    }
}

/// Abre/cria um caminho relativo a um diretorio ext2 (dirfd).
fn open_ext2_rel(dir_ino: u32, rel: &str, flags: usize, mode: u32) -> u64 {
    let (parent, name, nlen) = match crate::ext2::split_parent_from(dir_ino, rel) {
        Ok(v) => v,
        Err(e) => return errno(e as i64),
    };
    let name_str = match core::str::from_utf8(&name[..nlen]) {
        Ok(s) => s,
        Err(_) => return errno(-2),
    };
    match crate::ext2::lookup_from(parent, name_str) {
        Ok(ino) => {
            if flags & O_EXCL != 0 && flags & O_CREAT != 0 {
                return errno(-17);
            }
            open_ext2_ino(ino, flags)
        }
        Err(_) => {
            if flags & O_CREAT == 0 {
                return errno(-2);
            }
            if flags & O_DIRECTORY != 0 {
                return errno(-20);
            }
            if let Err(e) = ext2_parent_writable(parent) {
                return errno(e);
            }
            let cmode = if mode == 0 {
                0o644
            } else {
                (mode & 0o777) & !0o022
            };
            match crate::ext2::create(parent, &name[..nlen], cmode as u16) {
                Ok(ino) => open_ext2_ino(ino, flags),
                Err(e) => errno(e as i64),
            }
        }
    }
}

/// chmod de um caminho relativo a um diretorio ext2 (dirfd).
fn ext2_chmod_rel(dir_ino: u32, rel: &str, mode: u16) -> u64 {
    match crate::ext2::lookup_from(dir_ino, rel) {
        Ok(ino) => {
            // chmod: so o dono ou o root (Fase 8 item 23).
            match crate::ext2::stat_ino(ino) {
                Ok(i) if !owner_ok(i.uid as u32) => return errno(-1), // EPERM
                Ok(_) => {}
                Err(e) => return errno(e as i64),
            }
            match crate::ext2::chmod(ino, mode) {
                Ok(()) => 0,
                Err(e) => errno(e as i64),
            }
        }
        Err(e) => errno(e as i64),
    }
}

/// chmod de um no do tmpfs por caminho (Fase 8 item 23): so o dono
/// ou o root; /tmp em si e no-op; /var/x vira "var/x".
fn tmp_chmod_checked(rel: &str, mode: u32) -> u64 {
    if rel.is_empty() {
        return 0; // chmod no /tmp em si: no-op
    }
    let idx = match crate::tmpfs::tmp_lookup(rel.as_bytes(), false) {
        Some(usize::MAX) => return 0, // a raiz /tmp: no-op
        Some(idx) => idx,
        None => return errno(-2),
    };
    match crate::tmpfs::tmp_node_ids(idx) {
        Some((uid, _)) if !owner_ok(uid) => return errno(-1), // EPERM
        Some(_) => {}
        None => return errno(-2),
    }
    if crate::tmpfs::tmp_chmod(rel.as_bytes(), mode) {
        0
    } else {
        errno(-2)
    }
}

/// chown de um no do tmpfs por caminho (Fase 8 item 23): so o root.
fn tmp_chown_checked(rel: &str, uid: u32, gid: u32) -> u64 {
    if process::current_euid() != 0 {
        return errno(-1); // EPERM
    }
    if rel.is_empty() {
        return 0; // chown no /tmp em si: no-op
    }
    if crate::tmpfs::tmp_chown(rel.as_bytes(), uid, gid) {
        0
    } else {
        errno(-2)
    }
}

/// Copia um caminho do usuario p/ um buffer local. `user_path_str`
/// usa UM buffer estatico — sem a copia, a 2a leitura sobrescreve
/// a 1a (ver o link(), caso 86).
fn user_path_owned(ptr: usize) -> Option<([u8; 256], usize)> {
    let p = syscall::user_path_str(ptr)?;
    let b = p.as_bytes();
    let n = core::cmp::min(b.len(), 255);
    let mut a = [0u8; 256];
    a[..n].copy_from_slice(&b[..n]);
    Some((a, n))
}

/// unlink/rmdir de um caminho absoluto sob /home.
fn unlink_ext2_abs(path: &str, is_rmdir: bool) -> u64 {
    match crate::ext2::split_parent(path) {
        Ok((parent, name, nlen)) => ext2_unlink_rel(parent, &name[..nlen], is_rmdir),
        Err(e) => errno(e as i64),
    }
}

/// Apaga um no do tmpfs com a checagem de permissao (W|X no pai +
/// sticky — Fase 8 item 23). `rel` = caminho relativo ao tmpfs.
/// Devolve 0 ou o errno.
fn tmp_unlink_checked(rel: &str, is_rmdir: bool) -> u64 {
    let c = tmp_unlink_check(rel);
    if c != 0 {
        return c;
    }
    let r = if is_rmdir {
        crate::tmpfs::tmp_rmdir(rel.as_bytes())
    } else {
        crate::tmpfs::tmp_unlink(rel.as_bytes())
    };
    match r {
        Ok(()) => 0,
        Err(e) => errno(e),
    }
}

/// Apaga um no do ext2 dado o pai ja resolvido, com a checagem de
/// permissao (W|X no pai + sticky — Fase 8 item 23). Usado pelo
/// unlink_ext2_abs e pelo unlinkat relativo a um dirfd ext2.
fn ext2_unlink_rel(parent: u32, name: &[u8], is_rmdir: bool) -> u64 {
    if let Err(e) = ext2_parent_writable(parent) {
        return errno(e);
    }
    let name_str = match core::str::from_utf8(name) {
        Ok(s) => s,
        Err(_) => return errno(-2),
    };
    if let Ok(ino) = crate::ext2::lookup_from(parent, name_str) {
        if let Ok(inode) = crate::ext2::stat_ino(ino) {
            if let Ok(pinode) = crate::ext2::stat_ino(parent) {
                if !sticky_ok(pinode.mode as u32, pinode.uid as u32, inode.uid as u32) {
                    return errno(-1); // EPERM
                }
            }
        }
    }
    let r = if is_rmdir {
        crate::ext2::rmdir(parent, name)
    } else {
        crate::ext2::unlink(parent, name)
    };
    match r {
        Ok(()) => 0,
        Err(e) => errno(e as i64),
    }
}

/// mkdir no ext2 com a checagem W|X no pai (Fase 8 item 23).
fn ext2_mkdir_checked(parent: u32, name: &[u8], mode: u16) -> u64 {
    if let Err(e) = ext2_parent_writable(parent) {
        return errno(e);
    }
    match crate::ext2::mkdir(parent, name, mode) {
        Ok(_) => 0,
        Err(e) => errno(e as i64),
    }
}

/// mkdir no tmpfs com a checagem W|X no pai (Fase 8 item 23).
/// `rel` = caminho relativo ao tmpfs ("var/log" p/ /var/log).
fn tmp_mkdir_checked(rel: &str, mode: u32) -> u64 {
    match crate::tmpfs::tmp_parent_stat(rel.as_bytes()) {
        Some((pmode, puid, pgid)) => {
            if !process::perm_ok(pmode, puid, pgid, 0o3) {
                return errno(-13); // EACCES
            }
        }
        None => return errno(-2), // pai nao existe
    }
    match crate::tmpfs::tmp_mkdir(rel.as_bytes(), mode) {
        Ok(_) => 0,
        Err(e) => errno(e),
    }
}

/// Checa W|X + sticky p/ apagar um no do tmpfs (Fase 8 item 23).
/// `rel` = caminho relativo ao tmpfs ("var/log/x" p/ /var/log/x).
/// Devolve 0 ou o errno.
fn tmp_unlink_check(rel: &str) -> u64 {
    match crate::tmpfs::tmp_parent_stat(rel.as_bytes()) {
        Some((pmode, puid, pgid)) => {
            if !process::perm_ok(pmode, puid, pgid, 0o3) {
                return errno(-13); // EACCES
            }
            // Sticky: o dono do arquivo a apagar.
            if let Some(idx) = crate::tmpfs::tmp_lookup(rel.as_bytes(), false) {
                if idx != usize::MAX {
                    if let Some((fuid, _)) = crate::tmpfs::tmp_node_ids(idx) {
                        if !sticky_ok(pmode, puid, fuid) {
                            return errno(-1); // EPERM
                        }
                    }
                }
            }
            0
        }
        None => errno(-2), // pai nao existe
    }
}

/// Checa W|X nos dois pais + sticky no pai de origem p/ o rename
/// no tmpfs (Fase 8 item 23). `old`/`new` = rels ao tmpfs.
fn tmp_rename_check(old: &str, new: &str) -> u64 {
    // Pai de origem: W|X + sticky (o arquivo sai de la).
    match crate::tmpfs::tmp_parent_stat(old.as_bytes()) {
        Some((pmode, puid, pgid)) => {
            if !process::perm_ok(pmode, puid, pgid, 0o3) {
                return errno(-13); // EACCES
            }
            if let Some(idx) = crate::tmpfs::tmp_lookup(old.as_bytes(), false) {
                if idx != usize::MAX {
                    if let Some((fuid, _)) = crate::tmpfs::tmp_node_ids(idx) {
                        if !sticky_ok(pmode, puid, fuid) {
                            return errno(-1); // EPERM
                        }
                    }
                }
            }
        }
        None => return errno(-2),
    }
    // Pai de destino: W|X.
    match crate::tmpfs::tmp_parent_stat(new.as_bytes()) {
        Some((pmode, puid, pgid)) => {
            if !process::perm_ok(pmode, puid, pgid, 0o3) {
                return errno(-13); // EACCES
            }
        }
        None => return errno(-2),
    }
    0
}

/// Um lado do renameat: Ext2((pai, nome, len)) ou Other (fora do
/// ext2 — p/ o renameat decidir entre EXDEV e ENOSYS).
enum AtSide {
    Ext2((u32, [u8; 255], usize)),
    Tmp([u8; 128], usize), // caminho relativo sob /tmp (normalizado)
    Other,
}

fn renameat_side(dirfd: usize, path: &str) -> Result<AtSide, u64> {
    // Resolve p/ absoluto normalizado (o tmp_rename normaliza de
    // novo — a copia aqui so precisa caber em 128 bytes).
    let mut abs = [0u8; 256];
    let abs_len: usize;
    if path.as_bytes().first() == Some(&b'/') {
        let b = path.as_bytes();
        let n = core::cmp::min(b.len(), 255);
        abs[..n].copy_from_slice(&b[..n]);
        abs_len = n;
    } else if dirfd == AT_FDCWD {
        abs_len = make_absolute(path, &mut abs);
        if abs_len == 0 {
            return Err(errno(-2));
        }
    } else {
        let entry = match unsafe { process::fd_get(dirfd) } {
            Some(e) => e,
            None => return Err(errno(-9)),
        };
        if entry.kind as usize == process::FD_EXT2 {
            return crate::ext2::split_parent_from(entry.sock as u32, path)
                .map(AtSide::Ext2)
                .map_err(|e| errno(e as i64));
        }
        if entry.kind as usize == process::FD_TMPDIR {
            // dirfd do tmpfs (item 13): base = caminho absoluto do no.
            let mut base = [0u8; 256];
            let blen = crate::tmpfs::tmp_full_path(entry.sock as usize, &mut base);
            if blen == 0 {
                return Err(errno(-2));
            }
            let b = &base[..blen];
            let q = path.as_bytes();
            let n = core::cmp::min(b.len() + 1 + q.len(), 255);
            abs[..b.len()].copy_from_slice(b);
            abs[b.len()] = b'/';
            abs[b.len() + 1..n].copy_from_slice(&q[..n - b.len() - 1]);
            abs_len = n;
        } else if entry.kind as usize == process::FD_DIR {
            // dirfd de /proc/<pid>, /proc/<pid>/fd ou /sys dinamico:
            // o sock e >= 1000 e o dir_path truncava p/ u8.
            let mut base = [0u8; 256];
            let blen = dir_key_path(entry.sock, &mut base);
            if blen == 0 {
                return Err(errno(-2));
            }
            let b = &base[..blen];
            let q = path.as_bytes();
            let n = core::cmp::min(b.len() + 1 + q.len(), 255);
            abs[..b.len()].copy_from_slice(b);
            abs[b.len()] = b'/';
            abs[b.len() + 1..n].copy_from_slice(&q[..n - b.len() - 1]);
            abs_len = n;
        } else {
            return Ok(AtSide::Other);
        }
    }
    let mut norm = [0u8; 256];
    let nn = normalize_path(&abs[..abs_len], &mut norm);
    if nn == 0 {
        return Err(errno(-2));
    }
    let s = match core::str::from_utf8(&norm[..nn]) {
        Ok(s) => s,
        Err(_) => return Err(errno(-2)),
    };
    if let Some(rel) = s.strip_prefix("/tmp/") {
        let rb = rel.as_bytes();
        if rb.len() > 127 {
            return Err(errno(-36));
        }
        let mut buf = [0u8; 128];
        buf[..rb.len()].copy_from_slice(rb);
        return Ok(AtSide::Tmp(buf, rb.len()));
    }
    if s == "/tmp" {
        return Ok(AtSide::Other); // renomear o /tmp em si: nao suportado
    }
    if !s.starts_with("/home/") {
        return Ok(AtSide::Other);
    }
    if !crate::ext2::mounted() {
        return Err(errno(-2));
    }
    crate::ext2::split_parent(s)
        .map(AtSide::Ext2)
        .map_err(|e| errno(e as i64))
}

fn open_node(node: VfsNode, flags: usize) -> u64 {
    let acc = flags & O_ACCMODE;
    let want_write = acc == O_WRONLY || acc == O_RDWR;
    let want_create = flags & O_CREAT != 0;
    let want_trunc = flags & O_TRUNC != 0;
    match node {
        VfsNode::File(i) => {
            if flags & O_DIRECTORY != 0 {
                return errno(-20); // ENOTDIR
            }
            if want_write || want_create || want_trunc {
                return errno(-30); // EROFS (FS somente-leitura)
            }
            // Permissao (Fase 8 item 23): o modo vem do
            // initramfs_file_mode (o /etc/shadow e 0600 root — sem
            // isso qualquer usuario lia os hashes).
            let f = &initramfs::FILES[i];
            let mode = initramfs_file_mode(f.path, f.data);
            if !process::perm_ok(mode, 0, 0, want_for_access(flags)) {
                return errno(-13); // EACCES
            }
            match unsafe { process::fd_alloc(process::FD_FILE as u8, i as u16) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::SysFile(i) => {
            // /sys: somente leitura (fopen do libdrm).
            if flags & O_DIRECTORY != 0 {
                return errno(-20); // ENOTDIR
            }
            if want_write || want_create || want_trunc {
                return errno(-30); // EROFS
            }
            match unsafe { process::fd_alloc(process::FD_SYS as u8, i as u16) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::Dir(d) => {
            if want_write {
                return errno(-21); // EISDIR
            }
            match unsafe { process::fd_alloc(process::FD_DIR as u8, d as u16) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevNull => match unsafe { process::fd_alloc(process::FD_NULL as u8, 0) } {
            Some(fd) => fd as u64,
            None => errno(-24),
        },
        VfsNode::DevUrandom | VfsNode::DevRandom => {
            match unsafe { process::fd_alloc(process::FD_URANDOM as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevTty0 => {
            // /dev/tty0: 0600 root (item 23) — o console e do root.
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(process::FD_TTY as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevFb0 => {
            // /dev/fb0: 0600 root (item 23) — so o X (root) desenha.
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(process::FD_FB0 as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevBlk => {
            // /dev/vda: 0600 root (item 23).
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            // open("/dev/vda"): sem disco, ENODEV (Fase 3 item 11).
            if !crate::block::ready() {
                return errno(-19);
            }
            match unsafe { process::fd_alloc(process::FD_BLK as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevSnd => {
            // open("/dev/dsp"): sem AC97, ENODEV (Fase 4 item 16).
            if !crate::drivers::ac97::ready() {
                return errno(-19);
            }
            match unsafe { process::fd_alloc(process::FD_SND as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevUsb => {
            // open("/dev/usbhid"): sem xHCI, ENODEV (Fase 5 item 17).
            if !crate::drivers::xhci::ready() {
                return errno(-19);
            }
            match unsafe { process::fd_alloc(process::FD_USB as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevUsbBlk => {
            // /dev/usbblk: 0600 root (item 23).
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            // open("/dev/usbblk"): sem pendrive, ENODEV (item 17).
            if !crate::drivers::xhci::usbblk_ready() {
                return errno(-19);
            }
            match unsafe { process::fd_alloc(process::FD_USBBLK as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevKernel => {
            // /dev/kernel (instalador §2.2): 0600 root (item 23) —
            // a propria imagem do kernel, so leitura.
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(process::FD_KERNEL as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevUsbPart(n) => {
            // /dev/usbblkN (instalador §2.8): 0600 root, como o
            // disco inteiro. O resolve ja conferiu que a particao
            // existe no cache; o sock guarda o numero dela.
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(process::FD_USBBLK as u8, n as u16) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevBlkPart(n) => {
            // /dev/vdaN (simetria, §2.8): 0600 root.
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(process::FD_BLK as u8, n as u16) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevDri => {
            // /dev/dri/card0: 0660 root (item 23) — so o X (root)
            // faz modeset; o usuario usa o renderD128 (0666).
            if !process::perm_ok(0o0660, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            // open("/dev/dri/card0"): aloca um slot de arquivo DRM; o
            // contexto virgl nasce no primeiro RESOURCE_CREATE.
            match crate::drm::file_open() {
                Some(slot) => {
                    match unsafe {
                        process::fd_alloc(process::FD_DRI as u8, slot as u16)
                    } {
                        Some(fd) => fd as u64,
                        None => {
                            crate::drm::file_close(slot);
                            errno(-24)
                        }
                    }
                }
                None => errno(-24),
            }
        }
        VfsNode::DevDriRender => {
            // open("/dev/dri/renderD128"): mesmo DRM, no de render.
            match crate::drm::file_open_render() {
                Some(slot) => {
                    match unsafe {
                        process::fd_alloc(process::FD_DRI as u8, slot as u16)
                    } {
                        Some(fd) => fd as u64,
                        None => {
                            crate::drm::file_close(slot);
                            errno(-24)
                        }
                    }
                }
                None => errno(-24),
            }
        }
        VfsNode::DevInputEvent0 => {
            // /dev/input/event0: 0600 root (item 23) — o X (root)
            // le o teclado/mouse; clientes X nao abrem direto.
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(process::FD_INPUT_EVENT0 as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevInputEvent1 => {
            if !process::perm_ok(0o0600, 0, 0, want_for_access(flags)) {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(process::FD_INPUT_EVENT2 as u8, 0) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::DevPtmx => {
            // open("/dev/ptmx"): cria um par pty novo; retorna o fd
            // master (o slave e /dev/pts/N, N = numero do pty).
            match crate::pty::pty_create() {
                Some((master_ep, _slave_ep, _num)) => {
                    match unsafe {
                        process::fd_alloc(process::FD_PTY_MASTER as u8, master_ep as u16)
                    } {
                        Some(fd) => fd as u64,
                        None => {
                            crate::pty::pty_destroy_by_master(master_ep);
                            errno(-24)
                        }
                    }
                }
                None => errno(-24),
            }
        }
        VfsNode::DevPts(n) => {
            // open("/dev/pts/N"): retorna o fd slave do pty N.
            match crate::pty::pty_slave_ep(n) {
                Some(slave_ep) => {
                    // O numero do pty vai no spare (bits 2.., como o
                    // FD_PROC): o slot do pty na tabela some quando
                    // o filho do fork fecha a copia do master
                    // (pty_destroy_by_master), mas o slave continua
                    // valido — o readlink de /proc/<pid>/fd/N nao
                    // pode depender da tabela p/ achar o numero
                    // (bug item 29: ln=-2 com kind=13 sock=24).
                    match unsafe {
                        process::fd_alloc_spare(
                            process::FD_PTY_SLAVE as u8,
                            slave_ep as u16,
                            (n as u8) << process::FD_ID_SHIFT,
                        )
                    } {
                        Some(fd) => fd as u64,
                        None => errno(-24),
                    }
                }
                None => errno(-2),
            }
        }
        VfsNode::ProcSelfExe => {
            // Abrir /proc/self/exe = abrir o executavel do processo.
            let mut p = [0u8; 256];
            let n = node_abs_path(node, &mut p);
            if n == 0 {
                return errno(-2);
            }
            let s = match core::str::from_utf8(&p[..n]) {
                Ok(s) => s,
                Err(_) => return errno(-2),
            };
            open_node(resolve_path(s, true), flags)
        }
        VfsNode::ProcFile(k) => {
            // /proc/meminfo, cpuinfo, ...: somente leitura. O kind
            // vai no spare (bits 2..7) e o sock fica 0 (arquivo da
            // raiz, nao de um pid).
            if flags & O_DIRECTORY != 0 {
                return errno(-20); // ENOTDIR
            }
            if want_write || want_create || want_trunc {
                return errno(-30); // EROFS (FS somente-leitura)
            }
            match unsafe {
                process::fd_alloc_spare(
                    process::FD_PROC as u8,
                    0,
                    (k as u8) << process::FD_ID_SHIFT,
                )
            } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::ProcPid(pid, kind) => {
            let pid = pid as usize;
            match kind {
                procfs::PP_DIR => {
                    if want_write {
                        return errno(-21); // EISDIR
                    }
                    match unsafe {
                        process::fd_alloc(process::FD_DIR as u8, 1000 + pid as u16)
                    } {
                        Some(fd) => fd as u64,
                        None => errno(-24),
                    }
                }
                procfs::PP_FD => {
                    if want_write {
                        return errno(-21); // EISDIR
                    }
                    match unsafe {
                        process::fd_alloc(process::FD_DIR as u8, 2000 + pid as u16)
                    } {
                        Some(fd) => fd as u64,
                        None => errno(-24),
                    }
                }
                procfs::PP_EXE | procfs::PP_CWD => {
                    // Abrir o alvo do link (como o ProcSelfExe).
                    let mut t = [0u8; 128];
                    let n = procfs::readlink_pid(pid, kind, &mut t);
                    if n == 0 {
                        return errno(-2);
                    }
                    let s = match core::str::from_utf8(&t[..n]) {
                        Ok(s) => s,
                        Err(_) => return errno(-2),
                    };
                    open_node(resolve_path(s, true), flags)
                }
                _ => {
                    // Arquivo gerado por pid: somente leitura. O
                    // pid vai no sock e o kind no spare.
                    if flags & O_DIRECTORY != 0 {
                        return errno(-20); // ENOTDIR
                    }
                    if want_write || want_create || want_trunc {
                        return errno(-30); // EROFS
                    }
                    match unsafe {
                        process::fd_alloc_spare(
                            process::FD_PROC as u8,
                            pid as u16,
                            (kind as u8) << process::FD_ID_SHIFT,
                        )
                    } {
                        Some(fd) => fd as u64,
                        None => errno(-24),
                    }
                }
            }
        }
        // /proc/<pid>/fd/N e /proc/self: o open de um link da
        // ELOOP — o alvo nao e reaberto (o Linux reabre; aqui o
        // readlink devolve o alvo e e o bastante p/ o uso do /proc).
        VfsNode::ProcPidFd(..) => errno(-40),
        VfsNode::ProcSelf => errno(-40),
        VfsNode::SysDynDir(k, a) => {
            if want_write {
                return errno(-21); // EISDIR
            }
            match unsafe {
                process::fd_alloc(process::FD_DIR as u8, sysfs::dir_sock(k, a))
            } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::SysDynFile(id) => {
            // /sys dinamico: somente leitura; o id vai no sock.
            if flags & O_DIRECTORY != 0 {
                return errno(-20); // ENOTDIR
            }
            if want_write || want_create || want_trunc {
                return errno(-30); // EROFS
            }
            match unsafe { process::fd_alloc(process::FD_SYSDYN as u8, id) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            }
        }
        VfsNode::Link(_) => errno(-2), // nao deveria chegar aqui (segue)
        VfsNode::Ext2(ino) => open_ext2_ino(ino, flags),
        VfsNode::NotFound => {
            if want_create || want_write {
                errno(-30) // EROFS: nao se cria nada no FS somente-leitura
            } else {
                errno(-2)
            }
        }
    }
}

/// Abre (ou cria) um arquivo em /tmp/ (tmpfs em RAM).
/// `name` e o resto do caminho apos "/tmp/".
/// open() de um caminho sob /tmp (relativo a /tmp, sem o prefixo).
/// Resolve a arvore do tmpfs (item 13): diretorios aninhados,
/// O_DIRECTORY -> FD_TMPDIR, O_EXCL, O_TRUNC. `mode` e o modo do
/// openat (so vale com O_CREAT). Diretorio aberto sem O_DIRECTORY
/// devolve FD_TMPDIR (no Linux o open funciona e o read falha
/// com EISDIR — o do_read/do_write fazem isso aqui tambem).
fn open_tmp(rel: &str, flags: usize, mode: u32) -> u64 {
    let b = rel.as_bytes();
    if b.is_empty() || b.len() > crate::tmpfs::TMP_MAX_PATH {
        return errno(-2);
    }
    // O_APPEND vai no spare do fd (FD_APPEND) — ver open_ext2_ino.
    let spare = if flags & O_APPEND != 0 {
        process::FD_APPEND
    } else {
        0
    };
    if flags & O_DIRECTORY != 0 {
        // Abrir um diretorio do tmpfs: FD_TMPDIR com o indice do
        // no (usize::MAX = a raiz /tmp -> FD_DIR 18, o fd da raiz).
        return match crate::tmpfs::tmp_lookup(b, true) {
            Some(usize::MAX) => match unsafe { process::fd_alloc(process::FD_DIR as u8, 18) } {
                Some(fd) => fd as u64,
                None => errno(-24),
            },
            Some(idx) => {
                // Permissao (Fase 8 item 23): abrir um diretorio
                // exige R nele.
                let (nmode, nuid, ngid) =
                    match crate::tmpfs::tmp_node_info(idx) {
                        Some((_, m, _, _, _, _)) => (
                            m,
                            crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0)).0,
                            crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0)).1,
                        ),
                        None => return errno(-2),
                    };
                if !process::perm_ok(nmode, nuid, ngid, 0o4) {
                    return errno(-13); // EACCES
                }
                match unsafe {
                    process::fd_alloc(process::FD_TMPDIR as u8, idx as u16)
                } {
                    Some(fd) => fd as u64,
                    None => errno(-24),
                }
            }
            None => match crate::tmpfs::tmp_lookup(b, false) {
                Some(_) => errno(-20), // existe e nao e diretorio
                None => errno(-2),
            },
        };
    }
    if let Some(idx) = crate::tmpfs::tmp_lookup(b, false) {
        if idx == usize::MAX {
            return errno(-21); // a raiz /tmp como arquivo
        }
        let (nmode, nuid, ngid, is_dir) =
            match crate::tmpfs::tmp_node_info(idx) {
                Some((_, m, d, _, _, _)) => (
                    m,
                    crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0)).0,
                    crate::tmpfs::tmp_node_ids(idx).unwrap_or((0, 0)).1,
                    d,
                ),
                None => return errno(-2),
            };
        if is_dir {
            // Diretorio aberto sem O_DIRECTORY: FD_TMPDIR (o read
            // falha depois, como no Linux). Exige R no diretorio.
            if !process::perm_ok(nmode, nuid, ngid, 0o4) {
                return errno(-13); // EACCES
            }
            return match unsafe {
                process::fd_alloc(process::FD_TMPDIR as u8, idx as u16)
            } {
                Some(fd) => fd as u64,
                None => errno(-24),
            };
        }
        // Permissao (Fase 8 item 23): R p/ leitura, W p/ escrita.
        if !process::perm_ok(nmode, nuid, ngid, want_for_access(flags)) {
            return errno(-13); // EACCES
        }
        if flags & O_CREAT != 0 && flags & O_EXCL != 0 {
            return errno(-17); // EEXIST
        }
        if flags & O_TRUNC != 0 && flags & O_ACCMODE != 0 {
            crate::tmpfs::tmp_truncate(idx);
        }
        crate::tmpfs::tmp_open_ref(idx);
        return match unsafe {
            process::fd_alloc_spare(process::FD_TMP as u8, idx as u16, spare)
        } {
            Some(fd) => fd as u64,
            None => {
                crate::tmpfs::tmp_close_ref(idx);
                errno(-24)
            }
        };
    }
    if flags & O_CREAT == 0 {
        return errno(-2); // ENOENT
    }
    // Criar: W|X no diretorio pai (Fase 8 item 23).
    match crate::tmpfs::tmp_parent_stat(b) {
        Some((pmode, puid, pgid)) => {
            if !process::perm_ok(pmode, puid, pgid, 0o3) {
                return errno(-13); // EACCES
            }
        }
        None => return errno(-2), // pai nao existe (o tmp_create diria o mesmo)
    }
    let fmode = 0o0100000
        | if mode == 0 {
            0o644
        } else {
            (mode & 0o777) & !0o022
        };
    match crate::tmpfs::tmp_create(b, fmode) {
        Ok(idx) => {
            crate::tmpfs::tmp_open_ref(idx);
            match unsafe {
                process::fd_alloc_spare(process::FD_TMP as u8, idx as u16, spare)
            } {
                Some(fd) => fd as u64,
                None => {
                    crate::tmpfs::tmp_close_ref(idx);
                    errno(-24)
                }
            }
        }
        Err(e) => errno(e),
    }
}

/// openat(dirfd, path, flags, mode). dirfd = AT_FDCWD (-100) ou um
/// fd de diretorio (FD_DIR). Caminhos relativos usam o cwd do PCB.
fn do_openat(dirfd: usize, path_addr: usize, flags: usize, mode: u32) -> u64 {
    let path = match syscall::user_path_str(path_addr) {
        Some(p) => p,
        None => return errno(-14),
    };
    // /tmp/ e /var/ gravaveis (tmpfs em RAM): o X server cria o
    // lock /tmp/.tX0-lock e o diretorio de socket /tmp/.X11-unix/;
    // o /var vive no tmpfs como "var/..." (Fase 8 item 23).
    if path.as_bytes().first() == Some(&b'/') && path.starts_with("/tmp/") {
        return open_tmp(&path[5..], flags, mode);
    }
    if path.as_bytes().first() == Some(&b'/') && path.starts_with("/var/") {
        return open_tmp(&path[1..], flags, mode);
    }
    if path == "/var" {
        // Abrir /var como diretorio: FD_TMPDIR com o no "var"
        // (o /tmp como diretorio e FD_DIR 18 logo abaixo).
        if flags & O_ACCMODE != 0 {
            return errno(-21);
        }
        return open_tmp("var", flags | O_DIRECTORY, mode);
    }
    // /home: ext2 montado (Fase 3 item 12). Abrir a raiz como
    // diretorio (FD_EXT2, ino 2); criar/abrir arquivos sob /home.
    if path == "/home" {
        if !crate::ext2::mounted() {
            return errno(-2);
        }
        if flags & O_ACCMODE != 0 {
            return errno(-21);
        }
        return match unsafe { process::fd_alloc(process::FD_EXT2 as u8, 2) } {
            Some(fd) => fd as u64,
            None => errno(-24),
        };
    }
    if path.as_bytes().first() == Some(&b'/') && path.starts_with("/home/") {
        if flags & O_CREAT != 0 {
            if !crate::ext2::mounted() {
                return errno(-2);
            }
            return open_ext2_create(path, flags, mode);
        }
        // Sem O_CREAT: cai no resolve_path/open_node (Ext2).
    }
    if path == "/tmp" {
        // Abrir /tmp como diretorio: FD_DIR com o indice do /tmp
        // (18), p/ operacoes relativas contra o fd (openat/mkdirat/
        // fstatat) resolverem p/ /tmp/ e nao p/ / (era sock=0, raiz).
        if flags & O_ACCMODE != 0 {
            return errno(-21);
        }
        return match unsafe { process::fd_alloc(process::FD_DIR as u8, 18) } {
            Some(fd) => fd as u64,
            None => errno(-24),
        };
    }
    let resolved = if path.as_bytes().first() == Some(&b'/') || dirfd == AT_FDCWD {
        resolve_path(path, flags & O_NOFOLLOW == 0)
    } else {
        // dirfd relativo: base = diretorio do fd.
        let entry = match unsafe { process::fd_get(dirfd) } {
            Some(e) => e,
            None => return errno(-9),
        };
        if entry.kind as usize == process::FD_EXT2 {
            return open_ext2_rel(entry.sock as u32, path, flags, mode);
        }
        // Diretorio do tmpfs (item 13): base = caminho absoluto do
        // no (via tmp_full_path); normaliza ".." antes de despachar
        // (um "../home/x" saindo de /tmp tem que cair no ext2).
        if entry.kind as usize == process::FD_TMPDIR {
            let mut base = [0u8; 256];
            let blen = crate::tmpfs::tmp_full_path(entry.sock as usize, &mut base);
            if blen == 0 {
                return errno(-2);
            }
            let b = &base[..blen];
            let p = path.as_bytes();
            let mut joined = [0u8; 256];
            let n = core::cmp::min(b.len() + 1 + p.len(), 255);
            joined[..b.len()].copy_from_slice(b);
            joined[b.len()] = b'/';
            joined[b.len() + 1..n].copy_from_slice(&p[..n - b.len() - 1]);
            let mut norm = [0u8; 256];
            let nlen = normalize_path(&joined[..n], &mut norm);
            if nlen == 0 {
                return errno(-2);
            }
            let s = match core::str::from_utf8(&norm[..nlen]) {
                Ok(s) => s,
                Err(_) => return errno(-2),
            };
            if s.starts_with("/tmp/") {
                return open_tmp(&s[5..], flags, mode);
            }
            if s == "/tmp" {
                if flags & O_ACCMODE != 0 {
                    return errno(-21);
                }
                return match unsafe { process::fd_alloc(process::FD_DIR as u8, 18) } {
                    Some(fd) => fd as u64,
                    None => errno(-24),
                };
            }
            return open_node(resolve_path(s, flags & O_NOFOLLOW == 0), flags);
        }
        if entry.kind as usize != process::FD_DIR {
            return errno(-20); // ENOTDIR
        }
        let mut base = [0u8; 256];
        let blen = dir_key_path(entry.sock, &mut base);
        if blen == 0 {
            return errno(-2);
        }
        let mut joined = [0u8; 256];
        let b = &base[..blen];
        let p = path.as_bytes();
        let n = core::cmp::min(b.len() + 1 + p.len(), 255);
        joined[..b.len()].copy_from_slice(b);
        joined[b.len()] = b'/';
        joined[b.len() + 1..n].copy_from_slice(&p[..n - b.len() - 1]);
        let s = match core::str::from_utf8(&joined[..n]) {
            Ok(s) => s,
            Err(_) => return errno(-2),
        };
        resolve_path(s, flags & O_NOFOLLOW == 0)
    };
    // Criar sob /home (ext2) ou abrir sob /tmp (tmpfs) quando o
    // caminho nao existe: relativo ao cwd (ex.: openat(AT_FDCWD,
    // "x", O_CREAT) com cwd=/home ou cwd=/tmp/.fvwm). Sem O_CREAT,
    // um caminho relativo sob /tmp tambem cai aqui (o resolve_path
    // nao conhece subcaminhos de /tmp) — o open_tmp falha com
    // ENOENT sozinho se o arquivo nao existir.
    if let VfsNode::NotFound = resolved {
        let mut raw = [0u8; 256];
        let raw_len = make_absolute(path, &mut raw);
        if raw_len > 0 {
            let mut norm = [0u8; 256];
            let nlen = normalize_path(&raw[..raw_len], &mut norm);
            if nlen > 0 {
                if let Ok(s) = core::str::from_utf8(&norm[..nlen]) {
                    if s.starts_with("/tmp/") {
                        return open_tmp(&s[5..], flags, mode);
                    }
                    if s.starts_with("/var/") {
                        return open_tmp(&s[1..], flags, mode);
                    }
                    if s == "/var" {
                        return open_tmp("var", flags | O_DIRECTORY, mode);
                    }
                    if flags & O_CREAT != 0
                        && crate::ext2::mounted()
                        && s.starts_with("/home/")
                    {
                        return open_ext2_create(s, flags, mode);
                    }
                }
            }
        }
    }
    open_node(resolved, flags)
}

/// getdents64(fd, buf, count): lista um diretorio aberto.
/// O `off` do fd guarda o indice da proxima entrada (nao bytes).
/// Escreve UMA entrada linux_dirent64 em `buf + written` (d_ino,
/// d_off, d_reclen, d_type, nome + NUL). Devolve o novo `written`,
/// ou None se a entrada nao couber em `count` (o chamador para).
fn dents_write_one(
    buf: usize,
    written: usize,
    count: usize,
    ino: u64,
    dtype: u8,
    name: &[u8],
) -> Option<usize> {
    let reclen = (19 + name.len() + 1 + 7) & !7;
    if written + reclen > count {
        return None;
    }
    let base = buf + written;
    w64(base, 0, ino); // d_ino
    w64(base, 8, (written + reclen) as u64); // d_off (proxima)
    w16(base, 16, reclen as u16); // d_reclen
    w8(base, 18, dtype); // d_type
    w_bytes(base, 19, name);
    w8(base, 19 + name.len(), 0);
    Some(written + reclen)
}

/// A `idx`-esima entrada de /bin (arquivos do initramfs primeiro,
/// depois os symlinks), p/ o getdents64 paginado (item 32).
fn bin_entry_at(idx: usize) -> Option<(&'static str, u8, u64)> {
    let mut cur = 0usize;
    for (j, f) in initramfs::FILES.iter().enumerate() {
        if let Some(rest) = f.path.strip_prefix("/bin/") {
            if !rest.is_empty() && !rest.contains('/') {
                if cur == idx {
                    return Some((rest, DT_REG, (j + 1) as u64));
                }
                cur += 1;
            }
        }
    }
    for (i, (link, _)) in initramfs::LINKS.iter().enumerate() {
        if let Some(rest) = link.strip_prefix("/bin/") {
            if !rest.is_empty() && !rest.contains('/') {
                if cur == idx {
                    return Some((rest, DT_LNK, 200 + i as u64));
                }
                cur += 1;
            }
        }
    }
    None
}

/// A `idx`-esima pagina de /usr/share/man/man1 (item 32).
fn man_entry_at(idx: usize) -> Option<(&'static str, u8, u64)> {
    let mut cur = 0usize;
    for (j, f) in initramfs::FILES.iter().enumerate() {
        if let Some(rest) = f.path.strip_prefix("/usr/share/man/man1/") {
            if !rest.is_empty() && !rest.contains('/') {
                if cur == idx {
                    return Some((rest, DT_REG, (j + 1) as u64));
                }
                cur += 1;
            }
        }
    }
    None
}

fn do_getdents64(fd: usize, buf: usize, count: usize) -> u64 {
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9),
    };
    if entry.kind as usize == process::FD_EXT2 {
        // Diretorio ext2: o off do fd e o indice da entrada.
        if count == 0 {
            return 0;
        }
        if !syscall::user_range_ok(buf, count) {
            return errno(-14);
        }
        let ino = entry.sock as u32;
        let mut written = 0usize;
        let mut idx = entry.off as usize;
        let mut name_buf = [0u8; 255];
        loop {
            let (eino, eftype, elen) =
                match crate::ext2::dir_entry_at(ino, idx, &mut name_buf) {
                    Some(v) => v,
                    None => break, // fim do diretorio
                };
            let reclen = (19 + elen + 1 + 7) & !7;
            if written + reclen > count {
                break;
            }
            let base = buf + written;
            w64(base, 0, eino as u64); // d_ino
            w64(base, 8, (written + reclen) as u64); // d_off (proxima)
            w16(base, 16, reclen as u16); // d_reclen
            // file_type do ext2 (1=reg, 2=dir, 7=link) -> d_type.
            let dt = match eftype {
                1 => DT_REG,
                2 => DT_DIR,
                7 => DT_LNK,
                _ => 0,
            };
            w8(base, 18, dt); // d_type
            w_bytes(base, 19, &name_buf[..elen]);
            w8(base, 19 + elen, 0);
            written += reclen;
            idx += 1;
        }
        unsafe {
            let pcb = process::current_pcb_pub();
            if !pcb.is_null() {
                (*(*pcb).fds).entries[fd].off = idx as u64;
            }
        }
        return written as u64;
    }
    if entry.kind as usize == process::FD_TMPDIR
        || (entry.kind as usize == process::FD_DIR && entry.sock as u8 == 18)
    {
        // Diretorio do tmpfs (item 13): FD_TMPDIR com o indice do
        // no, ou a raiz /tmp (FD_DIR 18). O off do fd e o indice da
        // proxima entrada.
        if count == 0 {
            return 0;
        }
        if !syscall::user_range_ok(buf, count) {
            return errno(-14);
        }
        let parent: i16 = if entry.kind as usize == process::FD_TMPDIR {
            entry.sock as i16
        } else {
            -1
        };
        let mut written = 0usize;
        let mut idx = entry.off as usize;
        loop {
            let c = match crate::tmpfs::tmp_child_at(parent, idx) {
                Some(c) => c,
                None => break, // fim do diretorio
            };
            let name = &c.name[..c.name_len];
            let reclen = (19 + name.len() + 1 + 7) & !7;
            if written + reclen > count {
                break;
            }
            let base = buf + written;
            w64(base, 0, c.ino); // d_ino
            w64(base, 8, (written + reclen) as u64); // d_off (proxima)
            w16(base, 16, reclen as u16); // d_reclen
            w8(base, 18, if c.is_dir {
                DT_DIR
            } else if c.is_link {
                DT_LNK
            } else {
                DT_REG
            }); // d_type
            w_bytes(base, 19, name);
            w8(base, 19 + name.len(), 0);
            written += reclen;
            idx += 1;
        }
        unsafe {
            let pcb = process::current_pcb_pub();
            if !pcb.is_null() {
                (*(*pcb).fds).entries[fd].off = idx as u64;
            }
        }
        return written as u64;
    }
    if entry.kind as usize != process::FD_DIR {
        return errno(-20); // ENOTDIR
    }
    if count == 0 {
        return 0;
    }
    if !syscall::user_range_ok(buf, count) {
        return errno(-14);
    }
    // Diretorios dinamicos (Fase 6 item 29): /proc (raiz, por pid e
    // fd/) e /sys (slots PCI, dispositivos de bloco, classes). O off
    // do fd e o indice da proxima entrada, como nos outros casos.
    let sock = entry.sock;
    if sock == 3 || (1000..3000).contains(&sock) || sock == 30 || sock == 31
        || sock == 32 || sock == 34 || sock >= 3000
    {
        let mut written = 0usize;
        let mut idx = entry.off as usize;
        loop {
            // O buffer e zerado a cada entrada: os entry_at escrevem
            // so o nome (sem NUL) e o tamanho e achado pelo primeiro
            // 0 — um nome curto apos um longo leria bytes velhos.
            let mut name_buf = [0u8; 16];
            let got: Option<(u8, u64)> = if sock == 3 {
                procfs::root_entry_at(idx, &mut name_buf)
            } else if (1000..2000).contains(&sock) {
                procfs::pid_entry_at((sock - 1000) as usize, idx, &mut name_buf)
            } else if (2000..3000).contains(&sock) {
                procfs::pid_fd_entry_at((sock - 2000) as usize, idx, &mut name_buf)
            } else if sock == 30 {
                sysfs::pci_slot_entry_at(idx, &mut name_buf)
            } else if sock == 31 {
                sysfs::block_dev_entry_at(idx, &mut name_buf)
            } else if sock == 32 || sock == 34 {
                sysfs::block_entry_at(idx, &mut name_buf)
            } else {
                // sock >= 3000: diretorio dinamico do /sys.
                match sysfs::dir_sock_decode(sock) {
                    Some((kind, a)) => sysfs::sysdir_entry_at(kind, a, idx, &mut name_buf),
                    None => None,
                }
            };
            let (dtype, ino) = match got {
                Some(v) => v,
                None => break, // fim do diretorio
            };
            // O nome tem tamanho real (sem NUL de padding): acha o
            // primeiro 0 (ou usa os 16 bytes se nao houver).
            let mut nlen = 0usize;
            while nlen < 16 && name_buf[nlen] != 0 {
                nlen += 1;
            }
            let nw = match dents_write_one(buf, written, count, ino, dtype, &name_buf[..nlen]) {
                Some(v) => v,
                None => break,
            };
            written = nw;
            idx += 1;
        }
        unsafe {
            let pcb = process::current_pcb_pub();
            if !pcb.is_null() {
                (*(*pcb).fds).entries[fd].off = idx as u64;
            }
        }
        return written as u64;
    }
    // /bin (sock 1) e /usr/share/man/man1 (sock 37) tem mais
    // entradas que os 128 da dir_entries — e o `ls /bin` hoje so
    // mostra 32 dos 63 arquivos (o list_dir corta em 32). Listagem
    // paginada por indice (o off do fd e o indice global), sem
    // array grande na stack do kernel (item 32; mesma classe de bug
    // do tmp_link de 64 KB numa stack de 8 KB, 2026-12-04).
    if entry.sock == 1 || entry.sock == 37 {
        if count == 0 {
            return 0;
        }
        if !syscall::user_range_ok(buf, count) {
            return errno(-14);
        }
        let mut written = 0usize;
        let mut idx = entry.off as usize;
        loop {
            let (name, dtype, ino) = match if entry.sock == 1 {
                bin_entry_at(idx)
            } else {
                man_entry_at(idx)
            } {
                Some(v) => v,
                None => break,
            };
            let nw = match dents_write_one(buf, written, count, ino, dtype, name.as_bytes()) {
                Some(v) => v,
                None => break,
            };
            written = nw;
            idx += 1;
        }
        unsafe {
            let pcb = process::current_pcb_pub();
            if !pcb.is_null() {
                (*(*pcb).fds).entries[fd].off = idx as u64;
            }
        }
        return written as u64;
    }
    let mut names: [&'static str; 128] = [""; 128];
    let mut types: [u8; 128] = [0; 128];
    let mut inos: [u64; 128] = [0; 128];
    let n = dir_entries(entry.sock as u8, &mut names, &mut types, &mut inos);
    let mut written = 0usize;
    let mut idx = entry.off as usize;
    while idx < n {
        let name = names[idx].as_bytes();
        let nw = match dents_write_one(buf, written, count, inos[idx], types[idx], name) {
            Some(v) => v,
            None => break,
        };
        written = nw;
        idx += 1;
    }
    unsafe {
        let pcb = process::current_pcb_pub();
        if !pcb.is_null() {
            (*(*pcb).fds).entries[fd].off = idx as u64;
        }
    }
    written as u64
}

// --- ioctl: TTY fake + framebuffer ---

/// ioctl Linux. TCGETS/TIOCGWINSZ usam um termios/winsize falsos mas
/// plausiveis (o `sh` do BusyBox decide o modo interativo por eles);
/// TCSETS/TIOCSPGRP sao aceitos e ignorados (nao ha TTY de verdade —
/// o stdin e canonico no kernel, ver syscall::do_read).
fn do_ioctl_linux(fd: usize, cmd: usize, arg: usize) -> u64 {
    // O request do ioctl e um `unsigned int` de 32 bits (ABI Linux):
    // o wrapper ioctl() do musl faz movslq (estende com sinal) no
    // request, entao um comando com o bit 31 ligado (ex.: TIOCGPTN
    // 0x80045430) chega aqui como 0xffffffff80045430. Comparar o cmd
    // de 64 bits com as constantes de 32 bits falharia (bug real:
    // openpty() do musl -> ENOTTY, e o st morria). Mascara p/ 32 bits
    // na entrada — vale p/ todos os ioctls abaixo (pty, fb, drm, tty).
    let cmd = cmd as u32 as usize;
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => {
            if fd > 2 {
                return errno(-9);
            }
            // stdin/stdout/stderr (fd 0..2) nao tem entrada na tabela.
            return ioctl_tty(fd, cmd, arg);
        }
    };
    // fd fechado (close real): EBADF — e nao um ioctl de TTY.
    if entry.kind as usize == process::FD_NONE {
        return errno(-9);
    }
    if entry.kind as usize == process::FD_FB0 {
        return ioctl_fb_linux(fd, cmd, arg);
    }
    if entry.kind as usize == process::FD_DRI {
        return crate::drm::ioctl_drm(entry.sock as usize, cmd, arg);
    }
    // evdev (/dev/input/event0 = teclado, event1 = mouse): o KDrive
    // exige EVIOCGRAB + EVIOCGBIT na habilitacao (ver kernel::input).
    if entry.kind as usize == process::FD_INPUT_EVENT0 {
        return crate::input::ioctl(crate::input::DEV_KBD, cmd, arg);
    }
    if entry.kind as usize == process::FD_INPUT_EVENT2 {
        return crate::input::ioctl(crate::input::DEV_MOUSE, cmd, arg);
    }
    // FIONBIO (0x5421): poe/tira O_NONBLOCK num socket. O libxtrans do
    // X usa p/ os sockets dos clientes; sem isso o read bloqueava para
    // sempre e o servidor nao aceitava novos clientes (2026-12-04).
    if entry.kind as usize == process::FD_SOCKET && cmd == 0x5421 {
        if arg == 0 || !syscall::user_range_ok(arg, 4) {
            return errno(-14);
        }
        let on = unsafe { *(arg as *const u32) } != 0;
        unsafe { process::fd_set_nonblock(fd, on); }
        return 0;
    }
    if entry.kind as usize == process::FD_TTY {
        return ioctl_vt_linux(cmd, arg);
    }
    if entry.kind as usize == process::FD_PTY_MASTER {
        return ioctl_pty_master(entry.sock as usize, cmd, arg);
    }
    if entry.kind as usize == process::FD_PTY_SLAVE {
        return ioctl_pty_slave(entry.sock as usize, cmd, arg);
    }
    // stdio original (FD_STD): ioctl de TTY. O check e por KIND:
    // com o close real + o fd_alloc a partir de 0, um arquivo pode
    // estar no fd 0/1/2 — e um ioctl nele e ENOTTY (antes o
    // `fd <= 2 || FD_FILE` mandava ate arquivo p/ o ioctl_tty, que
    // devolvia um termios falso p/ um arquivo regular).
    if entry.kind as usize == process::FD_STD {
        return ioctl_tty(fd, cmd, arg);
    }
    // Som AC97 (Fase 4 item 16): ioctls OSS do /dev/dsp. BUG do
    // item 16: o braco FD_SND existia so no do_ioctl NATIVO
    // (int 0x80) — o caminho Linux (syscall 16) cai aqui e nao la,
    // entao o SETFMT voltava ENOTTY e o sndtest falhava no open.
    // Delega p/ o do_ioctl nativo, que implementa os ioctls OSS.
    if entry.kind as usize == process::FD_SND {
        return syscall::do_ioctl(fd, cmd, arg) as u64;
    }
    // USB HID (Fase 5 item 17): ioctls do /dev/usbhid. Mesmo
    // motivo do FD_SND acima — o usbtest usa a syscall Linux 16,
    // que cai aqui; delega p/ o do_ioctl nativo.
    if entry.kind as usize == process::FD_USB {
        return syscall::do_ioctl(fd, cmd, arg) as u64;
    }
    // Disco/particao (instalador §2.8): primeiro ioctl de bloco.
    // BLKRRPART relê a tabela de particoes (o `partprobe` — os nos
    // /dev/usbblkN passam a refletir o MBR novo sem reboot);
    // BLKGETSIZE64 devolve o tamanho do disco/particao em bytes
    // (o fdisk/mkfs do BusyBox pede — ver §2.3).
    if entry.kind as usize == process::FD_BLK
        || entry.kind as usize == process::FD_USBBLK
    {
        const BLKRRPART: usize = 0x125f;
        const BLKGETSIZE64: usize = 0x80081272;
        let disk = if entry.kind as usize == process::FD_USBBLK {
            crate::mbr::Disk::Usb
        } else {
            crate::mbr::Disk::Vda
        };
        return match cmd {
            BLKRRPART => {
                // So no disco inteiro (como no Linux): num no de
                // particao, EINVAL.
                if entry.sock != 0 {
                    return errno(-22);
                }
                match crate::mbr::reread(disk) {
                    n if n >= 0 => 0,
                    e => errno(e as i64),
                }
            }
            BLKGETSIZE64 => {
                if arg == 0 || !syscall::user_range_ok(arg, 8) {
                    return errno(-14);
                }
                let cap = match syscall::blk_window(entry.kind as usize, entry.sock) {
                    Some((_, cap)) => cap,
                    None => return errno(-5), // EIO: particao sumiu
                };
                w64(arg, 0, cap);
                0
            }
            _ => errno(-25), // ENOTTY
        };
    }
    errno(-25) // ENOTTY
}

/// ioctls do pty master (/dev/ptmx): TIOCGPTN (numero) e TIOCSPTLCK
/// (unlock, no-op). O musl `openpty()` usa os dois.
fn ioctl_pty_master(master_ep: usize, cmd: usize, arg: usize) -> u64 {
    const TIOCGPTN: usize = 0x80045430;
    const TIOCSPTLCK: usize = 0x40045431;
    const TIOCGWINSZ: usize = 0x5413;
    const TIOCSWINSZ: usize = 0x5414;
    match cmd {
        TIOCGPTN => {
            let n = match crate::pty::pty_num_for_master(master_ep) {
                Some(n) => n,
                None => return errno(-6),
            };
            if arg != 0 && syscall::user_range_ok(arg, 4) {
                w32(arg, 0, n as u32);
            }
            0
        }
        TIOCSPTLCK => 0, // unlock: o pty ja nasce desbloqueado
        // O st poe o tamanho da janela do terminal no master
        // (ttyresize); o shell le no slave via TIOCGWINSZ.
        TIOCSWINSZ => {
            if arg != 0 && syscall::user_range_ok(arg, 8) {
                crate::pty::pty_set_winsize(master_ep, r16(arg, 0), r16(arg, 2));
            }
            0
        }
        TIOCGWINSZ => {
            if arg != 0 && syscall::user_range_ok(arg, 8) {
                let (rows, cols) = crate::pty::pty_winsize(master_ep);
                w16(arg, 0, rows);
                w16(arg, 2, cols);
                w16(arg, 4, 0);
                w16(arg, 6, 0);
            }
            0
        }
        _ => errno(-25),
    }
}

/// ioctls do pty slave (/dev/pts/N): TIOCSCTTY (no-op), TCGETS/TCSETS
/// (termios padrao). O ash faz TCGETS p/ ler a disciplina de linha.
/// TIOCGPGRP/TIOCSPGRP: controle de job (Fase 2 item 10 — mesmo modelo
/// do console: grupo em primeiro plano por pty).
fn ioctl_pty_slave(slave_ep: usize, cmd: usize, arg: usize) -> u64 {
    const TIOCSCTTY: usize = 0x540E;
    const TIOCGPGRP: usize = 0x540F;
    const TIOCSPGRP: usize = 0x5410;
    const TCGETS: usize = 0x5401;
    const TCSETS: usize = 0x5402;
    const TCSETSW: usize = 0x5403;
    const TCSETSF: usize = 0x5404;
    const TIOCGWINSZ: usize = 0x5413;
    const TIOCSWINSZ: usize = 0x5414;
    match cmd {
        TIOCSCTTY => {
            // Adquirir o pty como controlador: registra o grupo do
            // chamador como primeiro plano (comportamento Linux).
            crate::pty::pty_set_fg_pgrp(slave_ep, process::current_pgid());
            0
        }
        TIOCGPGRP => {
            if arg != 0 && syscall::user_range_ok(arg, 4) {
                w32(arg, 0, crate::pty::pty_fg_pgrp(slave_ep) as u32);
            }
            0
        }
        TIOCSPGRP => {
            if arg != 0 && syscall::user_range_ok(arg, 4) {
                let p = r32(arg, 0) as usize;
                crate::pty::pty_set_fg_pgrp(slave_ep, p);
            }
            0
        }
        TCGETS => {
            // struct termios (60 bytes): c_iflag/c_oflag/c_cflag/
            // c_lflag + c_line + c_cc[19]. Padrao: icanon+echo, 38400.
            if arg != 0 && syscall::user_range_ok(arg, 60) {
                for i in 0..60 {
                    w8(arg, i, 0);
                }
                // c_iflag/c_oflag = armazenados no pty (padrao
                // BRKINT|ICRNL|IXON = 0x500 e OPOST|ONLCR = 0x3 — o
                // ash le e devolve no TCSETS), c_cflag = CS8|CREAD
                // (0x1CB), c_lflag e VINTR = armazenados no pty
                // (padrao 0xA3B e 3; o TCSETS os atualiza — antes o
                // lflag/VINTR eram fixos e o TCSETS os descartava).
                w32(arg, 0, crate::pty::pty_iflag(slave_ep)); // c_iflag
                w32(arg, 4, crate::pty::pty_oflag(slave_ep)); // c_oflag
                w32(arg, 8, 0x1CB); // c_cflag (B38400|CS8|CREAD)
                w32(arg, 12, crate::pty::pty_lflag(slave_ep)); // c_lflag
                w8(arg, 16, 0); // c_line
                // c_cc: VINTR (armazenado), VQUIT=28, VERASE=127,
                // VKILL=21, VEOF=4, VTIME=0, VMIN=1, VSTART=17, VSTOP=19.
                w8(arg, 17, crate::pty::pty_vintr(slave_ep)); // VINTR
                w8(arg, 18, 28); // VQUIT
                w8(arg, 19, 127); // VERASE
                w8(arg, 20, 21); // VKILL
                w8(arg, 21, 4); // VEOF
                w8(arg, 22, 0); // VTIME
                w8(arg, 23, 1); // VMIN
                w8(arg, 25, 17); // VSTART (cc[8])
                w8(arg, 26, 19); // VSTOP (cc[9])
            }
            0
        }
        TCSETS | TCSETSW | TCSETSF => {
            // Guarda o c_iflag (offset 0), o c_oflag (offset 4), o
            // c_lflag (offset 12) e o VINTR (c_cc[0], offset 17):
            // o ICRNL do iflag traduz CR -> NL na entrada do pty
            // (ver do_write, FD_PTY_MASTER), o ONLCR do oflag
            // traduz NL -> CRNL na saida, e o lflag/VINTR decidem
            // se o 0x03 vira SIGINT (ver pty_filter_input). O ash
            // le o termios, muda o lflag e devolve — o iflag/oflag
            // vem junto. O resto continua ignorado.
            if arg != 0 && syscall::user_range_ok(arg, 60) {
                let iflag = r32(arg, 0);
                let oflag = r32(arg, 4);
                let lflag = r32(arg, 12);
                let vintr = unsafe { *(arg as *const u8).add(17) };
                crate::pty::pty_set_iflag(slave_ep, iflag);
                crate::pty::pty_set_oflag(slave_ep, oflag);
                crate::pty::pty_set_lflag(slave_ep, lflag);
                crate::pty::pty_set_vintr(slave_ep, vintr);
            }
            0
        }
        TIOCGWINSZ => {
            // struct winsize (8 bytes): o tamanho posto pelo st no
            // master via TIOCSWINSZ (default 24x80).
            if arg != 0 && syscall::user_range_ok(arg, 8) {
                let (rows, cols) = crate::pty::pty_winsize(slave_ep);
                w16(arg, 0, rows); // ws_row
                w16(arg, 2, cols); // ws_col
                w16(arg, 4, 0);
                w16(arg, 6, 0);
            }
            0
        }
        TIOCSWINSZ => {
            if arg != 0 && syscall::user_range_ok(arg, 8) {
                crate::pty::pty_set_winsize(slave_ep, r16(arg, 0), r16(arg, 2));
            }
            0
        }
        _ => errno(-25),
    }
}

/// ioctls de terminal virtual (/dev/tty0) para o Xfbdev.
/// So ha um VT (o nosso, sempre ativo); tudo e no-op de sucesso,
/// exceto as leituras que devolvem um valor plausivel.
fn ioctl_vt_linux(cmd: usize, arg: usize) -> u64 {
    // VT_* (linux/vt.h) e KD_* (linux/kd.h).
    const VT_OPENQRY: usize = 0x5600;
    const VT_GETMODE: usize = 0x5601;
    const VT_SETMODE: usize = 0x5602;
    const VT_GETSTATE: usize = 0x5603;
    const VT_ACTIVATE: usize = 0x5606;
    const VT_WAITACTIVE: usize = 0x5607;
    const VT_DISALLOCATE: usize = 0x5608;
    const VT_RELDISP: usize = 0x5605;
    const KDSETMODE: usize = 0x4B3A;
    const KDGETMODE: usize = 0x4B3B;
    const KDGKBMODE: usize = 0x4B44;
    const KDSKBMODE: usize = 0x4B45;
    const KDGKBTYPE: usize = 0x4B33;
    const TIOCGWINSZ: usize = 0x5413;
    match cmd {
        VT_OPENQRY => {
            // Devolve um VT livre (o 1) no inteiro apontado por arg.
            if arg != 0 && syscall::user_range_ok(arg, 4) {
                w32(arg, 0, 1);
            }
            0
        }
        VT_GETMODE => {
            // struct vt_mode { mode(1), waitv(1), relsig(2), acqsig(2), frsig(2) }.
            // mode = VT_AUTO (0): o kernel gerencia a troca.
            if arg != 0 && syscall::user_range_ok(arg, 12) {
                w32(arg, 0, 0); // mode=VT_AUTO, waitv=0
                w32(arg, 4, 0); // relsig=0
                w32(arg, 8, 0); // acqsig/frsig=0
            }
            0
        }
        VT_GETSTATE => {
            // struct vt_stat { v_active(2), v_signal(2), v_state(2) }.
            // VT 1 ativo.
            if arg != 0 && syscall::user_range_ok(arg, 6) {
                w16(arg, 0, 1); // v_active=1
                w16(arg, 2, 0);
                w16(arg, 4, 0);
            }
            0
        }
        VT_SETMODE | VT_ACTIVATE | VT_WAITACTIVE | VT_DISALLOCATE | VT_RELDISP
        | KDSETMODE | KDSKBMODE => 0, // no-op: um so VT, sempre ativo
        KDGETMODE => {
            // KD_TEXT (0): o X depois poe KD_GRAPHICS via KDSETMODE.
            if arg != 0 && syscall::user_range_ok(arg, 4) {
                w32(arg, 0, 0);
            }
            0
        }
        KDGKBMODE => {
            // K_RAW (0) p/ o X ler o teclado cru.
            if arg != 0 && syscall::user_range_ok(arg, 4) {
                w32(arg, 0, 0);
            }
            0
        }
        KDGKBTYPE => {
            // KB_101 (2): teclado padrao.
            if arg != 0 && syscall::user_range_ok(arg, 4) {
                w32(arg, 0, 2);
            }
            0
        }
        TIOCGWINSZ => {
            // struct winsize { ws_row, ws_col, ws_xpixel, ws_ypixel }.
            if arg != 0 && syscall::user_range_ok(arg, 8) {
                w16(arg, 0, 50);
                w16(arg, 2, 160);
                w16(arg, 4, 1280);
                w16(arg, 6, 800);
            }
            0
        }
        _ => {
            // TCGETS/TCSETS e outros ioctls de tty: o fake termios.
            ioctl_tty(0, cmd, arg)
        }
    }
}

/// ioctl Linux do framebuffer (/dev/fb0).
///
/// ATENCAO: os numeros colidem com os ioctls NATIVOS do ORRA
/// (FB_INFO nativo = 0x4600, FB_FLUSH nativo = 0x4601), mas os layouts
/// sao DIFERENTES. O caminho nativo (int 0x80 -> syscall::do_ioctl)
/// mantem o FbInfo do ORRA (addr/width/height/pitch/size, 24 bytes).
/// O caminho Linux (syscall -> aqui) implementa os ioctls padrao do
/// Linux, que o Xfbdev (xorg-server 1.19.6) usa:
///   FBIOGET_VSCREENINFO = 0x4600 -> fb_var_screeninfo (160 bytes)
///   FBIOPUT_VSCREENINFO = 0x4601 -> aceita (nao muda o modo; o fb e
///     fixo em 1280x800 ou 1024x768 pela Fase 4)
///   FBIOGET_FSCREENINFO = 0x4602 -> fb_fix_screeninfo (80 bytes)
///   FBIOGETCMAP/FBIOPUTCMAP = 0x4604/0x4605 -> aceita (TrueColor 32bpp
///     nao usa paleta)
///   FBIOPAN_DISPLAY = 0x4606, FBIOBLANK = 0x4611 -> aceita, ignora.
///   FB_OWNER_QUERY = 0x460A (ORRA-privado, correcao gb/gbx
///     2026-12-08) -> devolve o pid do dono do display no retorno
///     (0 = livre); o shell usa p/ despachar gb -> gbx/gb.
///   FB_SET_RESOLUTION = 0x460B (ORRA-privado, Fase 9 item 39) ->
///     troca o modo do display (com clamp ao teto 1920x1080), so
///     com o display livre (sem X reivindicado).
/// Layouts verificados no host com /tmp/fblayout.c (linux/fb.h):
///   fb_fix_screeninfo = 80 bytes (id@0, smem_start@16, smem_len@24,
///     type@28, visual@36, line_length@48, mmio_start@56, accel@68)
///   fb_var_screeninfo = 160 bytes (xres@0, yres@4, xres_virtual@8,
///     yres_virtual@12, bits_per_pixel@24, grayscale@28, red@32,
///     green@44, blue@56, transp@68, nonstd@80, activate@84,
///     height@88, width@92, pixclock@100, left_margin@104,
///     hsync_len@120, vsync_len@124, sync@128, vmode@132, rotate@136)
/// O fb e B8G8R8A8 (32bpp): red off 16, green off 8, blue off 0,
/// transp off 24, todos com length 8.
fn ioctl_fb_linux(_fd: usize, cmd: usize, arg: usize) -> u64 {
    let info = crate::drivers::vesa::info();
    if info.width == 0 || info.height == 0 {
        return errno(-5); // EIO: fb nao pronto
    }
    match cmd {
        0x4600 => {
            // FBIOGET_VSCREENINFO
            if !syscall::user_range_ok(arg, 160) {
                return errno(-14);
            }
            write_var_screeninfo(arg, &info);
            0
        }
        0x4601 => {
            // FBIOPUT_VSCREENINFO: aceita o modo pedido (nao muda o fb,
            // que e fixo). Le e valida minimamente: se o pedido for
            // 32bpp e a resolucao for a atual, OK; senao, tambem OK
            // (o Xfbdev re-le com GET e usa o que o kernel devolve).
            // Flush aqui tambem: o KDrive fbdev NAO emite FBIOPAN_DISPLAY
            // (confirmado por grep no xorg-server 1.19.6 — o unico ioctl
            // de fb que ele emite no mode-set e este), entao sem flush
            // neste ponto o conteudo desenhado depois nunca chegaria ao
            // host. Sozinho nao basta (roda antes da pintura), por isso
            // ha tambem o flush periodico no init_thread (main.rs).
            // Fase 6 item 35: com o display reivindicado, so o dono
            // (o X) faz mode-set/flush por aqui.
            if !syscall::user_range_ok(arg, 160) {
                return errno(-14);
            }
            if !crate::drivers::vesa::fb_allowed(process::current_pid() as u32) {
                return errno(-16); // EBUSY
            }
            let _ = crate::drivers::vesa::flush();
            0
        }
        0x4602 => {
            // FBIOGET_FSCREENINFO
            if !syscall::user_range_ok(arg, 80) {
                return errno(-14);
            }
            write_fix_screeninfo(arg, &info);
            0
        }
        0x4604 | 0x4605 | 0x4611 => 0, // cmap/blank: aceita
        0x4606 => {
            // FBIOPAN_DISPLAY: o fbdev sinaliza que o conteudo mudou.
            // Dispara o flush do virtio-gpu (TRANSFER+FLUSH), senao o
            // QEMU nao atualiza o scanout e a tela fica com o conteudo
            // antigo (o Xfbdev escreve no fb via mmap e nao tem outro
            // jeito de avisar o display).
            // Fase 6 item 35: com o display reivindicado, so o dono
            // (o X) pede flush.
            if !crate::drivers::vesa::fb_allowed(process::current_pid() as u32) {
                return errno(-16); // EBUSY
            }
            let _ = crate::drivers::vesa::flush();
            0
        }
        0x4607 => {
            // FB_CLAIM_DISPLAY (ORRA-privado, Fase 6 item 35): arg =
            // pid do dono (o servidor X). Quem reivindica e o
            // supervisor do desktop (/bin/xstart); o dono e o X.
            let r = crate::drivers::vesa::fb_claim(arg as u32, process::current_pid() as u32);
            if r == 0 {
                0
            } else {
                errno(r as i64)
            }
        }
        0x4609 => {
            // FB_RELEASE_DISPLAY (ORRA-privado, Fase 6 item 35):
            // libera o display (so o reivindicador atual).
            crate::drivers::vesa::fb_release(process::current_pid() as u32);
            0
        }
        0x460A => {
            // FB_OWNER_QUERY (ORRA-privado, correcao gb/gbx
            // 2026-12-08): devolve o pid do dono do display no
            // retorno (0 = livre). Sem arg; o open de /dev/fb0 nao
            // e barrado pela reivindicacao, entao qualquer processo
            // pode perguntar — e o que o despacho gb/gbx do shell
            // usa em vez do flag /tmp/.desktop-up.
            crate::drivers::vesa::fb_owner() as u64
        }
        0x460B => {
            // FB_SET_RESOLUTION (ORRA-privado, Fase 9 item 39):
            // arg = ponteiro p/ struct { u32 w, h } (8 bytes).
            // Troca o modo do display (com clamp ao teto 1920x1080
            // no driver). So com o display LIVRE: com o X no ar o
            // servidor tem o tamanho antigo mapeado e a troca por
            // baixo dele corromperia a tela — quem troca o modo e o
            // supervisor (/bin/xstart) antes de subir o X, ou um
            // teste headless com o desktop parado. Com o display
            // reivindicado devolve -EBUSY.
            if !syscall::user_range_ok(arg, 8) {
                return errno(-14);
            }
            if !crate::drivers::vesa::fb_free() {
                return errno(-16); // EBUSY
            }
            let w = r32(arg, 0);
            let h = r32(arg, 4);
            let r = crate::drivers::vesa::fb_set_resolution(w, h);
            if r == 0 {
                0
            } else {
                errno(r as i64)
            }
        }
        _ => errno(-25), // ENOTTY
    }
}

fn write_bitfield(addr: usize, off: usize, bit_off: u32, len: u32) {
    w32(addr, off, bit_off);
    w32(addr, off + 4, len);
    w32(addr, off + 8, 0); // msb_right
}

fn write_var_screeninfo(arg: usize, info: &crate::drivers::vesa::FbInfo) {
    // Zera os 160 bytes primeiro (reserved, etc.).
    unsafe { core::ptr::write_bytes(arg as *mut u8, 0, 160) };
    w32(arg, 0, info.width); // xres
    w32(arg, 4, info.height); // yres
    w32(arg, 8, info.width); // xres_virtual
    w32(arg, 12, info.height); // yres_virtual
    w32(arg, 16, 0); // xoffset
    w32(arg, 20, 0); // yoffset
    w32(arg, 24, 32); // bits_per_pixel
    w32(arg, 28, 0); // grayscale
    write_bitfield(arg, 32, 16, 8); // red
    write_bitfield(arg, 44, 8, 8); // green
    write_bitfield(arg, 56, 0, 8); // blue
    write_bitfield(arg, 68, 24, 8); // transp
    w32(arg, 80, 0); // nonstd
    w32(arg, 84, 0); // activate = FB_ACTIVATE_NOW
    w32(arg, 88, 190); // height (mm, ~1280x800)
    w32(arg, 92, 300); // width (mm)
    w32(arg, 96, 0); // accel_flags
    w32(arg, 100, 11976); // pixclock (ps, ~83.5 MHz p/ 1280x800@60)
    w32(arg, 104, 64); // left_margin
    w32(arg, 108, 64); // right_margin
    w32(arg, 112, 16); // upper_margin
    w32(arg, 116, 16); // lower_margin
    w32(arg, 120, 128); // hsync_len
    w32(arg, 124, 8); // vsync_len
    w32(arg, 128, 0); // sync
    w32(arg, 132, 0); // vmode = FB_VMODE_NONINTERLACED
    w32(arg, 136, 0); // rotate
    w32(arg, 140, 0); // colorspace
}

fn write_fix_screeninfo(arg: usize, info: &crate::drivers::vesa::FbInfo) {
    unsafe { core::ptr::write_bytes(arg as *mut u8, 0, 80) };
    // id[16] = "ORRAFB"
    let id = b"ORRAFB";
    unsafe {
        core::ptr::copy_nonoverlapping(id.as_ptr(), arg as *mut u8, id.len());
    }
    // smem_start (item 7 do roadmap, 2026-12-06): o valor VERDADEIRO.
    // No item 5 era reportado alinhado a pagina como contorno, porque
    // o mmap devolvia o endereco exato e o driver fbdev do X soma
    // smem_start % pagesize por padrao (desenhava 154 px deslocado).
    // Agora o mmap devolve a base da pagina (como o Linux) e os
    // programas somam o offset — o contorno nao e mais necessario e
    // o smem_start volta a ser o endereco real do framebuffer.
    w64(arg, 16, info.addr); // smem_start (verdadeiro)
    w32(arg, 24, info.size); // smem_len
    w32(arg, 28, 0); // type = FB_TYPE_PACKED_PIXELS
    w32(arg, 32, 0); // type_aux
    w32(arg, 36, 2); // visual = FB_VISUAL_TRUECOLOR
    w16(arg, 40, 0); // xpanstep
    w16(arg, 42, 0); // ypanstep
    w16(arg, 44, 0); // ywrapstep
    w32(arg, 48, info.pitch); // line_length
    w64(arg, 56, 0); // mmio_start
    w32(arg, 64, 0); // mmio_len
    w32(arg, 68, 0); // accel = FB_ACCEL_NONE
    w16(arg, 72, 0); // capabilities
}

pub(crate) fn ioctl_tty(fd: usize, cmd: usize, arg: usize) -> u64 {
    // Pty slave (caminho nativo, int 0x80): o termios e o grupo em
    // primeiro plano sao POR PTY (ver pty.rs), nao o global do
    // console — um TCSETS no slave do st nao pode virar o lflag do
    // console serial, nem o VINTR dele. O caminho Linux (syscall
    // 16) usa o ioctl_pty_slave e ja faz isso; aqui o fd distingue.
    let slave_ep = match unsafe { process::fd_get(fd) } {
        Some(e) if e.kind as usize == process::FD_PTY_SLAVE => Some(e.sock as usize),
        _ => None,
    };
    match cmd {
        0x5401 => {
            // TCGETS: struct termios (60 bytes, offsets verificados no host).
            // O ash do BusyBox usa-o para decidir o modo interativo.
            // Devolve o lflag ATUAL (o TCSETS o altera) — sem isso o
            // ash não percebe que entrou em modo raw.
            if !syscall::user_range_ok(arg, 60) {
                return errno(-14);
            }
            if let Some(ep) = slave_ep {
                w32(arg, 0, crate::pty::pty_iflag(ep)); // c_iflag
                w32(arg, 4, crate::pty::pty_oflag(ep)); // c_oflag
                w32(arg, 8, 0xBF); // c_cflag: B38400|CS8|CREAD
                w32(arg, 12, crate::pty::pty_lflag(ep)); // c_lflag
            } else {
                w32(arg, 0, 0x502); // c_iflag: BRKINT|ICRNL|IXON
                w32(arg, 4, 0x5); // c_oflag: OPOST|ONLCR
                w32(arg, 8, 0xBF); // c_cflag: B38400|CS8|CREAD
                w32(arg, 12, crate::tty::lflag()); // c_lflag: atual (TCSETS)
            }
            w8(arg, 16, 0); // c_line
            // c_cc[32]: VINTR=3, VQUIT=28, VERASE=127, VKILL=21, VEOF=4, VMIN=1.
            for i in 0..32 {
                w8(arg, 17 + i, 0);
            }
            let vintr = match slave_ep {
                Some(ep) => crate::pty::pty_vintr(ep),
                None => 3,
            };
            w8(arg, 17 + 0, vintr); // VINTR
            w8(arg, 17 + 1, 28); // VQUIT
            w8(arg, 17 + 2, 127); // VERASE
            w8(arg, 17 + 3, 21); // VKILL
            w8(arg, 17 + 4, 4); // VEOF
            w8(arg, 17 + 6, 1); // VMIN
            w32(arg, 52, 38400); // c_ispeed
            w32(arg, 56, 38400); // c_ospeed
            0
        }
        0x5413 => {
            // TIOCGWINSZ: {rows=25, cols=80, xpixel=0, ypixel=0}.
            if !syscall::user_range_ok(arg, 8) {
                return errno(-14);
            }
            w16(arg, 0, 25);
            w16(arg, 2, 80);
            w16(arg, 4, 0);
            w16(arg, 6, 0);
            0
        }
        0x5402 | 0x5403 | 0x5404 => {
            // TCSETS/TCSETSW/TCSETSF: lê o lflag do termios do
            // usuário (offset 12) e o aplica — no pty slave, no
            // termios DO PTY (iflag/oflag/lflag/VINTR); no console,
            // no TTY global (tty.rs). É o que põe o stdin em modo
            // raw (ICANON limpo) para o line editing do ash — sem
            // isso o `sh` interativo não lê byte a byte. TCSETSF
            // também descarta a entrada pendente (flush do buffer
            // canônico: não há o que descartar aqui — o buffer é
            // drenado pelo read).
            if !syscall::user_range_ok(arg, 60) {
                return errno(-14);
            }
            if let Some(ep) = slave_ep {
                crate::pty::pty_set_iflag(ep, r32(arg, 0));
                crate::pty::pty_set_oflag(ep, r32(arg, 4));
                crate::pty::pty_set_lflag(ep, r32(arg, 12));
                crate::pty::pty_set_vintr(ep, unsafe {
                    *(arg as *const u8).add(17)
                });
            } else {
                crate::tty::set_lflag(r32(arg, 12));
            }
            0
        }
        0x540E => {
            // TIOCSCTTY: adquirir o console como terminal controlador
            // — registra o grupo do chamador como primeiro plano
            // (comportamento Linux). Antes este braco estava rotulado
            // como "TIOCSPGRP" (errado: 0x540E e TIOCSCTTY; o
            // TIOCSPGRP e 0x5410 e caia no ENOTTY — o ash saia 2 com
            // "can't set tty process group").
            match slave_ep {
                Some(ep) => crate::pty::pty_set_fg_pgrp(ep, process::current_pgid()),
                None => crate::tty::set_fg_pgrp(process::current_pgid()),
            }
            0
        }
        0x540F => {
            // TIOCGPGRP: devolve o grupo em primeiro plano (o
            // registrado, ou o grupo do chamador se nao ha nenhum).
            // Antes devolvia o pid do processo — o setjobctl do ash
            // comparava com o getpgrp e o loop nao fazia sentido.
            if !syscall::user_range_ok(arg, 4) {
                return errno(-14);
            }
            let fg = match slave_ep {
                Some(ep) => crate::pty::pty_fg_pgrp(ep),
                None => crate::tty::fg_pgrp(),
            };
            w32(arg, 0, fg as u32);
            0
        }
        0x5410 => {
            // TIOCSPGRP: poe o grupo em primeiro plano (arg = *int).
            if !syscall::user_range_ok(arg, 4) {
                return errno(-14);
            }
            let p = r32(arg, 0) as usize;
            match slave_ep {
                Some(ep) => crate::pty::pty_set_fg_pgrp(ep, p),
                None => crate::tty::set_fg_pgrp(p),
            }
            0
        }
        0x541B => {
            // FIONREAD: bytes disponiveis no stdin (0 ou 1).
            if !syscall::user_range_ok(arg, 4) {
                return errno(-14);
            }
            w32(arg, 0, if keyboard::keyboard_available() { 1 } else { 0 });
            0
        }
        _ => errno(-25), // ENOTTY
    }
}

// --- readv/writev, pread/pwrite, sendfile ---

fn do_readv(fd: usize, iov_addr: usize, iovcnt: usize) -> u64 {
    if iovcnt == 0 || iovcnt > 16 {
        return errno(-22);
    }
    if !syscall::user_range_ok(iov_addr, iovcnt * 16) {
        return errno(-14);
    }
    let mut total = 0usize;
    for i in 0..iovcnt {
        let base = match syscall::user_ptr_read(iov_addr + i * 16) {
            Some(b) => b,
            None => return errno(-14),
        };
        let len = match syscall::user_ptr_read(iov_addr + i * 16 + 8) {
            Some(l) => l,
            None => return errno(-14),
        };
        if len == 0 {
            continue;
        }
        let n = syscall::do_read(fd, base, len);
        if n as isize <= 0 && (n as i64) < 0 {
            if total > 0 {
                break;
            }
            return n as u64;
        }
        total += n;
        if n < len {
            break;
        }
    }
    total as u64
}

fn do_writev(fd: usize, iov_addr: usize, iovcnt: usize) -> u64 {
    if iovcnt == 0 || iovcnt > 16 {
        return errno(-22);
    }
    if !syscall::user_range_ok(iov_addr, iovcnt * 16) {
        return errno(-14);
    }
    let mut total = 0usize;
    for i in 0..iovcnt {
        let base = match syscall::user_ptr_read(iov_addr + i * 16) {
            Some(b) => b,
            None => return errno(-14),
        };
        let len = match syscall::user_ptr_read(iov_addr + i * 16 + 8) {
            Some(l) => l,
            None => return errno(-14),
        };
        if len == 0 {
            continue;
        }
        let n = syscall::do_write(fd, base, len);
        if (n as i64) < 0 {
            if total > 0 {
                break;
            }
            return n as u64;
        }
        total += n;
        if n < len {
            break;
        }
    }
    total as u64
}

/// pread/pwrite: posiciona com lseek, opera, restaura o offset.
fn do_pread_pwrite(fd: usize, buf: usize, count: usize, off: usize, is_write: bool) -> u64 {
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9),
    };
    if entry.kind as usize != process::FD_FILE
        && entry.kind as usize != process::FD_MEMPOOL
        && entry.kind as usize != process::FD_BLK
        && entry.kind as usize != process::FD_USBBLK
        && entry.kind as usize != process::FD_EXT2
        && entry.kind as usize != process::FD_TMP
    {
        return errno(-29); // ESPIPE
    }
    let saved = entry.off as usize;
    let pos = syscall::do_lseek(fd, off, 0);
    if (pos as i64) < 0 {
        return pos as u64;
    }
    let n = if is_write {
        // pwrite ignora O_APPEND (Linux) — escreve no offset dado.
        syscall::do_write_noappend(fd, buf, count)
    } else {
        syscall::do_read(fd, buf, count)
    };
    let _ = syscall::do_lseek(fd, saved, 0);
    n as u64
}

/// Variante de do_pread_pwrite p/ buffer de kernel (ex.: sendfile).
/// Mesma semantica, mas usa as variantes _buf/_kbuf que nao validam
/// o buffer como ponteiro de usuario. Nunca chamar com ponteiro
/// vindo do userland sem validar antes.
fn do_pread_pwrite_kbuf(fd: usize, buf: usize, count: usize, off: usize, is_write: bool) -> u64 {
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9),
    };
    if entry.kind as usize != process::FD_FILE
        && entry.kind as usize != process::FD_MEMPOOL
        && entry.kind as usize != process::FD_BLK
        && entry.kind as usize != process::FD_USBBLK
        && entry.kind as usize != process::FD_EXT2
        && entry.kind as usize != process::FD_TMP
    {
        return errno(-29); // ESPIPE
    }
    let saved = entry.off as usize;
    let pos = syscall::do_lseek(fd, off, 0);
    if (pos as i64) < 0 {
        return pos as u64;
    }
    let n = if is_write {
        syscall::do_write_noappend_kbuf(fd, buf, count)
    } else {
        syscall::do_read_buf(fd, buf, count)
    };
    let _ = syscall::do_lseek(fd, saved, 0);
    n as u64
}

fn do_sendfile(out_fd: usize, in_fd: usize, offset_addr: usize, count: usize) -> u64 {
    // Buffer de 512 bytes (era 4096): o do_read chamado abaixo tambem
    // tinha um buffer de 4096 na stack — os dois juntos estouravam a
    // stack de kernel de 8 KB (mesma classe do bug do ptyio, 2026-12-04).
    let mut buf = [0u8; 512];
    let mut total = 0usize;
    let mut off: Option<usize> = None;
    if offset_addr != 0 {
        if !syscall::user_range_ok(offset_addr, 8) {
            return errno(-14);
        }
        off = Some(unsafe { *(offset_addr as *const usize) });
    }
    // BUG (2026-12-08, item 22/dpkg-deb): o buffer `buf` e da stack
    // do kernel. As versoes do_read/do_write_noappend validam o
    // buffer com user_range_ok e rejeitam endereco de kernel com
    // EFAULT — o sendfile voltava 0 (como EOF) e o tar morria com
    // "short read" (bb_copyfd_exact_size) e o filho unxz/gunzip com
    // "Broken pipe". Por isso usa as variantes _buf/_kbuf, que nao
    // validam o buffer (so p/ buffer de kernel, nunca p/ userland).
    while total < count {
        let want = core::cmp::min(512, count - total);
        let n = match off {
            Some(o) => {
                let r = do_pread_pwrite_kbuf(in_fd, buf.as_mut_ptr() as usize, want, o + total, false);
                r as usize
            }
            None => syscall::do_read_buf(in_fd, buf.as_mut_ptr() as usize, want),
        };
        if (n as i64) <= 0 {
            break;
        }
        // sendfile gerencia o offset sozinho (o out_fd avancando) —
        // nao aplica O_APPEND (comportamento antigo preservado).
        let w = syscall::do_write_noappend_kbuf(out_fd, buf.as_ptr() as usize, n);
        if (w as i64) <= 0 {
            break;
        }
        total += w;
        if w < n {
            break;
        }
    }
    if let Some(o) = off {
        if total > 0 {
            unsafe {
                *(offset_addr as *mut usize) = o + total;
            }
        }
    }
    total as u64
}

// --- select/poll (via do_poll nativo) ---

fn fd_isset(set_addr: usize, fd: usize) -> bool {
    if set_addr == 0 || fd >= 1024 {
        return false;
    }
    let byte = unsafe { *((set_addr + fd / 8) as *const u8) };
    byte & (1u8 << (fd % 8)) != 0
}

fn fd_set_bit(set_addr: usize, fd: usize) {
    if set_addr == 0 || fd >= 1024 {
        return;
    }
    unsafe {
        let p = (set_addr + fd / 8) as *mut u8;
        *p |= 1u8 << (fd % 8);
    }
}

/// select(nfds, readfds, writefds, exceptfds, timeout_ms).
/// timeout_ms = usize::MAX significa "sem timeout" (limitado a 60 s).
fn do_select_linux(
    nfds: usize,
    readfds: usize,
    writefds: usize,
    exceptfds: usize,
    timeout_ms: usize,
) -> u64 {
    if nfds > 64 {
        return errno(-22);
    }
    if readfds != 0 && !syscall::user_range_ok(readfds, 128) {
        return errno(-14);
    }
    if writefds != 0 && !syscall::user_range_ok(writefds, 128) {
        return errno(-14);
    }
    if exceptfds != 0 && !syscall::user_range_ok(exceptfds, 128) {
        return errno(-14);
    }
    // pollfd {fd:i32, events:i16, revents:i16} na stack do kernel.
    let mut pfds: [u64; 64] = [0; 64];
    let mut n = 0usize;
    let mut want_w: [bool; 64] = [false; 64];
    let mut want_r: [bool; 64] = [false; 64];
    for fd in 0..nfds {
        let want_read = fd_isset(readfds, fd);
        let want_write = fd_isset(writefds, fd);
        if !want_read && !want_write {
            continue;
        }
        // BUG (2026-12-04, digitação no st): o events só tinha
        // POLLIN (1) — mesmo com o fd em writefds, o poll nunca
        // testava POLLOUT. O st, em ttywriteraw(), faz pselect com
        // o pty master em readfds E writefds esperando ele ficar
        // gravável; sem POLLOUT o pselect voltava sempre 0 e o st
        // girava para sempre sem escrever as teclas. Agora o events
        // leva POLLIN (se em readfds) e/ou POLLOUT (se em writefds).
        let mut ev: u64 = 0;
        if want_read {
            ev |= 1; // POLLIN
        }
        if want_write {
            ev |= 4; // POLLOUT
        }
        pfds[n] = (fd as u64) | (ev << 32);
        want_r[n] = want_read;
        want_w[n] = want_write;
        n += 1;
    }
    let ms = if timeout_ms == usize::MAX {
        60000
    } else {
        core::cmp::min(timeout_ms, 60000)
    };
    let ready = if n > 0 {
        // pfds[] esta na stack do kernel (ver do_poll_inner): nao
        // passa pelo `do_poll` (que validaria o endereco como se
        // fosse de usuario e daria EFAULT — item 7).
        syscall::do_poll_inner(pfds.as_ptr() as usize, n, ms)
    } else if ms > 0 {
        // Nada para vigiar: so espera o timeout.
        for _ in 0..(ms / 10 + 1) {
            unsafe {
                process::scheduler();
            }
        }
        0
    } else {
        0
    };
    // Reconstrói os fd_sets com os fds prontos.
    if readfds != 0 {
        for i in 0..128 {
            unsafe {
                *((readfds + i) as *mut u8) = 0;
            }
        }
    }
    if writefds != 0 {
        for i in 0..128 {
            unsafe {
                *((writefds + i) as *mut u8) = 0;
            }
        }
    }
    if exceptfds != 0 {
        for i in 0..128 {
            unsafe {
                *((exceptfds + i) as *mut u8) = 0;
            }
        }
    }
    let mut count = 0usize;
    for i in 0..n {
        let fd = (pfds[i] & 0xFFFF_FFFF) as usize;
        let revents = ((pfds[i] >> 48) & 0xFFFF) as u16;
        // BUG (2026-12-04): o ramo antigo testava fd_isset(writefds)
        // DEPOIS de zerar o writefds (sempre falso) e só tratava o
        // caso write-only — um fd em readfds E writefds nunca tinha
        // o bit de escrita restaurado, mesmo com POLLOUT no revents.
        // Agora usa os flags salvos (want_r/want_w) e conta o fd uma
        // só vez, pronto p/ leitura e/ou escrita.
        let mut ready = false;
        if want_r[i] && (revents & 1) != 0 {
            fd_set_bit(readfds, fd);
            ready = true;
        }
        if want_w[i] && (revents & 4) != 0 {
            fd_set_bit(writefds, fd);
            ready = true;
        }
        if want_w[i] && !want_r[i] {
            // Escrita pura: pronto se o fd for valido (comportamento
            // antigo — o poll nao reporta POLLOUT p/ fd nao-socket).
            if unsafe { process::fd_get(fd) }.is_some() {
                fd_set_bit(writefds, fd);
                ready = true;
            }
        }
        if ready {
            count += 1;
        }
    }
    let _ = ready;
    count as u64
}

// --- processos: fork/clone/execve (Linux) ---

/// fork/clone/vfork pelo caminho `syscall`: usa o frame salvo pelo
/// stub (star::linux_frame) e o contexto de retorno (star::user_ret_ctx).
fn do_fork_linux(child_stack: Option<usize>) -> u64 {
    let frame = unsafe { &*star::user_frame() };
    let ctx = star::user_ret_ctx();
    match unsafe { process::fork_current(frame, &ctx, child_stack, false, false) } {
        0 => errno(-12),
        pid => pid as u64,
    }
}

/// fork com namespaces novos p/ o filho (clone CLONE_NEWUTS/NEWNS,
/// Fase 8 item 34). Exige CAP_SYS_ADMIN (a regra do unshare). Os
/// namespaces sao pre-alocados ANTES do fork (falha limpa: ENOMEM
/// sem criar processo); apos o fork o filho os adota e solta as
/// refs compartilhadas que o fork_current deu a ele.
fn do_fork_linux_ns(child_stack: Option<usize>, new_uts: bool, new_mount: bool) -> u64 {
    if !new_uts && !new_mount {
        return do_fork_linux(child_stack);
    }
    if !crate::caps::capable(crate::caps::CAP_SYS_ADMIN) {
        return errno(-1);
    }
    let (pre_uts, pre_mount) = crate::namespaces::prealloc_for_clone(new_uts, new_mount);
    if (new_uts && pre_uts == crate::namespaces::NS_NONE)
        || (new_mount && pre_mount == crate::namespaces::NS_NONE)
    {
        return errno(-12);
    }
    let frame = unsafe { &*star::user_frame() };
    let ctx = star::user_ret_ctx();
    match unsafe { process::fork_current(frame, &ctx, child_stack, false, false) } {
        0 => {
            if pre_uts != crate::namespaces::NS_NONE {
                crate::namespaces::release_uts(pre_uts);
            }
            if pre_mount != crate::namespaces::NS_NONE {
                crate::namespaces::release_mount(pre_mount);
            }
            errno(-12)
        }
        pid => {
            crate::namespaces::adopt_preallocated(pid, pre_uts, pre_mount);
            pid as u64
        }
    }
}

/// clone de thread real (CLONE_VM, ex.: pthread_create): a1=flags,
/// a2=stack, a3=parent_tidptr, a4=child_tidptr, a5=tls.
///
/// PEGADINHA da ABI x86-64 (man 2 clone): os dois ultimos args do
/// clone chegam TROCADOS em relacao a ordem "logica" — r10 (a4) e o
/// child_tidptr e r8 (a5) e o tls (o `__clone` do musl desassemblado
/// confirma). Tratar a4 como tls fazia o kernel guardar o ponteiro
/// do TLS como clear_tid: o `__thread_list_lock` do musl nunca era
/// zerado na morte da thread e a main travava em
/// pthread_create -> __tl_lock -> __wait, sem nunca criar a RunLoop.
fn do_clone_thread(flags: usize, stack: usize, parent_tidptr: usize, child_tidptr: usize, tls: usize) -> u64 {
    let frame = unsafe { &*star::user_frame() };
    let ctx = star::user_ret_ctx();
    let st = if stack != 0 { Some(stack) } else { None };
    match unsafe {
        process::fork_thread(frame, &ctx, st, tls, parent_tidptr, child_tidptr, flags)
    } {
        0 => errno(-12),
        pid => pid as u64,
    }
}

/// execve Linux: resolve links (/bin/sh -> /bin/busybox), carrega o
/// ELF e registra o alvo para o stub fazer sysret para ele.
/// Retorna 0 em sucesso (nunca observado — o processo recomeça).
/// Checa X p/ o execve (Fase 8 item 23): o arquivo tem que ser
/// regular e executavel p/ o usuario (bit X p/ dono/grupo/outro;
/// root passa sempre). Diretorio -> EACCES. Devolve 0 ou o errno
/// (EACCES). O execve_load tem o mesmo check como backstop (la a
/// falha vira ENOENT — ver syscall.rs).
fn execve_x_check(apath: &str) -> u64 {
    let (mode, uid, gid) = file_owner_ids(apath);
    if mode & 0o170000 == 0o040000 {
        return errno(-13); // EACCES (diretorio)
    }
    if !process::perm_ok(mode, uid, gid, 0o1) {
        return errno(-13); // EACCES (sem bit X p/ o usuario)
    }
    0
}

/// Trava `execve_arg_lock`: serializa com os outros execves (os
/// buffers de argv/envp sao estaticos e compartilhados — ver o
/// comentario na trava em syscall.rs); o caminho vai p/ um buffer
/// local (nao o estatico do user_path_str).
fn do_execve_linux(path_addr: usize, argv_addr: usize, envp_addr: usize) -> u64 {
    syscall::execve_arg_lock();
    let r = do_execve_linux_inner(path_addr, argv_addr, envp_addr);
    syscall::execve_arg_unlock();
    r
}

fn do_execve_linux_inner(path_addr: usize, argv_addr: usize, envp_addr: usize) -> u64 {
    // Caminho p/ buffer local (nao o estatico do user_path_str).
    let (path_buf, path_len) = match syscall::user_path_owned(path_addr) {
        Some(t) => t,
        None => {
            return errno(-14);
        }
    };
    let path = match core::str::from_utf8(&path_buf[..path_len]) {
        Ok(s) => s,
        Err(_) => {
            return errno(-14);
        }
    };
    let node = resolve_path(path, true);
    let mut ap = [0u8; 256];
    // /home (ext2) nao tem caminho reverso no no (o inode nao
    // guarda o nome; o node_abs_path retorna 0): usa o proprio
    // caminho dado pelo usuario (abs_str resolve relativo p/ o
    // cwd). O loader le o arquivo da VFS (ElfSource em elf.rs,
    // streaming, sem teto de tamanho) — e o que permite executar
    // um binario instalado pelo pkg em /home/bin (Fase 8 item 22).
    // /tmp e /var (tmpfs — Fase 8 item 23, shebang em /tmp): o
    // resolve_path nao conhece subcaminhos do tmpfs (o no do
    // arquivo nao existe no VfsNode) — sem este ramo o
    // node_abs_path devolve 0 e o execve falha com ENOENT mesmo
    // com o arquivo existindo e legivel (o loader e o x-check ja
    // conhecem o tmpfs). Usa o caminho absoluto do usuario, como
    // o ramo ext2. Prova: `chmod +x /tmp/shebang-test.sh` +
    // exec dava `/bin/sh: /tmp/shebang-test.sh: not found` (127)
    // com o arquivo la (sonda probe-tmp.py, -q4).
    let apath: &str = match node {
        VfsNode::Ext2(_) => match abs_str(path, &mut ap) {
            Some(s) => s,
            None => return errno(-2),
        },
        _ => {
            if let Some(abs) = abs_str(path, &mut ap) {
                if is_tmpfs_path(abs) {
                    abs
                } else {
                    let n = node_abs_path(node, &mut ap);
                    if n == 0 {
                        return errno(-2);
                    }
                    match core::str::from_utf8(&ap[..n]) {
                        Ok(s) => s,
                        Err(_) => return errno(-2),
                    }
                }
            } else {
                return errno(-2);
            }
        }
    };
    let (argv, argc) = match syscall::copy_user_vec(argv_addr, 0) {
        Some(t) => t,
        None => {
            return errno(-14);
        }
    };
    let (envp, envc) = match syscall::copy_user_vec(envp_addr, 1) {
        Some(t) => t,
        None => {
            return errno(-14);
        }
    };
    // Check de execucao (Fase 8 item 23): sem bit X p/ o usuario,
    // EACCES — antes qualquer arquivo legivel era "executavel".
    let xc = execve_x_check(apath);
    if xc != 0 {
        return xc;
    }
    let mut argv_refs: [&[u8]; 64] = [&[]; 64];
    for i in 0..argc {
        argv_refs[i] = argv[i];
    }
    let mut envp_refs: [&[u8]; 64] = [&[]; 64];
    for i in 0..envc {
        envp_refs[i] = envp[i];
    }
    crate::drivers::vesa::set_boot_stage(apath);
    let (entry, rsp) = match syscall::execve_load(apath, &argv_refs[..argc], &envp_refs[..envc]) {
        Some(t) => t,
        None => {
            return errno(-2);
        }
    };
    star::set_execve_target(entry, rsp);
    0
}

/// execveat(dirfd, path, argv, envp, flags): resolve o caminho
/// (relativo ao dirfd/cwd) e executa como o execve.
/// Idem `do_execve_linux` (trava + caminho em buffer local).
fn do_execveat_linux(
    dirfd: usize,
    path_addr: usize,
    argv_addr: usize,
    envp_addr: usize,
    flags: usize,
) -> u64 {
    syscall::execve_arg_lock();
    let r = do_execveat_linux_inner(dirfd, path_addr, argv_addr, envp_addr, flags);
    syscall::execve_arg_unlock();
    r
}

fn do_execveat_linux_inner(
    dirfd: usize,
    path_addr: usize,
    argv_addr: usize,
    envp_addr: usize,
    flags: usize,
) -> u64 {
    if flags & 0x1000 != 0 {
        return errno(-38); // AT_EMPTY_PATH: nao suportado
    }
    // Caminho p/ buffer local (nao o estatico do user_path_str).
    let (path_buf, path_len) = match syscall::user_path_owned(path_addr) {
        Some(t) => t,
        None => return errno(-14),
    };
    let path = match core::str::from_utf8(&path_buf[..path_len]) {
        Ok(s) => s,
        Err(_) => return errno(-14),
    };
    let abs_path: [u8; 256];
    let abs_len: usize;
    let mut tmp = [0u8; 256];
    if path.as_bytes().first() == Some(&b'/') || dirfd == AT_FDCWD {
        let b = path.as_bytes();
        let n = core::cmp::min(b.len(), 255);
        tmp[..n].copy_from_slice(&b[..n]);
        abs_len = n;
    } else {
        let entry = match unsafe { process::fd_get(dirfd) } {
            Some(e) => e,
            None => return errno(-9),
        };
        if entry.kind as usize != process::FD_DIR {
            return errno(-20);
        }
        let mut base = [0u8; 256];
        let blen = dir_key_path(entry.sock, &mut base);
        if blen == 0 {
            return errno(-2);
        }
        let b = &base[..blen];
        let p = path.as_bytes();
        let n = core::cmp::min(b.len() + 1 + p.len(), 255);
        tmp[..b.len()].copy_from_slice(b);
        tmp[b.len()] = b'/';
        tmp[b.len() + 1..n].copy_from_slice(&p[..n - b.len() - 1]);
        abs_len = n;
    }
    abs_path = tmp;
    let s = match core::str::from_utf8(&abs_path[..abs_len]) {
        Ok(s) => s,
        Err(_) => return errno(-2),
    };
    // Reaproveita o execve: escreve o caminho absoluto num buffer
    // estatico e chama o helper com o endereco dele. Como o helper le
    // o caminho do userland, usamos o buffer do proprio syscall.rs
    // (user_path_str) — mais simples: chama a logica direta aqui.
    let node = resolve_path(s, true);
    let mut ap = [0u8; 256];
    // /home (ext2): sem caminho reverso no no — usa o `s`
    // absoluto ja calculado acima (ver do_execve_linux).
    // /tmp e /var (tmpfs — Fase 8 item 23, shebang em /tmp):
    // mesmo motivo do do_execve_linux (o resolve_path nao
    // conhece subcaminhos do tmpfs; sem este ramo o execve de
    // um arquivo do tmpfs falha com ENOENT).
    let apath: &str = match node {
        VfsNode::Ext2(_) => s,
        _ if is_tmpfs_path(s) => s,
        _ => {
            let n = node_abs_path(node, &mut ap);
            if n == 0 {
                return errno(-2);
            }
            match core::str::from_utf8(&ap[..n]) {
                Ok(s2) => s2,
                Err(_) => return errno(-2),
            }
        }
    };
    // Check de execucao (Fase 8 item 23) — ver do_execve_linux.
    let xc = execve_x_check(apath);
    if xc != 0 {
        return xc;
    }
    let (argv, argc) = match syscall::copy_user_vec(argv_addr, 0) {
        Some(t) => t,
        None => return errno(-14),
    };
    let (envp, envc) = match syscall::copy_user_vec(envp_addr, 1) {
        Some(t) => t,
        None => return errno(-14),
    };
    let mut argv_refs: [&[u8]; 64] = [&[]; 64];
    for i in 0..argc {
        argv_refs[i] = argv[i];
    }
    let mut envp_refs: [&[u8]; 64] = [&[]; 64];
    for i in 0..envc {
        envp_refs[i] = envp[i];
    }
    let (entry, rsp) = match syscall::execve_load(apath, &argv_refs[..argc], &envp_refs[..envc]) {
        Some(t) => t,
        None => return errno(-2),
    };
    star::set_execve_target(entry, rsp);
    0
}

// --- getrandom (xorshift, sem RNG de hardware) ---

static mut RNG_STATE: u64 = 0x9E3779B97F4A7C15;

fn do_getrandom(buf: usize, len: usize) -> u64 {
    if len == 0 {
        return 0;
    }
    if len > 4096 || !syscall::user_range_ok(buf, len) {
        return errno(-14);
    }
    let dst = unsafe { core::slice::from_raw_parts_mut(buf as *mut u8, len) };
    syscall::fill_random(dst);
    len as u64
}

// --- statx (256 bytes) ---

/// chmod(path, mode): em /tmp/ atualiza o modo do diretorio
/// registrado (o X precisa do 01777 em /tmp/.X11-unix); fora de
/// /tmp/ e no-op de sucesso (o FS e somente-leitura, mas o chmod e
/// best-effort p/ a maioria dos programas). Retorna 0.
fn do_chmod_path(path: &str, mode: u32) -> u64 {
    let mut abuf = [0u8; 256];
    let path = match abs_str(path, &mut abuf) {
        Some(s) => s,
        None => return errno(-2),
    };
    // /home (ext2): chmod de verdade no inode.
    if path == "/home" || path.starts_with("/home/") {
        if !crate::ext2::mounted() {
            return errno(-2);
        }
        return match crate::ext2::lookup_path(path) {
            Ok(ino) => {
                // chmod: so o dono ou o root (Fase 8 item 23).
                match crate::ext2::stat_ino(ino) {
                    Ok(i) if !owner_ok(i.uid as u32) => return errno(-1), // EPERM
                    Ok(_) => {}
                    Err(e) => return errno(e as i64),
                }
                match crate::ext2::chmod(ino, mode as u16) {
                    Ok(()) => 0,
                    Err(e) => errno(e as i64),
                }
            }
            Err(e) => errno(e as i64),
        };
    }
    // /tmp (tmpfs, item 13): chmod de verdade no no (arquivo ou
    // diretorio). Antes so o modo de diretorio era guardado — e o
    // chmod sempre retornava 0, mesmo p/ caminho inexistente.
    if path == "/tmp" || path.starts_with("/tmp/") {
        let rel = path.strip_prefix("/tmp/").unwrap_or("");
        return tmp_chmod_checked(rel, mode);
    }
    // /var vive no tmpfs como "var/..." (Fase 8 item 23).
    if path == "/var" {
        return 0; // chmod no /var em si: no-op
    }
    if let Some(name) = path.strip_prefix("/var/") {
        let mut rbuf = [0u8; 256];
        return match var_rel(name, &mut rbuf) {
            Some(rel) => tmp_chmod_checked(rel, mode),
            None => errno(-2),
        };
    }
    0
}

/// chown(path, uid, gid) e lchown (Fase 8 item 23): de verdade, so
/// o root. uid/gid = u32::MAX significa "nao muda" (o -1 do
/// chown(2)). Fora dos FS gravaveis: no-op (somente-leitura).
fn do_chown_path(path: &str, uid: u32, gid: u32) -> u64 {
    if process::current_euid() != 0 {
        return errno(-1); // EPERM
    }
    let mut abuf = [0u8; 256];
    let path = match abs_str(path, &mut abuf) {
        Some(s) => s,
        None => return errno(-2),
    };
    if path == "/home" || path.starts_with("/home/") {
        if !crate::ext2::mounted() {
            return errno(-2);
        }
        return match crate::ext2::lookup_path(path) {
            Ok(ino) => match crate::ext2::chown(ino, uid, gid) {
                Ok(()) => 0,
                Err(e) => errno(e as i64),
            },
            Err(e) => errno(e as i64),
        };
    }
    if path == "/tmp" || path.starts_with("/tmp/") {
        let rel = path.strip_prefix("/tmp/").unwrap_or("");
        return tmp_chown_checked(rel, uid, gid);
    }
    if path == "/var" {
        return 0; // chown no /var em si: no-op
    }
    if let Some(name) = path.strip_prefix("/var/") {
        let mut rbuf = [0u8; 256];
        return match var_rel(name, &mut rbuf) {
            Some(rel) => tmp_chown_checked(rel, uid, gid),
            None => errno(-2),
        };
    }
    0
}

fn do_statx(dirfd: usize, path_addr: usize, flags: usize, buf: usize) -> u64 {
    let _ = dirfd;
    // Item 32: AT_SYMLINK_NOFOLLOW (0x100) — o `stat` do coreutils
    // usa statx e sem isso o lstat de um link seguia o alvo.
    let follow = flags & 0x100 == 0;
    let path = match syscall::user_path_str(path_addr) {
        Some(p) => p,
        None => return errno(-14),
    };
    let mut abuf = [0u8; 256];
    let path = match abs_str(path, &mut abuf) {
        Some(s) => s,
        None => return errno(-2),
    };
    if !syscall::user_range_ok(buf, 256) {
        return errno(-14);
    }
    // /tmp/ (tmpfs, item 13): arvore de arquivos e diretorios.
    // O statx do musl cai aqui; sem isso o X via o diretorio com
    // modo errado / ENOENT e imprimia o erro do _XSERVTransmkdir
    // a cada boot (2026-12-04).
    if path == "/tmp" || path.starts_with("/tmp/") {
        let rel = path.strip_prefix("/tmp/").unwrap_or("");
        let (size, mode, is_dir, ino, atime, mtime) = match stat_tmp_info(rel, follow) {
            Some(v) => v,
            None => return errno(-2),
        };
        for i in 0..256 {
            w8(buf, i, 0);
        }
        w32(buf, 0, 0x7FF);
        w32(buf, 4, 4096);
        w32(buf, 16, if is_dir { 2 } else { 1 });
        w32(buf, 20, 0);
        w32(buf, 24, 0);
        w16(buf, 28, mode as u16);
        w64(buf, 32, ino);
        w64(buf, 40, size as u64);
        w64(buf, 48, ((size + 511) / 512) as u64);
        w64(buf, 64, atime as u64); // stx_atime.sec
        w64(buf, 80, mtime as u64); // stx_mtime.sec
        w64(buf, 96, mtime as u64); // stx_ctime.sec (ctime = mtime)
        w64(buf, 112, atime as u64); // stx_btime.sec
        return 0;
    }
    let node = resolve_path(path, follow);
    let (size, mode, ino, is_dir) = match node {
        VfsNode::File(i) => {
            let f = &initramfs::FILES[i];
            let mode = initramfs_file_mode(f.path, f.data);
            (f.data.len(), mode, (i + 1) as u64, false)
        }
        VfsNode::Dir(d) => (4096, 0o040755, 100 + d as u64, true),
        VfsNode::DevNull => (0, 0o020666, 300, false),
        VfsNode::DevUrandom => (0, 0o020666, 309, false),
        VfsNode::DevRandom => (0, 0o020666, 310, false),
        VfsNode::DevFb0 => (0, 0o020600, 301, false),
        VfsNode::DevBlk => (
            crate::block::capacity_bytes() as usize,
            0o060600,
            302,
            false,
        ),
        VfsNode::DevUsbBlk => (
            crate::drivers::xhci::usbblk_capacity_bytes() as usize,
            0o060600,
            308,
            false,
        ),
        VfsNode::DevKernel => (
            crate::kernelimg::total_size() as usize,
            0o020600,
            311,
            false,
        ),
        VfsNode::DevUsbPart(n) => (
            crate::mbr::partition(crate::mbr::Disk::Usb, n)
                .map(|p| p.size_bytes() as usize)
                .unwrap_or(0),
            0o060600,
            320 + n as u64,
            false,
        ),
        VfsNode::DevBlkPart(n) => (
            crate::mbr::partition(crate::mbr::Disk::Vda, n)
                .map(|p| p.size_bytes() as usize)
                .unwrap_or(0),
            0o060600,
            330 + n as u64,
            false,
        ),
        VfsNode::DevSnd => (0, 0o020666, 303, false), // 0666 (item 23): o audiod da sessao abre o /dev/dsp
        VfsNode::DevUsb => (0, 0o020666, 307, false), // 0666 (item 23): HID legivel p/ qualquer usuario local
        VfsNode::DevDri => (0, 0o020660, 305, false),
        VfsNode::DevDriRender => (0, 0o020666, 306, false), // 0666 (item 23): o no de render e do usuario logado (o card0 continua 0660 — so o X, root, faz modeset)
        VfsNode::SysFile(i) => {
            let data = sys_content(i);
            (data.len(), 0o100444, 600 + i as u64, false)
        }
        VfsNode::DevTty0 => (0, 0o020600, 302, false),
        VfsNode::DevInputEvent0 => (0, 0o020600, 303, false),
        VfsNode::DevInputEvent1 => (0, 0o020600, 307, false),
        VfsNode::DevPtmx => (0, 0o020666, 304, false),
        VfsNode::DevPts(n) => (0, 0o020666, 310 + n as u64, false), // 0666 (item 23): ver stat_path
        VfsNode::ProcSelfExe => (0, 0o100755, 1, false),
        VfsNode::ProcFile(k) => (0, 0o100444, procfs::root_file_ino(k), false),
        VfsNode::ProcPid(pid, kind) => {
            let pid = pid as usize;
            match kind {
                procfs::PP_DIR => (4096, 0o040555, procfs::pid_dir_ino(pid), true),
                procfs::PP_FD => (4096, 0o040555, procfs::pid_fd_dir_ino(pid), true),
                // statx sempre segue: exe vira o arquivo, cwd o
                // diretorio, o resto arquivo gerado de tamanho 0.
                procfs::PP_EXE => (0, 0o100755, procfs::pid_file_ino(pid, kind), false),
                procfs::PP_CWD => (4096, 0o040755, procfs::pid_file_ino(pid, kind), true),
                _ => (0, 0o100444, procfs::pid_file_ino(pid, kind), false),
            }
        }
        VfsNode::ProcPidFd(pid, fd) => (
            0,
            0o120777,
            procfs::pid_fd_ino(pid as usize, fd as usize),
            false,
        ),
        // statx sempre segue: /proc/self vira o diretorio do pid.
        VfsNode::ProcSelf => (
            4096,
            0o040555,
            procfs::pid_dir_ino(process::current_pid()),
            true,
        ),
        VfsNode::SysDynDir(k, a) => (4096, 0o040555, sysfs::sys_dir_ino(k, a), true),
        VfsNode::SysDynFile(id) => (4096, 0o100444, sysfs::sys_file_ino(id), false),
        VfsNode::Link(i) => (initramfs::LINKS[i].1.len(), 0o120777, 200 + i as u64, false),
        VfsNode::Ext2(ino) => match crate::ext2::stat_ino(ino) {
            Ok(inode) => (
                inode.size as usize,
                inode.mode as u32,
                ino as u64,
                inode.mode & 0o170000 == 0o040000,
            ),
            Err(e) => return errno(e as i64),
        },
        VfsNode::NotFound => return errno(-2),
    };
    let _ = is_dir;
    for i in 0..256 {
        w8(buf, i, 0);
    }
    w32(buf, 0, 0x7FF); // stx_mask: STATX_BASIC_STATS
    w32(buf, 4, 4096); // stx_blksize
    w32(buf, 16, if is_dir { 2 } else { 1 }); // stx_nlink
    w32(buf, 20, 0); // uid
    w32(buf, 24, 0); // gid
    w16(buf, 28, mode as u16);
    w64(buf, 32, ino);
    w64(buf, 40, size as u64);
    w64(buf, 48, ((size + 511) / 512) as u64);
    // Tempos reais p/ ext2 (o resto fica em zero, como antes).
    if let VfsNode::Ext2(eino) = node {
        if let Ok(inode) = crate::ext2::stat_ino(eino) {
            w64(buf, 64, inode.atime as u64);
            w64(buf, 80, inode.mtime as u64);
            w64(buf, 96, inode.ctime as u64);
            w64(buf, 112, inode.ctime as u64);
        }
    }
    0
}

/// Resolve de /proc/... (Fase 6 item 29). `s` comeca com "/proc/".
/// Devolve None quando o caminho nao e um caminho /proc valido
/// (o chamador transforma em NotFound). O `follow` so importa p/
/// /proc/self: sem follow e o link ProcSelf; com follow, o
/// diretorio do pid do chamador.
fn resolve_proc(s: &str, follow: bool) -> Option<VfsNode> {
    let rest = &s["/proc/".len()..];
    // /proc/self/exe: caminho legado testado (ProcSelfExe) — o
    // stat/readlink/open dele ja existem e continuam iguais.
    if rest == "self/exe" {
        return Some(VfsNode::ProcSelfExe);
    }
    // /proc/self[/...]
    if rest == "self" {
        return Some(if follow {
            VfsNode::ProcPid(process::current_pid() as u16, procfs::PP_DIR)
        } else {
            VfsNode::ProcSelf
        });
    }
    if let Some(f) = rest.strip_prefix("self/") {
        return resolve_proc_tail(process::current_pid(), f);
    }
    // /proc/<pid>[/...] ou /proc/<arquivo da raiz>.
    let (first, tail) = match rest.split_once('/') {
        Some((a, b)) => (a, Some(b)),
        None => (rest, None),
    };
    if !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit()) {
        let pid: usize = first.parse().ok()?;
        if !procfs::pid_exists(pid) {
            return Some(VfsNode::NotFound);
        }
        return match tail {
            None => Some(VfsNode::ProcPid(pid as u16, procfs::PP_DIR)),
            Some(f) => resolve_proc_tail(pid, f),
        };
    }
    // Arquivo da raiz (so sem tail).
    if tail.is_none() {
        for (i, n) in procfs::PROC_ROOT_NAMES.iter().enumerate() {
            if *n == first {
                return Some(VfsNode::ProcFile(i as u8));
            }
        }
    }
    None
}

/// Sufixo de /proc/<pid>/...: arquivo, fd/ ou fd/N.
fn resolve_proc_tail(pid: usize, f: &str) -> Option<VfsNode> {
    if let Some(n) = f.strip_prefix("fd/") {
        // /proc/<pid>/fd/N: o fd precisa existir (readlink/open
        // olham a tabela do processo; o open da ELOOP).
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let fd: usize = n.parse().ok()?;
        if fd >= process::FD_TABLE_SIZE {
            return Some(VfsNode::NotFound);
        }
        let pcb = unsafe { process::find_pid(pid) };
        if pcb.is_null() {
            return Some(VfsNode::NotFound);
        }
        if unsafe { (*(*pcb).fds).entries[fd].kind as usize } == process::FD_NONE {
            return Some(VfsNode::NotFound);
        }
        return Some(VfsNode::ProcPidFd(pid as u16, fd as u8));
    }
    // /proc/<pid>/mounts: a tabela e a mesma da raiz do /proc
    // (o `df` le /proc/self/mounts — item 32).
    if f == "mounts" {
        return Some(VfsNode::ProcFile(procfs::PF_MOUNTS));
    }
    // /proc/<pid>/mountinfo: idem (o `df` do coreutils 9.5 le o
    // mountinfo, nao o mounts — item 32).
    if f == "mountinfo" {
        return Some(VfsNode::ProcFile(procfs::PF_MOUNTINFO));
    }
    let kind = match f {
        "stat" => procfs::PP_STAT,
        "status" => procfs::PP_STATUS,
        "cmdline" => procfs::PP_CMDLINE,
        "statm" => procfs::PP_STATM,
        "maps" => procfs::PP_MAPS,
        "exe" => procfs::PP_EXE,
        "cwd" => procfs::PP_CWD,
        "fd" => procfs::PP_FD,
        "comm" => procfs::PP_COMM,
        "environ" => procfs::PP_ENVIRON,
        _ => return None,
    };
    Some(VfsNode::ProcPid(pid as u16, kind))
}

// --- caminho absoluto (para chdir) ---

fn make_absolute(path: &str, out: &mut [u8; 256]) -> usize {
    let mut abs = [0u8; 256];
    let abs_len;
    if path.as_bytes().first() == Some(&b'/') {
        let b = path.as_bytes();
        let n = core::cmp::min(b.len(), 255);
        abs[..n].copy_from_slice(&b[..n]);
        abs_len = n;
    } else {
        unsafe {
            let pcb = process::current_pcb_pub();
            if pcb.is_null() {
                return 0;
            }
            let cwd = core::slice::from_raw_parts((*pcb).cwd.as_ptr(), (*pcb).cwd_len);
            let mut n = 0;
            abs[..cwd.len()].copy_from_slice(cwd);
            n += cwd.len();
            if n == 0 || abs[n - 1] != b'/' {
                abs[n] = b'/';
                n += 1;
            }
            let b = path.as_bytes();
            let take = core::cmp::min(b.len(), 255 - n);
            abs[n..n + take].copy_from_slice(&b[..take]);
            abs_len = n + take;
        }
    }
    let n = normalize_path(&abs[..abs_len], out);
    if n == 0 && abs_len <= 1 {
        // "/": normaliza para "/" (len 1).
        out[0] = b'/';
        return 1;
    }
    n
}

// --- Item 32: symlink, utimensat, statfs, chown/nice/priority ---

/// Resolve um caminho (absoluto, relativo ao cwd, ou relativo a um
/// dirfd) p/ absoluto normalizado em `out`. Retorna o tamanho, ou 0
/// se o dirfd for invalido ou nao suportado p/ relativo (dirfd do
/// ext2: o inode nao guarda o nome — o chamador vira ENOSYS).
fn resolve_at_path(dirfd: usize, path: &str, out: &mut [u8; 256]) -> usize {
    if path.as_bytes().first() == Some(&b'/') || dirfd == AT_FDCWD {
        return make_absolute(path, out);
    }
    let entry = match unsafe { process::fd_get(dirfd) } {
        Some(e) => e,
        None => return 0,
    };
    // Diretorio do tmpfs: base = caminho absoluto do no.
    if entry.kind as usize == process::FD_TMPDIR {
        let mut base = [0u8; 256];
        let blen = crate::tmpfs::tmp_full_path(entry.sock as usize, &mut base);
        if blen == 0 {
            return 0;
        }
        let mut joined = [0u8; 256];
        let mut n = 0usize;
        joined[..blen].copy_from_slice(&base[..blen]);
        n += blen;
        if n == 0 || joined[n - 1] != b'/' {
            joined[n] = b'/';
            n += 1;
        }
        let b = path.as_bytes();
        let take = core::cmp::min(b.len(), 255 - n);
        joined[n..n + take].copy_from_slice(&b[..take]);
        return normalize_path(&joined[..n + take], out);
    }
    0
}

/// symlink(target, linkpath) com o linkpath ja absoluto e
/// normalizado. /home -> ext2, /tmp -> tmpfs, resto EROFS.
fn do_symlink_abs(abs: &str, target: &str) -> u64 {
    if abs == "/home" || abs.starts_with("/home/") {
        if !crate::ext2::mounted() {
            return errno(-2);
        }
        let (parent, name, nlen) = match crate::ext2::split_parent(abs) {
            Ok(v) => v,
            Err(e) => return errno(e as i64),
        };
        return match crate::ext2::symlink(parent, &name[..nlen], target.as_bytes()) {
            Ok(_) => 0,
            Err(e) => errno(e as i64),
        };
    }
    if let Some(rel) = abs.strip_prefix("/tmp/") {
        return match crate::tmpfs::tmp_symlink(rel.as_bytes(), target.as_bytes()) {
            Ok(_) => 0,
            Err(e) => errno(e),
        };
    }
    errno(-30)
}

fn do_symlink(target_addr: usize, linkpath_addr: usize) -> u64 {
    // user_path_owned no alvo: user_path_str tem UM buffer estatico
    // e a 2a chamada sobrescreveria o alvo (bug real: o link
    // apontava p/ o proprio caminho).
    let (target_owned, target_len) = match user_path_owned(target_addr) {
        Some(v) => v,
        None => return errno(-14),
    };
    let target = match core::str::from_utf8(&target_owned[..target_len]) {
        Ok(t) => t,
        Err(_) => return errno(-14),
    };
    let link = match syscall::user_path_str(linkpath_addr) {
        Some(p) => p,
        None => return errno(-14),
    };
    let mut abs = [0u8; 256];
    let n = make_absolute(link, &mut abs);
    if n == 0 {
        return errno(-2);
    }
    do_symlink_abs(core::str::from_utf8(&abs[..n]).unwrap_or(""), target)
}

fn do_symlinkat(target_addr: usize, newdirfd: usize, linkpath_addr: usize) -> u64 {
    // user_path_owned no alvo (mesmo motivo do do_symlink: o buffer
    // estatico do user_path_str seria sobrescrito pela 2a chamada).
    let (target_owned, target_len) = match user_path_owned(target_addr) {
        Some(v) => v,
        None => return errno(-14),
    };
    let target = match core::str::from_utf8(&target_owned[..target_len]) {
        Ok(t) => t,
        Err(_) => return errno(-14),
    };
    let link = match syscall::user_path_str(linkpath_addr) {
        Some(p) => p,
        None => return errno(-14),
    };
    let mut abs = [0u8; 256];
    let n = resolve_at_path(newdirfd, link, &mut abs);
    if n == 0 {
        return errno(-38); // dirfd ext2 relativo: sem suporte
    }
    do_symlink_abs(core::str::from_utf8(&abs[..n]).unwrap_or(""), target)
}

/// Resolve (atime, mtime) a aplicar a partir de timespec[2] ja lido.
/// UTIME_NOW = 1073741823, UTIME_OMIT = 1073741822.
fn utimens_resolve(
    cur_atime: u32,
    cur_mtime: u32,
    at_sec: i64,
    at_nsec: i64,
    mt_sec: i64,
    mt_nsec: i64,
    now: u32,
) -> (u32, u32) {
    let atime = if at_nsec == 1073741822 {
        cur_atime
    } else if at_nsec == 1073741823 {
        now
    } else {
        at_sec as u32
    };
    let mtime = if mt_nsec == 1073741822 {
        cur_mtime
    } else if mt_nsec == 1073741823 {
        now
    } else {
        mt_sec as u32
    };
    (atime, mtime)
}

/// Nucleo do utimensat/utime/futimens: `times` = None poe agora nos
/// dois campos; Some((at_sec, at_nsec, mt_sec, mt_nsec)) aplica
/// UTIME_NOW/OMIT. `path_addr` = 0 e futimens (o fd e o alvo).
fn utimensat_core(
    dirfd: usize,
    path_addr: usize,
    times: Option<(i64, i64, i64, i64)>,
    flags: usize,
) -> u64 {
    let now = (crate::drivers::pit::now_ns() / 1_000_000_000) as u32;
    let follow = flags & 0x100 == 0; // AT_SYMLINK_NOFOLLOW
    // futimens: o fd e o alvo.
    if path_addr == 0 {
        let entry = match unsafe { process::fd_get(dirfd) } {
            Some(e) => e,
            None => return errno(-9),
        };
        return match entry.kind as usize {
            k if k == process::FD_EXT2 => {
                let ino = entry.sock as u32;
                let (ca, cm) = match crate::ext2::stat_ino(ino) {
                    Ok(i) => (i.atime, i.mtime),
                    Err(e) => return errno(e as i64),
                };
                let (at, mt) = match times {
                    None => (now, now),
                    Some((a, an, m, mn)) => utimens_resolve(ca, cm, a, an, m, mn, now),
                };
                match crate::ext2::set_times(ino, at, mt) {
                    Ok(()) => 0,
                    Err(e) => errno(e as i64),
                }
            }
            k if k == process::FD_TMP || k == process::FD_TMPDIR => {
                let idx = entry.sock as usize;
                let (ca, cm) = match crate::tmpfs::tmp_node_info(idx) {
                    Some((_, _, _, _, a, m)) => (a, m),
                    None => return errno(-9),
                };
                let (at, mt) = match times {
                    None => (now, now),
                    Some((a, an, m, mn)) => utimens_resolve(ca, cm, a, an, m, mn, now),
                };
                if crate::tmpfs::tmp_set_times(idx, at, mt) {
                    0
                } else {
                    errno(-9)
                }
            }
            _ => errno(-22),
        };
    }
    let path = match syscall::user_path_str(path_addr) {
        Some(p) => p,
        None => return errno(-14),
    };
    let mut abs = [0u8; 256];
    let n = resolve_at_path(dirfd, path, &mut abs);
    if n == 0 {
        return errno(-38);
    }
    let abs = core::str::from_utf8(&abs[..n]).unwrap_or("");
    if abs == "/home" || abs.starts_with("/home/") {
        if !crate::ext2::mounted() {
            return errno(-2);
        }
        let r = if follow {
            crate::ext2::lookup_path(abs)
        } else {
            crate::ext2::lookup_path_nofollow(abs)
        };
        let ino = match r {
            Ok(i) => i,
            Err(e) => return errno(e as i64),
        };
        let (ca, cm) = match crate::ext2::stat_ino(ino) {
            Ok(i) => (i.atime, i.mtime),
            Err(e) => return errno(e as i64),
        };
        let (at, mt) = match times {
            None => (now, now),
            Some((a, an, m, mn)) => utimens_resolve(ca, cm, a, an, m, mn, now),
        };
        return match crate::ext2::set_times(ino, at, mt) {
            Ok(()) => 0,
            Err(e) => errno(e as i64),
        };
    }
    if abs == "/tmp" {
        return 0; // a raiz do tmpfs nao guarda tempos
    }
    if let Some(rel) = abs.strip_prefix("/tmp/") {
        let idx = if follow {
            crate::tmpfs::tmp_lookup(rel.as_bytes(), false)
        } else {
            crate::tmpfs::tmp_lookup_nofollow(rel.as_bytes(), false)
        };
        let idx = match idx {
            Some(usize::MAX) => return 0,
            Some(i) => i,
            None => return errno(-2),
        };
        let (ca, cm) = match crate::tmpfs::tmp_node_info(idx) {
            Some((_, _, _, _, a, m)) => (a, m),
            None => return errno(-9),
        };
        let (at, mt) = match times {
            None => (now, now),
            Some((a, an, m, mn)) => utimens_resolve(ca, cm, a, an, m, mn, now),
        };
        return if crate::tmpfs::tmp_set_times(idx, at, mt) {
            0
        } else {
            errno(-9)
        };
    }
    // initramfs: somente-leitura.
    match resolve_path(abs, follow) {
        VfsNode::NotFound => errno(-2),
        _ => errno(-30),
    }
}

fn do_utimensat(dirfd: usize, path_addr: usize, times_addr: usize, flags: usize) -> u64 {
    let times = if times_addr == 0 {
        None
    } else {
        if !syscall::user_range_ok(times_addr, 32) {
            return errno(-14);
        }
        unsafe {
            Some((
                *(times_addr as *const i64),
                *((times_addr + 8) as *const i64),
                *((times_addr + 16) as *const i64),
                *((times_addr + 24) as *const i64),
            ))
        }
    };
    utimensat_core(dirfd, path_addr, times, flags)
}

fn do_utime(path_addr: usize, times_addr: usize) -> u64 {
    let times = if times_addr == 0 {
        None
    } else {
        if !syscall::user_range_ok(times_addr, 16) {
            return errno(-14);
        }
        unsafe {
            Some((
                *(times_addr as *const i64),
                0,
                *((times_addr + 8) as *const i64),
                0,
            ))
        }
    };
    utimensat_core(AT_FDCWD, path_addr, times, 0)
}

/// Escreve struct statfs (120 bytes) em `buf`.
fn write_statfs(
    buf: usize,
    ftype: i64,
    bsize: i64,
    blocks: u64,
    bfree: u64,
    bavail: u64,
    files: u64,
    ffree: u64,
    namelen: i64,
    frsize: i64,
    flags: i64,
) -> u64 {
    if !syscall::user_range_ok(buf, 120) {
        return errno(-14);
    }
    for i in 0..120 {
        w8(buf, i, 0);
    }
    w64(buf, 0, ftype as u64);
    w64(buf, 8, bsize as u64);
    w64(buf, 16, blocks);
    w64(buf, 24, bfree);
    w64(buf, 32, bavail);
    w64(buf, 40, files);
    w64(buf, 48, ffree);
    // f_fsid @56 (2 ints): fica zero.
    w64(buf, 64, namelen as u64);
    w64(buf, 72, frsize as u64);
    w64(buf, 80, flags as u64);
    0
}

fn do_statfs_path(path: &str, buf: usize) -> u64 {
    // /home: ext2 (f_type 0xEF53).
    if path == "/home" || path.starts_with("/home/") {
        if !crate::ext2::mounted() {
            return errno(-2);
        }
        let bs = crate::ext2::block_size() as i64;
        return write_statfs(
            buf,
            0xEF53,
            bs,
            crate::ext2::total_blocks() as u64,
            crate::ext2::free_blocks() as u64,
            crate::ext2::free_blocks() as u64,
            crate::ext2::total_inodes() as u64,
            crate::ext2::free_inodes() as u64,
            255,
            bs,
            0,
        );
    }
    // /tmp: tmpfs (f_type 0x01021994).
    if path == "/tmp" || path.starts_with("/tmp/") {
        let (nodes, used) = crate::tmpfs::tmp_stats();
        let total = crate::tmpfs::TMP_MAX_TOTAL as u64;
        let bsize = 4096u64;
        return write_statfs(
            buf,
            0x01021994,
            bsize as i64,
            total / bsize,
            (total - used as u64) / bsize,
            (total - used as u64) / bsize,
            crate::tmpfs::TMP_MAX_NODES as u64,
            (crate::tmpfs::TMP_MAX_NODES - nodes) as u64,
            crate::tmpfs::TMP_MAX_NAME as i64,
            bsize as i64,
            0,
        );
    }
    // /proc: PROC_SUPER_MAGIC 0x9fa0.
    if path == "/proc" || path.starts_with("/proc/") {
        return write_statfs(buf, 0x9fa0, 4096, 0, 0, 0, 0, 0, 255, 4096, 1);
    }
    // /sys: SYSFS_MAGIC 0x62656572.
    if path == "/sys" || path.starts_with("/sys/") {
        return write_statfs(buf, 0x62656572, 4096, 0, 0, 0, 0, 0, 255, 4096, 1);
    }
    // /dev: devtmpfs (tmpfs) — sem blocos.
    if path == "/dev" || path.starts_with("/dev/") {
        return write_statfs(buf, 0x01021994, 4096, 0, 0, 0, 0, 0, 255, 4096, 1);
    }
    // Resto: initramfs (ramfs, somente-leitura).
    match resolve_path(path, true) {
        VfsNode::NotFound => errno(-2),
        _ => {
            let mut bytes = 0usize;
            for f in initramfs::FILES.iter() {
                bytes += f.data.len();
            }
            let blocks = ((bytes + 4095) / 4096) as u64;
            let n = (initramfs::FILES.len() + initramfs::LINKS.len()) as u64;
            write_statfs(buf, 0x858458f6, 4096, blocks, 0, 0, n, 0, 255, 4096, 1)
        }
    }
}

fn do_statfs(path_addr: usize, buf: usize) -> u64 {
    let path = match syscall::user_path_str(path_addr) {
        Some(p) => p,
        None => return errno(-14),
    };
    let mut abuf = [0u8; 256];
    let path = match abs_str(path, &mut abuf) {
        Some(s) => s,
        None => return errno(-2),
    };
    do_statfs_path(path, buf)
}

fn do_fstatfs(fd: usize, buf: usize) -> u64 {
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9),
    };
    match entry.kind as usize {
        k if k == process::FD_EXT2 => do_statfs_path("/home", buf),
        k if k == process::FD_TMP || k == process::FD_TMPDIR => do_statfs_path("/tmp", buf),
        k if k == process::FD_DIR => do_statfs_path(dir_path(entry.sock as u8), buf),
        _ => do_statfs_path("/", buf),
    }
}


/// Absolutiza `path` (relativo ao cwd) em `out` e devolve o &str.
/// Caminhos absolutos voltam como estao. Usado pelos bracos que
/// despacham por prefixo /tmp/ e /home/ (item 32): sem isso, um
/// caminho relativo sob /tmp nao casava nenhum prefixo e falhava
/// com ENOENT/EROFS (ex.: `git add ola.txt` com cwd=/tmp/gittest).
fn abs_str<'a>(path: &'a str, out: &'a mut [u8; 256]) -> Option<&'a str> {
    if path.as_bytes().first() == Some(&b'/') {
        return Some(path);
    }
    let n = make_absolute(path, out);
    if n == 0 {
        return None;
    }
    core::str::from_utf8(&out[..n]).ok()
}

/// fchdir(fd): poe o cwd no diretorio do fd (o `df` usa: abre ".",
/// chdir p/ o alvo, statfs, e volta com fchdir — item 32).
/// FD_DIR: dir_path; FD_TMPDIR: tmp_full_path; FD_EXT2: o caminho
/// e reconstruido subindo via ".." (ext2::full_path). Arquivo
/// comum: ENOTDIR. O cwd do PCB tem 64 bytes (ENAMETOOLONG acima).
fn do_fchdir(fd: usize) -> u64 {
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9),
    };
    let mut path = [0u8; 256];
    let plen = match entry.kind as usize {
        k if k == process::FD_DIR => {
            let p = dir_path(entry.sock as u8);
            let b = p.as_bytes();
            let n = core::cmp::min(b.len(), 255);
            path[..n].copy_from_slice(&b[..n]);
            n
        }
        k if k == process::FD_TMPDIR => {
            crate::tmpfs::tmp_full_path(entry.sock as usize, &mut path)
        }
        k if k == process::FD_EXT2 => {
            crate::ext2::full_path(entry.sock as u32, &mut path)
        }
        _ => return errno(-20), // ENOTDIR
    };
    if plen == 0 {
        return errno(-2);
    }
    if plen > 63 {
        return errno(-36); // ENAMETOOLONG: o cwd do PCB tem 64 B
    }
    unsafe {
        let pcb = process::current_pcb_pub();
        if pcb.is_null() {
            return errno(-2);
        }
        core::ptr::copy_nonoverlapping(path.as_ptr(), (*pcb).cwd.as_mut_ptr(), plen);
        (*pcb).cwd_len = plen;
    }
    0
}

// --- dispatcher Linux ---

/// Anel das ultimas syscalls Linux (pid, num, a1): para identificar
/// qual syscall um processo fazia quando o frame de outro foi
/// corrompido (crash xstart 2026-12-04). Despejado no handler de
/// FRAME-CORRUPT. Barato: 1 store por syscall.
static mut SYSCALL_RING: [(usize, u64, u64); 64] = [(0, 0, 0); 64];
static mut SYSCALL_RING_IDX: usize = 0;

pub fn dump_syscall_ring() {
    unsafe {
        crate::serial_write_str("SYSCALL-RING (pid num a1):\n");
        let mut k = 0;
        while k < 32 {
            let idx = (SYSCALL_RING_IDX + 64 - 32 + k) % 64;
            let (pid, num, a1) = SYSCALL_RING[idx];
            if pid != 0 {
                crate::serial_write_str("  pid=");
                crate::serial_write_num(pid);
                crate::serial_write_str(" num=");
                crate::serial_write_num(num as usize);
                crate::serial_write_str(" a1=0x");
                crate::serial_write_hex(a1 as usize);
                crate::serial_write_str("\n");
            }
            k += 1;
        }
    }
}

/// Dispatcher das syscalls Linux (chamado por star.rs).
/// Argumentos: (num, rdi, rsi, rdx, r10, r8, r9). Retorno: 0..=2^63-1
/// em sucesso, ou -errno (como u64) em erro.
/// recvmsg/sendmsg (46/47): o libxtrans do X usa recvmsg p/ ler os
/// clientes; o tmux passa fds por SCM_RIGHTS (item 32: o identify do
/// cliente manda stdin/stdout p/ o servidor). Sem isso o servidor recebia
/// -ENOSYS no ReadRequestFromClient, fechava o cliente e o XOpenDisplay
/// falhava ("Failed to open the display", 2026-12-04). Le/escreve
/// DIRETO nos iovecs do usuario — NUNCA um buffer temporario grande na
/// stack de kernel (8 KB): um `[u8; 4096]` aqui estourou a stack e
/// corrompeu o frame do pid 5 (FRAME-CORRUPT, mesmo bug do tmp_link).
/// msghdr (x86-64): name@0, namelen@8, iov@16, iovlen@24, control@32,
/// controllen@40, flags@48.
fn do_recvmsg(fd: usize, msg: usize) -> u64 {
    if !syscall::user_range_ok(msg, 56) {
        return errno(-14);
    }
    // AF_INET (item 15): recvmsg de UDP/RAW precisa do msg_name com
    // a origem — o do_read nao o preenche. TCP cai no caminho de
    // baixo (do_read no 1o iovec).
    if let Some(e) = unsafe { process::fd_get(fd) } {
        if e.kind as usize == process::FD_INET
            && crate::net::sock_kind(e.sock as usize) != crate::net::SK_STREAM
        {
            let name = r64(msg, 0) as usize;
            let iov_ptr = r64(msg, 16) as usize;
            let iovlen = r64(msg, 24) as usize;
            if iovlen == 0 || iovlen > 1024 { // IOV_MAX (item 32: tmux empilha ~90 iovecs)
                return errno(-22);
            }
            if !syscall::user_range_ok(iov_ptr, iovlen * 16) {
                return errno(-14);
            }
            // Le num temporario e espalha nos iovecs.
            let mut tmp = [0u8; 2048];
            let nonblock = e.spare & process::FD_NONBLOCK != 0;
            let (n, ip, port) =
                match crate::net::sock_recvfrom(e.sock as usize, &mut tmp, nonblock) {
                    Ok(v) => v,
                    Err(e) => return errno(e as i64),
                };
            let mut off = 0usize;
            for i in 0..iovlen {
                if off >= n {
                    break;
                }
                let base = r64(iov_ptr, i * 16) as usize;
                let len = r64(iov_ptr, i * 16 + 8) as usize;
                if len == 0 {
                    continue;
                }
                if !syscall::user_range_ok(base, len) {
                    return errno(-14);
                }
                let m = core::cmp::min(len, n - off);
                unsafe {
                    core::ptr::copy_nonoverlapping(tmp.as_ptr().add(off), base as *mut u8, m);
                }
                off += m;
            }
            if name != 0 && syscall::user_range_ok(name, 16) {
                w16(name, 0, 2);
                w16(name, 2, port.to_be());
                w32(name, 4, ip.to_be());
                w32(msg, 8, 16); // msg_namelen
            } else {
                w32(msg, 8, 0);
            }
            w64(msg, 40, 0); // msg_controllen
            w32(msg, 48, 0); // msg_flags
            return n as u64;
        }
    }
    let iov_ptr = r64(msg, 16) as usize;
    let iovlen = r64(msg, 24) as usize;
    if iovlen == 0 || iovlen > 1024 { // IOV_MAX (item 32: tmux empilha ~90 iovecs)
        return errno(-22);
    }
    if !syscall::user_range_ok(iov_ptr, iovlen * 16) {
        return errno(-14);
    }
    // Datagrama AF_UNIX (Fase 8 item 30): UMA mensagem por recvmsg.
    // O caminho de stream abaixo leria a 1a mensagem no 1o iovec e
    // drenaria a mensagem SEGUINTE como se fosse continuacao dela.
    // Le a mensagem num temporario e espalha nos iovecs; o remetente
    // nao tem endereco (namelen 0). Bloqueia como o do_read.
    if let Some(e) = unsafe { process::fd_get(fd) } {
        if e.kind as usize == process::FD_SOCKET && crate::socket::is_dgram(e.sock as usize) {
            let iov_ptr = r64(msg, 16) as usize;
            let iovlen = r64(msg, 24) as usize;
            if iovlen == 0 || iovlen > 1024 {
                return errno(-22);
            }
            if !syscall::user_range_ok(iov_ptr, iovlen * 16) {
                return errno(-14);
            }
            let nonblock = e.spare & process::FD_NONBLOCK != 0;
            let mut tmp = [0u8; 2048];
            let n = loop {
                match crate::socket::dgram_recv(e.sock as usize, &mut tmp) {
                    n if n >= 0 => break n as usize,
                    -11 => {
                        if crate::socket::dgram_peer_gone(e.sock as usize) {
                            break 0usize;
                        }
                        if nonblock {
                            return errno(-11);
                        }
                        if unsafe { syscall::check_blocked() } {
                            return errno(-4);
                        }
                        unsafe {
                            process::scheduler();
                        }
                    }
                    err => return errno(err as i64),
                }
            };
            let mut off = 0usize;
            for i in 0..iovlen {
                if off >= n {
                    break;
                }
                let base = r64(iov_ptr, i * 16) as usize;
                let len = r64(iov_ptr, i * 16 + 8) as usize;
                if len == 0 {
                    continue;
                }
                if !syscall::user_range_ok(base, len) {
                    return errno(-14);
                }
                let chunk = core::cmp::min(len, n - off);
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        tmp.as_ptr().add(off),
                        base as *mut u8,
                        chunk,
                    );
                }
                off += chunk;
            }
            w32(msg, 8, 0); // msg_namelen = 0 (remetente sem endereco)
            w64(msg, 40, 0); // msg_controllen = 0
            w32(msg, 48, 0); // msg_flags = 0
            return n as u64;
        }
    }
    // 1. Primeiro iovec: do_read bloqueante (cede ate haver dado ou o
    // peer morrer), lendo direto no buffer do usuario.
    let base0 = r64(iov_ptr, 0) as usize;
    let len0 = r64(iov_ptr, 8) as usize;
    if len0 == 0 {
        return 0;
    }
    if !syscall::user_range_ok(base0, len0) {
        return errno(-14);
    }
    let n0 = syscall::do_read(fd, base0, len0);
    if (n0 as i64) < 0 {
        return n0 as u64; // propaga -errno do do_read
    }
    let mut total = n0 as usize;
    // 2. Restante (resto do 1o iovec + demais iovecs): drena sem
    // bloquear o que ainda houver no buffer do socket. So p/ sockets.
    let sock = match unsafe { process::fd_get(fd) } {
        Some(e)
            if e.kind as usize == process::FD_SOCKET
                || e.kind as usize == process::FD_PTY_MASTER
                || e.kind as usize == process::FD_PTY_SLAVE =>
        {
            e.sock as usize
        }
        _ => {
            // Nao e socket: so o 1o read vale.
            w32(msg, 8, 0);
            w64(msg, 40, 0);
            w32(msg, 48, 0);
            return total as u64;
        }
    };
    // Termina o 1o iovec e os seguintes, sem bloquear.
    let mut i = 0usize;
    let mut off_in_iov = total; // ja lidos dentro do iovec i
    while i < iovlen {
        let base = r64(iov_ptr, i * 16) as usize;
        let len = r64(iov_ptr, i * 16 + 8) as usize;
        if off_in_iov >= len {
            i += 1;
            off_in_iov = 0;
            continue;
        }
        let want = len - off_in_iov;
        if !syscall::user_range_ok(base + off_in_iov, want) {
            return errno(-14);
        }
        let mut tmp = [0u8; 256];
        let chunk = core::cmp::min(want, 256);
        let got = crate::socket::read_from(sock, &mut tmp[..chunk]);
        if got == 0 {
            break; // sem mais dado em buffer; nao espera
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                tmp.as_ptr(),
                (base + off_in_iov) as *mut u8,
                got,
            );
        }
        total += got;
        off_in_iov += got;
    }
    // Sem endereco de origem (socket conectado).
    w32(msg, 8, 0); // msg_namelen = 0
    // SCM_RIGHTS (item 32, tmux): fds enfileirados pelo sendmsg do
    // peer sao entregues aqui, em ordem FIFO, no buffer de controle
    // (cmsghdr SOL_SOCKET/SCM_RIGHTS + os numeros dos fds novos).
    // Sem buffer de controle, os fds sao descartados (como no Linux).
    let mut msg_flags: u32 = 0;
    let control = r64(msg, 32) as usize;
    let controllen = r64(msg, 40) as usize;
    let is_sock =
        matches!(unsafe { process::fd_get(fd) }, Some(e) if e.kind as usize == process::FD_SOCKET);
    if is_sock {
        let mut pending: [process::FdEntry; 4] = [process::FdEntry {
            kind: 0,
            sock: 0,
            spare: 0,
            off: 0,
        }; 4];
        let n = crate::socket::dequeue_fds(sock, &mut pending);
        if n > 0 {
            if control == 0 || controllen < 20 {
                // Nao cabe nem 1 fd: descarta todos.
                msg_flags |= 0x8; // MSG_CTRUNC
                w64(msg, 40, 0);
            } else {
                let cap = ((controllen - 16) / 4).min(n);
                let mut installed = 0usize;
                for i in 0..cap {
                    match unsafe { process::fd_install(pending[i]) } {
                        Some(nfd) => {
                            w32(control, 16 + i * 4, nfd as u32);
                            installed += 1;
                        }
                        None => break, // tabela de fds cheia
                    }
                }
                w64(control, 0, (16 + 4 * installed) as u64); // cmsg_len
                w32(control, 8, 1); // cmsg_level = SOL_SOCKET
                w32(control, 12, 1); // cmsg_type = SCM_RIGHTS
                w64(msg, 40, (16 + 4 * installed) as u64); // msg_controllen
                if installed < n {
                    msg_flags |= 0x8; // MSG_CTRUNC: sobraram fds
                }
            }
        } else {
            w64(msg, 40, 0);
        }
    } else {
        w64(msg, 40, 0);
    }
    // SCM_CREDENTIALS (SO_PASSCRED, WebKitGTK): se o receptor ligou
    // o flag e alguem ja enviou, anexa o cmsg (SOL_SOCKET /
    // SCM_CREDENTIALS + struct ucred pid/uid/gid, 12 bytes) DEPOIS de
    // um eventual SCM_RIGHTS — ou no inicio do buffer se nao houve
    // fds. cmsg_len = CMSG_LEN(12) = 28 (cabecalho de 16 + 12 de dado
    // espaco total 32. Sem espaco no buffer de controle: MSG_CTRUNC.
    if is_sock && crate::socket::passcred(sock) {
        if let Some((pid, uid, gid)) = crate::socket::sender_cred(sock) {
            let used = r64(msg, 40) as usize; // ja escrito pelo SCM_RIGHTS (0 se nada)
            let off = (used + 7) & !7;
            if control != 0 && off + 32 <= controllen {
                w64(control + off, 0, 28); // cmsg_len
                w32(control + off, 8, 1); // cmsg_level = SOL_SOCKET
                w32(control + off, 12, 2); // cmsg_type = SCM_CREDENTIALS
                w32(control + off, 16, pid);
                w32(control + off, 20, uid);
                w32(control + off, 24, gid);
                w64(msg, 40, (off + 32) as u64); // msg_controllen
            } else {
                msg_flags |= 0x8; // MSG_CTRUNC
            }
        }
    }
    w32(msg, 48, msg_flags);
    total as u64
}

/// Registra a credencial do processo atual como remetente no peer do
/// socket `fd` (p/ o SCM_CREDENTIALS do recvmsg dele). Sem peer ou
/// fd nao-socket: no-op. Chamado pelo sendmsg quando pelo menos 1
/// byte foi escrito.
fn note_send_cred(fd: usize) {
    let sock = match unsafe { process::fd_get(fd) } {
        Some(e) if e.kind as usize == process::FD_SOCKET => e.sock as usize,
        _ => return,
    };
    let peer = match crate::socket::peer_of(sock) {
        Some(p) => p,
        None => return,
    };
    let pid = process::current_pid();
    let cred = match process::ids_of_pid(pid) {
        Some((_uid, euid, _gid, egid)) => (pid as u32, euid, egid),
        None => (pid as u32, 0, 0),
    };
    crate::socket::note_sender(peer, cred);
}

fn do_sendmsg(fd: usize, msg: usize) -> u64 {
    if !syscall::user_range_ok(msg, 56) {
        return errno(-14);
    }
    // AF_INET (item 15): sendmsg com destino (UDP/RAW) precisa do
    // msg_name — o loop de do_write nao o usa. Sem destino, o loop
    // ja resolve (TCP ou UDP/RAW conectado).
    if let Some(e) = unsafe { process::fd_get(fd) } {
        if e.kind as usize == process::FD_INET
            && crate::net::sock_kind(e.sock as usize) != crate::net::SK_STREAM
        {
            let name = r64(msg, 0) as usize;
            if name != 0 {
                let namelen = r64(msg, 8) as u32 as usize;
                if namelen < 16 || !syscall::user_range_ok(name, 16) {
                    return errno(-22);
                }
                let fam = unsafe { *(name as *const u16) };
                if fam != 2 {
                    return errno(-97);
                }
                let port = u16::from_be(unsafe { *(name as *const u16).add(1) });
                let ip = u32::from_be(unsafe { *(name as *const u32).add(1) });
                let iov_ptr = r64(msg, 16) as usize;
                let iovlen = r64(msg, 24) as usize;
                if iovlen == 0 || iovlen > 1024 { // IOV_MAX (item 32: tmux empilha ~90 iovecs)
                    return errno(-22);
                }
                if !syscall::user_range_ok(iov_ptr, iovlen * 16) {
                    return errno(-14);
                }
                // Junta os iovecs (datagrama UDP: max 1472 de carga).
                let mut tmp = [0u8; 2048];
                let mut total = 0usize;
                for i in 0..iovlen {
                    let base = r64(iov_ptr, i * 16) as usize;
                    let len = r64(iov_ptr, i * 16 + 8) as usize;
                    if len == 0 {
                        continue;
                    }
                    if total + len > 2048 || !syscall::user_range_ok(base, len) {
                        return errno(-14);
                    }
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            base as *const u8,
                            tmp.as_mut_ptr().add(total),
                            len,
                        );
                    }
                    total += len;
                }
                return match crate::net::sock_sendto(e.sock as usize, &tmp[..total], ip, port) {
                    Ok(n) => n as u64,
                    Err(e) => errno(e as i64),
                };
            }
        }
    }
    // Datagrama AF_UNIX (Fase 8 item 30): junta os iovecs numa SO
    // mensagem — o loop abaixo mandaria um datagrama por iovec e
    // quebraria a fronteira (o syslog chegaria fatiado). Teto de
    // 2048 bytes p/ o temporario (o syslog usa < 1 KB); maior que
    // isso: EINVAL, honesto (o staging nao cabe na stack de 8 KB).
    if let Some(e) = unsafe { process::fd_get(fd) } {
        if e.kind as usize == process::FD_SOCKET && crate::socket::is_dgram(e.sock as usize) {
            let iov_ptr = r64(msg, 16) as usize;
            let iovlen = r64(msg, 24) as usize;
            if iovlen == 0 || iovlen > 1024 {
                return errno(-22);
            }
            if !syscall::user_range_ok(iov_ptr, iovlen * 16) {
                return errno(-14);
            }
            let mut tmp = [0u8; 2048];
            let mut total = 0usize;
            for i in 0..iovlen {
                let base = r64(iov_ptr, i * 16) as usize;
                let len = r64(iov_ptr, i * 16 + 8) as usize;
                if len == 0 {
                    continue;
                }
                if total + len > 2048 || !syscall::user_range_ok(base, len) {
                    return errno(-22);
                }
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        base as *const u8,
                        tmp.as_mut_ptr().add(total),
                        len,
                    );
                }
                total += len;
            }
            // Envia com o mesmo bloqueio do do_write (EAGAIN -> yield).
            let nonblock = e.spare & process::FD_NONBLOCK != 0;
            loop {
                let n = crate::socket::dgram_send(e.sock as usize, &tmp[..total]);
                if n >= 0 {
                    return n as u64;
                }
                if n == -90 || n == -107 || n == -32 {
                    return errno(n as i64);
                }
                if nonblock {
                    return errno(-11);
                }
                if unsafe { syscall::check_blocked() } {
                    return errno(-4);
                }
                unsafe {
                    process::scheduler();
                }
            }
        }
    }
    let iov_ptr = r64(msg, 16) as usize;
    let iovlen = r64(msg, 24) as usize;
    if iovlen == 0 || iovlen > 1024 { // IOV_MAX (item 32: tmux empilha ~90 iovecs)
        return errno(-22);
    }
    if !syscall::user_range_ok(iov_ptr, iovlen * 16) {
        return errno(-14);
    }
    // Escreve direto de cada iovec (do_write le do usuario); para no
    // primeiro write parcial (buffer cheio) e devolve o total.
    let mut total = 0usize;
    for i in 0..iovlen {
        let base = r64(iov_ptr, i * 16) as usize;
        let len = r64(iov_ptr, i * 16 + 8) as usize;
        if len == 0 {
            continue;
        }
        if !syscall::user_range_ok(base, len) {
            return errno(-14);
        }
        let n = syscall::do_write(fd, base, len);
        if (n as i64) < 0 {
            if total > 0 {
                note_send_cred(fd);
                return total as u64;
            }
            return n as u64; // propaga -errno
        }
        total += n as usize;
        if (n as usize) < len {
            break; // parcial: nao tenta os proximos iovecs
        }
    }
    if total > 0 {
        note_send_cred(fd);
    }
    // SCM_RIGHTS (item 32, tmux): o cliente passa stdin/stdout p/ o
    // servidor no identify. Le os fds do cmsghdr (SOL_SOCKET /
    // SCM_RIGHTS) e enfileira copias no endpoint peer — a entrega e
    // no recvmsg do peer, em ordem, junto com os dados.
    let control = r64(msg, 32) as usize;
    let controllen = r64(msg, 40) as usize;
    if control != 0 && controllen >= 16 && syscall::user_range_ok(control, controllen) {
        let mut parsed: [process::FdEntry; 8] = [process::FdEntry {
            kind: 0,
            sock: 0,
            spare: 0,
            off: 0,
        }; 8];
        let mut nparsed = 0usize;
        let mut off = 0usize;
        while off + 16 <= controllen {
            let clen = r64(control + off, 0) as usize;
            let level = r32(control + off, 8) as i32;
            let ctype = r32(control + off, 12) as i32;
            if clen < 16 {
                break;
            }
            let aligned = (clen + 7) & !7;
            if level == 1 && ctype == 1 {
                let nfd = (clen - 16) / 4;
                for i in 0..nfd {
                    if nparsed >= 8 {
                        break;
                    }
                    let fdnum = r32(control + off, 16 + i * 4) as usize;
                    if let Some(e) = unsafe { process::fd_get(fdnum) } {
                        if (e.kind as usize) != process::FD_NONE {
                            parsed[nparsed] = e;
                            nparsed += 1;
                        }
                    }
                }
            }
            if aligned == 0 {
                break;
            }
            off += aligned;
        }
        if nparsed > 0 {
            if let Some(e) = unsafe { process::fd_get(fd) } {
                if e.kind as usize == process::FD_SOCKET {
                    if let Some(peer) = crate::socket::peer_of(e.sock as usize) {
                        if !crate::socket::enqueue_fds(peer, &parsed[..nparsed]) {
                            return errno(-11); // EAGAIN: fila de fds cheia
                        }
                    }
                }
            }
        }
    }
    total as u64
}

/// readlink(path, buf, bufsize): resolve sem seguir o link final.
/// Usado por readlink(89) e readlinkat(267). O musl usa o 89 para
/// `readlink()` (o 267 so aparece no `readlinkat()` direto) — sem o
/// 89 o libdrm falhava com -ENOSYS no `drmGetDevice2` (o
/// `get_subsystem_type` faz readlink de .../device/subsystem).
fn do_readlink(path: &str, buf: usize, bufsize: usize) -> u64 {
    let mut abuf = [0u8; 256];
    let path = match abs_str(path, &mut abuf) {
        Some(s) => s,
        None => return errno(-2),
    };
    // /tmp (tmpfs, item 32): link no tmpfs.
    if path == "/tmp" || path.starts_with("/tmp/") {
        let rel = path.strip_prefix("/tmp/").unwrap_or("");
        if rel.is_empty() {
            return errno(-22);
        }
        let idx = match crate::tmpfs::tmp_lookup_nofollow(rel.as_bytes(), false) {
            Some(usize::MAX) => return errno(-22),
            Some(idx) => idx,
            None => return errno(-2),
        };
        let mut t = [0u8; 4096];
        let n = crate::tmpfs::tmp_readlink(idx, &mut t);
        if n == 0 {
            return errno(-22); // nao e um link
        }
        if !syscall::user_range_ok(buf, bufsize) {
            return errno(-14);
        }
        let take = core::cmp::min(n, bufsize);
        w_bytes(buf, 0, &t[..take]);
        return take as u64;
    }
    // /home (ext2, item 32): link no ext2.
    if path == "/home" || path.starts_with("/home/") {
        if !crate::ext2::mounted() {
            return errno(-2);
        }
        let ino = match crate::ext2::lookup_path_nofollow(path) {
            Ok(i) => i,
            Err(e) => return errno(e as i64),
        };
        let mut t = [0u8; 4096];
        let n = match crate::ext2::readlink(ino, &mut t) {
            Ok(n) => n,
            Err(e) => return errno(e as i64),
        };
        if !syscall::user_range_ok(buf, bufsize) {
            return errno(-14);
        }
        let take = core::cmp::min(n, bufsize);
        w_bytes(buf, 0, &t[..take]);
        return take as u64;
    }
    let node = resolve_path(path, false);
    let target: &[u8] = match node {
        VfsNode::Link(i) => initramfs::LINKS[i].1.as_bytes(),
        VfsNode::ProcSelfExe => {
            let mut p = [0u8; 256];
            let n = node_abs_path(node, &mut p);
            if n == 0 {
                return errno(-2);
            }
            // O buffer estatico nao pode ser devolvido como slice;
            // copia direto e retorna.
            if !syscall::user_range_ok(buf, bufsize) {
                return errno(-14);
            }
            let take = core::cmp::min(n, bufsize);
            w_bytes(buf, 0, &p[..take]);
            return take as u64;
        }
        // /proc dinamico (Fase 6 item 29): /proc/self, /proc/<pid>/
        // exe|cwd e /proc/<pid>/fd/N sao links gerados na hora.
        VfsNode::ProcSelf => {
            let mut t = [0u8; 32];
            t[..6].copy_from_slice(b"/proc/");
            let n = 6 + itoa_into(process::current_pid(), &mut t[6..]);
            if !syscall::user_range_ok(buf, bufsize) {
                return errno(-14);
            }
            let take = core::cmp::min(n, bufsize);
            w_bytes(buf, 0, &t[..take]);
            return take as u64;
        }
        VfsNode::ProcPid(pid, kind) if kind == procfs::PP_EXE || kind == procfs::PP_CWD => {
            let mut t = [0u8; 128];
            let n = procfs::readlink_pid(pid as usize, kind, &mut t);
            if n == 0 {
                return errno(-2);
            }
            if !syscall::user_range_ok(buf, bufsize) {
                return errno(-14);
            }
            let take = core::cmp::min(n, bufsize);
            w_bytes(buf, 0, &t[..take]);
            return take as u64;
        }
        VfsNode::ProcPidFd(pid, fd) => {
            let mut t = [0u8; 128];
            let n = procfs::fd_target(pid as usize, fd as usize, &mut t);
            if n == 0 {
                return errno(-2);
            }
            if !syscall::user_range_ok(buf, bufsize) {
                return errno(-14);
            }
            let take = core::cmp::min(n, bufsize);
            w_bytes(buf, 0, &t[..take]);
            return take as u64;
        }
        VfsNode::NotFound => return errno(-2),
        _ => return errno(-22), // EINVAL: nao e um link
    };
    if !syscall::user_range_ok(buf, bufsize) {
        return errno(-14);
    }
    let take = core::cmp::min(target.len(), bufsize);
    w_bytes(buf, 0, &target[..take]);
    take as u64
}

// ==================================================================
/// Escreve um siginfo_t (128 bytes) no buffer do usuario, no mesmo
/// layout do build_signal_frame (si_signo@0, si_errno@4, si_code@8,
/// uniao em +16: si_addr p/ SIGSEGV, senao si_pid/si_uid/si_value).
fn write_siginfo(buf: usize, sig: usize, info: process::SigInfo) {
    if !syscall::user_range_ok(buf, 128) {
        return;
    }
    for i in 0..128 {
        w8(buf, i, 0);
    }
    w32(buf, 0, sig as u32);
    w32(buf, 4, 0);
    w32(buf, 8, info.code as u32);
    if sig == syscall::SIGSEGV {
        w64(buf, 16, info.addr as u64);
    } else {
        w32(buf, 16, info.pid as u32);
        w32(buf, 20, 0);
        w64(buf, 24, info.value as u64);
    }
}

/// preadv/pwritev (e as variantes *2): le/escreve vetores em offset
/// posicional, sem mover o offset do fd. So arquivos (initramfs,
/// tmpfs, /sys, memfd) suportam posicao; socket/pipe/tty -> ESPIPE.
/// `flags` (preadv2/pwritev2): RWF_HIPRI/RWF_DSYNC/RWF_SYNC/RWF_NOWAIT
/// sao ignorados (sem disco); RWF_APPEND (0x10) = escreve no fim.
fn do_readv_writev(fd: usize, iov_ptr: usize, iovcnt: usize, offset: i64, is_write: bool, flags: u64) -> u64 {
    if iovcnt > 1024 {
        return errno(-22) as u64;
    }
    if offset < 0 && flags & 0x10 == 0 {
        return errno(-22) as u64; // offset negativo sem RWF_APPEND
    }
    if !syscall::user_range_ok(iov_ptr, iovcnt * 16) {
        return errno(-14) as u64;
    }
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9) as u64,
    };
    let k = entry.kind as usize;
    // Posicao inicial: RWF_APPEND escreve no fim do arquivo.
    let mut pos: usize = if is_write && flags & 0x10 != 0 {
        match k {
            kk if kk == process::FD_EXT2 => {
                match crate::ext2::stat_ino(entry.sock as u32) {
                    Ok(i) => i.size as usize,
                    Err(_) => return errno(-9) as u64,
                }
            }
            kk if kk == process::FD_TMP => crate::tmpfs::tmp_len(entry.sock as usize),
            kk if kk == process::FD_MEMPOOL => {
                match crate::anon::memfd_info(entry.sock as usize) {
                    Some((_, s)) => s,
                    None => return errno(-9) as u64,
                }
            }
            _ => return errno(-29) as u64, // ESPIPE
        }
    } else {
        offset as usize
    };
    let mut total: usize = 0;
    for i in 0..iovcnt {
        let base = unsafe { *((iov_ptr + i * 16) as *const usize) };
        let len = unsafe { *((iov_ptr + i * 16 + 8) as *const usize) };
        if len == 0 {
            continue;
        }
        if !syscall::user_range_ok(base, len) {
            return if total > 0 { total as u64 } else { errno(-14) as u64 };
        }
        let n: usize = match k {
            kk if kk == process::FD_FILE => {
                if is_write {
                    return errno(-30) as u64; // EROFS
                }
                let idx = entry.sock as usize;
                if idx >= initramfs::FILES.len() {
                    return errno(-9) as u64;
                }
                let data = initramfs::FILES[idx].data;
                if pos >= data.len() {
                    0
                } else {
                    let n = core::cmp::min(len, data.len() - pos);
                    unsafe {
                        core::ptr::copy_nonoverlapping(data.as_ptr().add(pos), base as *mut u8, n);
                    }
                    n
                }
            }
            kk if kk == process::FD_SYS => {
                if is_write {
                    return errno(-30) as u64;
                }
                let data = sys_content(entry.sock as u8);
                if pos >= data.len() {
                    0
                } else {
                    let n = core::cmp::min(len, data.len() - pos);
                    unsafe {
                        core::ptr::copy_nonoverlapping(data.as_ptr().add(pos), base as *mut u8, n);
                    }
                    n
                }
            }
            // /proc e /sys dinamico (Fase 6 item 29): o conteudo e
            // gerado a cada read (nao ha slice estatico) — gera num
            // buffer da pilha e copia a partir de `pos`, como o
            // FD_SYS acima. Escrita da EROFS.
            kk if kk == process::FD_PROC => {
                if is_write {
                    return errno(-30) as u64;
                }
                let mut cbuf = [0u8; 2048];
                let pid = entry.sock as usize;
                let kind = (entry.spare >> process::FD_ID_SHIFT) & 0xF;
                let clen = if pid == 0 {
                    procfs::root_file_content(kind, &mut cbuf)
                } else {
                    procfs::pid_file_content(pid, kind, &mut cbuf)
                };
                if pos >= clen {
                    0
                } else {
                    let n = core::cmp::min(len, clen - pos);
                    unsafe {
                        core::ptr::copy_nonoverlapping(cbuf.as_ptr().add(pos), base as *mut u8, n);
                    }
                    n
                }
            }
            kk if kk == process::FD_SYSDYN => {
                if is_write {
                    return errno(-30) as u64;
                }
                let mut cbuf = [0u8; 512];
                let clen = sysfs::file_content(entry.sock, &mut cbuf);
                if pos >= clen {
                    0
                } else {
                    let n = core::cmp::min(len, clen - pos);
                    unsafe {
                        core::ptr::copy_nonoverlapping(cbuf.as_ptr().add(pos), base as *mut u8, n);
                    }
                    n
                }
            }
            kk if kk == process::FD_TMP => {
                let idx = entry.sock as usize;
                if is_write {
                    let data = unsafe { core::slice::from_raw_parts(base as *const u8, len) };
                    crate::tmpfs::tmp_write(idx, pos, data)
                } else {
                    let ubuf = unsafe { core::slice::from_raw_parts_mut(base as *mut u8, len) };
                    crate::tmpfs::tmp_read(idx, pos, ubuf)
                }
            }
            kk if kk == process::FD_MEMPOOL => {
                let idx = entry.sock as usize;
                let (base_va, size) = match crate::anon::memfd_info(idx) {
                    Some(v) => v,
                    None => return errno(-9) as u64,
                };
                if is_write {
                    let need = pos.checked_add(len);
                    let need = match need {
                        Some(n) => n,
                        None => return errno(-27) as u64, // EFBIG
                    };
                    if need > size {
                        if !crate::anon::memfd_resize(idx, need) {
                            return errno(-12) as u64;
                        }
                        let (base_va2, _) = match crate::anon::memfd_info(idx) {
                            Some(v) => v,
                            None => return errno(-9) as u64, // EBADF: sumiu no resize
                        };
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                base as *const u8,
                                (base_va2 + pos) as *mut u8,
                                len,
                            );
                        }
                        len
                    } else {
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                base as *const u8,
                                (base_va + pos) as *mut u8,
                                len,
                            );
                        }
                        len
                    }
                } else {
                    if pos >= size {
                        0
                    } else {
                        let n = core::cmp::min(len, size - pos);
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                (base_va + pos) as *const u8,
                                base as *mut u8,
                                n,
                            );
                        }
                        n
                    }
                }
            }
            kk if kk == process::FD_BLK => {
                // Disco virtio-blk (Fase 3 item 11): I/O posicional
                // alinhado a setor (pos e len em bytes, multiplos de
                // 512 — ver block.rs).
                if is_write {
                    match crate::block::write_user(pos as u64, base, len) {
                        Ok(n) => n,
                        Err(e) => return errno(e as i64),
                    }
                } else {
                    match crate::block::read_user(pos as u64, base, len) {
                        Ok(n) => n,
                        Err(e) => return errno(e as i64),
                    }
                }
            }
            kk if kk == process::FD_EXT2 => {
                // Arquivo do ext2 montado em /home (Fase 3 item 12).
                let ino = entry.sock as u32;
                if is_write {
                    match crate::ext2::write(ino, pos, base, len) {
                        Ok(n) => n,
                        Err(e) => return errno(e as i64),
                    }
                } else {
                    match crate::ext2::read(ino, pos, base, len) {
                        Ok(n) => n,
                        Err(e) => return errno(e as i64),
                    }
                }
            }
            _ => return errno(-29) as u64, // ESPIPE: socket/pipe/tty/dir
        };
        total += n;
        pos += n;
        // Leitura curta (EOF) ou escrita curta: para (como o Linux).
        if n < len {
            break;
        }
    }
    total as u64
}

// --- Capabilities: capget(125)/capset(126) (Fase 8 item 34) ---
//
// struct __user_cap_header_struct { u32 version; int pid; } (8B)
// struct __user_cap_data_struct { u32 effective, permitted,
//   inheritable; }[2] (24B) — o u64 de cada conjunto e partido em
// lo (data[0]) e hi (data[1]).

const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;

/// capget(header, data): le os 3 conjuntos do processo `pid`
/// (0 = o chamador). Outro processo: so com euid 0 ou mesmo euid.
fn do_capget(hdr_ptr: usize, data_ptr: usize) -> u64 {
    if !syscall::user_range_ok(hdr_ptr, 8) || !syscall::user_range_ok(data_ptr, 24) {
        return errno(-14);
    }
    let version = r32(hdr_ptr, 0);
    if version != LINUX_CAPABILITY_VERSION_3 {
        return errno(-22);
    }
    let pid = r32(hdr_ptr, 4) as i32;
    let target = if pid == 0 {
        unsafe { process::current_pcb_pub() }
    } else {
        unsafe { process::find_pid(pid as usize) }
    };
    if target.is_null() {
        return errno(-3); // ESRCH
    }
    let me = unsafe { process::current_pcb_pub() };
    if !me.is_null() && target != me {
        unsafe {
            if (*me).euid != 0 && (*me).euid != (*target).euid {
                return errno(-1);
            }
        }
    }
    unsafe {
        let eff = (*target).cap_effective;
        let prm = (*target).cap_permitted;
        let inh = (*target).cap_inheritable;
        w32(data_ptr, 0, eff as u32);
        w32(data_ptr, 4, prm as u32);
        w32(data_ptr, 8, inh as u32);
        w32(data_ptr, 12, (eff >> 32) as u32);
        w32(data_ptr, 16, (prm >> 32) as u32);
        w32(data_ptr, 20, (inh >> 32) as u32);
    }
    0
}

/// capset(header, data): escreve os 3 conjuntos do processo `pid`.
/// Regras (capabilities(7)): efetivo' ⊆ permitido'; sem CAP_SETPCAP
/// no efetivo do chamador, permitido' ⊆ permitido e herdavel' ⊆
/// herdavel | permitido; e permitido' ⊆ limitante (o teto). Outro
/// processo: exige CAP_SETPCAP no efetivo do chamador.
fn do_capset(hdr_ptr: usize, data_ptr: usize) -> u64 {
    if !syscall::user_range_ok(hdr_ptr, 8) || !syscall::user_range_ok(data_ptr, 24) {
        return errno(-14);
    }
    let version = r32(hdr_ptr, 0);
    if version != LINUX_CAPABILITY_VERSION_3 {
        return errno(-22);
    }
    let pid = r32(hdr_ptr, 4) as i32;
    let target = if pid == 0 {
        unsafe { process::current_pcb_pub() }
    } else {
        unsafe { process::find_pid(pid as usize) }
    };
    if target.is_null() {
        return errno(-3); // ESRCH
    }
    let me = unsafe { process::current_pcb_pub() };
    if me.is_null() {
        return errno(-2);
    }
    let new_eff = (r32(data_ptr, 0) as u64) | ((r32(data_ptr, 12) as u64) << 32);
    let new_prm = (r32(data_ptr, 4) as u64) | ((r32(data_ptr, 16) as u64) << 32);
    let new_inh = (r32(data_ptr, 8) as u64) | ((r32(data_ptr, 20) as u64) << 32);
    if new_eff & !crate::caps::CAP_FULL != 0
        || new_prm & !crate::caps::CAP_FULL != 0
        || new_inh & !crate::caps::CAP_FULL != 0
    {
        return errno(-22); // bit alem de CAP_LAST_CAP
    }
    unsafe {
        let has_setpcap = crate::caps::capable(crate::caps::CAP_SETPCAP);
        if target != me && !has_setpcap {
            return errno(-1);
        }
        if new_eff & !new_prm != 0 {
            return errno(-1); // efetivo fora do permitido
        }
        if new_prm & !(*target).cap_bounding != 0 {
            return errno(-1); // permitido fora do limitante
        }
        if !has_setpcap {
            if new_prm & !(*target).cap_permitted != 0 {
                return errno(-1); // subir o permitido sem SETPCAP
            }
            if new_inh & !((*target).cap_inheritable | (*target).cap_permitted) != 0 {
                return errno(-1); // herdavel fora de (herdavel|permitido)
            }
        }
        (*target).cap_effective = new_eff;
        (*target).cap_permitted = new_prm;
        (*target).cap_inheritable = new_inh;
    }
    0
}

pub fn linux_syscall_dispatch(
    num: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
) -> u64 {
    unsafe {
        let i = SYSCALL_RING_IDX;
        SYSCALL_RING[i] = (crate::process::current_pid(), num, a1);
        SYSCALL_RING_IDX = (i + 1) % 64;
        // Detector de spin (item 22, hang do tar): se o MESMO pid
        // fizer a MESMA syscall 5000 vezes seguidas (sem outra
        // syscall no meio), ele esta em laco apertado — despeja
        // pid + numero da syscall. Um read bloqueante nao dispara
        // (ele fica dentro de uma so chamada); um laco de
        // read-com-EAGAIN/EINTR dispara na hora.
        static mut SPIN_PID: usize = 0;
        static mut SPIN_NUM: u64 = 0;
        static mut SPIN_COUNT: u64 = 0;
        let cur = crate::process::current_pid();
        if cur == SPIN_PID && num == SPIN_NUM {
            SPIN_COUNT += 1;
            if SPIN_COUNT == 1000 {
                crate::serial_write_str("[SPIN pid=");
                crate::serial_write_num(cur);
                crate::serial_write_str(" num=");
                crate::serial_write_num(num as usize);
                crate::serial_write_str(" a1=");
                crate::serial_write_num(a1 as usize);
                crate::serial_write_str("]\n");
                SPIN_COUNT = 0;
            }
        } else {
            SPIN_PID = cur;
            SPIN_NUM = num;
            SPIN_COUNT = 1;
        }
    }
    // Preempcao cooperativa + flush do fb (Fase 6): ver tick_hook().
    syscall::tick_hook();
    let a1 = a1 as usize;
    let a2 = a2 as usize;
    let a3 = a3 as usize;
    let a4 = a4 as usize;
    let a5 = a5 as usize;
    // Seccomp (Fase 8 item 34): o filtro/strict do processo atual
    // decide se a syscall roda. KILL morre com SIGKILL (die_by_
    // signal nao retorna); TRAP entrega SIGSYS e a syscall
    // devolve -ENOSYS; ERRNO devolve -errno. O modo 0 (a maioria
    // dos processos) passa direto — custo de um branch por syscall.
    match crate::seccomp::check_current(
        num,
        [a1 as u64, a2 as u64, a3 as u64, a4 as u64, a5 as u64, a6],
    ) {
        crate::seccomp::Action::Allow => {}
        crate::seccomp::Action::Errno(e) => return errno(-(e as i64)),
        crate::seccomp::Action::Kill => unsafe {
            crate::syscall::die_by_signal(9);
        },
        crate::seccomp::Action::Trap => {
            let cur = process::current_pid();
            unsafe {
                process::deliver_to_pid(cur, 31, -1);
            }
            return errno(-38);
        }
    }
    let r = match num {
        0 => syscall::do_read(a1, a2, a3) as u64,
        1 => syscall::do_write(a1, a2, a3) as u64,
        2 => do_openat(AT_FDCWD, a1, a2, a3 as u32),
        3 => syscall::do_close(a1) as u64,
        4 => {
            let path = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            stat_path(path, a2, true)
        }
        5 => stat_fd(a1, a2),
        6 => {
            let path = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            stat_path(path, a2, false)
        }
        7 => {
            // poll(fds, nfds, timeout_ms). timeout -1 = infinito.
            let r = syscall::do_poll(a1, a2, a3) as u64;
            r
        }
        8 => syscall::do_lseek(a1, a2, a3) as u64,
        9 => {
            // mmap(addr, len, prot, flags, fd, off).
            // MAP_FIXED e ignorado (o kernel escolhe o endereco);
            // fd -1 (usize::MAX) = anonimo, fd valido = mmap de arquivo.
            if a2 == 0 {
                return errno(-12);
            }
            syscall::do_mmap(a1, a2, a3, a4, a5, a6 as usize) as u64
        }
        10 => syscall::do_mprotect(a1, a2, a3) as u64, // mprotect real (PTE+faixas)
        11 => syscall::do_munmap(a1, a2) as u64,
        12 => syscall::do_brk(a1) as u64,
        13 => {
            // rt_sigaction(signum, act, oldact, sigsetsize).
            // Layout do kernel (uapi asm/signal.h, x86_64 — 32 bytes):
            // sa_handler (8), sa_flags (8), sa_restorer (8),
            // sa_mask (sigset_t do kernel, 8 bytes). O musl (e a
            // glibc) TRADUZ o struct do userland p/ este layout
            // antes da syscall — o struct do userland tem outra
            // ordem (handler, mask[16], flags, restorer). A versao
            // anterior lia handler/mask/flags/restorer e o restorer
            // vinha 0 (era a mascara) — o handler retornava p/ 0 e
            // o processo morria com RIP=0 (EXC vec=14 rip=0x0).
            // Guarda o handler no PCB (Fase 1 item 2): o #PF em Ring
            // 3 entrega o SIGSEGV a ele. SIGKILL (9) e SIGSTOP (19)
            // nao podem ser capturados (o Linux ignora a instalacao).
            if a4 != 8 {
                return errno(-22);
            }
            let signum = a1;
            if signum == 0 || signum > 31 {
                return errno(-22);
            }
            if a3 != 0 {
                if !syscall::user_range_ok(a3, 32) {
                    return errno(-14);
                }
                let pcb = unsafe { process::current_pcb_pub() };
                let cur = if pcb.is_null() {
                    process::SigAction { handler: 0, flags: 0, restorer: 0, mask: 0 }
                } else {
                    unsafe { (*pcb).sig_handlers[signum] }
                };
                w64(a3, 0, cur.handler as u64);
                w64(a3, 8, cur.flags);
                w64(a3, 16, cur.restorer as u64);
                w64(a3, 24, cur.mask);
            }
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 32) {
                    return errno(-14);
                }
                if signum != 9 && signum != 19 {
                    let pcb = unsafe { process::current_pcb_pub() };
                    if !pcb.is_null() {
                        unsafe {
                            (*pcb).sig_handlers[signum] = process::SigAction {
                                handler: r64(a2, 0) as usize,
                                flags: r64(a2, 8),
                                restorer: r64(a2, 16) as usize,
                                mask: r64(a2, 24),
                            };
                        }
                    }
                }
            }
            0
        }
        14 => {
            // rt_sigprocmask(how, set, oldset, sigsetsize).
            // how: 0=BLOCK, 1=UNBLOCK, 2=SETMASK.
            if a4 != 8 {
                return errno(-22);
            }
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-14);
            }
            if a3 != 0 {
                if !syscall::user_range_ok(a3, 8) {
                    return errno(-14);
                }
                w64(a3, 0, unsafe { (*pcb).sig_mask });
            }
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 8) {
                    return errno(-14);
                }
                let set = r64(a2, 0);
                unsafe {
                    match a1 {
                        0 => (*pcb).sig_mask |= set,
                        1 => (*pcb).sig_mask &= !set,
                        2 => (*pcb).sig_mask = set,
                        _ => return errno(-22),
                    }
                }
            }
            0
        }
        15 => {
            // rt_sigreturn: restaura o contexto do ucontext do frame
            // rt (o restorer __restore_rt do musl chama esta syscall
            // com o rsp na base do frame). Le o ucontext em rsp+8 e
            // redireciona o sysret p/ o contexto restaurado.
            crate::compat::linux::star::do_sigreturn()
        }
        16 => do_ioctl_linux(a1, a2, a3),
        17 => do_pread_pwrite(a1, a2, a3, a4, false),
        18 => do_pread_pwrite(a1, a2, a3, a4, true),
        19 => do_readv(a1, a2, a3),
        20 => do_writev(a1, a2, a3),
        21 => {
            // access(path, mode).
            let path = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            // /tmp e /var (tmpfs, item 13 / item 23): resolve o
            // caminho absoluto e faz stat direto no tmpfs (o
            // resolve_path nao conhece subcaminhos de /tmp nem de
            // /var). A checagem e por perm_ok (dono/grupo/outro),
            // nao mais "W_OK sempre passa".
            {
                let mut raw = [0u8; 256];
                let raw_len = make_absolute(path, &mut raw);
                if raw_len > 0 {
                    let mut norm = [0u8; 256];
                    let nlen = normalize_path(&raw[..raw_len], &mut norm);
                    if nlen > 0 {
                        if let Ok(s) = core::str::from_utf8(&norm[..nlen]) {
                            if is_tmpfs_path(s) {
                                let mut rbuf = [0u8; 256];
                                let rlen = tmpfs_rel(s, &mut rbuf);
                                let rel = match core::str::from_utf8(&rbuf[..rlen]) {
                                    Ok(r) => r,
                                    Err(_) => return errno(-2),
                                };
                                return match stat_tmp_info(
                                    rel,
                                    a4 & AT_SYMLINK_NOFOLLOW == 0,
                                ) {
                                    Some((_, mode, is_dir, _, _, _)) => {
                                        let (uid, gid) = match crate::tmpfs::tmp_lookup(
                                            rel.as_bytes(),
                                            false,
                                        ) {
                                            Some(idx) if idx != usize::MAX => {
                                                crate::tmpfs::tmp_node_ids(idx)
                                                    .unwrap_or((0, 0))
                                            }
                                            _ => (0, 0), // a raiz /tmp (ou /var)
                                        };
                                        let _ = is_dir;
                                        // a2: F_OK=0, X_OK=1, W_OK=2,
                                        // R_OK=4 — os mesmos bits do
                                        // `want` do perm_ok.
                                        if process::perm_ok(
                                            mode,
                                            uid,
                                            gid,
                                            a2 as u32 & 0o7,
                                        ) {
                                            0
                                        } else {
                                            errno(-13) // EACCES
                                        }
                                    }
                                    None => errno(-2),
                                };
                            }
                        }
                    }
                }
            }
            let node = resolve_path(path, true);
            match node {
                VfsNode::NotFound => errno(-2),
                VfsNode::File(_) | VfsNode::Dir(_) | VfsNode::DevNull | VfsNode::DevFb0
                | VfsNode::DevTty0 | VfsNode::DevInputEvent0 | VfsNode::DevInputEvent1 | VfsNode::DevPtmx
                | VfsNode::DevPts(_) | VfsNode::DevDri | VfsNode::DevDriRender | VfsNode::DevBlk
                | VfsNode::DevUsbBlk | VfsNode::DevKernel
                | VfsNode::DevUsbPart(_) | VfsNode::DevBlkPart(_)
                | VfsNode::DevSnd | VfsNode::DevUsb
                | VfsNode::DevUrandom | VfsNode::DevRandom
                | VfsNode::ProcSelfExe | VfsNode::SysFile(_)
                | VfsNode::ProcFile(_) | VfsNode::ProcPid(..) | VfsNode::ProcPidFd(..)
                | VfsNode::ProcSelf | VfsNode::SysDynDir(..) | VfsNode::SysDynFile(_) => {
                    if a2 & 2 != 0 {
                        // W_OK: FS somente-leitura (salvo /dev/null).
                        match node {
                            VfsNode::DevNull | VfsNode::DevFb0 | VfsNode::DevTty0
                            | VfsNode::DevDri | VfsNode::DevDriRender | VfsNode::DevBlk
                            | VfsNode::DevUsbBlk
                            | VfsNode::DevUsbPart(_) | VfsNode::DevBlkPart(_)
                            | VfsNode::DevSnd | VfsNode::DevUsb
                            | VfsNode::DevUrandom | VfsNode::DevRandom => 0,
                            _ => errno(-30),
                        }
                    } else if a2 & 1 != 0 {
                        // X_OK: arquivo executavel. Antes era so o
                        // sufixo ".elf" no caminho — mas os modulos do
                        // fvwm (/usr/libexec/fvwm/2.6.9/FvwmIconMan, sem
                        // sufixo) e os binarios /bin/* tambem sao ELF e
                        // o fvwm procura modulos com access(X_OK). O
                        // teste certo e o magic ELF no conteudo (o
                        // execve do kernel tambem carrega por magic,
                        // nao por extensao).
                        match node {
                            VfsNode::Dir(_) => 0,
                            // Diretorios do /proc e do /sys dinamico:
                            // X_OK = pode atravessar (como um Dir).
                            VfsNode::ProcPid(_, k)
                                if k == procfs::PP_DIR || k == procfs::PP_FD =>
                            {
                                0
                            }
                            VfsNode::SysDynDir(..) | VfsNode::ProcSelf => 0,
                            VfsNode::File(i) => {
                                let d = initramfs::FILES[i].data;
                                if d.len() >= 4
                                    && d[0] == 0x7f
                                    && d[1] == b'E'
                                    && d[2] == b'L'
                                    && d[3] == b'F'
                                {
                                    0
                                } else {
                                    errno(-13)
                                }
                            }
                            _ => errno(-13),
                        }
                    } else {
                        0
                    }
                }
                VfsNode::Link(_) => 0,
                VfsNode::Ext2(ino) => {
                    // /home (ext2, gravavel): checagem por perm_ok
                    // (Fase 8 item 23) — dono/grupo/outro, root passa
                    // sempre. F_OK (a2==0) so exige existir.
                    let inode = match crate::ext2::stat_ino(ino) {
                        Ok(i) => i,
                        Err(e) => return errno(e as i64),
                    };
                    if process::perm_ok(
                        inode.mode as u32,
                        inode.uid as u32,
                        inode.gid as u32,
                        a2 as u32 & 0o7,
                    ) {
                        0
                    } else {
                        errno(-13) // EACCES
                    }
                }
            }
        }
        22 => syscall::do_pipe(a1, 0) as u64,
        23 => {
            // select(nfds, readfds, writefds, exceptfds, timeval*).
            let timeout_ms = if a5 == 0 {
                usize::MAX
            } else {
                if !syscall::user_range_ok(a5, 16) {
                    return errno(-14);
                }
                let sec = unsafe { *(a5 as *const i64) };
                let usec = unsafe { *(a5 as *const i64).add(1) };
                if sec < 0 {
                    return errno(-22);
                }
                let mut ms = (sec as usize).saturating_mul(1000) + (usec as usize) / 1000;
                if ms > 60000 {
                    ms = 60000;
                }
                ms
            };
            let r = do_select_linux(a1, a2, a3, a4, timeout_ms);
            r
        }
        24 => {
            syscall::do_yield();
            0
        }
        32 => syscall::do_dup(a1) as u64,
        33 => syscall::do_dup2(a1, a2) as u64,
        34 => {
            // pause: cede a CPU uma vez e retorna -EINTR.
            syscall::do_yield();
            errno(-4)
        }
        35 => {
            // nanosleep(req, rem): espera de verdade ate o deadline
            // (PIT 1000 Hz). Sem relogio retornava na hora e o X/
            // Openbox nunca viam o tempo avancar. Interrompido por
            // sinal -> -EINTR e o tempo restante em `rem` (POSIX).
            match read_timespec_ns(a1) {
                Some(ns) => {
                    let deadline = crate::drivers::pit::now_ns().saturating_add(ns);
                    if sleep_until_ns(deadline) {
                        let rem = deadline.saturating_sub(crate::drivers::pit::now_ns());
                        write_timespec_ns(a2, rem);
                        return errno(-4);
                    }
                    0
                }
                None => errno(-22),
            }
        }
        36 => {
            // getitimer(which, curr_value): ITIMER_REAL=0, VIRTUAL=1,
            // PROF=2. struct itimerval {it_interval (16), it_value (16)}.
            if a1 > 2 {
                return errno(-22);
            }
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 32) {
                    return errno(-14);
                }
                let pcb = unsafe { process::current_pcb_pub() };
                if pcb.is_null() {
                    return errno(-2);
                }
                unsafe {
                    let now = crate::drivers::pit::now_ns() / 1_000_000;
                    let it = (*pcb).itimers[a1 as usize];
                    let rem = if it.next == 0 {
                        0
                    } else if it.next > now {
                        it.next - now
                    } else {
                        0
                    };
                    w64(a2, 0, it.interval / 1000);
                    w64(a2, 8, (it.interval % 1000) * 1_000_000);
                    w64(a2, 16, rem / 1000);
                    w64(a2, 24, (rem % 1000) * 1_000_000);
                }
            }
            0
        }
        37 => {
            // alarm(seconds): arma o SIGALRM em `seconds` segundos;
            // retorna os segundos restantes do alarme anterior (0 se
            // nao havia). seconds=0 cancela.
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                let now = crate::drivers::pit::now_ns() / 1_000_000;
                let prev = if (*pcb).alarm_at == 0 {
                    0
                } else if (*pcb).alarm_at > now {
                    ((*pcb).alarm_at - now + 999) / 1000
                } else {
                    0
                };
                (*pcb).alarm_at = if a1 == 0 {
                    0
                } else {
                    now + a1 as u64 * 1000
                };
                prev
            }
        }
        38 => {
            // setitimer(which, new_value, old_value).
            if a1 > 2 {
                return errno(-22);
            }
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                if a3 != 0 {
                    if !syscall::user_range_ok(a3, 32) {
                        return errno(-14);
                    }
                    let now = crate::drivers::pit::now_ns() / 1_000_000;
                    let it = (*pcb).itimers[a1 as usize];
                    let rem = if it.next == 0 {
                        0
                    } else if it.next > now {
                        it.next - now
                    } else {
                        0
                    };
                    w64(a3, 0, it.interval / 1000);
                    w64(a3, 8, (it.interval % 1000) * 1_000_000);
                    w64(a3, 16, rem / 1000);
                    w64(a3, 24, (rem % 1000) * 1_000_000);
                }
                if a2 != 0 {
                    let interval_ms = match read_timespec_ns(a2) {
                        Some(ns) => ns / 1_000_000,
                        None => return errno(-14),
                    };
                    let value_ms = match read_timespec_ns(a2 + 16) {
                        Some(ns) => ns / 1_000_000,
                        None => return errno(-14),
                    };
                    let now = crate::drivers::pit::now_ns() / 1_000_000;
                    (*pcb).itimers[a1 as usize].interval = interval_ms;
                    (*pcb).itimers[a1 as usize].next = if value_ms == 0 {
                        0
                    } else {
                        now + value_ms
                    };
                }
            }
            0
        }
        39 => process::current_tgid() as u64, // getpid (= tgid; p/ thread, o pid do lider)
        40 => do_sendfile(a1, a2, a3, a4),
        41 => {
            // socket(domain, type, protocol).
            // AF_UNIX (1): o de sempre. AF_INET (2): pilha TCP/IP
            // (Fase 4 item 15). `type` traz SOCK_NONBLOCK (0x800) e
            // SOCK_CLOEXEC (0x80000) nos bits altos.
            let ty = a2 & 0xFF;
            let nonblock = a2 & 0x800 != 0;
            if a1 == 2 {
                let kind = match ty {
                    1 => crate::net::SK_STREAM,
                    2 => crate::net::SK_DGRAM,
                    3 => crate::net::SK_RAW,
                    _ => return errno(-95), // EOPNOTSUPP
                };
                // RAW so ICMP (1): o resto nao tem entrega definida.
                if kind == crate::net::SK_RAW && a3 != 1 {
                    return errno(-93); // EPROTONOSUPPORT
                }
                match crate::net::sock_create(kind, a3 as u8) {
                    Some(idx) => {
                        match unsafe {
                            process::fd_alloc(process::FD_INET as u8, idx as u16)
                        } {
                            Some(fd) => {
                                if nonblock {
                                    unsafe { process::fd_set_nonblock(fd, true) };
                                }
                                fd as u64
                            }
                            None => {
                                crate::net::sock_destroy(idx);
                                errno(-24) // EMFILE
                            }
                        }
                    }
                    None => errno(-24), // EMFILE
                }
            } else if a1 == 1 {
                // AF_UNIX: SOCK_STREAM (1) e o de sempre; SOCK_DGRAM
                // (2) e datagrama (Fase 8 item 30 — /dev/log do syslog).
                if ty == 2 {
                    syscall::do_socket_dgram() as u64
                } else if ty == 1 {
                    syscall::do_socket() as u64
                } else {
                    errno(-95) // EOPNOTSUPP
                }
            } else {
                errno(-97) // EAFNOSUPPORT
            }
        }
        42 => {
            // connect(fd, sockaddr*, addrlen).
            if a3 < 2 || !syscall::user_range_ok(a2, a3) {
                return errno(-22);
            }
            // AF_INET (item 15): sockaddr_in (fam 2, porta BE, addr BE).
            if let Some(e) = unsafe { process::fd_get(a1) } {
                if e.kind as usize == process::FD_INET {
                    let fam = unsafe { *(a2 as *const u16) };
                    if fam != 2 || a3 < 16 {
                        return errno(-97);
                    }
                    let port = u16::from_be(unsafe { *(a2 as *const u16).add(1) });
                    let ip = u32::from_be(unsafe { *(a2 as *const u32).add(1) });
                    let nonblock = e.spare & process::FD_NONBLOCK != 0;
                    return match crate::net::sock_connect(e.sock as usize, ip, port, nonblock) {
                        0 => 0,
                        e => errno(e as i64),
                    };
                }
            }
            if unsafe { *(a2 as *const u16) } != 1 {
                return errno(-97);
            }
            let plen = core::cmp::min(a3 - 2, 107);
            let mut pbuf = [0u8; 108];
            let mut len = 0;
            if plen > 0 && unsafe { *((a2 + 2) as *const u8) } == 0 {
                // Socket ABSTRATO (mesmo encoding do bind: NUL inicial).
                pbuf[0] = 0;
                len = 1;
                for i in 1..plen {
                    pbuf[i] = unsafe { *((a2 + 2 + i) as *const u8) };
                    len += 1;
                }
            } else {
                for i in 0..plen {
                    let c = unsafe { *((a2 + 2 + i) as *const u8) };
                    if c == 0 {
                        break;
                    }
                    pbuf[i] = c;
                    len += 1;
                }
            }
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            if entry.kind as usize != process::FD_SOCKET {
                return errno(-9);
            }
            let client_ep = entry.sock as usize;
            // Datagrama (Fase 8 item 30): sem accept — liga o peer
            // direto no endpoint com bind no caminho (o syslogd no
            // /dev/log). Sem ninguem la: ECONNREFUSED.
            if crate::socket::is_dgram(client_ep) {
                return if crate::socket::dgram_connect(client_ep, &pbuf[..len]) {
                    0
                } else {
                    errno(-111)
                };
            }
            match crate::socket::connect(&pbuf[..len]) {
                Some(server_ep) => {
                    crate::socket::finish_connect(client_ep, server_ep);
                    0
                }
                None => errno(-111), // ECONNREFUSED
            }
        }
        43 => {
            // accept(fd, sockaddr*, addrlen*).
            // AF_INET (item 15): aceita o handshake e devolve o
            // sockaddr_in do peer.
            if let Some(e) = unsafe { process::fd_get(a1) } {
                if e.kind as usize == process::FD_INET {
                    let nonblock = e.spare & process::FD_NONBLOCK != 0;
                    return match crate::net::sock_accept(e.sock as usize, nonblock) {
                        Ok(ns) => {
                            match unsafe {
                                process::fd_alloc(process::FD_INET as u8, ns as u16)
                            } {
                                Some(fd) => {
                                    if a2 != 0 && syscall::user_range_ok(a2, 16) {
                                        if let Some((ip, port)) =
                                            crate::net::sock_getpeername(ns)
                                        {
                                            w16(a2, 0, 2);
                                            w16(a2, 2, port.to_be());
                                            w32(a2, 4, ip.to_be());
                                            if a3 != 0 && syscall::user_range_ok(a3, 4) {
                                                w32(a3, 0, 16);
                                            }
                                        }
                                    }
                                    fd as u64
                                }
                                None => {
                                    crate::net::sock_destroy(ns);
                                    errno(-24) // EMFILE
                                }
                            }
                        }
                        Err(e) => errno(e as i64),
                    };
                }
            }
            let newfd = syscall::do_accept(a1);
            if (newfd as i64) < 0 {
                return newfd as u64;
            }
            if a2 != 0 && syscall::user_range_ok(a2, 2) {
                w16(a2, 0, 1); // AF_UNIX
                if a3 != 0 && syscall::user_range_ok(a3, 4) {
                    w32(a3, 0, 2);
                }
            }
            newfd as u64
        }
        44 => {
            // sendto(fd, buf, len, flags, sockaddr*, addrlen).
            // AF_INET (item 15): com destino, manda p/ ele (UDP/RAW);
            // sem destino, e o send do socket conectado.
            if let Some(e) = unsafe { process::fd_get(a1) } {
                if e.kind as usize == process::FD_INET && a5 != 0 {
                    if a6 < 16 || !syscall::user_range_ok(a5, 16) {
                        return errno(-22);
                    }
                    let fam = unsafe { *(a5 as *const u16) };
                    if fam != 2 {
                        return errno(-97);
                    }
                    let port = u16::from_be(unsafe { *(a5 as *const u16).add(1) });
                    let ip = u32::from_be(unsafe { *(a5 as *const u32).add(1) });
                    if !syscall::user_range_ok(a2, a3) {
                        return errno(-14);
                    }
                    let n = core::cmp::min(a3, 4096);
                    let data =
                        unsafe { core::slice::from_raw_parts(a2 as *const u8, n) };
                    return match crate::net::sock_sendto(e.sock as usize, data, ip, port) {
                        Ok(m) => m as u64,
                        Err(e) => errno(e as i64),
                    };
                }
            }
            syscall::do_write(a1, a2, a3) as u64
        }
        45 => {
            // recvfrom(fd, buf, len, flags, sockaddr*, addrlen*).
            // AF_INET (item 15): preenche o sockaddr_in de origem.
            if let Some(e) = unsafe { process::fd_get(a1) } {
                if e.kind as usize == process::FD_INET {
                    if !syscall::user_range_ok(a2, a3) {
                        return errno(-14);
                    }
                    let nonblock = e.spare & process::FD_NONBLOCK != 0;
                    let n = core::cmp::min(a3, 4096);
                    let ubuf =
                        unsafe { core::slice::from_raw_parts_mut(a2 as *mut u8, n) };
                    return match crate::net::sock_recvfrom(e.sock as usize, ubuf, nonblock) {
                        Ok((m, ip, port)) => {
                            if a5 != 0 && syscall::user_range_ok(a5, 16) {
                                w16(a5, 0, 2);
                                w16(a5, 2, port.to_be());
                                w32(a5, 4, ip.to_be());
                                if a6 != 0 && syscall::user_range_ok(a6 as usize, 4) {
                                    w32(a6 as usize, 0, 16);
                                }
                            }
                            m as u64
                        }
                        Err(e) => errno(e as i64),
                    };
                }
            }
            syscall::do_read(a1, a2, a3) as u64
        }
        46 => do_sendmsg(a1, a2),                    // sendmsg
        47 => do_recvmsg(a1, a2),                    // recvmsg
        48 => 0,                                     // shutdown
        49 => {
            // bind(fd, sockaddr*, addrlen).
            if a3 < 2 || !syscall::user_range_ok(a2, a3) {
                return errno(-22);
            }
            // AF_INET (item 15): sockaddr_in (fam 2, porta BE, addr BE).
            if let Some(e) = unsafe { process::fd_get(a1) } {
                if e.kind as usize == process::FD_INET {
                    let fam = unsafe { *(a2 as *const u16) };
                    if fam != 2 || a3 < 16 {
                        return errno(-97);
                    }
                    let port = u16::from_be(unsafe { *(a2 as *const u16).add(1) });
                    let ip = u32::from_be(unsafe { *(a2 as *const u32).add(1) });
                    return match crate::net::sock_bind(e.sock as usize, ip, port) {
                        0 => 0,
                        e => errno(e as i64),
                    };
                }
            }
            if unsafe { *(a2 as *const u16) } != 1 {
                return errno(-97);
            }
            let plen = core::cmp::min(a3 - 2, 107);
            let mut pbuf = [0u8; 108];
            let mut len = 0;
            if plen > 0 && unsafe { *((a2 + 2) as *const u8) } == 0 {
                // Socket ABSTRATO: sun_path comeca com NUL; o nome sao
                // os bytes apos o NUL, com tamanho addrlen-2 (nao e
                // NUL-terminado). O X usa p/ /tmp/.X11-unix/X0.
                // Guarda com o NUL inicial como marcador.
                pbuf[0] = 0;
                len = 1;
                for i in 1..plen {
                    pbuf[i] = unsafe { *((a2 + 2 + i) as *const u8) };
                    len += 1;
                }
            } else {
                for i in 0..plen {
                    let c = unsafe { *((a2 + 2 + i) as *const u8) };
                    if c == 0 {
                        break;
                    }
                    pbuf[i] = c;
                    len += 1;
                }
            }
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            if entry.kind as usize != process::FD_SOCKET {
                return errno(-9);
            }
            if crate::socket::bind(entry.sock as usize, &pbuf[..len]) {
                0
            } else {
                errno(-98) // EADDRINUSE
            }
        }
        50 => {
            // listen(fd, backlog).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            // AF_INET (item 15).
            if entry.kind as usize == process::FD_INET {
                return match crate::net::sock_listen(entry.sock as usize, a2 as usize) {
                    0 => 0,
                    e => errno(e as i64),
                };
            }
            if entry.kind as usize != process::FD_SOCKET {
                return errno(-9);
            }
            crate::socket::listen(entry.sock as usize);
            0
        }
        51 => {
            // getsockname(fd, sockaddr*, addrlen*).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            if entry.kind as usize == process::FD_INET {
                if a2 == 0 || !syscall::user_range_ok(a2, 16) {
                    return errno(-22);
                }
                match crate::net::sock_getsockname(entry.sock as usize) {
                    Some((ip, port)) => {
                        w16(a2, 0, 2);
                        w16(a2, 2, port.to_be());
                        w32(a2, 4, ip.to_be());
                        if a3 != 0 && syscall::user_range_ok(a3, 4) {
                            w32(a3, 0, 16);
                        }
                        0
                    }
                    None => errno(-9),
                }
            } else if entry.kind as usize == process::FD_SOCKET {
                // AF_UNIX: familia + tamanho (sem caminho guardado).
                if a2 != 0 && syscall::user_range_ok(a2, 2) {
                    w16(a2, 0, 1);
                    if a3 != 0 && syscall::user_range_ok(a3, 4) {
                        w32(a3, 0, 2);
                    }
                }
                0
            } else {
                errno(-9)
            }
        }
        52 => {
            // getpeername(fd, sockaddr*, addrlen*).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            if entry.kind as usize == process::FD_INET {
                if a2 == 0 || !syscall::user_range_ok(a2, 16) {
                    return errno(-22);
                }
                match crate::net::sock_getpeername(entry.sock as usize) {
                    Some((ip, port)) => {
                        w16(a2, 0, 2);
                        w16(a2, 2, port.to_be());
                        w32(a2, 4, ip.to_be());
                        if a3 != 0 && syscall::user_range_ok(a3, 4) {
                            w32(a3, 0, 16);
                        }
                        0
                    }
                    None => errno(-107), // ENOTCONN
                }
            } else if entry.kind as usize == process::FD_SOCKET {
                if a2 != 0 && syscall::user_range_ok(a2, 2) {
                    w16(a2, 0, 1);
                    if a3 != 0 && syscall::user_range_ok(a3, 4) {
                        w32(a3, 0, 2);
                    }
                }
                0
            } else {
                errno(-9)
            }
        }
        53 => syscall::do_socketpair(a1, a2, a3, a4) as u64,
        54 => {
            // setsockopt(fd, level, optname, optval, optlen).
            // SO_PASSCRED (SOL_SOCKET=1, optname=16): com o flag, o
            // recvmsg anexa um cmsg SCM_CREDENTIALS com a credencial
            // do remetente (WebKitGTK). Outras opcoes continuam no
            // stub (0, sem efeito).
            if a2 == 1 && a3 == 16 {
                match unsafe { process::fd_get(a1) } {
                    Some(e) if e.kind as usize == process::FD_SOCKET => {
                        let on = a4 != 0
                            && syscall::user_range_ok(a4, 4)
                            && r32(a4, 0) != 0;
                        crate::socket::set_passcred(e.sock as usize, on);
                        0
                    }
                    _ => errno(-9), // EBADF: fd invalido ou nao-socket
                }
            } else {
                0
            }
        }
        55 => {
            // getsockopt(fd, level, optname, optval, optlen) — item 32.
            // SO_PEERCRED (SOL_SOCKET=1, optname=17): struct ucred
            // (pid/uid/gid, 12 bytes). O tmux usa via getpeereid p/
            // o server_acl_join; o stub antigo devolvia 0 sem
            // escrever nada e o musl lia lixo da pilha como uid.
            // Outras opcoes continuam no stub (0, sem escrever).
            // SO_PASSCRED (SOL_SOCKET=1, optname=16): devolve 1 se o
            // flag esta ligado no socket, 0 se nao.
            if a2 == 1 && a3 == 16 {
                match unsafe { process::fd_get(a1) } {
                    Some(e) if e.kind as usize == process::FD_SOCKET => {
                        let on = crate::socket::passcred(e.sock as usize);
                        if a4 != 0 && syscall::user_range_ok(a4, 4) {
                            w32(a4, 0, on as u32);
                        }
                        if a5 != 0 && syscall::user_range_ok(a5, 4) {
                            w32(a5, 0, 4);
                        }
                        0
                    }
                    _ => errno(-9), // EBADF: fd invalido ou nao-socket
                }
            } else if a2 == 1 && a3 == 17 {
                let fd = a1 as usize;
                let cred = match unsafe { process::fd_get(fd) } {
                    Some(e) if e.kind as usize == process::FD_SOCKET => {
                        crate::socket::peer_cred(e.sock as usize)
                    }
                    _ => None,
                };
                match cred {
                    Some((pid, uid, gid)) => {
                        if a4 != 0 && syscall::user_range_ok(a4, 12) {
                            w32(a4, 0, pid as u32);
                            w32(a4, 4, uid);
                            w32(a4, 8, gid);
                        }
                        if a5 != 0 && syscall::user_range_ok(a5, 4) {
                            w32(a5, 0, 12);
                        }
                        0
                    }
                    None => errno(-107), // ENOTCONN: sem peer
                }
            } else if a2 == 1 && a3 == 1000 {
                // SO_ORRA_DNS (ORRA, sem equivalente Linux; optname
                // 1000, fora da faixa do SOL_SOCKET do Linux):
                // servidor DNS da opcao 6 do DHCP, como struct
                // in_addr (4 bytes, network order — .to_be(), como
                // o getsockname faz com o IP: o u32 interno esta em
                // host order). Dispara o DHCP preguicoso como o
                // getsockname (via net::dns_server). 0.0.0.0 = sem
                // DNS (sem rede ou DHCP sem opcao 6); o resolver do
                // userland cai p/ o fallback 8.8.8.8.
                // Correcao do teste manual, pre-requisito do item 22.
                match unsafe { process::fd_get(a1 as usize) } {
                    Some(e) if e.kind as usize == process::FD_INET => {
                        let dns = crate::net::dns_server();
                        if a4 != 0 && syscall::user_range_ok(a4, 4) {
                            w32(a4, 0, dns.to_be());
                        }
                        if a5 != 0 && syscall::user_range_ok(a5, 4) {
                            w32(a5, 0, 4);
                        }
                        0
                    }
                    _ => errno(-9), // EBADF: fd invalido ou nao-INET
                }
            } else {
                0
            }
        }
        56 => {
            // clone(flags, stack, parent_tidptr, child_tidptr, tls).
            // CLONE_VM sem CLONE_VFORK = thread real (pthread_create):
            // implementado (fork_thread) — o ORRA tem um so espaco de
            // endereco, entao a memoria ja e compartilhada; faltam so
            // TLS/tgid/clear_tid (2026-12-04: o pango do openbox cria
            // a thread '[pango] fontconfig' e sem ela o openbox aborta).
            // CLONE_VM|CLONE_VFORK = vfork (o musl usa p/ popen() e o sh
            // p/ rodar comandos): o filho execve/exit logo; tratar como
            // fork normal (copia o espaco de endereco — o filho nao
            // escreve na memoria do pai antes do exec, que e o uso do
            // popen/sh).
            // A stack do filho (a2) TEM que ser honrada: o __clone do musl
            // passa o arg do filho nela ([RSP] = arg, fn em r9); ignorar
            // a2 fazia o filho ler lixo como arg e o child() do
            // posix_spawn faultar em *(arg+0x98) (EXC vec=14 rip=0x40487b).
            //
            // Namespaces (Fase 8 item 34): CLONE_NEWUTS/NEWNS criam
            // namespaces novos p/ o filho (ver do_fork_linux_ns);
            // NEWUSER/NEWPID/NEWNET/NEWIPC/NEWCGROUP/NEWTIME nao
            // existem aqui -> EINVAL. Thread (CLONE_VM) com flag de
            // namespace -> EINVAL (o Linux tambem barra).
            let ns = a1
                & (crate::namespaces::CLONE_NEWNS
                    | crate::namespaces::CLONE_NEWUTS
                    | crate::namespaces::CLONE_NEW_UNSUPPORTED);
            if ns & crate::namespaces::CLONE_NEW_UNSUPPORTED != 0 {
                return errno(-22);
            }
            let new_uts = ns & crate::namespaces::CLONE_NEWUTS != 0;
            let new_mount = ns & crate::namespaces::CLONE_NEWNS != 0;
            if a1 & 0x100 != 0 && a1 & 0x4000 == 0 {
                if new_uts || new_mount {
                    return errno(-22);
                }
                return do_clone_thread(a1, a2, a3, a4, a5);
            }
            let st = if a2 != 0 { Some(a2) } else { None };
            do_fork_linux_ns(st, new_uts, new_mount)
        }
        57 => do_fork_linux(None),
        58 => do_fork_linux(None), // vfork
        59 => do_execve_linux(a1, a2, a3),
        60 => syscall::do_exit(a1) as u64,
        61 => syscall::do_waitpid(a1, a2, a3) as u64,
        62 => {
            // kill(pid, sig) — logica em syscall::do_kill (Fase 6
            // item 28: compartilhada com a nativa 31).
            syscall::do_kill(a1 as i64, a2 as usize) as u64
        }
        63 => {
            // uname(buf): struct utsname (390 bytes). sysname,
            // release, version e machine sao fixos; nodename e
            // domainname vem do namespace UTS atual (Fase 8 item
            // 34) — cada namespace ve o seu hostname.
            if !syscall::user_range_ok(a1, 390) {
                return errno(-14);
            }
            for i in 0..390 {
                w8(a1, i, 0);
            }
            let fields: [(&str, usize); 4] = [
                ("Linux", 0),
                ("6.6.0-orra", 130),
                ("#1 ORRA SMP", 195),
                ("x86_64", 260),
            ];
            for (s, off) in fields {
                w_bytes(a1, off, s.as_bytes());
            }
            let (hn, hn_len) = crate::namespaces::uts_hostname();
            w_bytes(a1, 65, &hn[..hn_len]);
            let (dn, dn_len) = crate::namespaces::uts_domainname();
            w_bytes(a1, 325, &dn[..dn_len]);
            0
        }
        72 => {
            // fcntl(fd, cmd, arg).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            match a2 {
                // F_DUPFD (0) limpa o FD_CLOEXEC no fd novo;
                // F_DUPFD_CLOEXEC (1030) liga o flag (WebKitGTK).
                0 | 1030 => match unsafe { process::fd_dup_min(a1, a3, a2 == 1030) } {
                    Some(fd) => fd as u64,
                    None => errno(-9),
                }, // F_DUPFD(_CLOEXEC)
                // F_GETFD: devolve FD_CLOEXEC (1) se ligado, 0 se nao.
                1 => {
                    if entry.spare & process::FD_CLOEXEC != 0 {
                        1
                    } else {
                        0
                    }
                }
                // F_SETFD: a3 & 1 liga/desliga o FD_CLOEXEC.
                2 => {
                    unsafe { process::fd_set_cloexec(a1, a3 & 1 != 0); }
                    0
                }
                3 => {
                    // F_GETFL: modo de acesso + O_NONBLOCK se setado.
                    let base = match entry.kind as usize {
                        k if k == process::FD_FILE => 0,
                        k if k == process::FD_DIR => 0,
                        k if k == process::FD_FB0 => 2,
                        k if k == process::FD_DRI => 2,
                        k if k == process::FD_SOCKET => 2,
                        k if k == process::FD_MEMPOOL => 2,
                        k if k == process::FD_NULL => 2,
                        k if k == process::FD_URANDOM => 2,
                        _ => 0,
                    };
                    if entry.spare & process::FD_NONBLOCK != 0 {
                        (base | 0x800) as u64 // O_NONBLOCK
                    } else {
                        base as u64
                    }
                }
                4 => {
                    // F_SETFL: honra O_NONBLOCK (0x800). Antes era no-op
                    // e o read de socket bloqueava para sempre — o X
                    // poe os sockets dos clientes em non-blocking e
                    // espera EAGAIN quando nao ha dado (2026-12-04).
                    let on = (a3 & 0x800) != 0;
                    unsafe { process::fd_set_nonblock(a1, on); }
                    0
                }
                5 | 6 | 7 => 0,   // F_GETLK/F_SETLK/F_SETLKW: sem locks
                _ => errno(-22), // EINVAL
            }
        }
        77 => syscall::do_ftruncate(a1, a2) as u64,
        79 => {
            // getcwd(buf, size).
            if !syscall::user_range_ok(a1, a2) {
                return errno(-14);
            }
            unsafe {
                let pcb = process::current_pcb_pub();
                if pcb.is_null() {
                    return errno(-2);
                }
                let cwd = core::slice::from_raw_parts((*pcb).cwd.as_ptr(), (*pcb).cwd_len);
                if a2 < cwd.len() + 1 {
                    return errno(-34); // ERANGE
                }
                w_bytes(a1, 0, cwd);
                w8(a1, cwd.len(), 0);
                (cwd.len() + 1) as u64
            }
        }
        80 => {
            // chdir(path).
            let path = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            // /tmp (tmpfs, item 13): o resolve_path nao conhece
            // subcaminhos de /tmp — resolve direto no tmpfs.
            {
                let mut raw = [0u8; 256];
                let raw_len = make_absolute(path, &mut raw);
                if raw_len > 0 {
                    let mut norm = [0u8; 256];
                    let nlen = normalize_path(&raw[..raw_len], &mut norm);
                    if nlen > 0 {
                        if let Ok(s) = core::str::from_utf8(&norm[..nlen]) {
                            if s == "/tmp" || s.starts_with("/tmp/") {
                                let rel = s.strip_prefix("/tmp/").unwrap_or("");
                                if !rel.is_empty() {
                                    match crate::tmpfs::tmp_lookup(rel.as_bytes(), false) {
                                        Some(usize::MAX) => {}
                                        Some(idx) => {
                                            let is_dir = crate::tmpfs::tmp_node_info(idx)
                                                .map(|(_, _, d, _, _, _)| d)
                                                .unwrap_or(false);
                                            if !is_dir {
                                                return errno(-20); // ENOTDIR
                                            }
                                        }
                                        None => return errno(-2),
                                    }
                                }
                                unsafe {
                                    let pcb = process::current_pcb_pub();
                                    if pcb.is_null() {
                                        return errno(-2);
                                    }
                                    core::ptr::copy_nonoverlapping(
                                        norm.as_ptr(),
                                        (*pcb).cwd.as_mut_ptr(),
                                        nlen,
                                    );
                                    (*pcb).cwd_len = nlen;
                                }
                                return 0;
                            }
                        }
                    }
                }
            }
            let node = resolve_path(path, true);
            match node {
                VfsNode::Dir(d) => {
                    let mut abs = [0u8; 256];
                    let n = make_absolute(dir_path(d), &mut abs);
                    unsafe {
                        let pcb = process::current_pcb_pub();
                        if pcb.is_null() {
                            return errno(-2);
                        }
                        core::ptr::copy_nonoverlapping(abs.as_ptr(), (*pcb).cwd.as_mut_ptr(), n);
                        (*pcb).cwd_len = n;
                    }
                    0
                }
                VfsNode::NotFound => errno(-2),
                VfsNode::Ext2(ino) => {
                    // Diretorio ext2: o cwd vira o caminho absoluto
                    // normalizado.
                    let inode = match crate::ext2::stat_ino(ino) {
                        Ok(i) => i,
                        Err(e) => return errno(e as i64),
                    };
                    if inode.mode & 0o170000 != 0o040000 {
                        return errno(-20);
                    }
                    let mut raw = [0u8; 256];
                    let rn = make_absolute(path, &mut raw);
                    let mut abs = [0u8; 256];
                    let n = normalize_path(&raw[..rn], &mut abs);
                    if n == 0 {
                        return errno(-2);
                    }
                    unsafe {
                        let pcb = process::current_pcb_pub();
                        if pcb.is_null() {
                            return errno(-2);
                        }
                        core::ptr::copy_nonoverlapping(abs.as_ptr(), (*pcb).cwd.as_mut_ptr(), n);
                        (*pcb).cwd_len = n;
                    }
                    0
                }
                _ => errno(-20), // ENOTDIR
            }
        }
        95 => 0o022, // umask: retorna a mascara antiga
        96 => {
            // gettimeofday(tv, tz): relogio desde o boot (PIT),
            // mesma base do clock_gettime. Antes {0,0} congelava
            // System.currentTimeMillis dependendo do caminho.
            if a1 != 0 {
                if !syscall::user_range_ok(a1, 16) {
                    return errno(-14);
                }
                let ns = crate::drivers::pit::now_ns();
                w64(a1, 0, ns / 1_000_000_000);
                w64(a1, 8, (ns % 1_000_000_000) / 1000);
            }
            0
        }
        97 => {
            // getrlimit(resource, rlimit*): le do PCB (setrlimit
            // escreve aqui; padrao: NOFILE=64, resto infinito).
            if a1 >= 16 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a2, 16) {
                return errno(-14);
            }
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            let [cur, max] = unsafe { (*pcb).rlimits[a1 as usize] };
            w64(a2, 0, cur as u64);
            w64(a2, 8, max as u64);
            0
        }
        99 => {
            // sysinfo(info): struct sysinfo (112 bytes).
            if !syscall::user_range_ok(a1, 112) {
                return errno(-14);
            }
            for i in 0..112 {
                w8(a1, i, 0);
            }
            w64(a1, 32, 256 * 1024 * 1024); // totalram 256 MB
            w64(a1, 40, 200 * 1024 * 1024); // freeram 200 MB
            w64(a1, 80, 4); // procs
            w32(a1, 104, 1); // mem_unit
            0
        }
        100 => {
            // times(tms): {0,0,0,0}.
            if a1 != 0 {
                if !syscall::user_range_ok(a1, 32) {
                    return errno(-14);
                }
                for i in 0..32 {
                    w8(a1, i, 0);
                }
            }
            0
        }
        102 => process::current_uid() as u64, // getuid (= ruid)
        103 => {
            // syslog(type, buf, len) — klogctl (Fase 8 item 30): le o
            // anel de log do kernel (o que o `dmesg` mostra) e limpa.
            // Acoes (man 2 syslog): 0=CLOSE, 1=OPEN, 2=READ,
            // 3=READ_ALL, 4=READ_CLEAR, 5=CLEAR, 6=CONSOLE_OFF,
            // 7=CONSOLE_ON, 8=CONSOLE_LEVEL, 9=SIZE_UNREAD,
            // 10=SIZE_BUFFER. O resto: EINVAL.
            match a1 {
                0 | 1 | 6 | 7 => 0,
                8 => 0, // CONSOLE_LEVEL: sem filtro por nivel aqui
                2 | 3 | 4 => {
                    // READ (2, destrutiva), READ_ALL (3) e READ_CLEAR
                    // (4, le tudo e limpa). O buffer do usuario ja foi
                    // validado — o klog copia direto p/ ele, sem
                    // temporario na stack (o anel tem 64 KiB).
                    // Miro 2026-12-10: o klogd (busybox) le o anel em
                    // loop com a acao 2, e o Linux BLOQUEIA essa
                    // leitura ate haver dado novo — aqui ela voltava 0
                    // na hora com o anel vazio, e o klogd girava em
                    // busy-loop (3:18 de CPU em 180 s, ~50% do guest,
                    // sem flood no serial). Dorme 100 ms quando nao ha
                    // nada p/ ler (mesmo primitivo do nanosleep) antes
                    // de voltar 0: vira poll a 10 Hz em vez de spin.
                    // (So a acao 2: READ_ALL/READ_CLEAR sao usadas
                    // pelo dmesg, nao em loop.)
                    if a1 == 2 && crate::klog::unread_len() == 0 {
                        sleep_until_ns(
                            crate::drivers::pit::now_ns() + 100_000_000,
                        );
                    }
                    if a2 == 0 || a3 == 0 {
                        return errno(-22);
                    }
                    if !syscall::user_range_ok(a2, a3) {
                        return errno(-14);
                    }
                    let n = core::cmp::min(a3, 65536);
                    let ubuf = unsafe {
                        core::slice::from_raw_parts_mut(a2 as *mut u8, n)
                    };
                    let got = if a1 == 2 {
                        crate::klog::read_unread(ubuf)
                    } else {
                        crate::klog::read_all(ubuf)
                    };
                    if a1 == 4 {
                        crate::klog::clear();
                    }
                    got as u64
                }
                5 => {
                    crate::klog::clear();
                    0
                }
                9 => crate::klog::unread_len() as u64,
                10 => crate::klog::total_len() as u64,
                _ => errno(-22),
            }
        }
        104 => process::current_gid() as u64, // getgid (= rgid)
        105 => {
            // setuid(uid) — Fase 8 item 30: antes era no-op (o filho
            // do Popen() do X fazia _exit(127) se falhasse — 2026-12-04).
            // Regra POSIX: euid 0 muda os tres; sem privilegio, so
            // pode por o euid em ruid ou suid; resto: EPERM.
            // Fase 8 item 34: o privilegio e euid 0 OU CAP_SETUID
            // no efetivo; ao sair do root p/ nao-root os conjuntos
            // de capabilities sao limpos (salvo keepcaps).
            let uid = a1 as u32;
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                let old_euid = (*pcb).euid;
                let r = if old_euid == 0 || crate::caps::capable(crate::caps::CAP_SETUID) {
                    (*pcb).uid = uid;
                    (*pcb).euid = uid;
                    (*pcb).suid = uid;
                    crate::caps::apply_setuid(pcb, old_euid);
                    0
                } else if uid == (*pcb).uid || uid == (*pcb).suid {
                    (*pcb).euid = uid;
                    crate::caps::apply_setuid(pcb, old_euid);
                    0
                } else {
                    errno(-1) // EPERM
                };
                r
            }
        }
        106 => {
            // setgid(gid): mesma regra do setuid, p/ o grupo.
            // Correcao do item 30 (2026-12-08): o privilegio e o
            // EUID 0 (CAP_SETGID), nao o egid — o teste antigo
            // (`egid == 0`) negava o setgid p/ um binario setuid-root
            // (euid 0, egid do chamador), e o `su` falhava com EPERM
            // mesmo com o bit 04755. O `sudo` tinha o mesmo problema
            // em silencio (gid ficava 1000 apos `sudo id`).
            // Fase 8 item 34: o privilegio e euid 0 OU CAP_SETGID
            // no efetivo (o setgid nao mexe nas capabilities).
            let gid = a1 as u32;
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                if (*pcb).euid == 0 || crate::caps::capable(crate::caps::CAP_SETGID) {
                    (*pcb).gid = gid;
                    (*pcb).egid = gid;
                    (*pcb).sgid = gid;
                    0
                } else if gid == (*pcb).gid || gid == (*pcb).sgid {
                    (*pcb).egid = gid;
                    0
                } else {
                    errno(-1) // EPERM
                }
            }
        }
        107 => process::current_euid() as u64, // geteuid
        108 => process::current_egid() as u64, // getegid
        110 => {
            // getppid.
            unsafe {
                let pcb = process::current_pcb_pub();
                if pcb.is_null() {
                    0
                } else {
                    (*pcb).ppid as u64
                }
            }
        }
        112 => {
            // setsid() — Fase 8 item 30: antes devolvia o pid sem
            // fazer nada. Regra: lider de grupo (pid == pgid) nao pode
            // criar sessao (EPERM); senao vira lider de sessao e de
            // grupo novos (sid = pgid = pid). O login usa p/ abrir a
            // sessao do usuario.
            let pid = process::current_pid();
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                if (*pcb).pgid == pid {
                    errno(-1) // EPERM: ja e lider de grupo
                } else {
                    (*pcb).sid = pid;
                    (*pcb).pgid = pid;
                    pid as u64
                }
            }
        }
        113 => {
            // setreuid(ruid, euid): -1 = nao muda. Privilegiado (euid
            // 0) muda os dois livremente; sem privilegio, cada valor
            // novo tem que ser ruid, euid ou suid atual. Se o ruid muda
            // ou o euid passa a diferir do ruid, suid = euid novo.
            let (ruid, euid) = (a1 as i64, a2 as i64);
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                let (or, oe, os) = ((*pcb).uid, (*pcb).euid, (*pcb).suid);
                let nr = if ruid == -1 { or } else { ruid as u32 };
                let ne = if euid == -1 { oe } else { euid as u32 };
                let ok = oe == 0
                    || (ruid == -1 || nr == or || nr == oe || nr == os)
                        && (euid == -1 || ne == or || ne == oe || ne == os);
                if !ok {
                    return errno(-1);
                }
                if nr != or || ne != or {
                    (*pcb).suid = ne;
                }
                (*pcb).uid = nr;
                (*pcb).euid = ne;
                0
            }
        }
        114 => {
            // setregid(rgid, egid): mesma regra do setreuid, p/ grupo.
            let (rgid, egid) = (a1 as i64, a2 as i64);
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                let (or, oe, os) = ((*pcb).gid, (*pcb).egid, (*pcb).sgid);
                let nr = if rgid == -1 { or } else { rgid as u32 };
                let ne = if egid == -1 { oe } else { egid as u32 };
                // Privilegio = euid 0 (mesma correcao do setgid, item
                // 30, 2026-12-08): o teste antigo usava o egid.
                let ok = (*pcb).euid == 0
                    || (rgid == -1 || nr == or || nr == oe || nr == os)
                        && (egid == -1 || ne == or || ne == oe || ne == os);
                if !ok {
                    return errno(-1);
                }
                if nr != or || ne != or {
                    (*pcb).sgid = ne;
                }
                (*pcb).gid = nr;
                (*pcb).egid = ne;
                0
            }
        }
        115 => 0, // getgroups: sem grupos suplementares no PCB
        116 => 0, // setgroups: sem grupos suplementares p/ guardar
        117 => {
            // setresuid(ruid, euid, suid): -1 = nao muda. Privilegiado
            // muda os tres; sem privilegio, cada valor novo tem que
            // ser ruid, euid ou suid atual.
            let (ruid, euid, suid) = (a1 as i64, a2 as i64, a3 as i64);
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                let (or, oe, os) = ((*pcb).uid, (*pcb).euid, (*pcb).suid);
                let nr = if ruid == -1 { or } else { ruid as u32 };
                let ne = if euid == -1 { oe } else { euid as u32 };
                let ns = if suid == -1 { os } else { suid as u32 };
                let ok = oe == 0
                    || (ruid == -1 || nr == or || nr == oe || nr == os)
                        && (euid == -1 || ne == or || ne == oe || ne == os)
                        && (suid == -1 || ns == or || ns == oe || ns == os);
                if !ok {
                    return errno(-1);
                }
                (*pcb).uid = nr;
                (*pcb).euid = ne;
                (*pcb).suid = ns;
                // Fase 8 item 34 (item 23, RERUN4): o setuid(105) ja
                // chamava apply_setuid, mas o setresuid nao — o filho
                // do multitest virava uid 1000 com o CAP_DAC_OVERRIDE
                // (e o CAP_KILL) ainda no efetivo e o perm_ok deixava
                // tudo passar (kill-eperm, ext2-read-shadow,
                // ext2-create-etc, convidado-read, exec-nox e
                // shadow-0600 falhavam: multitest 11/17). A regra e a
                // do capabilities(7), igual a do setuid.
                crate::caps::apply_setuid(pcb, oe);
                0
            }
        }
        118 => {
            // getresuid(ruid*, euid*, suid*).
            if a1 == 0 || a2 == 0 || a3 == 0 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a1, 4)
                || !syscall::user_range_ok(a2, 4)
                || !syscall::user_range_ok(a3, 4)
            {
                return errno(-14);
            }
            unsafe {
                w32(a1, 0, process::current_uid());
                w32(a2, 0, process::current_euid());
                let pcb = process::current_pcb_pub();
                if pcb.is_null() {
                    return errno(-2);
                }
                w32(a3, 0, (*pcb).suid);
            }
            0
        }
        119 => {
            // setresgid(rgid, egid, sgid): mesma regra do setresuid.
            let (rgid, egid, sgid) = (a1 as i64, a2 as i64, a3 as i64);
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                let (or, oe, os) = ((*pcb).gid, (*pcb).egid, (*pcb).sgid);
                let nr = if rgid == -1 { or } else { rgid as u32 };
                let ne = if egid == -1 { oe } else { egid as u32 };
                let ns = if sgid == -1 { os } else { sgid as u32 };
                // Privilegio = euid 0 (mesma correcao do setgid, item
                // 30, 2026-12-08): o teste antigo usava o egid.
                let ok = (*pcb).euid == 0
                    || (rgid == -1 || nr == or || nr == oe || nr == os)
                        && (egid == -1 || ne == or || ne == oe || ne == os)
                        && (sgid == -1 || ns == or || ns == oe || ns == os);
                if !ok {
                    return errno(-1);
                }
                (*pcb).gid = nr;
                (*pcb).egid = ne;
                (*pcb).sgid = ns;
                0
            }
        }
        120 => {
            // getresgid(rgid*, egid*, sgid*).
            if a1 == 0 || a2 == 0 || a3 == 0 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a1, 4)
                || !syscall::user_range_ok(a2, 4)
                || !syscall::user_range_ok(a3, 4)
            {
                return errno(-14);
            }
            unsafe {
                w32(a1, 0, process::current_gid());
                w32(a2, 0, process::current_egid());
                let pcb = process::current_pcb_pub();
                if pcb.is_null() {
                    return errno(-2);
                }
                w32(a3, 0, (*pcb).sgid);
            }
            0
        }
        121 => {
            // getpgid(pid): pid=0 = o chamador. Devolve o PGID do
            // processo (nao o pid — a musl implementa getpgrp() via
            // getpgid(0), e o retorno errado quebrava o setjobctl do
            // ash: o getpgrp() mentia ser o proprio pid).
            let pid = if a1 == 0 {
                process::current_pid()
            } else {
                a1 as usize
            };
            let p = unsafe { process::find_pid(pid) };
            if p.is_null() {
                errno(-3) // ESRCH
            } else {
                unsafe { (*p).pgid as u64 }
            }
        }
        124 => {
            // getsid(pid) — Fase 8 item 30: antes devolvia o pid.
            // pid=0 = o chamador; senao a sessao do pid (ESRCH sem ele).
            let pid = if a1 == 0 {
                process::current_pid()
            } else {
                a1 as usize
            };
            let p = unsafe { process::find_pid(pid) };
            if p.is_null() {
                errno(-3) // ESRCH
            } else {
                unsafe { (*p).sid as u64 }
            }
        }
        125 => do_capget(a1, a2), // capget (Fase 8 item 34)
        126 => do_capset(a1, a2), // capset (Fase 8 item 34)
        // (137/138 statfs/fstatfs: bracos proprios mais abaixo, item 32.
        // Um stub velho aqui devolvia TMPFS_MAGIC p/ tudo e sombreava
        // os bracos novos — o match usa o PRIMEIRO que casa.)
        154 => errno(-38), // modify_ldt: sem suporte (nunca existiu aqui — o rotulo antigo "setpgid" estava errado)
        157 => {
            // prctl(option, arg2..arg5). Opcoes implementadas:
            // PR_SET_PDEATHSIG=1, PR_GET_PDEATHSIG=2, PR_GET_DUMPABLE=3,
            // PR_SET_DUMPABLE=4, PR_GET_NAME=16, PR_SET_NAME=15,
            // PR_GET_NO_NEW_PRIVS=39, PR_SET_NO_NEW_PRIVS=38,
            // PR_SET_CHILD_SUBREAPER=36, PR_GET_CHILD_SUBREAPER=37,
            // PR_SET_TIMERSLACK=29, PR_GET_TIMERSLACK=30,
            // PR_GET_KEEPCAPS=7, PR_SET_KEEPCAPS=8, PR_GET_SECCOMP=21,
            // PR_SET_SECCOMP=22, PR_CAPBSET_READ=23, PR_CAPBSET_DROP=24
            // (Fase 8 item 34). PR_CAP_AMBIENT (47/48): ENOSYS.
            // O resto: ENOSYS (honesto) — antes retornava 0 sempre.
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            match a1 {
                1 => {
                    // PR_SET_PDEATHSIG: sinal p/ entregar quando o pai morrer.
                    if a2 > 31 {
                        return errno(-22);
                    }
                    unsafe {
                        (*pcb).pdeathsig = a2 as u8;
                    }
                    0
                }
                2 => {
                    // PR_GET_PDEATHSIG.
                    if !syscall::user_range_ok(a2, 4) {
                        return errno(-14);
                    }
                    unsafe {
                        w32(a2, 0, (*pcb).pdeathsig as u32);
                    }
                    0
                }
                3 => unsafe { (*pcb).dumpable as u64 }, // PR_GET_DUMPABLE
                4 => {
                    // PR_SET_DUMPABLE: so 0/1.
                    if a2 > 1 {
                        return errno(-22);
                    }
                    unsafe {
                        (*pcb).dumpable = a2 as u32;
                    }
                    0
                }
                15 => {
                    // PR_SET_NAME: 16 bytes (com NUL).
                    if !syscall::user_range_ok(a2, 16) {
                        return errno(-14);
                    }
                    unsafe {
                        let mut i = 0usize;
                        while i < 15 {
                            let b = *((a2 + i) as *const u8);
                            (*pcb).name[i] = b;
                            if b == 0 {
                                break;
                            }
                            i += 1;
                        }
                        (*pcb).name[15] = 0;
                    }
                    0
                }
                16 => {
                    // PR_GET_NAME.
                    if !syscall::user_range_ok(a2, 16) {
                        return errno(-14);
                    }
                    unsafe {
                        let mut i = 0usize;
                        while i < 16 {
                            let b = (*pcb).name[i];
                            *((a2 + i) as *mut u8) = b;
                            if b == 0 {
                                break;
                            }
                            i += 1;
                        }
                    }
                    0
                }
                36 => {
                    // PR_SET_CHILD_SUBREAPER.
                    unsafe {
                        (*pcb).child_subreaper = a2 != 0;
                    }
                    0
                }
                37 => unsafe { (*pcb).child_subreaper as u64 }, // PR_GET_CHILD_SUBREAPER
                38 => {
                    // PR_SET_NO_NEW_PRIVS: so liga (nunca desliga).
                    if a2 != 1 {
                        return errno(-22);
                    }
                    unsafe {
                        (*pcb).no_new_privs = true;
                    }
                    0
                }
                39 => unsafe { (*pcb).no_new_privs as u64 }, // PR_GET_NO_NEW_PRIVS
                29 => 0, // PR_SET_TIMERSLACK: aceito, sem efeito
                30 => 50_000, // PR_GET_TIMERSLACK: 50 us (padrao)
                7 => unsafe { (*pcb).keep_caps as u64 }, // PR_GET_KEEPCAPS (item 34)
                8 => {
                    // PR_SET_KEEPCAPS: 0/1.
                    if a2 > 1 {
                        return errno(-22);
                    }
                    unsafe {
                        (*pcb).keep_caps = a2 != 0;
                    }
                    0
                }
                21 => unsafe { (*pcb).seccomp_mode as u64 }, // PR_GET_SECCOMP (item 34)
                22 => {
                    // PR_SET_SECCOMP: arg2 = modo (1=strict,
                    // 2=filter), arg3 = fprog p/ o filtro.
                    crate::seccomp::prctl_set(a2 as u64, a3) as u64
                }
                23 => {
                    // PR_CAPBSET_READ: o bit `cap` esta no limitante?
                    if a2 > crate::caps::CAP_LAST_CAP as usize {
                        return errno(-22);
                    }
                    unsafe {
                        ((*pcb).cap_bounding >> a2) & 1
                    }
                }
                24 => {
                    // PR_CAPBSET_DROP: tira `cap` do limitante (so
                    // desce, nunca sobe). Qualquer processo pode
                    // largar do proprio limitante.
                    if a2 > crate::caps::CAP_LAST_CAP as usize {
                        return errno(-22);
                    }
                    unsafe {
                        (*pcb).cap_bounding &= !(1u64 << a2);
                    }
                    0
                }
                47 | 48 => errno(-38), // PR_CAP_AMBIENT: sem ambient (item 34)
                _ => errno(-38),
            }
        }
        158 => {
            // arch_prctl(code, addr).
            match a1 {
                ARCH_SET_FS => {
                    star::set_fs_base(a2);
                    unsafe {
                        let pcb = process::current_pcb_pub();
                        if !pcb.is_null() {
                            (*pcb).fs_base = a2;
                        }
                    }
                    0
                }
                ARCH_GET_FS => {
                    if a2 != 0 {
                        if !syscall::user_range_ok(a2, 8) {
                            return errno(-14);
                        }
                        unsafe {
                            *(a2 as *mut u64) = star::fs_base() as u64;
                        }
                    }
                    0
                }
                _ => errno(-22),
            }
        }
        159 => errno(-38), // adjtimex: sem relogio ajustavel (o rotulo antigo "sched_setaffinity" estava errado)
        160 => {
            // setrlimit(resource, rlimit*): aplica no PCB (getrlimit
            // le daqui). So abaixar o hard e subir o soft ate o hard;
            // subir o hard -> EPERM (sem privilegio).
            if a1 >= 16 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a2, 16) {
                return errno(-14);
            }
            let (cur, max) = unsafe {
                (*(a2 as *const u64) as usize, *((a2 + 8) as *const u64) as usize)
            };
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                let old = (*pcb).rlimits[a1 as usize];
                if max != usize::MAX && max > old[1] {
                    return errno(-1); // EPERM
                }
                if cur != usize::MAX && cur > max && max != usize::MAX {
                    return errno(-22);
                }
                // RLIMIT_NOFILE nao pode passar do tamanho da tabela.
                if a1 == 7 && cur != usize::MAX && cur as usize > process::FD_TABLE_SIZE {
                    return errno(-22);
                }
                (*pcb).rlimits[a1 as usize] = [cur as usize, max as usize];
            }
            0
        }
        161 => {
            // chroot(path): sem FS gravavel nem namespaces — EPERM
            // (o rotulo antigo "sched_setparam" estava errado; antes
            // retornava 0 mentindo que tinha trocado a raiz).
            errno(-1)
        }
        162 => {
            // sync(): descarrega o ext2 (se montado) + FLUSH no disco.
            if crate::ext2::mounted() {
                match crate::ext2::sync() {
                    0 => 0,
                    e => errno(e as i64),
                }
            } else {
                0
            }
        }
        163 => errno(-1), // acct: sem suporte (antes "sched_getparam")
        164 => {
            // settimeofday: sem RTC (o relogio nao e ajustavel) —
            // mas a PERMISSAO e real (Fase 8 item 34): exige
            // CAP_SYS_TIME; com ela, aceita e ignora (como o
            // timerslack); sem ela, EPERM (como antes).
            if crate::caps::capable(crate::caps::CAP_SYS_TIME) {
                0
            } else {
                errno(-1)
            }
        }
        165 => {
            // mount(source, target, fstype, flags, data). So ext2 em
            // /home, a partir de /dev/vda (Fase 3 item 12) ou do
            // primeiro pendrive /dev/usbblk (Fase 11: o kernel le o
            // MBR e monta a particao de dados OVSB-DATA). Nenhuma
            // outra origem e aceita — persistencia SO no pendrive,
            // nunca no disco interno (que nem existe no kernel).
            let (source_owned, sn) = match user_path_owned(a1) {
                Some(v) => v,
                None => return errno(-14),
            };
            let source = match core::str::from_utf8(&source_owned[..sn]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            let (target_owned, tn) = match user_path_owned(a2) {
                Some(v) => v,
                None => return errno(-14),
            };
            let target = match core::str::from_utf8(&target_owned[..tn]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            let (fstype_owned, fn_) = match user_path_owned(a3) {
                Some(v) => v,
                None => return errno(-14),
            };
            let fstype = match core::str::from_utf8(&fstype_owned[..fn_]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            if fstype != "ext2" {
                return errno(-19); // ENODEV: tipo desconhecido
            }
            if target != "/home" {
                return errno(-2); // ENOENT: so /home e ponto de montagem
            }
            if source != "/dev/vda" && source != "/dev/usbblk"
                && !matches!(
                    source,
                    "/dev/usbblk1" | "/dev/usbblk2" | "/dev/usbblk3" | "/dev/usbblk4"
                        | "/dev/vda1" | "/dev/vda2" | "/dev/vda3" | "/dev/vda4"
                )
            {
                // Instalador §2.8: alem do disco inteiro, montar uma
                // particao escolhida (/dev/usbblk1 = P1 de boot,
                // /dev/usbblk2 = P2 de dados) — um FS por vez.
                return errno(-19); // ENODEV: so vda/usbblk (e particoes) tem ext2
            }
            // Fase 8 item 34: montar exige CAP_SYS_ADMIN e vale
            // so no namespace de montagem atual (o ext2 real so
            // monta na primeira vez — ver namespaces::mount_home_dev).
            if !crate::caps::capable(crate::caps::CAP_SYS_ADMIN) {
                return errno(-1);
            }
            match crate::namespaces::mount_home_dev(source) {
                0 => 0,
                e => errno(e as i64),
            }
        }
        166 => {
            // umount2(target, flags). So /home, so no namespace
            // atual (Fase 8 item 34: exige CAP_SYS_ADMIN; o ext2
            // real so desmonta quando o ultimo namespace some).
            let target = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            if target != "/home" {
                return errno(-22);
            }
            if !crate::caps::capable(crate::caps::CAP_SYS_ADMIN) {
                return errno(-1);
            }
            match crate::namespaces::umount_home() {
                0 => 0,
                e => errno(e as i64),
            }
        }
        167 => errno(-1), // swapon: sem swap (antes "sched_rr_get_interval")
        169 => {
            // reboot(magic1, magic2, cmd, arg) — Fase 6 item 28.
            // Log da tentativa (diagnostico: nas primeiras sondas o
            // `reboot -f` do BusyBox nao chegava aqui — o log mostra
            // o que o userspace realmente passou).
            crate::serial_write_str("[REBOOT] syscall magic1=0x");
            crate::serial_write_hex(a1);
            crate::serial_write_str(" magic2=0x");
            crate::serial_write_hex(a2);
            crate::serial_write_str(" cmd=0x");
            crate::serial_write_hex(a3);
            crate::serial_write_str("\n");
            // Magics erradas -> EINVAL (o Linux exige as magics).
            // RB_ENABLE_CAD/RB_DISABLE_CAD: no-op (sem Ctrl-Alt-Del).
            // RB_AUTOBOOT/RB_HALT_SYSTEM/RB_POWER_OFF: nunca retornam
            // (o hardware reinicia/desliga/para a CPU).
            // O resto (KEXEC, SW_SUSPEND): ENOSYS, honesto.
            // Fase 8 item 34: reiniciar/desligar exige CAP_SYS_BOOT.
            if a1 as u32 != crate::reboot::LINUX_REBOOT_MAGIC1
                || !matches!(
                    a2 as u32,
                    crate::reboot::LINUX_REBOOT_MAGIC2
                        | crate::reboot::LINUX_REBOOT_MAGIC2A
                        | crate::reboot::LINUX_REBOOT_MAGIC2B
                        | crate::reboot::LINUX_REBOOT_MAGIC2C
                        | crate::reboot::LINUX_REBOOT_MAGIC2D
                )
            {
                return errno(-22);
            }
            if !crate::caps::capable(crate::caps::CAP_SYS_BOOT) {
                return errno(-1);
            }
            match a3 as u32 {
                crate::reboot::RB_AUTOBOOT
                | crate::reboot::RB_HALT_SYSTEM
                | crate::reboot::RB_POWER_OFF => crate::reboot::reboot_hw(a3 as u32),
                crate::reboot::RB_ENABLE_CAD | crate::reboot::RB_DISABLE_CAD => 0,
                _ => errno(-38),
            }
        }
        170 => {
            // sethostname(name, len) (Fase 8 item 34): escreve no
            // namespace UTS atual; exige CAP_SYS_ADMIN. len > 64:
            // EINVAL (o Linux aceita ate 64).
            if !crate::caps::capable(crate::caps::CAP_SYS_ADMIN) {
                return errno(-1);
            }
            if a2 > 64 || !syscall::user_range_ok(a1, a2) {
                return errno(-22);
            }
            let mut buf = [0u8; 64];
            for i in 0..a2 {
                buf[i] = unsafe { *((a1 + i) as *const u8) };
            }
            errno(crate::namespaces::set_hostname(&buf[..a2]))
        }
        171 => {
            // setdomainname(name, len): idem, p/ o domainname.
            if !crate::caps::capable(crate::caps::CAP_SYS_ADMIN) {
                return errno(-1);
            }
            if a2 > 64 || !syscall::user_range_ok(a1, a2) {
                return errno(-22);
            }
            let mut buf = [0u8; 64];
            for i in 0..a2 {
                buf[i] = unsafe { *((a1 + i) as *const u8) };
            }
            errno(crate::namespaces::set_domainname(&buf[..a2]))
        }
        186 => process::current_pid() as u64, // gettid (= pid, single-thread)
        187 => 0, // readahead
        188 => 0, // setxattr (ignorado)
        189 => 0, // lsetxattr
        190 => 0, // fsetxattr
        191 => 0, // getxattr
        192 => 0, // lgetxattr
        193 => 0, // fgetxattr
        194 => 0, // listxattr
        195 => 0, // llistxattr
        196 => 0, // flistxattr
        197 => 0, // removexattr
        198 => 0, // lremovexattr
        199 => 0, // fremovexattr
        201 => crate::drivers::pit::now_ns() / 1_000_000_000, // time: segundos desde o boot (sem RTC)
        202 => {
            // futex (2026-12-04, regressao do desktop): WAIT com espera
            // de verdade. Antes o stub retornava 0 na hora, e qualquer
            // waiter (ex.: o Xfbdev no input_mutex) girava em loop de
            // syscalls a ~1,4M/s matando o scheduler de fome — o
            // tick_hook so preempta a cada 200k syscalls, entao a sessao
            // levava ~10 min para os 7000 yields do xstart e o desktop
            // nunca subia no tempo do teste. Agora o WAIT cede a CPU
            // (scheduler) ate *uaddr mudar; o retorno 0 apos o limite
            // de yields e um wakeup espurio (legal: o chamador re-checa
            // a condicao). WAKE e no-op: os waiters fazem polling do
            // valor, entao nao ha lista de espera para acordar. O
            // timeout (a4, timespec relativo) agora e honrado — o
            // relogio real (PIT) existe desde 2026-12-04; sem timeout,
            // o limite de yields faz o papel de timeout maximo.
            let op = (a2 as u32) & 0x7f; // tira PRIVATE(128)/REALTIME(256)
            match op {
                0 => {
                    // FUTEX_WAIT / FUTEX_WAIT_PRIVATE.
                    if !syscall::user_range_ok(a1, 4) {
                        return errno(-14);
                    }
                    let cur = unsafe { *(a1 as *const u32) };
                    if cur != a3 as u32 {
                        return errno(-11); // EAGAIN: valor ja mudou
                    }
                    let deadline = if a4 != 0 {
                        read_timespec_ns(a4 as usize).map(|ns| {
                            crate::drivers::pit::now_ns().saturating_add(ns)
                        })
                    } else {
                        None
                    };
                    for _ in 0..100_000 {
                        if let Some(d) = deadline {
                            if crate::drivers::pit::now_ns() >= d {
                                return errno(-110); // ETIMEDOUT
                            }
                        }
                        // Sinal com handler pendente: -EINTR (o hook
                        // de retorno entrega o sinal). Fatal: morre.
                        if unsafe { syscall::check_blocked() } {
                            return errno(-4);
                        }
                        unsafe {
                            crate::process::scheduler();
                        }
                        let cur2 = unsafe { *(a1 as *const u32) };
                        if cur2 != a3 as u32 {
                            return 0;
                        }
                    }
                    0 // wakeup espurio apos o limite; o chamador retenta
                }
                1 => 0, // FUTEX_WAKE / FUTEX_WAKE_PRIVATE: sem lista; polling
                _ => 0, // demais ops (REQUEUE, PI, BITSET...): nao implementadas
            }
        }
        203 => 0, // sched_setaffinity (duplicado, ver 159)
        204 => {
            // sched_getaffinity(pid, cpusetsize, mask): 1 CPU.
            if a3 != 0 {
                if !syscall::user_range_ok(a3, 8) {
                    return errno(-14);
                }
                w64(a3, 0, 1);
            }
            8
        }
        217 => do_getdents64(a1, a2, a3),
        218 => process::current_pid() as u64, // set_tid_address
        228 => {
            // clock_gettime(clockid, ts): relogio real (PIT 1000 Hz).
            // Sem RTC, REALTIME == MONOTONIC == BOOTTIME (desde o boot).
            // clockid invalido -> EINVAL.
            match a1 {
                0 | 1 | 7 => {
                    if !syscall::user_range_ok(a2, 16) {
                        return errno(-14);
                    }
                    let ns = crate::drivers::pit::now_ns();
                    w64(a2, 0, ns / 1_000_000_000);
                    w64(a2, 8, ns % 1_000_000_000);
                    0
                }
                _ => errno(-22),
            }
        }
        229 => {
            // clock_getres(clockid, res): {0, 1000000} (1 ms).
            if !syscall::user_range_ok(a2, 16) {
                return errno(-14);
            }
            w64(a2, 0, 0);
            w64(a2, 8, 1_000_000);
            0
        }
        230 => {
            // clock_nanosleep(clockid, flags, req, rem): espera ate o
            // deadline (absoluto se TIMER_ABSTIME, relativo se nao).
            match a1 {
                0 | 1 | 7 => {
                    let ns = match read_timespec_ns(a3) {
                        Some(ns) => ns,
                        None => return errno(-22),
                    };
                    let deadline = if a2 & 1 != 0 {
                        ns
                    } else {
                        crate::drivers::pit::now_ns().saturating_add(ns)
                    };
                    if sleep_until_ns(deadline) {
                        let rem = deadline.saturating_sub(crate::drivers::pit::now_ns());
                        write_timespec_ns(a4, rem);
                        return errno(-4);
                    }
                    0
                }
                _ => errno(-22),
            }
        }
        231 => syscall::do_exit_group(a1) as u64, // exit_group: grupo inteiro
        213 => crate::epoll::epoll_create() as u64, // epoll_create
        232 => crate::epoll::epoll_wait(a1 as usize, a2 as usize, a3 as usize, a4 as usize) as u64, // epoll_wait
        233 => crate::epoll::epoll_ctl(a1 as usize, a2 as usize, a3 as usize, a4 as usize) as u64, // epoll_ctl
        291 => crate::epoll::epoll_create() as u64, // epoll_create1
        280 => do_utimensat(a1, a2, a3, a4), // utimensat(dirfd, path, times, flags) — `touch -d`, `cp -p` (item 32)
        281 => crate::epoll::epoll_wait(a1 as usize, a2 as usize, a3 as usize, a4 as usize) as u64, // epoll_pwait (sem sigmask)
        272 => {
            // unshare(flags) (Fase 8 item 34): cria namespaces
            // novos p/ o processo atual. So NEWUTS e NEWNS; os
            // outros CLONE_NEW* -> EINVAL. Exige CAP_SYS_ADMIN
            // (ver namespaces::unshare_current).
            let flags = a1;
            if flags & crate::namespaces::CLONE_NEW_UNSUPPORTED != 0 {
                return errno(-22);
            }
            let new_uts = flags & crate::namespaces::CLONE_NEWUTS != 0;
            let new_mount = flags & crate::namespaces::CLONE_NEWNS != 0;
            errno(crate::namespaces::unshare_current(new_uts, new_mount))
        }
        308 => errno(-38), // setns: sem nsfs (nao ha fds de namespace) — item 34
        317 => {
            // seccomp(operation, flags, args) (Fase 8 item 34):
            // 0 = STRICT, 1 = FILTER (args = sock_fprog*).
            // Operacao invalida -> EINVAL.
            match a1 as u64 {
                crate::seccomp::SECCOMP_SET_MODE_STRICT => {
                    errno(crate::seccomp::install_strict())
                }
                crate::seccomp::SECCOMP_SET_MODE_FILTER => {
                    errno(crate::seccomp::install_filter(a3, a2 as u64))
                }
                _ => errno(-22),
            }
        }
        292 => syscall::do_dup2(a1, a2) as u64, // dup3 (flags em a3 ignoradas: sem CLOEXEC)
        293 => syscall::do_pipe(a1, a2) as u64, // pipe2 (flags em a2: O_NONBLOCK/O_CLOEXEC)
        // NOTA (2026-12-04): 292/293 estavam mapeados errado (epoll_ctl_old/
        // epoll_pwait) e o popen() do musl (que usa pipe2) falhava com
        // EINVAL — o Xfbdev nao conseguia rodar o xkbcomp e morria com
        // "Failed to compile keymap". Numeros certos (unistd_64.h):
        // 291=epoll_create1, 292=dup3, 293=pipe2, 294=inotify_init1.
        234 => {
            // tgkill(tgid, tid, sig): entrega de verdade na thread
            // alvo (pthread_kill/SIGUSR2 do HotSpot). Antes retornava
            // 0 sem entregar nada.
            if a3 > 31 {
                return errno(-22);
            }
            let alvo = unsafe { process::find_pid(a2) };
            if alvo.is_null() || unsafe { (*alvo).tgid } != a1 {
                errno(-3) // ESRCH
            } else if a3 == 0 {
                0
            } else if unsafe { process::deliver_to_pid(a2, a3, -6) } {
                0
            } else {
                errno(-3)
            }
        }
        257 => do_openat(a1, a2, a3, a4 as u32),
        262 => {
            // newfstatat(dirfd, path, statbuf, flags).
            let path = match syscall::user_path_str(a2) {
                Some(p) => p,
                None => return errno(-14),
            };
            stat_path(path, a3, a4 & AT_SYMLINK_NOFOLLOW == 0)
        }
        89 => {
            // readlink(path, buf, bufsize) — o musl usa o 89 para
            // readlink() (nao o 267); sem ele o libdrm dava -ENOSYS.
            // (87 e o unlink — nao confundir.)
            match syscall::user_path_str(a1) {
                Some(p) => do_readlink(p, a2, a3),
                None => errno(-14),
            }
        }
        267 => {
            // readlinkat(dirfd, path, buf, bufsize).
            match syscall::user_path_str(a2) {
                Some(p) => do_readlink(p, a3, a4),
                None => errno(-14),
            }
        }
        266 => do_symlinkat(a1, a2, a3),
        269 => {
            // faccessat(dirfd, path, mode, flags).
            let path = match syscall::user_path_str(a2) {
                Some(p) => p,
                None => return errno(-14),
            };
            let node = resolve_path(path, a4 & AT_SYMLINK_NOFOLLOW == 0);
            match node {
                VfsNode::NotFound => errno(-2),
                _ => 0,
            }
        }
        270 => {
            // pselect6(nfds, readfds, writefds, exceptfds, timespec*, sigmask*).
            let timeout_ms = if a5 == 0 {
                usize::MAX
            } else {
                if !syscall::user_range_ok(a5, 16) {
                    return errno(-14);
                }
                let sec = unsafe { *(a5 as *const i64) };
                let nsec = unsafe { *(a5 as *const i64).add(1) };
                if sec < 0 {
                    return errno(-22);
                }
                let mut ms = (sec as usize).saturating_mul(1000) + (nsec as usize) / 1_000_000;
                if ms > 60000 {
                    ms = 60000;
                }
                ms
            };
            do_select_linux(a1, a2, a3, a4, timeout_ms)
        }
        271 => {
            // ppoll(fds, nfds, timespec*, sigmask*).
            let timeout_ms = if a3 == 0 {
                usize::MAX
            } else {
                if !syscall::user_range_ok(a3, 16) {
                    return errno(-14);
                }
                let sec = unsafe { *(a3 as *const i64) };
                let nsec = unsafe { *(a3 as *const i64).add(1) };
                if sec < 0 {
                    return errno(-22);
                }
                let mut ms = (sec as usize).saturating_mul(1000) + (nsec as usize) / 1_000_000;
                if ms > 60000 {
                    ms = 60000;
                }
                ms
            };
            syscall::do_poll(a1, a2, timeout_ms) as u64
        }
        273 => 0, // set_robust_list
        288 => {
            // accept4(fd, sockaddr*, addrlen*, flags).
            let newfd = syscall::do_accept(a1);
            if (newfd as i64) < 0 {
                return newfd as u64;
            }
            if a2 != 0 && syscall::user_range_ok(a2, 2) {
                w16(a2, 0, 1);
                if a3 != 0 && syscall::user_range_ok(a3, 4) {
                    w32(a3, 0, 2);
                }
            }
            newfd as u64
        }
        302 => {
            // prlimit64(pid, resource, new*, old*): pid=0 = o chamador
            // (outro pid: so leitura, e o alvo tem que existir).
            if a2 >= 16 {
                return errno(-22);
            }
            let cur = process::current_pid();
            let pid = if a1 == 0 { cur } else { a1 };
            let target = unsafe { process::find_pid(pid) };
            if target.is_null() {
                return errno(-3);
            }
            if a4 != 0 {
                if !syscall::user_range_ok(a4, 16) {
                    return errno(-14);
                }
                let [c, m] = unsafe { (*target).rlimits[a2 as usize] };
                w64(a4, 0, c as u64);
                w64(a4, 8, m as u64);
            }
            if a3 != 0 && pid == cur {
                if !syscall::user_range_ok(a3, 16) {
                    return errno(-14);
                }
                let (nc, nm) = unsafe {
                    (*(a3 as *const u64) as usize, *((a3 + 8) as *const u64) as usize)
                };
                unsafe {
                    let old = (*target).rlimits[a2 as usize];
                    if nm != usize::MAX && nm > old[1] {
                        return errno(-1);
                    }
                    if nc != usize::MAX && nm != usize::MAX && nc > nm {
                        return errno(-22);
                    }
                    if a2 == 7 && nc != usize::MAX && nc > process::FD_TABLE_SIZE {
                        return errno(-22);
                    }
                    (*target).rlimits[a2 as usize] = [nc as usize, nm as usize];
                }
            } else if a3 != 0 {
                return errno(-1); // EPERM: nao muda limite de outro
            }
            0
        }
        309 => {
            // getcpu(cpu*, node*, cache*).
            if a1 != 0 {
                if !syscall::user_range_ok(a1, 4) {
                    return errno(-14);
                }
                w32(a1, 0, 0);
            }
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 4) {
                    return errno(-14);
                }
                w32(a2, 0, 0);
            }
            0
        }
        318 => do_getrandom(a1, a2),
        319 => syscall::do_memfd_create() as u64,
        322 => do_execveat_linux(a1, a2, a3, a4, a5),
        332 => do_statx(a1, a2, a3, a5), // statx(dirfd, path, flags, mask, buf)
        436 => {
            // close_range(first, last, flags).
            let last = if a2 == usize::MAX { 63 } else { a2 };
            for fd in a1..=last {
                unsafe {
                    process::fd_close(fd);
                }
            }
            0
        }
        439 => errno(-38), // faccessat2
        440 => errno(-38), // process_madvise
        441 => errno(-38), // epoll_pwait2 (Fase 6)
        442 => errno(-38), // mount_setattr
        443 => errno(-38), // quotactl_fd
        444 => errno(-38), // landlock_create_ruleset
        445 => errno(-38), // landlock_add_rule
        446 => errno(-38), // landlock_restrict_self
        447 => errno(-38), // memfd_secret
        448 => errno(-38), // process_mrelease
        449 => errno(-38), // futex_waitv
        450 => errno(-38), // set_mempolicy_home_node
        73 => {
            // flock(fd, op): lock consultivo. Um so servidor X roda por
            // vez, sem contencao: sempre sucede. O X usa p/ o lock file.
            let _ = a1;
            let _ = a2;
            0
        }
        83 => {
            // mkdir(path, mode). Em /tmp/ (tmpfs plano) o diretorio
            // existe implicitamente; fora dele o FS e somente-leitura.
            // Registra o diretorio no tmpfs p/ o stat() depois
            // (o X exige modo 01777 em /tmp/.X11-unix).
            let p = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            let mut abuf = [0u8; 256];
            let p = match abs_str(p, &mut abuf) {
                Some(s) => s,
                None => return errno(-2),
            };
            if p == "/home" {
                return if crate::ext2::mounted() { errno(-17) } else { errno(-2) };
            }
            if p.starts_with("/home/") {
                if !crate::ext2::mounted() {
                    return errno(-2);
                }
                return match crate::ext2::split_parent(p) {
                    Ok((parent, name, nlen)) => {
                        ext2_mkdir_checked(parent, &name[..nlen], a2 as u16)
                    }
                    Err(e) => errno(e as i64),
                };
            }
            // /tmp (tmpfs, item 13): mkdir de verdade na arvore
            // (com EEXIST/ENOENT/ENOTDIR de verdade, nao mais o
            // "sempre 0" do tmpfs plano).
            if p == "/tmp" {
                return errno(-17); // EEXIST: /tmp ja existe
            }
            if p == "/var" {
                return errno(-17); // EEXIST: /var ja existe (criado pelo init)
            }
            if let Some(name) = p.strip_prefix("/tmp/") {
                if name.is_empty() {
                    return errno(-17);
                }
                let mode = 0o040000 | (a2 as u32 & 0o7777);
                return tmp_mkdir_checked(name, mode);
            }
            if let Some(name) = p.strip_prefix("/var/") {
                let mut rbuf = [0u8; 256];
                let mode = 0o040000 | (a2 as u32 & 0o7777);
                return match var_rel(name, &mut rbuf) {
                    Some(rel) => tmp_mkdir_checked(rel, mode),
                    None => errno(-2),
                };
            }
            errno(-30)
        }
        258 => {
            // mkdirat(dirfd, path, mode). So /tmp/ e gravavel.
            // Registra o diretorio no tmpfs (ver mkdir, caso 83).
            // Caminho relativo: resolve contra o dirfd (como o
            // openat) — o X pode abrir /tmp e mkdirat(fd, ".X11-unix").
            let p = match syscall::user_path_str(a2) {
                Some(p) => p,
                None => return errno(-14),
            };
            // Resolve p/ absoluto.
            let mut abs = [0u8; 256];
            let abs_len: usize;
            if p.as_bytes().first() == Some(&b'/') {
                let b = p.as_bytes();
                let n = core::cmp::min(b.len(), 255);
                abs[..n].copy_from_slice(&b[..n]);
                abs_len = n;
            } else if a1 == AT_FDCWD {
                abs_len = make_absolute(p, &mut abs);
                if abs_len == 0 {
                    return errno(-2);
                }
            } else {
                let entry = match unsafe { process::fd_get(a1) } {
                    Some(e) => e,
                    None => return errno(-9),
                };
                if entry.kind as usize == process::FD_EXT2 {
                    // dirfd ext2: mkdir relativo ao inode.
                    return match crate::ext2::split_parent_from(entry.sock as u32, p) {
                        Ok((parent, name, nlen)) => {
                            ext2_mkdir_checked(parent, &name[..nlen], a3 as u16)
                        }
                        Err(e) => errno(e as i64),
                    };
                }
                if entry.kind as usize == process::FD_TMPDIR {
                    // dirfd do tmpfs (item 13): base = caminho
                    // absoluto do no (via tmp_full_path).
                    let mut base = [0u8; 256];
                    let blen = crate::tmpfs::tmp_full_path(entry.sock as usize, &mut base);
                    if blen == 0 {
                        return errno(-2);
                    }
                    let b = &base[..blen];
                    let q = p.as_bytes();
                    let n = core::cmp::min(b.len() + 1 + q.len(), 255);
                    abs[..b.len()].copy_from_slice(b);
                    abs[b.len()] = b'/';
                    abs[b.len() + 1..n].copy_from_slice(&q[..n - b.len() - 1]);
                    abs_len = n;
                } else if entry.kind as usize != process::FD_DIR {
                    return errno(-20);
                } else {
                    // dirfd de /proc/<pid> ou /sys dinamico: o sock
                    // e >= 1000 e o dir_path truncava p/ u8.
                    let mut base = [0u8; 256];
                    let blen = dir_key_path(entry.sock, &mut base);
                    if blen == 0 {
                        return errno(-2);
                    }
                    let b = &base[..blen];
                    let q = p.as_bytes();
                    let n = core::cmp::min(b.len() + 1 + q.len(), 255);
                    abs[..b.len()].copy_from_slice(b);
                    abs[b.len()] = b'/';
                    abs[b.len() + 1..n].copy_from_slice(&q[..n - b.len() - 1]);
                    abs_len = n;
                }
            }
            // Normaliza ".." antes de despachar (um "../home/x"
            // saindo de /tmp tem que cair no ext2, nao em /tmp).
            let mut norm = [0u8; 256];
            let nlen = normalize_path(&abs[..abs_len], &mut norm);
            if nlen == 0 {
                return errno(-2);
            }
            let ap = match core::str::from_utf8(&norm[..nlen]) {
                Ok(s) => s,
                Err(_) => return errno(-2),
            };
            if ap == "/home" {
                return if crate::ext2::mounted() { errno(-17) } else { errno(-2) };
            }
            if ap.starts_with("/home/") {
                if !crate::ext2::mounted() {
                    return errno(-2);
                }
                return match crate::ext2::split_parent(ap) {
                    Ok((parent, name, nlen)) => {
                        ext2_mkdir_checked(parent, &name[..nlen], a3 as u16)
                    }
                    Err(e) => errno(e as i64),
                };
            }
            if ap == "/tmp" {
                return errno(-17);
            }
            if ap == "/var" {
                return errno(-17);
            }
            if let Some(name) = ap.strip_prefix("/tmp/") {
                if name.is_empty() {
                    return errno(-17);
                }
                let mode = 0o040000 | (a3 as u32 & 0o7777);
                return tmp_mkdir_checked(name, mode);
            }
            if let Some(name) = ap.strip_prefix("/var/") {
                let mut rbuf = [0u8; 256];
                let mode = 0o040000 | (a3 as u32 & 0o7777);
                return match var_rel(name, &mut rbuf) {
                    Some(rel) => tmp_mkdir_checked(rel, mode),
                    None => errno(-2),
                };
            }
            errno(-30)
        }
        90 => {
            // chmod(path, mode). O X faz mkdir("/tmp/.X11-unix",
            // 01777) e depois chmod(..., 01777) p/ garantir o sticky
            // bit; sem o chmod o trans_mkdir (libXtrans) imprimia o
            // erro de modo a cada boot (2026-12-04). Em /tmp/ atualiza
            // o modo do diretorio registrado; fora de /tmp/ o FS e
            // somente-leitura mas o chmod e no-op de sucesso (muitos
            // programas ignoram o erro; o X so precisa de /tmp/).
            let p = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            do_chmod_path(p, a2 as u32)
        }
        91 => {
            // fchmod(fd, mode). Ext2/tmpfs: de verdade, com a
            // checagem de dono (Fase 8 item 23). Os outros fds:
            // no-op de sucesso (comportamento antigo).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            match entry.kind as usize {
                k if k == process::FD_EXT2 => {
                    let ino = entry.sock as u32;
                    match crate::ext2::stat_ino(ino) {
                        Ok(i) if !owner_ok(i.uid as u32) => errno(-1), // EPERM
                        Ok(_) => match crate::ext2::chmod(ino, a2 as u16) {
                            Ok(()) => 0,
                            Err(e) => errno(e as i64),
                        },
                        Err(e) => errno(e as i64),
                    }
                }
                k if k == process::FD_TMP || k == process::FD_TMPDIR => {
                    let idx = entry.sock as usize;
                    match crate::tmpfs::tmp_node_ids(idx) {
                        Some((uid, _)) if !owner_ok(uid) => errno(-1), // EPERM
                        Some(_) => {
                            if crate::tmpfs::tmp_chmod_idx(idx, a2 as u32) {
                                0
                            } else {
                                errno(-9)
                            }
                        }
                        None => errno(-9),
                    }
                }
                _ => 0,
            }
        }
        // chown/fchown/lchown (Fase 8 item 23): de verdade, so o
        // root. Antes eram no-op de sucesso p/ todo mundo.
        92 => {
            // chown(path, uid, gid).
            let p = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            do_chown_path(p, a2 as u32, a3 as u32)
        }
        93 => {
            // fchown(fd, uid, gid).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            if process::current_euid() != 0 {
                return errno(-1); // EPERM
            }
            match entry.kind as usize {
                k if k == process::FD_EXT2 => {
                    match crate::ext2::chown(entry.sock as u32, a2 as u32, a3 as u32) {
                        Ok(()) => 0,
                        Err(e) => errno(e as i64),
                    }
                }
                k if k == process::FD_TMP || k == process::FD_TMPDIR => {
                    if crate::tmpfs::tmp_chown_idx(
                        entry.sock as usize,
                        a2 as u32,
                        a3 as u32,
                    ) {
                        0
                    } else {
                        errno(-9)
                    }
                }
                _ => 0,
            }
        }
        94 => {
            // lchown(path, uid, gid): como o chown aqui (o chown do
            // link em si nao e suportado — limitacao documentada).
            let p = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            do_chown_path(p, a2 as u32, a3 as u32)
        }
        268 => {
            // fchmodat(dirfd, path, mode). Como o chmod, p/ /tmp/.
            // Caminho relativo: resolve contra o dirfd (como o
            // mkdirat) — o X pode usar fchmodat(fd, ".X11-unix").
            let p = match syscall::user_path_str(a2) {
                Some(p) => p,
                None => return errno(-14),
            };
            // Resolve p/ absoluto num unico buffer (vive ate o fim).
            let mut abs = [0u8; 256];
            let abs_len: usize;
            if p.as_bytes().first() == Some(&b'/') {
                let b = p.as_bytes();
                let n = core::cmp::min(b.len(), 255);
                abs[..n].copy_from_slice(&b[..n]);
                abs_len = n;
            } else if a1 == AT_FDCWD {
                abs_len = make_absolute(p, &mut abs);
                if abs_len == 0 {
                    return errno(-2);
                }
            } else {
                let entry = match unsafe { process::fd_get(a1) } {
                    Some(e) => e,
                    None => return errno(-9),
                };
                if entry.kind as usize == process::FD_EXT2 {
                    // dirfd ext2: chmod relativo ao inode.
                    return ext2_chmod_rel(entry.sock as u32, p, a3 as u16);
                }
                if entry.kind as usize == process::FD_TMPDIR {
                    // dirfd do tmpfs (item 13): base = caminho
                    // absoluto do no (via tmp_full_path).
                    let mut base = [0u8; 256];
                    let blen = crate::tmpfs::tmp_full_path(entry.sock as usize, &mut base);
                    if blen == 0 {
                        return errno(-2);
                    }
                    let b = &base[..blen];
                    let q = p.as_bytes();
                    let n = core::cmp::min(b.len() + 1 + q.len(), 255);
                    abs[..b.len()].copy_from_slice(b);
                    abs[b.len()] = b'/';
                    abs[b.len() + 1..n].copy_from_slice(&q[..n - b.len() - 1]);
                    abs_len = n;
                } else if entry.kind as usize != process::FD_DIR {
                    return errno(-20);
                } else {
                    // dirfd de /proc/<pid> ou /sys dinamico: o sock
                    // e >= 1000 e o dir_path truncava p/ u8.
                    let mut base = [0u8; 256];
                    let blen = dir_key_path(entry.sock, &mut base);
                    if blen == 0 {
                        return errno(-2);
                    }
                    let b = &base[..blen];
                    let q = p.as_bytes();
                    let n = core::cmp::min(b.len() + 1 + q.len(), 255);
                    abs[..b.len()].copy_from_slice(b);
                    abs[b.len()] = b'/';
                    abs[b.len() + 1..n].copy_from_slice(&q[..n - b.len() - 1]);
                    abs_len = n;
                }
            }
            let ap = match core::str::from_utf8(&abs[..abs_len]) {
                Ok(s) => s,
                Err(_) => return errno(-2),
            };
            do_chmod_path(ap, a3 as u32)
        }
        74 => {
            // fsync(fd): descarrega o arquivo. Ext2: sync + FLUSH no
            // disco. tmpfs/memfd/initramfs: nada a descarregar (RAM).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            match entry.kind as usize {
                k if k == process::FD_EXT2 => match crate::ext2::sync() {
                    0 => 0,
                    e => errno(e as i64),
                },
                k if k == process::FD_TMP
                    || k == process::FD_MEMPOOL
                    || k == process::FD_FILE
                    || k == process::FD_SYS
                    || k == process::FD_NULL
                    || k == process::FD_URANDOM => 0,
                _ => errno(-22),
            }
        }
        75 => {
            // fdatasync(fd): como o fsync (sem metadados separados
            // aqui — o sync do ext2 descarrega tudo).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) => e,
                None => return errno(-9),
            };
            match entry.kind as usize {
                k if k == process::FD_EXT2 => match crate::ext2::sync() {
                    0 => 0,
                    e => errno(e as i64),
                },
                k if k == process::FD_TMP
                    || k == process::FD_MEMPOOL
                    || k == process::FD_FILE
                    || k == process::FD_SYS
                    || k == process::FD_NULL
                    || k == process::FD_URANDOM => 0,
                _ => errno(-22),
            }
        }
        76 => {
            // truncate(path, length). Em /home trunca o arquivo ext2;
            // em /tmp/ encolhe o arquivo do tmpfs (estender: EINVAL).
            let p = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            let mut abuf = [0u8; 256];
            let p = match abs_str(p, &mut abuf) {
                Some(s) => s,
                None => return errno(-2),
            };
            if p.starts_with("/home/") {
                if !crate::ext2::mounted() {
                    return errno(-2);
                }
                return match crate::ext2::lookup_path(p) {
                    Ok(ino) => match crate::ext2::truncate(ino, a2) {
                        Ok(()) => 0,
                        Err(e) => errno(e as i64),
                    },
                    Err(e) => errno(e as i64),
                };
            }
            if let Some(name) = p.strip_prefix("/tmp/") {
                return match crate::tmpfs::tmp_lookup(name.as_bytes(), false) {
                    Some(usize::MAX) => errno(-21), // EISDIR: /tmp
                    Some(idx) => {
                        if crate::tmpfs::tmp_node_info(idx)
                            .map(|(_, _, d, _, _, _)| d)
                            .unwrap_or(false)
                        {
                            errno(-21) // EISDIR
                        } else if crate::tmpfs::tmp_set_len(idx, a2) {
                            0
                        } else if a2 > crate::tmpfs::TMP_MAX_FILE {
                            errno(-27) // EFBIG: acima do teto por arquivo
                        } else {
                            errno(-28) // ENOSPC: teto total do tmpfs
                        }
                    }
                    None => errno(-2),
                };
            }
            match resolve_path(p, true) {
                VfsNode::File(_) => errno(-30),
                VfsNode::NotFound => errno(-2),
                _ => errno(-22),
            }
        }
        81 => do_fchdir(a1), // fchdir(fd) — o `df` volta ao cwd com ele (item 32)
        82 => {
            // rename(oldpath, newpath). Ambos sob /home: rename no
            // ext2 (mesmo FS). Um lado so no /home: EXDEV. Nenhum
            // lado no /home: ENOSYS (comportamento antigo).
            let (old_owned, old_len) = match user_path_owned(a1) {
                Some(v) => v,
                None => return errno(-14),
            };
            let old = match core::str::from_utf8(&old_owned[..old_len]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            let (new_owned, new_len) = match user_path_owned(a2) {
                Some(v) => v,
                None => return errno(-14),
            };
            let new = match core::str::from_utf8(&new_owned[..new_len]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            let mut old_abs = [0u8; 256];
            let old = match abs_str(old, &mut old_abs) {
                Some(s) => s,
                None => return errno(-2),
            };
            let mut new_abs = [0u8; 256];
            let new = match abs_str(new, &mut new_abs) {
                Some(s) => s,
                None => return errno(-2),
            };
            let old_home = old.starts_with("/home/");
            let new_home = new.starts_with("/home/");
            // Ambos sob /tmp (tmpfs, item 13): rename na arvore.
            if old == "/tmp" {
                return errno(-16); // EBUSY: nao se renomeia o /tmp
            }
            if old.starts_with("/tmp/") && new.starts_with("/tmp/") {
                return match crate::tmpfs::tmp_rename(old[5..].as_bytes(), new[5..].as_bytes()) {
                    Ok(()) => 0,
                    Err(e) => errno(e),
                };
            }
            if old.starts_with("/tmp/") != new.starts_with("/tmp/") {
                return errno(-18); // EXDEV (tmpfs <-> outro FS)
            }
            if !old_home && !new_home {
                return errno(-38);
            }
            if old_home != new_home {
                return errno(-18); // EXDEV
            }
            if !crate::ext2::mounted() {
                return errno(-2);
            }
            let (op, on, onlen) = match crate::ext2::split_parent(old) {
                Ok(v) => v,
                Err(e) => return errno(e as i64),
            };
            let (np, nn, nnlen) = match crate::ext2::split_parent(new) {
                Ok(v) => v,
                Err(e) => return errno(e as i64),
            };
            match crate::ext2::rename(op, &on[..onlen], np, &nn[..nnlen]) {
                Ok(()) => 0,
                Err(e) => errno(e as i64),
            }
        }
        84 => {
            // rmdir(path). Em /home remove o diretorio vazio do ext2.
            let p = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            let mut abuf = [0u8; 256];
            let p = match abs_str(p, &mut abuf) {
                Some(s) => s,
                None => return errno(-2),
            };
            if p == "/home" {
                return errno(-16); // EBUSY: nao se remove o ponto de montagem
            }
            if p.starts_with("/home/") {
                if !crate::ext2::mounted() {
                    return errno(-2);
                }
                return unlink_ext2_abs(p, true);
            }
            // /tmp (tmpfs, item 13): rmdir de verdade na arvore.
            if p == "/tmp" {
                return errno(-16); // EBUSY: nao se remove o /tmp
            }
            if p == "/var" {
                return errno(-16); // EBUSY: nao se remove o /var
            }
            if let Some(name) = p.strip_prefix("/tmp/") {
                return tmp_unlink_checked(name, true);
            }
            if let Some(name) = p.strip_prefix("/var/") {
                let mut rbuf = [0u8; 256];
                return match var_rel(name, &mut rbuf) {
                    Some(rel) => tmp_unlink_checked(rel, true),
                    None => errno(-2),
                };
            }
            errno(-38) // ENOSYS: sem rmdir nos outros FS
        }
        86 => {
            // link(oldpath, newpath). Em /tmp/ cria um segundo nome
            // para o mesmo conteudo (copia). Fora de /tmp, EROFS.
            // ATENCAO: user_path_str usa UM buffer estatico; copiar
            // o 1o caminho p/ um buffer local antes de ler o 2o, senao
            // o 2o sobrescreve o 1o (bug 2026-12-04: old virou
            // "/tmp/.X0-lockk" e o link falhava com ENOENT).
            let old_owned: [u8; 256] = {
                let p = match syscall::user_path_str(a1) {
                    Some(p) => p,
                    None => return errno(-14),
                };
                let mut a = [0u8; 256];
                let b = p.as_bytes();
                let n = core::cmp::min(b.len(), 255);
                a[..n].copy_from_slice(&b[..n]);
                a
            };
            let old_len = {
                let mut n = 0;
                while n < 256 && old_owned[n] != 0 {
                    n += 1;
                }
                n
            };
            let old = match core::str::from_utf8(&old_owned[..old_len]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            let new = match syscall::user_path_str(a2) {
                Some(p) => p,
                None => return errno(-14),
            };
            let mut old_abs = [0u8; 256];
            let old = match abs_str(old, &mut old_abs) {
                Some(s) => s,
                None => return errno(-2),
            };
            let mut new_abs = [0u8; 256];
            let new = match abs_str(new, &mut new_abs) {
                Some(s) => s,
                None => return errno(-2),
            };
            // /home (ext2): hard link dentro do mesmo FS.
            if old.starts_with("/home/") || new.starts_with("/home/") {
                if !(old.starts_with("/home/") && new.starts_with("/home/")) {
                    return errno(-18); // EXDEV
                }
                if !crate::ext2::mounted() {
                    return errno(-2);
                }
                let ino = match crate::ext2::lookup_path(old) {
                    Ok(i) => i,
                    Err(e) => return errno(e as i64),
                };
                let (np, nn, nnlen) = match crate::ext2::split_parent(new) {
                    Ok(v) => v,
                    Err(e) => return errno(e as i64),
                };
                return match crate::ext2::link(np, &nn[..nnlen], ino) {
                    Ok(()) => 0,
                    Err(e) => errno(e as i64),
                };
            }
            let oldn = match old.strip_prefix("/tmp/") {
                Some(n) => n,
                None => return errno(-30),
            };
            let newn = match new.strip_prefix("/tmp/") {
                Some(n) => n,
                None => return errno(-30),
            };
            match crate::tmpfs::tmp_link(oldn.as_bytes(), newn.as_bytes()) {
                Ok(()) => 0,
                Err(e) => errno(e),
            }
        }
        87 => {
            // unlink(path). Em /tmp/ remove do tmpfs; em /home/
            // remove do ext2; fora, EROFS.
            let p = match syscall::user_path_str(a1) {
                Some(p) => p,
                None => return errno(-14),
            };
            let mut abuf = [0u8; 256];
            let p = match abs_str(p, &mut abuf) {
                Some(s) => s,
                None => return errno(-2),
            };
            if p.starts_with("/home/") {
                if !crate::ext2::mounted() {
                    return errno(-2);
                }
                return unlink_ext2_abs(p, false);
            }
            if let Some(name) = p.strip_prefix("/tmp/") {
                return tmp_unlink_checked(name, false);
            }
            if let Some(name) = p.strip_prefix("/var/") {
                let mut rbuf = [0u8; 256];
                return match var_rel(name, &mut rbuf) {
                    Some(rel) => tmp_unlink_checked(rel, false),
                    None => errno(-2),
                };
            }
            errno(-30)
        }
        88 => do_symlink(a1, a2),
        263 => {
            // unlinkat(dirfd, path, flags). AT_REMOVEDIR=0x200 -> rmdir.
            // /tmp/ (tmpfs) e /home/ (ext2) sao gravaveis.
            let p = match syscall::user_path_str(a2) {
                Some(p) => p,
                None => return errno(-14),
            };
            let is_rmdir = a3 & 0x200 != 0;
            if let Some(name) = p.strip_prefix("/tmp/") {
                return tmp_unlink_checked(name, is_rmdir);
            } else if let Some(name) = p.strip_prefix("/var/") {
                let mut rbuf = [0u8; 256];
                return match var_rel(name, &mut rbuf) {
                    Some(rel) => tmp_unlink_checked(rel, is_rmdir),
                    None => errno(-2),
                };
            } else if p.starts_with("/home/") {
                if !crate::ext2::mounted() {
                    errno(-2)
                } else {
                    unlink_ext2_abs(p, is_rmdir)
                }
            } else if a1 == AT_FDCWD {
                if let Some(name) = p.strip_prefix("tmp/") {
                    return tmp_unlink_checked(name, is_rmdir);
                } else if let Some(name) = p.strip_prefix("var/") {
                    let mut rbuf = [0u8; 256];
                    return match var_rel(name, &mut rbuf) {
                        Some(rel) => tmp_unlink_checked(rel, is_rmdir),
                        None => errno(-2),
                    };
                } else {
                    let mut abs = [0u8; 256];
                    let n = make_absolute(p, &mut abs);
                    if n == 0 {
                        return errno(-2);
                    }
                    let mut norm = [0u8; 256];
                    let nn = normalize_path(&abs[..n], &mut norm);
                    if nn == 0 {
                        return errno(-2);
                    }
                    match core::str::from_utf8(&norm[..nn]) {
                        Ok(s) if s.starts_with("/tmp/") => {
                            tmp_unlink_checked(&s[5..], is_rmdir)
                        }
                        Ok(s) if s.starts_with("/var/") => {
                            let mut rbuf = [0u8; 256];
                            match var_rel(&s[5..], &mut rbuf) {
                                Some(rel) => tmp_unlink_checked(rel, is_rmdir),
                                None => errno(-2),
                            }
                        }
                        Ok(s) if s.starts_with("/home/") => {
                            if crate::ext2::mounted() {
                                unlink_ext2_abs(s, is_rmdir)
                            } else {
                                errno(-2)
                            }
                        }
                        _ => errno(-30),
                    }
                }
            } else {
                let entry = match unsafe { process::fd_get(a1) } {
                    Some(e) => e,
                    None => return errno(-9),
                };
                if entry.kind as usize == process::FD_EXT2 {
                    match crate::ext2::split_parent_from(entry.sock as u32, p) {
                        Ok((parent, name, nlen)) => {
                            ext2_unlink_rel(parent, &name[..nlen], is_rmdir)
                        }
                        Err(e) => errno(e as i64),
                    }
                } else if entry.kind as usize == process::FD_TMPDIR {
                    // dirfd do tmpfs (item 13): base = caminho
                    // absoluto do no; normaliza ".." antes de
                    // despachar.
                    let mut base = [0u8; 256];
                    let blen = crate::tmpfs::tmp_full_path(entry.sock as usize, &mut base);
                    if blen == 0 {
                        return errno(-2);
                    }
                    let b = &base[..blen];
                    let q = p.as_bytes();
                    let mut joined = [0u8; 256];
                    let n = core::cmp::min(b.len() + 1 + q.len(), 255);
                    joined[..b.len()].copy_from_slice(b);
                    joined[b.len()] = b'/';
                    joined[b.len() + 1..n].copy_from_slice(&q[..n - b.len() - 1]);
                    let mut norm = [0u8; 256];
                    let nn = normalize_path(&joined[..n], &mut norm);
                    if nn == 0 {
                        return errno(-2);
                    }
                    match core::str::from_utf8(&norm[..nn]) {
                        Ok(s) if s.starts_with("/tmp/") => {
                            tmp_unlink_checked(&s[5..], is_rmdir)
                        }
                        Ok(s) if s.starts_with("/var/") => {
                            let mut rbuf = [0u8; 256];
                            match var_rel(&s[5..], &mut rbuf) {
                                Some(rel) => tmp_unlink_checked(rel, is_rmdir),
                                None => errno(-2),
                            }
                        }
                        Ok(s) if s.starts_with("/home/") => {
                            if crate::ext2::mounted() {
                                unlink_ext2_abs(s, is_rmdir)
                            } else {
                                errno(-2)
                            }
                        }
                        _ => errno(-30),
                    }
                } else {
                    errno(-30)
                }
            }
        }
        264 => {
            // renameat(olddirfd, oldpath, newdirfd, newpath). Ambos os
            // lados no ext2: rename. Um lado so: EXDEV. Nenhum lado
            // no ext2: ENOSYS (comportamento antigo).
            let (old_owned, old_len) = match user_path_owned(a2) {
                Some(v) => v,
                None => return errno(-14),
            };
            let old = match core::str::from_utf8(&old_owned[..old_len]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            let (new_owned, new_len) = match user_path_owned(a4) {
                Some(v) => v,
                None => return errno(-14),
            };
            let new = match core::str::from_utf8(&new_owned[..new_len]) {
                Ok(s) => s,
                Err(_) => return errno(-14),
            };
            let old_side = match renameat_side(a1, old) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let new_side = match renameat_side(a3, new) {
                Ok(s) => s,
                Err(e) => return e,
            };
            match (old_side, new_side) {
                (AtSide::Ext2((op, on, onlen)), AtSide::Ext2((np, nn, nnlen))) => {
                    // Permissao (Fase 8 item 23): W|X nos dois pais
                    // + sticky no pai de origem (o nome antigo sai
                    // de la).
                    if let Err(e) = ext2_parent_writable(op) {
                        return errno(e);
                    }
                    if let Err(e) = ext2_parent_writable(np) {
                        return errno(e);
                    }
                    if let Ok(name_str) = core::str::from_utf8(&on[..onlen]) {
                        if let Ok(ino) = crate::ext2::lookup_from(op, name_str) {
                            if let Ok(inode) = crate::ext2::stat_ino(ino) {
                                if let Ok(pinode) = crate::ext2::stat_ino(op) {
                                    if !sticky_ok(
                                        pinode.mode as u32,
                                        pinode.uid as u32,
                                        inode.uid as u32,
                                    ) {
                                        return errno(-1); // EPERM
                                    }
                                }
                            }
                        }
                    }
                    match crate::ext2::rename(op, &on[..onlen], np, &nn[..nnlen]) {
                        Ok(()) => 0,
                        Err(e) => errno(e as i64),
                    }
                }
                // Ambos sob /tmp (tmpfs, item 13): rename na arvore.
                (AtSide::Tmp(old, olen), AtSide::Tmp(new, nlen)) => {
                    let old_s = match core::str::from_utf8(&old[..olen]) {
                        Ok(s) => s,
                        Err(_) => return errno(-2),
                    };
                    let new_s = match core::str::from_utf8(&new[..nlen]) {
                        Ok(s) => s,
                        Err(_) => return errno(-2),
                    };
                    let c = tmp_rename_check(old_s, new_s);
                    if c != 0 {
                        return c;
                    }
                    match crate::tmpfs::tmp_rename(&old[..olen], &new[..nlen]) {
                        Ok(()) => 0,
                        Err(e) => errno(e),
                    }
                }
                (AtSide::Other, AtSide::Other) => errno(-38),
                _ => errno(-18), // EXDEV
            }
        }
        98 => {
            // getrusage(who, rusage*): struct rusage (144 bytes).
            // who: RUSAGE_SELF=0, RUSAGE_CHILDREN=-1. Tempos de CPU
            // reais (ticks de 1 ms do PCB); o resto e 0 (sem memoria
            // contabilizada por processo ainda).
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 144) {
                    return errno(-14);
                }
                for i in 0..144 {
                    w8(a2, i, 0);
                }
                let pcb = unsafe { process::current_pcb_pub() };
                if pcb.is_null() {
                    return errno(-2);
                }
                unsafe {
                    let (ut, st) = if a1 as i64 == -1 {
                        // RUSAGE_CHILDREN: soma dos filhos ja reapados
                        // (o PCB guarda os acumulados no reaper).
                        ((*pcb).cutime_ticks, (*pcb).cstime_ticks)
                    } else if a1 == 0 {
                        ((*pcb).utime_ticks, (*pcb).stime_ticks)
                    } else {
                        return errno(-22);
                    };
                    // struct timeval: tv_sec@0, tv_usec@8 (utime),
                    // tv_sec@16, tv_usec@24 (stime).
                    w64(a2, 0, ut / 1000);
                    w64(a2, 8, (ut % 1000) * 1000);
                    w64(a2, 16, st / 1000);
                    w64(a2, 24, (st % 1000) * 1000);
                }
            }
            0
        }
        109 => {
            // setpgid(pid, pgid): pid=0 = o chamador. pgid=0 = o pid.
            // So o proprio processo ou um filho direto (sem execve
            // ainda) pode mudar de grupo — aqui so o proprio.
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            let cur = process::current_pid();
            let pid = if a1 == 0 { cur } else { a1 };
            if pid != cur {
                return errno(-3); // ESRCH (so o proprio)
            }
            unsafe {
                (*pcb).pgid = if a2 == 0 { pid } else { a2 };
            }
            0
        }
        111 => {
            // getpgrp(): o pgid do chamador.
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe { (*pcb).pgid as u64 }
        }
        127 => {
            // rt_sigpending(set, size): sinais pendentes (bloqueados
            // ou nao) do processo.
            if a2 != 8 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a1, 8) {
                return errno(-14);
            }
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            unsafe {
                w64(a1, 0, (*pcb).sig_pending);
            }
            0
        }
        128 => {
            // rt_sigtimedwait(set, info, timeout, size): espera um
            // sinal do conjunto `set`. Consome o primeiro pendente
            // (menor numero), preenche o siginfo e retorna o signo.
            // Timeout: NULL = para sempre; 0 = so testa; senao,
            // -EAGAIN ao expirar. Sinal com handler fora do conjunto
            // interrompe com -EINTR.
            if a4 != 8 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a1, 8) {
                return errno(-14);
            }
            let set = unsafe { *(a1 as *const u64) };
            let deadline = if a3 != 0 {
                match read_timespec_ns(a3) {
                    Some(ns) => Some(crate::drivers::pit::now_ns().saturating_add(ns)),
                    None => return errno(-14),
                }
            } else {
                None
            };
            loop {
                let pcb = unsafe { process::current_pcb_pub() };
                if pcb.is_null() {
                    return errno(-2);
                }
                let pend = unsafe { (*pcb).sig_pending & set };
                if pend != 0 {
                    let mut sig = 1usize;
                    while sig <= 31 {
                        if pend & (1u64 << (sig - 1)) != 0 {
                            break;
                        }
                        sig += 1;
                    }
                    if sig <= 31 {
                        let info = unsafe { (*pcb).sig_info[sig] };
                        unsafe {
                            (*pcb).sig_pending &= !(1u64 << (sig - 1));
                        }
                        if a2 != 0 {
                            write_siginfo(a2, sig, info);
                        }
                        return sig as u64;
                    }
                }
                // Sinal com handler fora do conjunto: interrompe.
                if unsafe { syscall::check_blocked() } {
                    return errno(-4);
                }
                if let Some(d) = deadline {
                    if crate::drivers::pit::now_ns() >= d {
                        return errno(-11); // EAGAIN
                    }
                }
                unsafe {
                    process::scheduler();
                }
            }
        }
        130 => {
            // rt_sigsuspend(mask, size): troca a mascara pela dada e
            // suspende ate um sinal chegar; restaura a mascara antiga
            // e retorna -EINTR (o hook de retorno entrega o sinal).
            if a2 != 8 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a1, 8) {
                return errno(-14);
            }
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            let newmask = unsafe { *(a1 as *const u64) };
            let oldmask = unsafe { (*pcb).sig_mask };
            unsafe {
                // SIGKILL/SIGSTOP nao podem ser bloqueados.
                (*pcb).sig_mask = newmask & !((1u64 << 8) | (1u64 << 18));
            }
            loop {
                match unsafe { syscall::pending_action() } {
                    syscall::PendAct::None => {
                        unsafe {
                            process::scheduler();
                        }
                    }
                    syscall::PendAct::Deliver(_) => {
                        // Nao restaura a mascara aqui: o hook de
                        // retorno entrega o sinal ao handler com a
                        // mascara da suspensao; o rt_sigreturn
                        // restaura a mascara anterior (ver
                        // suspend_oldmask/suspend_restore no PCB).
                        unsafe {
                            (*pcb).suspend_oldmask = oldmask;
                            (*pcb).suspend_restore = true;
                        }
                        return errno(-4);
                    }
                    syscall::PendAct::Die(sig) => unsafe {
                        syscall::die_by_signal(sig)
                    },
                    syscall::PendAct::Stop => {
                        unsafe {
                            (*pcb).stopped = true;
                            process::scheduler();
                        }
                    }
                    syscall::PendAct::Cont => {
                        unsafe {
                            (*pcb).stopped = false;
                            (*pcb).sig_pending &= !((1u64 << 17) | (1u64 << 18));
                        }
                    }
                }
            }
        }
        131 => {
            // sigaltstack(ss, oss): struct stack_t (24 bytes):
            // ss_sp@0 (8), ss_flags@8 (4), ss_size@16 (8).
            // SS_DISABLE=2, SS_ONSTACK=1. Tamanho minimo: 2048.
            let pcb = unsafe { process::current_pcb_pub() };
            if pcb.is_null() {
                return errno(-2);
            }
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 24) {
                    return errno(-14);
                }
                unsafe {
                    w64(a2, 0, (*pcb).altstack_base as u64);
                    w32(a2, 8, (*pcb).altstack_flags as u32);
                    w64(a2, 16, (*pcb).altstack_size as u64);
                }
            }
            if a1 != 0 {
                if !syscall::user_range_ok(a1, 24) {
                    return errno(-14);
                }
                let (sp, flags, size) = unsafe {
                    (
                        *(a1 as *const usize),
                        *((a1 + 8) as *const u32) as usize,
                        *((a1 + 16) as *const usize),
                    )
                };
                if flags & 2 != 0 {
                    // SS_DISABLE: desliga o altstack.
                    unsafe {
                        (*pcb).altstack_base = 0;
                        (*pcb).altstack_size = 0;
                        (*pcb).altstack_flags = 0;
                    }
                } else {
                    if size < 2048 {
                        return errno(-12); // ENOMEM
                    }
                    if !syscall::user_range_ok(sp, size) {
                        return errno(-14);
                    }
                    unsafe {
                        (*pcb).altstack_base = sp;
                        (*pcb).altstack_size = size;
                        (*pcb).altstack_flags = 0;
                    }
                }
            }
            0
        }
        132 => do_utime(a1, a2), // utime(path, utimbuf*)
        134 => 0, // nice(inc): sem prioridade no escalonador (item 32)
        137 => do_statfs(a1, a2), // statfs(path, buf) — `df` (item 32)
        138 => do_fstatfs(a1, a2), // fstatfs(fd, buf)
        140 => 20, // getpriority: nice padrao (sem escalonador de prioridade)
        141 => 0, // setpriority: aceito sem efeito
        142 => {
            // sched_setparam(pid, param): aceito (sem efeito — 1 CPU,
            // round-robin). pid=0 = o chamador; outro pid tem que existir.
            if a1 != 0 && unsafe { process::find_pid(a1) }.is_null() {
                return errno(-3);
            }
            0
        }
        143 => {
            // sched_getparam(pid, param*): {sched_priority=0}.
            if a1 != 0 && unsafe { process::find_pid(a1) }.is_null() {
                return errno(-3);
            }
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 4) {
                    return errno(-14);
                }
                w32(a2, 0, 0);
            }
            0
        }
        144 => {
            // sched_setscheduler(pid, policy, param): aceito, sem
            // efeito. policy invalida -> EINVAL.
            if a2 > 6 || a2 == 4 {
                return errno(-22);
            }
            if a1 != 0 && unsafe { process::find_pid(a1) }.is_null() {
                return errno(-3);
            }
            0
        }
        145 => {
            // sched_getscheduler(pid): SCHED_OTHER (0).
            if a1 != 0 && unsafe { process::find_pid(a1) }.is_null() {
                return errno(-3);
            }
            0
        }
        146 => {
            // sched_get_priority_max(policy): OTHER/BATCH/IDLE=0,
            // FIFO/RR=99. policy invalida -> EINVAL.
            match a1 {
                0 | 3 | 5 => 0,
                1 | 2 => 99,
                6 => 0,
                _ => errno(-22),
            }
        }
        147 => {
            // sched_get_priority_min(policy): OTHER/BATCH/IDLE=0,
            // FIFO/RR=1.
            match a1 {
                0 | 3 | 5 => 0,
                1 | 2 => 1,
                6 => 0,
                _ => errno(-22),
            }
        }
        148 => {
            // sched_rr_get_interval(pid, ts): quantum do round-robin
            // (10 ms).
            if a2 != 0 {
                if !syscall::user_range_ok(a2, 16) {
                    return errno(-14);
                }
                w64(a2, 0, 0);
                w64(a2, 8, 10_000_000);
            }
            0
        }
        200 => {
            // tkill(tid, sig): como o kill, mas p/ a thread (aqui o
            // tid e o pid — single-thread por processo, exceto as
            // threads do clone, que tem PCB proprio com o pid da
            // thread). si_code = SI_TKILL (-6).
            if a2 > 31 {
                return errno(-22);
            }
            if a2 == 0 {
                let p = unsafe { process::find_pid(a1) };
                if p.is_null() {
                    return errno(-3);
                }
                return 0;
            }
            if unsafe { process::deliver_to_pid(a1, a2 as usize, -6) } {
                0
            } else {
                errno(-3)
            }
        }
        247 => {
            // waitid(idtype, id, infop, options): espera um filho
            // mudar de estado (so saida — zombie). idtype: 0=PID,
            // 1=PGID, 2=ALL. infop: siginfo_t (128 bytes). options:
            // WNOHANG=1, WEXITED=4, WSTOPPED=2, WCONTINUED=8,
            // WNOWAIT=0x1000000.
            let idtype = a1;
            if idtype > 2 {
                return errno(-22);
            }
            if a3 != 0 && !syscall::user_range_ok(a3, 128) {
                return errno(-14);
            }
            let cur = process::current_pid();
            // idtype: P_ALL=0 (qualquer filho), P_PID=1 (o pid),
            // P_PGID=2 (o grupo). O codigo anterior trocava P_PID e
            // P_PGID (e tratava P_PGID como ALL) — o waitid(P_PID)
            // devolvia ECHILD com o filho zombie la.
            let want_pid = if idtype == 0 {
                usize::MAX
            } else {
                a2
            };
            let pgid_match = idtype == 2;
            loop {
                if let Some((cpid, code, sig)) =
                    unsafe { process::reap_child_match(cur, want_pid, pgid_match) }
                {
                    if a3 != 0 {
                        let (si_code, status) = if sig != 0 {
                            (2i32, sig as i64) // CLD_KILLED
                        } else {
                            (1i32, code as i64) // CLD_EXITED
                        };
                        let info = process::SigInfo {
                            code: si_code,
                            pid: cpid as i32,
                            value: status,
                            addr: 0,
                        };
                        // si_signo = SIGCHLD (17); o write_siginfo
                        // escreve si_pid@16 e si_status@24.
                        write_siginfo(a3, 17, info);
                    }
                    return 0;
                }
                if a4 & 1 != 0 {
                    // WNOHANG: sem filho pronto — siginfo zerado
                    // (si_signo=0) e retorno 0.
                    if a3 != 0 {
                        for i in 0..128 {
                            w8(a3, i, 0);
                        }
                    }
                    return 0;
                }
                // Ha filho vivo que pode sair?
                let has = unsafe {
                    let mut p = process::process_list_head();
                    let mut found = false;
                    while !p.is_null() {
                        if (*p).ppid == cur
                            && (*p).pid != cur
                            && (idtype == 2
                                || (!pgid_match && (*p).pid == a2)
                                || (pgid_match && (*p).pgid == a2))
                        {
                            found = true;
                            break;
                        }
                        p = (*p).next;
                    }
                    found
                };
                if !has {
                    return errno(-10); // ECHILD
                }
                if unsafe { syscall::check_blocked() } {
                    return errno(-4);
                }
                unsafe {
                    process::scheduler();
                }
            }
        }
        253 => {
            // inotify_init(): cria a instancia (sem flags).
            match crate::fdobj::inotify_init(0) {
                Some(idx) => match unsafe { process::fd_alloc(process::FD_INOTIFY as u8, idx as u16) } {
                    Some(fd) => fd as u64,
                    None => errno(-24),
                },
                None => errno(-24),
            }
        }
        254 => {
            // inotify_add_watch(fd, pathname, mask).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) if e.kind as usize == process::FD_INOTIFY => e,
                _ => return errno(-9),
            };
            let path = match syscall::user_path_str(a2) {
                Some(p) => p,
                None => return errno(-14),
            };
            let wd = crate::fdobj::inotify_add_watch(entry.sock as usize, path.as_bytes(), a3 as u32);
            if wd < 0 {
                errno(wd as i64)
            } else {
                wd as u64
            }
        }
        255 => {
            // inotify_rm_watch(fd, wd).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) if e.kind as usize == process::FD_INOTIFY => e,
                _ => return errno(-9),
            };
            let r = crate::fdobj::inotify_rm_watch(entry.sock as usize, a2 as i32);
            if r < 0 {
                errno(r as i64)
            } else {
                0
            }
        }
        282 => {
            // signalfd(fd, mask, size): fd=-1 cria; senao, troca a
            // mascara do existente. size tem que ser 8.
            if a3 != 8 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a2, 8) {
                return errno(-14);
            }
            let mask = unsafe { *(a2 as *const u64) };
            if a1 as i64 == -1 {
                match crate::fdobj::signalfd_create(mask, 0) {
                    Some(idx) => match unsafe { process::fd_alloc(process::FD_SIGNALFD as u8, idx as u16) } {
                        Some(fd) => fd as u64,
                        None => errno(-24),
                    },
                    None => errno(-24),
                }
            } else {
                let entry = match unsafe { process::fd_get(a1) } {
                    Some(e) if e.kind as usize == process::FD_SIGNALFD => e,
                    _ => return errno(-9),
                };
                let r = crate::fdobj::signalfd_setmask(entry.sock as usize, mask);
                if r < 0 {
                    errno(r as i64)
                } else {
                    a1 as u64
                }
            }
        }
        283 => {
            // timerfd_create(clockid, flags): 0=MONOTONIC, 1=REALTIME.
            // TFD_NONBLOCK=0x800, TFD_CLOEXEC=0x80000: vao p/ o spare
            // do fd (o do_read bloqueia sem o NONBLOCK — o timer de
            // one-shot ja consumido travava o read para sempre).
            if a1 > 1 {
                return errno(-22);
            }
            match crate::fdobj::timerfd_create(a1 as u32, a2 as u32) {
                Some(idx) => {
                    match unsafe { process::fd_alloc(process::FD_TIMERFD as u8, idx as u16) } {
                        Some(fd) => {
                            if a2 & 0x80000 != 0 {
                                unsafe { process::fd_set_cloexec(fd, true); }
                            }
                            if a2 & 0x800 != 0 {
                                unsafe { process::fd_set_nonblock(fd, true); }
                            }
                            fd as u64
                        }
                        None => errno(-24),
                    }
                }
                None => errno(-24),
            }
        }
        284 => {
            // eventfd(initval, flags): EFD_SEMAPHORE=1,
            // EFD_CLOEXEC=0x80000, EFD_NONBLOCK=0x800 (mesmo que o
            // eventfd2 — o musl usa o eventfd2, mas o syscall direto
            // com flags existe).
            match crate::fdobj::eventfd_create(a1 as u64, a2 as u32) {
                Some(idx) => {
                    match unsafe { process::fd_alloc(process::FD_EVENTFD as u8, idx as u16) } {
                        Some(fd) => {
                            if a2 & 0x80000 != 0 {
                                unsafe { process::fd_set_cloexec(fd, true); }
                            }
                            if a2 & 0x800 != 0 {
                                unsafe { process::fd_set_nonblock(fd, true); }
                            }
                            fd as u64
                        }
                        None => errno(-24),
                    }
                }
                None => errno(-24),
            }
        }
        286 => {
            // timerfd_settime(fd, flags, new_value, old_value).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) if e.kind as usize == process::FD_TIMERFD => e,
                _ => return errno(-9),
            };
            let r = crate::fdobj::timerfd_settime(entry.sock as usize, a2 as u32, a3, a4);
            if r < 0 {
                errno(r as i64)
            } else {
                0
            }
        }
        287 => {
            // timerfd_gettime(fd, curr_value).
            let entry = match unsafe { process::fd_get(a1) } {
                Some(e) if e.kind as usize == process::FD_TIMERFD => e,
                _ => return errno(-9),
            };
            let r = crate::fdobj::timerfd_gettime(entry.sock as usize, a2);
            if r < 0 {
                errno(r as i64)
            } else {
                0
            }
        }
        289 => {
            // signalfd4(fd, mask, size, flags): como o signalfd, com
            // flags (SFD_CLOEXEC/SFD_NONBLOCK).
            if a3 != 8 {
                return errno(-22);
            }
            if !syscall::user_range_ok(a2, 8) {
                return errno(-14);
            }
            let mask = unsafe { *(a2 as *const u64) };
            let flags = a4 as u32;
            if a1 as i64 == -1 {
                match crate::fdobj::signalfd_create(mask, flags) {
                    Some(idx) => {
                        match unsafe { process::fd_alloc(process::FD_SIGNALFD as u8, idx as u16) } {
                            Some(fd) => {
                                if flags & 0x80000 != 0 {
                                    unsafe { process::fd_set_cloexec(fd, true); }
                                }
                                if flags & 0x800 != 0 {
                                    unsafe { process::fd_set_nonblock(fd, true); }
                                }
                                fd as u64
                            }
                            None => errno(-24),
                        }
                    }
                    None => errno(-24),
                }
            } else {
                let entry = match unsafe { process::fd_get(a1) } {
                    Some(e) if e.kind as usize == process::FD_SIGNALFD => e,
                    _ => return errno(-9),
                };
                let r = crate::fdobj::signalfd_setmask(entry.sock as usize, mask);
                if r < 0 {
                    errno(r as i64)
                } else {
                    a1 as u64
                }
            }
        }
        290 => {
            // eventfd2(initval, flags): EFD_SEMAPHORE=1,
            // EFD_CLOEXEC=0x80000, EFD_NONBLOCK=0x800.
            match crate::fdobj::eventfd_create(a1 as u64, a2 as u32) {
                Some(idx) => {
                    match unsafe { process::fd_alloc(process::FD_EVENTFD as u8, idx as u16) } {
                        Some(fd) => {
                            if a2 & 0x80000 != 0 {
                                unsafe { process::fd_set_cloexec(fd, true); }
                            }
                            if a2 & 0x800 != 0 {
                                unsafe { process::fd_set_nonblock(fd, true); }
                            }
                            fd as u64
                        }
                        None => errno(-24),
                    }
                }
                None => errno(-24),
            }
        }
        294 => {
            // inotify_init1(flags): IN_CLOEXEC=0x80000,
            // IN_NONBLOCK=0x800.
            match crate::fdobj::inotify_init(a2 as u32) {
                Some(idx) => {
                    match unsafe { process::fd_alloc(process::FD_INOTIFY as u8, idx as u16) } {
                        Some(fd) => {
                            if a2 & 0x80000 != 0 {
                                unsafe { process::fd_set_cloexec(fd, true); }
                            }
                            if a2 & 0x800 != 0 {
                                unsafe { process::fd_set_nonblock(fd, true); }
                            }
                            fd as u64
                        }
                        None => errno(-24),
                    }
                }
                None => errno(-24),
            }
        }
        295 => do_readv_writev(a1, a2, a3, a4 as i64, false, 0),
        296 => do_readv_writev(a1, a2, a3, a4 as i64, true, 0),
        297 => {
            // rt_tgsigqueueinfo(tgid, tid, sig, info): enfileira um
            // sinal com siginfo (o info e copiado). Sem RT signals
            // (32/33) aqui — sig 1..31.
            if a3 > 31 {
                return errno(-22);
            }
            if a3 == 0 {
                return errno(-22);
            }
            // info: siginfo_t do usuario (so si_value e lido).
            let value: i64 = if a4 != 0 {
                if !syscall::user_range_ok(a4, 128) {
                    return errno(-14);
                }
                unsafe { *((a4 + 24) as *const i64) }
            } else {
                0
            };
            let target = unsafe { process::find_pid(a2) };
            if target.is_null() {
                return errno(-3);
            }
            // tgid tem que ser o grupo do tid (aqui tid==tgid).
            if a1 != a2 {
                return errno(-3);
            }
            unsafe {
                process::queue_signal(target, a3 as usize, -1, process::current_pid() as i32, value, 0);
            }
            0
        }
        327 => do_readv_writev(a1, a2, a3, a4 as i64, false, a5 as u64),
        328 => do_readv_writev(a1, a2, a3, a4 as i64, true, a5 as u64),
        _ => {
            // Syscalls sem implementacao: sem choro, so ENOSYS.
            // O musl tolera ENOSYS para a maioria delas.
            errno(-38)
        }
    };
    r
}
