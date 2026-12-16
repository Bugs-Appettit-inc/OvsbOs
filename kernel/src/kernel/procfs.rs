//! /proc (Fase 6 item 29 do roadmap): processos, memoria e dispositivos.
//!
//! Antes so existia /proc/self/exe (sintetico). Agora o /proc e de
//! verdade: a raiz lista os arquivos de sistema (meminfo, cpuinfo,
//! version, uptime, loadavg, stat, mounts, mountinfo, devices, filesystems,
//! cmdline, interrupts, partitions) + `self` (link p/ o pid atual) +
//! um diretorio por processo vivo; cada /proc/<pid>/ tem stat,
//! status, cmdline, statm, maps, exe, cwd, fd/, comm e environ.
//!
//! Tudo e gerado na hora da leitura (sem snapshot): o conteudo vem
//! da lista de processos (process.rs), do alocador de frames
//! (addrspace.rs), do PIT (uptime), do CPUID (cpuinfo) e dos
//! contadores de IRQ (pic.rs). Arquivos do /proc tem st_size 0
//! (como no Linux — o leitor le ate o EOF); o /proc/<pid>/stat
//! segue o formato do Linux (52 campos).
//!
//! Limitacoes honestas (documentadas, nao escondidas):
//! - Sem RTC: CLOCK_REALTIME == MONOTONIC (segundos desde o boot);
//!   por isso nao ha `btime` no /proc/stat nem datas.
//! - `loadavg` e sempre 0.00 (sem amostragem de carga historica);
//!   so o `running/total last_pid` e real.
//! - `idle` do /proc/stat e total - user - system (o kernel nao
//!   tem thread idle; o tempo da thread do kernel nao e contado).
//! - `intr` soma so os IRQs do PIC (timer/teclado/mouse); os IRQs
//!   MSI-X dos virtio nao passam pelo PIC e nao sao contados.
//! - `environ` e vazio: o envp nao e guardado no PCB (so o argv).
//! - `stat`/`status` nao tem estado S (sleeping): o PCB so tem
//!   Running/Ready/Zombie (+ stopped) — processo bloqueado em read
//!   continua R. `procs_blocked` e 0 pelo mesmo motivo.
//! - `rss` == `vsize` em paginas: sem paginacao por demanda, tudo
//!   que esta mapeado esta residente (segmentos + brk + stack sao
//!   mapeados com eager no load/brk).
//! - `vsize` nao conta a arena de mmap (48 MB reservada, mapeada
//!   sob demanda): so segmentos + brk + stack.
//!
//! **Caminho do Codigo:** `src/kernel/procfs.rs`
//! **Depende de:** [process.rs](process.rs) (lista de PCBs),
//!   [addrspace.rs](addrspace.rs) (frames),
//!   [pit.rs](../drivers/pit.rs) (uptime), [pic.rs](../drivers/pic.rs)
//!   (contadores de IRQ), [tmpfs.rs](tmpfs.rs) (alvo de fd /tmp),
//!   [pty.rs](pty.rs) (numero do pty), [drm.rs](drm.rs) (render?),
//!   [syscall.rs](syscall.rs) (leitura dos fds p/ o alvo — via
//!   process::FdEntry, sem syscall).
//! **E dependencia de:** [syscalls.rs](../compat/linux/syscalls.rs)
//!   (resolve_path/stat/readlink/getdents/open do /proc) e
//!   [syscall.rs](syscall.rs) (do_read/do_lseek/fd_stat/poll do
//!   FD_PROC).

use core::fmt::Write as _;

use crate::process::{self, PCB};

// --- Kinds dos arquivos (usados no VfsNode::ProcFile/ProcPid) ---

/// Arquivos da raiz do /proc (ProcFile kind).
pub const PF_MEMINFO: u8 = 0;
pub const PF_CPUINFO: u8 = 1;
pub const PF_VERSION: u8 = 2;
pub const PF_UPTIME: u8 = 3;
pub const PF_LOADAVG: u8 = 4;
pub const PF_STAT: u8 = 5;
pub const PF_MOUNTS: u8 = 6;
pub const PF_DEVICES: u8 = 7;
pub const PF_FILESYSTEMS: u8 = 8;
pub const PF_CMDLINE: u8 = 9;
pub const PF_INTERRUPTS: u8 = 10;
pub const PF_PARTITIONS: u8 = 11;
pub const PF_MOUNTINFO: u8 = 12;
pub const PF_THERMAL: u8 = 13; // Fase 11: temperatura da CPU (DTS via MSR)

/// Nomes dos arquivos da raiz do /proc (mesma ordem dos PF_*).
pub const PROC_ROOT_NAMES: [&str; 14] = [
    "meminfo",
    "cpuinfo",
    "version",
    "uptime",
    "loadavg",
    "stat",
    "mounts",
    "devices",
    "filesystems",
    "cmdline",
    "interrupts",
    "partitions",
    "mountinfo",
    "thermal",
];

/// Arquivos de /proc/<pid>/ (ProcPid kind; 0 = o diretorio).
pub const PP_DIR: u8 = 0;
pub const PP_STAT: u8 = 1;
pub const PP_STATUS: u8 = 2;
pub const PP_CMDLINE: u8 = 3;
pub const PP_STATM: u8 = 4;
pub const PP_MAPS: u8 = 5;
pub const PP_EXE: u8 = 6;
pub const PP_CWD: u8 = 7;
pub const PP_FD: u8 = 8;
pub const PP_COMM: u8 = 9;
pub const PP_ENVIRON: u8 = 10;

/// Nome de cada arquivo por pid, indexado pelo kind PP_* (""
/// p/ PP_DIR e PP_FD, que sao diretorios e tem caminho proprio).
pub const PP_FILE_NAMES: [&str; 11] = [
    "", "stat", "status", "cmdline", "statm", "maps", "exe", "cwd", "", "comm", "environ",
];

/// Nomes dos arquivos de /proc/<pid>/ (mesma ordem dos PP_*).
pub const PROC_PID_NAMES: [&str; 10] = [
    "stat", "status", "cmdline", "statm", "maps", "exe", "cwd", "fd", "comm", "environ",
];

/// d_type do getdents64 (mesmos valores de syscalls.rs).
pub const DT_DIR: u8 = 4;
pub const DT_REG: u8 = 8;
pub const DT_LNK: u8 = 10;

/// Inodes do /proc (o musl so usa p/ readdir; precisam ser
/// distintos entre si e dos do VFS estatico).
pub fn root_file_ino(kind: u8) -> u64 {
    7000 + kind as u64
}
pub fn pid_dir_ino(pid: usize) -> u64 {
    10000 + pid as u64
}
pub fn pid_file_ino(pid: usize, kind: u8) -> u64 {
    20000 + pid as u64 * 16 + kind as u64
}
pub fn pid_fd_dir_ino(pid: usize) -> u64 {
    30000 + pid as u64
}
pub fn pid_fd_ino(pid: usize, fd: usize) -> u64 {
    40000 + pid as u64 * 64 + fd as u64
}

// --- Escritor num buffer fixo ---

/// Escritor `core::fmt::Write` sobre um buffer fixo (trunca em
/// silencio quando cheio — o chamador garante folga p/ o conteudo
/// maximo: maps ~1,7 KB, status ~0,7 KB; o buffer e 2048).
struct Bw<'a> {
    b: &'a mut [u8],
    n: usize,
}

impl<'a> Bw<'a> {
    fn new(b: &'a mut [u8]) -> Self {
        Bw { b, n: 0 }
    }
    fn push_str(&mut self, s: &str) {
        let t = s.as_bytes();
        let m = core::cmp::min(t.len(), self.b.len().saturating_sub(self.n));
        self.b[self.n..self.n + m].copy_from_slice(&t[..m]);
        self.n += m;
    }
    fn push_bytes(&mut self, bs: &[u8]) {
        let m = core::cmp::min(bs.len(), self.b.len().saturating_sub(self.n));
        self.b[self.n..self.n + m].copy_from_slice(&bs[..m]);
        self.n += m;
    }
}

impl core::fmt::Write for Bw<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.push_str(s);
        Ok(())
    }
}

/// O pid existe (vivo ou zumbi, ainda na lista)?
pub fn pid_exists(pid: usize) -> bool {
    unsafe { !process::find_pid(pid).is_null() }
}

/// (rodando, total): rodando = PCBs nao-zumbi; total = processos
/// ja criados desde o boot (p/ loadavg/stat).
pub fn count_procs() -> (usize, usize) {
    let mut running = 0usize;
    unsafe {
        let mut p = process::process_list_head();
        while !p.is_null() {
            if (*p).state != process::ProcState::Zombie {
                running += 1;
            }
            p = (*p).next;
        }
    }
    (running, process::total_processes())
}

/// Numero de threads do grupo (PCBs com o mesmo tgid).
fn count_threads(tgid: usize) -> usize {
    let mut n = 0usize;
    unsafe {
        let mut p = process::process_list_head();
        while !p.is_null() {
            if (*p).tgid == tgid {
                n += 1;
            }
            p = (*p).next;
        }
    }
    n
}

/// (utime, stime) somados de todos os processos, em ticks de 1 ms.
fn sum_cpu_ticks() -> (u64, u64) {
    let mut u = 0u64;
    let mut s = 0u64;
    unsafe {
        let mut p = process::process_list_head();
        while !p.is_null() {
            u = u.wrapping_add((*p).utime_ticks);
            s = s.wrapping_add((*p).stime_ticks);
            p = (*p).next;
        }
    }
    (u, s)
}

/// comm do processo: basename do nome (caminho), max 15 chars
/// (limite do Linux), sem '(' nem ')' (quebrariam o parse do stat).
/// Escreve em `out` e devolve o tamanho.
fn comm_of(pcb: *const PCB, out: &mut [u8; 16]) -> usize {
    unsafe {
        let name = &(*pcb).name;
        let mut n = 0usize;
        while n < 64 && name[n] != 0 {
            n += 1;
        }
        let name = &name[..n];
        // Basename: apos a ultima '/'.
        let mut start = 0usize;
        for i in 0..name.len() {
            if name[i] == b'/' {
                start = i + 1;
            }
        }
        let base = &name[start..];
        let mut m = 0usize;
        for &c in base.iter() {
            if m >= 15 {
                break;
            }
            out[m] = match c {
                b'(' | b')' => b'_',
                c => c,
            };
            m += 1;
        }
        m
    }
}

/// Caractere de estado do /proc/<pid>/stat: R (Running/Ready),
/// Z (Zombie), T (parado por SIGSTOP — flag `stopped`).
fn state_char(pcb: *const PCB) -> u8 {
    unsafe {
        if (*pcb).state == process::ProcState::Zombie {
            b'Z'
        } else if (*pcb).stopped {
            b'T'
        } else {
            b'R'
        }
    }
}

/// vsize (bytes) e rss (paginas) do processo: soma dos spans dos
/// segmentos (programa + interpretador) + brk + stack. Threads do
/// kernel (sem imagem) tem 0.
fn vsize_rss(pcb: *const PCB) -> (usize, usize) {
    unsafe {
        let mut v = 0usize;
        for i in 0..(*pcb).nsegs {
            let (s, e, _, _) = (*pcb).segs[i];
            if e > s {
                v += e - s;
            }
        }
        for i in 0..(*pcb).nisegs {
            let (s, e, _, _) = (*pcb).isegs[i];
            if e > s {
                v += e - s;
            }
        }
        if (*pcb).brk_end > (*pcb).brk_base {
            v += (*pcb).brk_end - (*pcb).brk_base;
        }
        v += (*pcb).user_stack_size;
        (v, v / 4096)
    }
}

/// Span da imagem executavel (programa + interpretador), em bytes —
/// p/ o VmExe do status e o `text` do statm.
fn image_span(pcb: *const PCB) -> usize {
    unsafe {
        let mut v = 0usize;
        for i in 0..(*pcb).nsegs {
            let (s, e, _, _) = (*pcb).segs[i];
            if e > s {
                v += e - s;
            }
        }
        for i in 0..(*pcb).nisegs {
            let (s, e, _, _) = (*pcb).isegs[i];
            if e > s {
                v += e - s;
            }
        }
        v
    }
}

// --- Arquivos da raiz do /proc ---

/// Conteudo de um arquivo da raiz do /proc. Devolve o tamanho
/// (0 = kind desconhecido).
pub fn root_file_content(kind: u8, out: &mut [u8; 2048]) -> usize {
    let mut w = Bw::new(out);
    match kind {
        PF_MEMINFO => {
            // MemTotal = RAM gerenciada (1 GiB fixo, ver
            // addrspace::frame_total_count); MemFree = frames livres
            // de verdade. Sem swap, sem buffers/cache (o kernel nao
            // tem page cache — os arquivos sao lidos do initramfs).
            let total_kb = crate::addrspace::frame_total_count() * 4;
            let free_kb = crate::addrspace::frame_free_count() * 4;
            let _ = write!(
                w,
                "MemTotal:       {:>8} kB\nMemFree:        {:>8} kB\nMemAvailable:   {:>8} kB\nBuffers:        {:>8} kB\nCached:         {:>8} kB\nSwapTotal:      {:>8} kB\nSwapFree:       {:>8} kB\n",
                total_kb, free_kb, free_kb, 0, 0, 0, 0
            );
        }
        PF_CPUINFO => {
            cpuinfo(&mut w);
        }
        PF_VERSION => {
            // Mesmos campos do uname (sysname/nodename/release/
            // version/machine): "Linux version 6.6.0-orra ...".
            w.push_str("Linux version 6.6.0-orra (orra@ovsbos) #1 ORRA SMP x86_64 GNU/Linux\n");
        }
        PF_UPTIME => {
            // Segundos desde o boot com 2 decimais + idle 0.00 (sem
            // thread idle — ver o cabecalho do modulo).
            let ms = crate::drivers::pit::now_ms();
            let _ = write!(w, "{}.{:02} 0.00\n", ms / 1000, (ms % 1000) / 10);
        }
        PF_LOADAVG => {
            // Sem amostragem de carga: as medias sao 0.00; o resto
            // (rodando/total ultimo-pid) e real.
            let (running, total) = count_procs();
            let _ = write!(
                w,
                "0.00 0.00 0.00 {}/{} {}\n",
                running,
                total,
                process::last_pid()
            );
        }
        PF_STAT => {
            let (utime_ms, stime_ms) = sum_cpu_ticks();
            let user = utime_ms / 10; // USER_HZ=100
            let system = stime_ms / 10;
            let total_ticks = crate::drivers::pit::ticks() / 10;
            let idle = total_ticks.saturating_sub(user + system);
            let intr = crate::drivers::pic::IRQ_TICKS.load(core::sync::atomic::Ordering::Relaxed)
                + crate::drivers::pic::IRQ_KBD_COUNT.load(core::sync::atomic::Ordering::Relaxed)
                + crate::drivers::pic::IRQ_MOUSE_COUNT.load(core::sync::atomic::Ordering::Relaxed)
                + crate::drivers::pic::IRQ_SPURIOUS_COUNT.load(core::sync::atomic::Ordering::Relaxed);
            let (running, total) = count_procs();
            let _ = write!(
                w,
                "cpu  {} 0 {} {} 0 0 0 0 0 0\nintr {}\nctxt {}\nprocesses {}\nprocs_running {}\nprocs_blocked 0\n",
                user,
                system,
                idle,
                intr,
                process::switch_count(),
                total,
                running
            );
        }
        PF_MOUNTS => {
            w.push_str("none / initramfs rw 0 0\n");
            w.push_str("proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0\n");
            w.push_str("sysfs /sys sysfs rw,nosuid,nodev,noexec,relatime 0 0\n");
            w.push_str("devtmpfs /dev devtmpfs rw,nosuid 0 0\n");
            w.push_str("tmpfs /tmp tmpfs rw,nosuid,nodev,relatime 0 0\n");
            if crate::ext2::mounted() {
                w.push_str("/dev/vda /home ext2 rw,relatime 0 0\n");
            }
        }
        PF_MOUNTINFO => {
            // Formato do Linux (proc(5)): id pai maj:min root ponto
            // opcoes [campos opcionais] - tipo fonte superopcoes.
            // O df do coreutils 9.5 le ESTE arquivo (nao o mounts)
            // p/ casar o caminho com a montagem e achar o tipo do
            // fs — sem ele o `df` sem args falha ("cannot read table
            // of mounted file systems") e o `df -T` mostra "-" no
            // lugar do tipo (item 32). maj:min tem que casar com o
            // st_dev do stat: tudo que nao e ext2 usa st_dev=1
            // (0:1, como o rootfs no Linux); /home e 8:0 (st_dev
            // 0x800, ver write_stat_ext2). O df casa pelo maior
            // prefixo do ponto de montagem, entao /tmp (0:1) nao
            // confunde com / (0:1).
            w.push_str("22 21 0:1 / / rw,relatime shared:1 - initramfs none rw,relatime\n");
            w.push_str("23 22 0:1 / /proc rw,nosuid,nodev,noexec,relatime shared:2 - proc proc rw,nosuid,nodev,noexec,relatime\n");
            w.push_str("24 22 0:1 / /sys rw,nosuid,nodev,noexec,relatime shared:3 - sysfs sysfs rw,nosuid,nodev,noexec,relatime\n");
            w.push_str("25 22 0:1 / /dev rw,nosuid shared:4 - devtmpfs devtmpfs rw,nosuid\n");
            w.push_str("26 22 0:1 / /tmp rw,nosuid,nodev,relatime shared:5 - tmpfs tmpfs rw,nosuid,nodev,relatime\n");
            if crate::ext2::mounted() {
                w.push_str("27 22 8:0 / /home rw,relatime shared:6 - ext2 /dev/vda rw,relatime\n");
            }
        }
        PF_DEVICES => {
            // Majors reais do kernel (os mesmos do stat/rdev):
            // 1 null, 4 tty, 5 ptmx/pts, 13 input, 14 dsp, 29 fb0,
            // 180 usbhid, 226 drm; bloco 8 sd (vda/usbblk).
            w.push_str(
                "Character devices:\n  1 null\n  4 tty\n  5 ptmx\n  5 pts\n 13 input\n 14 dsp\n 29 fb\n180 usb\n226 drm\n\nBlock devices:\n  8 sd\n",
            );
        }
        PF_FILESYSTEMS => {
            w.push_str("nodev\tsysfs\nnodev\tproc\nnodev\tdevtmpfs\nnodev\ttmpfs\n\text2\n");
        }
        PF_CMDLINE => {
            // O GRUB boota sem linha de comando (ver Makefile:
            // `multiboot2 /boot/kernel.elf` sem args) e o kernel nao
            // le a tag cmdline do Multiboot2 — arquivo vazio (como
            // no Linux sem cmdline).
        }
        PF_INTERRUPTS => {
            // So os IRQs do PIC sao contados (ver o cabecalho).
            let t = crate::drivers::pic::IRQ_TICKS.load(core::sync::atomic::Ordering::Relaxed);
            let k = crate::drivers::pic::IRQ_KBD_COUNT.load(core::sync::atomic::Ordering::Relaxed);
            let m = crate::drivers::pic::IRQ_MOUSE_COUNT.load(core::sync::atomic::Ordering::Relaxed);
            let e = crate::drivers::pic::IRQ_SPURIOUS_COUNT.load(core::sync::atomic::Ordering::Relaxed);
            let _ = write!(
                w,
                "           CPU0\n  0: {:>10}   XT-PIC  timer\n  1: {:>10}   XT-PIC  keyboard\n 12: {:>10}   XT-PIC  mouse\nNMI:          0\nERR: {:>10}\n",
                t, k, m, e
            );
        }
        PF_PARTITIONS => {
            w.push_str("major minor  #blocks  name\n\n");
            let _ = write!(
                w,
                "   8        0 {:>10} vda\n",
                crate::block::capacity_bytes() / 512
            );
            if crate::drivers::xhci::usbblk_ready() {
                let _ = write!(
                    w,
                    "   8       16 {:>10} sdb\n",
                    crate::drivers::xhci::usbblk_capacity_bytes() / 512
                );
            }
        }
        PF_THERMAL => {
            // Fase 11: temperatura da CPU via DTS (ver
            // drivers/thermal.rs). O poll_tick roda a cada leitura:
            // é o watchdog térmico — registra no serial a primeira
            // leitura e cada mudança de nível (ok/aviso/crítico).
            // Sem sensor (QEMU sem DTS), o arquivo diz
            // "available: no" — não é erro.
            crate::drivers::thermal::poll_tick();
            crate::drivers::thermal::write_proc(&mut w);
        }
        _ => {}
    }
    w.n
}

/// /proc/cpuinfo a partir do CPUID de verdade (vendor, brand,
/// familia/modelo/stepping e flags dos bits setados na folha 1).
/// Sem cpu MHz / cache size (sem calibracao de TSC nem CPUID 4).
fn cpuinfo(w: &mut Bw) {
    let (max_basic, ebx, ecx, edx) = cpuid(0);
    let mut vendor = [0u8; 12];
    vendor[0..4].copy_from_slice(&ebx.to_le_bytes());
    vendor[4..8].copy_from_slice(&edx.to_le_bytes());
    vendor[8..12].copy_from_slice(&ecx.to_le_bytes());
    let vendor = core::str::from_utf8(&vendor).unwrap_or("Unknown");
    let _ = write!(w, "processor\t: 0\nvendor_id\t: {}\n", vendor);
    if max_basic >= 1 {
        let (eax, _, ecx1, edx1) = cpuid(1);
        let stepping = eax & 0xF;
        let model = ((eax >> 4) & 0xF) | (((eax >> 16) & 0xF) << 4);
        let family = ((eax >> 8) & 0xF) + (((eax >> 20) & 0xFF) << 4);
        let _ = write!(
            w,
            "cpu family\t: {}\nmodel\t\t: {}\nstepping\t: {}\n",
            family, model, stepping
        );
        // Brand string (folhas estendidas 0x80000002..04).
        let (max_ext, _, _, _) = cpuid(0x8000_0000);
        if max_ext >= 0x8000_0004 {
            let mut brand = [0u8; 48];
            for i in 0..3u32 {
                let (a, b, c, d) = cpuid(0x8000_0002 + i);
                let o = (i * 16) as usize;
                brand[o..o + 4].copy_from_slice(&a.to_le_bytes());
                brand[o + 4..o + 8].copy_from_slice(&b.to_le_bytes());
                brand[o + 8..o + 12].copy_from_slice(&c.to_le_bytes());
                brand[o + 12..o + 16].copy_from_slice(&d.to_le_bytes());
            }
            let mut end = 48usize;
            while end > 0 && (brand[end - 1] == 0 || brand[end - 1] == b' ') {
                end -= 1;
            }
            if end > 0 {
                if let Ok(s) = core::str::from_utf8(&brand[..end]) {
                    let _ = write!(w, "model name\t: {}\n", s);
                }
            }
        }
        let _ = write!(w, "physical id\t: 0\nsiblings\t: 1\ncore id\t\t: 0\ncpu cores\t: 1\nflags\t\t:");
        // Folha 1 EDX (bit -> nome).
        const EDX_FLAGS: [(u32, &str); 24] = [
            (0, "fpu"), (1, "vme"), (2, "de"), (3, "pse"), (4, "tsc"), (5, "msr"),
            (6, "pae"), (7, "mce"), (8, "cx8"), (9, "apic"), (11, "sep"),
            (12, "mtrr"), (13, "pge"), (14, "mca"), (15, "cmov"), (16, "pat"),
            (17, "pse36"), (19, "clflush"), (22, "acpi"), (23, "mmx"),
            (24, "fxsr"), (25, "sse"), (26, "sse2"), (28, "ht"),
        ];
        for (bit, name) in EDX_FLAGS {
            if edx1 & (1 << bit) != 0 {
                let _ = write!(w, " {}", name);
            }
        }
        // Folha 1 ECX.
        const ECX_FLAGS: [(u32, &str); 19] = [
            (0, "sse3"), (1, "pclmulqdq"), (3, "monitor"), (5, "vmx"),
            (9, "ssse3"), (12, "fma"), (13, "cx16"), (17, "pcid"),
            (19, "sse4_1"), (20, "sse4_2"), (21, "x2apic"), (22, "movbe"),
            (23, "popcnt"), (24, "tsc_deadline_timer"), (25, "aes"),
            (26, "xsave"), (28, "avx"), (29, "f16c"), (30, "rdrand"),
        ];
        for (bit, name) in ECX_FLAGS {
            if ecx1 & (1 << bit) != 0 {
                let _ = write!(w, " {}", name);
            }
        }
        // Hypervisor (ECX 31): o QEMU expoe — e informacao real.
        if ecx1 & (1 << 31) != 0 {
            let _ = write!(w, " hypervisor");
        }
        w.push_str("\n");
    }
}

#[cfg(target_arch = "x86_64")]
fn cpuid(leaf: u32) -> (u32, u32, u32, u32) {
    let r = unsafe { core::arch::x86_64::__cpuid(leaf) };
    (r.eax, r.ebx, r.ecx, r.edx)
}

#[cfg(not(target_arch = "x86_64"))]
fn cpuid(_leaf: u32) -> (u32, u32, u32, u32) {
    (0, 0, 0, 0)
}

// --- Arquivos de /proc/<pid>/ ---

/// Conteudo de um arquivo de /proc/<pid>/. Devolve o tamanho
/// (0 = pid inexistente, kind desconhecido, ou arquivo vazio como
/// o environ). `kind` segue os PP_* (exe/cwd/fd sao links/diretorio
/// e nao tem conteudo — devolvem 0 aqui).
pub fn pid_file_content(pid: usize, kind: u8, out: &mut [u8; 2048]) -> usize {
    let pcb = unsafe { process::find_pid(pid) };
    if pcb.is_null() {
        return 0;
    }
    let mut w = Bw::new(out);
    match kind {
        PP_STAT => {
            // 52 campos do Linux, em grupos (um write! por grupo p/
            // nao errar a contagem): pid (comm) state ppid pgrp
            // session | tty_nr tpgid flags minflt cminflt majflt
            // cmajflt (7 zeros) | utime stime cutime cstime priority
            // nice num_threads itrealvalue starttime vsize rss |
            // resto (25..52): 13 zeros, exit_signal=17, 14 zeros.
            let mut comm = [0u8; 16];
            let clen = comm_of(pcb, &mut comm);
            let comm = core::str::from_utf8(&comm[..clen]).unwrap_or("?");
            let (vsize, rss) = vsize_rss(pcb);
            let state = state_char(pcb) as char;
            unsafe {
                let _ = write!(
                    w,
                    "{} ({}) {} {} {} {} 0 0 0 0 0 0 0 ",
                    (*pcb).pid,
                    comm,
                    state,
                    (*pcb).ppid,
                    (*pcb).pgid,
                    (*pcb).pgid, // session: sem sessoes, usa o pgid
                );
                let _ = write!(
                    w,
                    "{} {} {} {} 20 {} {} 0 {} {} {} ",
                    (*pcb).utime_ticks / 10,
                    (*pcb).stime_ticks / 10,
                    (*pcb).cutime_ticks / 10,
                    (*pcb).cstime_ticks / 10,
                    (*pcb).nice,
                    count_threads((*pcb).tgid),
                    (*pcb).start_ms / 10,
                    vsize,
                    rss,
                );
                // Campos 25..37 = 13 zeros; 38 exit_signal = 17
                // (SIGCHLD, o sinal que o filho manda ao morrer);
                // 39..52 = 14 zeros.
                w.push_str("0 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n");
            }
        }
        PP_STATUS => {
            let mut comm = [0u8; 16];
            let clen = comm_of(pcb, &mut comm);
            let comm = core::str::from_utf8(&comm[..clen]).unwrap_or("?");
            let (vsize, rss) = vsize_rss(pcb);
            let state = state_char(pcb);
            let state_word: &str = match state {
                b'R' => "R (running)",
                b'Z' => "Z (zombie)",
                b'T' => "T (stopped)",
                _ => "R (running)",
            };
            unsafe {
                // SigIgn/SigCgt a partir dos handlers instalados;
                // SigQ = sinais pendentes / 256.
                let mut ign: u64 = 0;
                let mut cgt: u64 = 0;
                for i in 1..32usize {
                    let h = (*pcb).sig_handlers[i].handler;
                    if h == 1 {
                        ign |= 1u64 << (i - 1);
                    } else if h > 1 {
                        cgt |= 1u64 << (i - 1);
                    }
                }
                let queued = (*pcb).sig_pending.count_ones();
                let brk_span = (*pcb).brk_end.saturating_sub((*pcb).brk_base);
                let _ = write!(
                    w,
                    "Name:\t{}\nUmask:\t0022\nState:\t{}\nTgid:\t{}\nPid:\t{}\nPPid:\t{}\nUid:\t{}\t{}\t{}\t{}\nGid:\t{}\t{}\t{}\t{}\nVmSize:\t{} kB\nVmRSS:\t{} kB\nVmData:\t{} kB\nVmStk:\t{} kB\nVmExe:\t{} kB\nThreads:\t{}\nSigQ:\t{}/256\nSigPnd:\t{:016x}\nSigBlk:\t{:016x}\nSigIgn:\t{:016x}\nSigCgt:\t{:016x}\nNoNewPrivs:\t{}\nSeccomp:\t{}\nCapInh:\t{:016x}\nCapPrm:\t{:016x}\nCapEff:\t{:016x}\nCapBnd:\t{:016x}\nCapAmb:\t0000000000000000\n",
                    comm,
                    state_word,
                    (*pcb).tgid,
                    (*pcb).pid,
                    (*pcb).ppid,
                    // Uid/Gid reais do PCB (Fase 8 item 30): antes
                    // eram 0 fixos ("tudo roda como root"). O 4o
                    // campo e o fsuid/fsgid, que segue o euid/egid.
                    (*pcb).uid,
                    (*pcb).euid,
                    (*pcb).suid,
                    (*pcb).euid,
                    (*pcb).gid,
                    (*pcb).egid,
                    (*pcb).sgid,
                    (*pcb).egid,
                    vsize / 1024,
                    rss * 4,
                    brk_span / 1024,
                    (*pcb).user_stack_size / 1024,
                    image_span(pcb) / 1024,
                    count_threads((*pcb).tgid),
                    queued,
                    (*pcb).sig_pending,
                    (*pcb).sig_mask,
                    ign,
                    cgt,
                    // Seguranca (Fase 8 item 34): NoNewPrivs, modo
                    // seccomp (0/1/2) e os 4 conjuntos de caps.
                    if (*pcb).no_new_privs { 1 } else { 0 },
                    (*pcb).seccomp_mode,
                    (*pcb).cap_inheritable,
                    (*pcb).cap_permitted,
                    (*pcb).cap_effective,
                    (*pcb).cap_bounding,
                );
            }
        }
        PP_CMDLINE => {
            unsafe {
                // Emprestimo explicito: indexar (*pcb).cmdline direto
                // dispara o lint dangerous_implicit_autorefs (o
                // autoref implicito atras de *mut PCB e negado).
                let cmdline = &(*pcb).cmdline;
                let len = (*pcb).cmdline_len;
                w.push_bytes(&cmdline[..len]);
            }
        }
        PP_STATM => {
            let (vsize, rss) = vsize_rss(pcb);
            let text = image_span(pcb) / 4096;
            let data = unsafe {
                (*pcb).brk_end.saturating_sub((*pcb).brk_base) / 4096
            };
            let _ = write!(
                w,
                "{} {} 0 {} 0 {} 0\n",
                vsize / 4096,
                rss,
                text,
                data
            );
        }
        PP_MAPS => {
            maps_of(pcb, &mut w);
        }
        PP_COMM => {
            let mut comm = [0u8; 16];
            let clen = comm_of(pcb, &mut comm);
            w.push_bytes(&comm[..clen]);
            w.push_str("\n");
        }
        PP_ENVIRON => {
            // Vazio: o envp nao e guardado no PCB (ver o cabecalho).
        }
        _ => {}
    }
    w.n
}

/// Linhas do /proc/<pid>/maps: segmentos do programa, do
/// interpretador, [heap] e [stack]. Formato do Linux:
/// `start-end perms offset dev ino pathname`.
fn maps_of(pcb: *const PCB, w: &mut Bw) {
    unsafe {
        let name = &(*pcb).name;
        let mut nn = 0usize;
        while nn < 64 && name[nn] != 0 {
            nn += 1;
        }
        let exe = core::str::from_utf8(&name[..nn]).unwrap_or("");
        let exe_path: &str = if exe.starts_with('/') { exe } else { "" };
        for i in 0..(*pcb).nsegs {
            let (s, e, f, o) = (*pcb).segs[i];
            let _ = write!(
                w,
                "{:08x}-{:08x} {} {:08x} 00:00 0 {}\n",
                s,
                e,
                perms_str(f),
                o,
                exe_path
            );
        }
        if (*pcb).nisegs > 0 {
            let ip = &(*pcb).interp_path;
            let mut il = 0usize;
            while il < 64 && ip[il] != 0 {
                il += 1;
            }
            let ipath = core::str::from_utf8(&ip[..il]).unwrap_or("");
            for i in 0..(*pcb).nisegs {
                let (s, e, f, o) = (*pcb).isegs[i];
                let _ = write!(
                    w,
                    "{:08x}-{:08x} {} {:08x} 00:00 0 {}\n",
                    s,
                    e,
                    perms_str(f),
                    o,
                    ipath
                );
            }
        }
        if (*pcb).brk_end > (*pcb).brk_base {
            let _ = write!(
                w,
                "{:08x}-{:08x} rw-p 00000000 00:00 0 [heap]\n",
                (*pcb).brk_base,
                (*pcb).brk_end
            );
        }
        if (*pcb).user_stack_size > 0 {
            let _ = write!(
                w,
                "{:08x}-{:08x} rw-p 00000000 00:00 0 [stack]\n",
                (*pcb).user_stack_base,
                (*pcb).user_stack_base + (*pcb).user_stack_size
            );
        }
    }
}

/// "rwxp" a partir dos p_flags do ELF (PF_X=1, PF_W=2, PF_R=4).
/// Devolve um &str estatico (o conjunto de perms e fechado).
fn perms_str(flags: u8) -> &'static str {
    match (flags & 4 != 0, flags & 2 != 0, flags & 1 != 0) {
        (true, true, true) => "rwxp",
        (true, true, false) => "rw-p",
        (true, false, true) => "r-xp",
        (true, false, false) => "r--p",
        (false, true, true) => "-wxp",
        (false, true, false) => "-w-p",
        (false, false, true) => "--xp",
        (false, false, false) => "---p",
    }
}

// --- Listagem (getdents64) ---

/// Entrada `idx` da raiz do /proc: arquivos fixos, `self` (link),
/// depois um diretorio por processo (ordem da lista). Escreve o
/// nome em `name` e devolve (d_type, d_ino). None = fim.
pub fn root_entry_at(idx: usize, name: &mut [u8; 16]) -> Option<(u8, u64)> {
    if idx < PROC_ROOT_NAMES.len() {
        let n = PROC_ROOT_NAMES[idx];
        name[..n.len()].copy_from_slice(n.as_bytes());
        return Some((DT_REG, root_file_ino(idx as u8)));
    }
    let idx = idx - PROC_ROOT_NAMES.len();
    if idx == 0 {
        name[..4].copy_from_slice(b"self");
        return Some((DT_LNK, 7999));
    }
    let idx = idx - 1;
    unsafe {
        let mut p = process::process_list_head();
        let mut i = 0usize;
        while !p.is_null() {
            if i == idx {
                let pid = (*p).pid;
                let mut tmp = [0u8; 6];
                let n = itoa(pid, &mut tmp);
                name[..n].copy_from_slice(&tmp[..n]);
                return Some((DT_DIR, pid_dir_ino(pid)));
            }
            i += 1;
            p = (*p).next;
        }
    }
    None
}

/// Entrada `idx` de /proc/<pid>/: os arquivos do PROC_PID_NAMES.
/// None = fim (ou pid inexistente).
pub fn pid_entry_at(pid: usize, idx: usize, name: &mut [u8; 16]) -> Option<(u8, u64)> {
    if !pid_exists(pid) {
        return None;
    }
    if idx >= PROC_PID_NAMES.len() {
        return None;
    }
    let n = PROC_PID_NAMES[idx];
    name[..n.len()].copy_from_slice(n.as_bytes());
    let kind = (idx + 1) as u8; // PP_STAT=1 .. PP_ENVIRON=10
    let ty = match kind {
        PP_EXE | PP_CWD => DT_LNK,
        PP_FD => DT_DIR,
        _ => DT_REG,
    };
    Some((ty, pid_file_ino(pid, kind)))
}

/// Entrada `idx` de /proc/<pid>/fd/: um link por fd aberto (nome =
/// numero do fd). None = fim (ou pid inexistente).
pub fn pid_fd_entry_at(pid: usize, idx: usize, name: &mut [u8; 16]) -> Option<(u8, u64)> {
    let pcb = unsafe { process::find_pid(pid) };
    if pcb.is_null() {
        return None;
    }
    // Zombie (exit ja liberou a tabela): diretorio vazio.
    if unsafe { (*pcb).fds.is_null() } {
        return None;
    }
    unsafe {
        let mut seen = 0usize;
        for fd in 0..process::FD_TABLE_SIZE {
            if (*(*pcb).fds).entries[fd].kind as usize == process::FD_NONE {
                continue;
            }
            if seen == idx {
                let mut tmp = [0u8; 6];
                let n = itoa(fd, &mut tmp);
                name[..n].copy_from_slice(&tmp[..n]);
                return Some((DT_LNK, pid_fd_ino(pid, fd)));
            }
            seen += 1;
        }
    }
    None
}

/// Decimal sem alocacao (pid/fd <= 6 digitos). Escreve os digitos
/// em `out` (a partir do inicio) e devolve o tamanho.
fn itoa(v: usize, out: &mut [u8; 6]) -> usize {
    if v == 0 {
        out[0] = b'0';
        return 1;
    }
    let mut rev = [0u8; 6];
    let mut n = 0usize;
    let mut x = v;
    while x > 0 && n < 6 {
        rev[n] = b'0' + (x % 10) as u8;
        x /= 10;
        n += 1;
    }
    for i in 0..n {
        out[i] = rev[n - 1 - i];
    }
    n
}

// --- readlink de /proc/<pid>/exe, cwd e fd/N ---

/// Alvo do link /proc/<pid>/exe ou /proc/<pid>/cwd. Devolve o
/// tamanho em `out` (0 = pid inexistente ou sem alvo — exe de
/// thread do kernel, cujo nome nao e caminho).
pub fn readlink_pid(pid: usize, kind: u8, out: &mut [u8; 128]) -> usize {
    let pcb = unsafe { process::find_pid(pid) };
    if pcb.is_null() {
        return 0;
    }
    unsafe {
        match kind {
            PP_EXE => {
                let name = &(*pcb).name;
                let mut n = 0usize;
                while n < 64 && name[n] != 0 {
                    n += 1;
                }
                if n == 0 || name[0] != b'/' {
                    return 0;
                }
                let m = core::cmp::min(n, out.len());
                out[..m].copy_from_slice(&name[..m]);
                m
            }
            PP_CWD => {
                let n = core::cmp::min((*pcb).cwd_len, out.len());
                // Emprestimo explicito (ver PP_CMDLINE acima).
                let cwd = unsafe { &(*pcb).cwd };
                out[..n].copy_from_slice(&cwd[..n]);
                n
            }
            _ => 0,
        }
    }
}

/// Alvo do link /proc/<pid>/fd/N (o que o fd aponta). Devolve o
/// tamanho em `out` (0 = pid/fd inexistente ou sem alvo conhecido).
/// Formato do Linux: caminho p/ arquivos/diretorios, `socket:[n]`
/// p/ sockets e pipes (aqui o pipe E um par de sockets), `/dev/pts/N`
/// p/ o slave do pty, `anon_inode:[...]` p/ eventfd/timerfd/etc.
pub fn fd_target(pid: usize, fd: usize, out: &mut [u8; 128]) -> usize {
    let pcb = unsafe { process::find_pid(pid) };
    if pcb.is_null() || fd >= process::FD_TABLE_SIZE {
        return 0;
    }
    // Zombie (exit ja liberou a tabela): sem alvo.
    if unsafe { (*pcb).fds.is_null() } {
        return 0;
    }
    let e = unsafe { (*(*pcb).fds).entries[fd] };
    if e.kind as usize == process::FD_NONE {
        return 0;
    }
    let mut w = Bw::new(out);
    match e.kind as usize {
        k if k == process::FD_STD => w.push_str("/dev/console"),
        k if k == process::FD_FILE => {
            let idx = e.sock as usize;
            if idx >= crate::initramfs::FILES.len() {
                return 0;
            }
            w.push_str(crate::initramfs::FILES[idx].path);
        }
        k if k == process::FD_DIR => {
            // Diretorio do VFS: o sock e o indice estatico (< 256),
            // 1000+pid (/proc/<pid>), 2000+pid (/proc/<pid>/fd) ou
            // 3000+ (diretorio dinamico do /sys).
            let mut b = [0u8; 256];
            let n = crate::compat::linux::syscalls::dir_key_path_pub(e.sock, &mut b);
            if n == 0 {
                return 0;
            }
            w.push_bytes(&b[..n]);
        }
        k if k == process::FD_TMP => {
            let mut b = [0u8; 256];
            let n = crate::tmpfs::tmp_full_path(e.sock as usize, &mut b);
            if n == 0 {
                return 0;
            }
            w.push_bytes(&b[..n]);
        }
        k if k == process::FD_TMPDIR => {
            if e.sock as usize == usize::MAX {
                w.push_str("/tmp");
            } else {
                let mut b = [0u8; 256];
                let n = crate::tmpfs::tmp_full_path(e.sock as usize, &mut b);
                if n == 0 {
                    return 0;
                }
                w.push_bytes(&b[..n]);
            }
        }
        k if k == process::FD_FB0 => w.push_str("/dev/fb0"),
        k if k == process::FD_NULL => w.push_str("/dev/null"),
        k if k == process::FD_TTY => w.push_str("/dev/tty0"),
        k if k == process::FD_BLK => {
            // /dev/vda ou /dev/vdaN (particao, instalador §2.8).
            w.push_str("/dev/vda");
            if e.sock > 0 {
                w.push_bytes(&[b'0' + e.sock as u8]);
            }
        }
        k if k == process::FD_USBBLK => {
            w.push_str("/dev/usbblk");
            if e.sock > 0 {
                w.push_bytes(&[b'0' + e.sock as u8]);
            }
        }
        k if k == process::FD_KERNEL => w.push_str("/dev/kernel"),
        k if k == process::FD_SND => w.push_str("/dev/dsp"),
        k if k == process::FD_USB => w.push_str("/dev/usbhid"),
        k if k == process::FD_DRI => {
            if crate::drm::file_is_render(e.sock as usize) {
                w.push_str("/dev/dri/renderD128");
            } else {
                w.push_str("/dev/dri/card0");
            }
        }
        k if k == process::FD_INPUT_EVENT0 => w.push_str("/dev/input/event0"),
        k if k == process::FD_INPUT_EVENT1 => w.push_str("/dev/input/mice"),
        k if k == process::FD_INPUT_EVENT2 => w.push_str("/dev/input/event1"),
        k if k == process::FD_PTY_MASTER => w.push_str("/dev/ptmx"),
        k if k == process::FD_PTY_SLAVE => {
            // O numero do pty esta no spare do fd (bits 2..), gravado
            // no open de /dev/pts/N: a tabela de ptys nao serve aqui
            // porque o slot some quando o filho do fork fecha a sua
            // copia do master, embora o slave continue valido
            // (pty_destroy_by_master) — pty_num_for_slave daria None
            // e o readlink falhava com ENOENT (bug item 29).
            let num = (e.spare >> process::FD_ID_SHIFT) as usize;
            let _ = write!(w, "/dev/pts/{}", num);
        }
        k if k == process::FD_SOCKET || k == process::FD_INET => {
            let _ = write!(w, "socket:[{}]", e.sock);
        }
        k if k == process::FD_MEMPOOL => {
            let _ = write!(w, "memfd:[{}]", e.sock);
        }
        k if k == process::FD_EPOLL => w.push_str("anon_inode:[eventpoll]"),
        k if k == process::FD_EVENTFD => w.push_str("anon_inode:[eventfd]"),
        k if k == process::FD_TIMERFD => w.push_str("anon_inode:[timerfd]"),
        k if k == process::FD_SIGNALFD => w.push_str("anon_inode:[signalfd]"),
        k if k == process::FD_INOTIFY => w.push_str("anon_inode:[inotify]"),
        k if k == process::FD_EXT2 => {
            if e.sock as u32 == 2 {
                w.push_str("/home");
            } else {
                let _ = write!(w, "ext2:[{}]", e.sock);
            }
        }
        _ => return 0,
    }
    w.n
}
