// OvsbOS ORRA - Process Manager (Fase 3).
// Porte de process.zig do Redondo para Rust puro.
//
// Estado de um processo, PCB, escalonador round-robin com context
// switch real (context_switch.asm) — cooperativo nos yields e
// PREEMPTIVO por timer (Fase 1 item 3 do roadmap): o IRQ0 do PIT
// cobra um quantum de 10 ms por processo user e, ao expirar, o
// escalonador preempta o processo (ver `timer_tick`/`maybe_resched`).
// A preempção só acontece quando o processo está em Ring 3 ou na
// entrada de uma syscall — nunca no meio de uma seção crítica do
// kernel (spin::Mutex), então não há deadlock por lock segurado.
//
// Concorrencia: single-core. A lista global de processos e
// `static mut` acessada sem lock; com a preempção, o acesso a ela
// só acontece em contexto de thread (nunca em handler de IRQ — o
// IRQ0 só toca o PCB atual e a flag NEED_RESCHED, ambos atômicos
// por construção single-core).

use core::alloc::Layout;

/// Estado de um processo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    Running,
    Ready,
    Zombie,
}

// File descriptors por processo.
pub const FD_STDIN: usize = 0;
pub const FD_STDOUT: usize = 1;
pub const FD_STDERR: usize = 2;
/// Primeiro fd "nao-stdio" (3): era o inicio do `fd_alloc` — agora
/// o `fd_alloc` comeca em 0 (regra POSIX do menor fd livre; ver o
/// comentario no `fd_alloc`). Mantido como documentacao do limite
/// stdio e p/ o `fd_dup_min` historico.
pub const FD_FIRST: usize = 3;
pub const FD_TABLE_SIZE: usize = 64;
pub const FD_NONE: usize = 0;
pub const FD_FB0: usize = 1;
pub const FD_INPUT_EVENT0: usize = 2;
pub const FD_INPUT_EVENT1: usize = 3;
pub const FD_SOCKET: usize = 4;
pub const FD_MEMPOOL: usize = 5;
pub const FD_FILE: usize = 6;
pub const FD_EPOLL: usize = 7;
pub const FD_NULL: usize = 8;
/// Diretorio aberto (getdents64): `sock` = indice do diretorio no VFS
/// (0=/, 1=/bin, 2=/dev, 3=/proc, 4=/etc); `off` = offset de leitura.
pub const FD_DIR: usize = 9;
/// Arquivo gravavel do tmpfs (/tmp/): `sock` = indice no tmpfs;
/// `off` = offset de leitura/escrita.
pub const FD_TMP: usize = 10;
/// /dev/tty0 (terminal virtual): o Xfbdev abre p/ VT switching.
/// Leitura retorna EOF; escrita descarta; ioctls VT_* sao no-op.
pub const FD_TTY: usize = 11;
/// /dev/ptmx (master do pty): `sock` = endpoint master do socket.
/// Leitura/escrita bloqueante via o peer (o slave). ioctls:
/// TIOCGPTN (numero) e TIOCSPTLCK (unlock, no-op).
pub const FD_PTY_MASTER: usize = 12;
/// /dev/pts/N (slave do pty): `sock` = endpoint slave.
/// ioctls: TIOCSCTTY (no-op), TCGETS/TCSETS (termios padrao).
pub const FD_PTY_SLAVE: usize = 13;
/// stdio (fd 0/1/2): `sock` = o numero do fd original (0, 1 ou 2).
/// Sem isso, um dup2(1, 10) copiava kind FD_NONE e o write no fd 10
/// dava EBADF (do_write so aceitava fd 1/2 por numero). Com FD_STD,
/// o dup herda o kind e o read/write despacham pelo `sock`.
pub const FD_STD: usize = 14;
/// /dev/dri/card0 (DRM virgl, Fase 7): `sock` = slot do arquivo DRM.
/// ioctls: DRM_IOCTL_VIRTGPU_* + VERSION/GET_CAP/GEM_CLOSE.
pub const FD_DRI: usize = 15;

/// /dev/input/event1 (mouse evdev, struct input_event): `sock` nao
/// usado (0). ioctls: EVIOCGRAB/EVIOCGBIT (ver kernel::input).
pub const FD_INPUT_EVENT2: usize = 17;

/// Arquivo do /sys minimo (Fase 7, libdrm): `sock` = indice em
/// syscalls::SYS_FILES (uevent/vendor/device/... do virtio-gpu).
/// Somente leitura; o conteudo vem de uma tabela estatica.
pub const FD_SYS: usize = 16;

/// eventfd (Fase 2 item 9): `sock` = indice na tabela de fdobj.
/// Leitura devolve o contador (u64); escrita soma.
pub const FD_EVENTFD: usize = 18;
/// timerfd (Fase 2 item 9): `sock` = indice na tabela de fdobj.
/// Leitura devolve o numero de expiracoes (u64).
pub const FD_TIMERFD: usize = 19;
/// signalfd (Fase 2 item 9): `sock` = indice na tabela de fdobj.
/// Leitura devolve structs signalfd_siginfo dos sinais pendentes.
pub const FD_SIGNALFD: usize = 20;
/// inotify (Fase 2 item 9): `sock` = indice na tabela de fdobj.
/// Num FS so-leitura nenhum evento dispara (read = EAGAIN/0).
pub const FD_INOTIFY: usize = 21;
/// Disco virtio-blk (Fase 3 item 11): `/dev/vda`. `sock` = indice da
/// particao (0 = disco inteiro, 1..=4 = /dev/vdaN, instalador
/// §2.8); `off` = offset em bytes dentro do disco/particao (u64 —
/// o teto de 4 GiB por fd caiu no instalador §2.5).
pub const FD_BLK: usize = 22;
/// Arquivo/diretorio ext2 (Fase 3 item 12): `/home`. `sock` = numero
/// do inode (u16 — o FS de teste tem 16384 inodes); `off` = offset em
/// bytes (u64 — o teto de 4 GiB por fd caiu no instalador §2.5).
pub const FD_EXT2: usize = 23;
/// fd de diretorio do tmpfs (item 13): `sock` = indice do no
/// (usize::MAX = a raiz /tmp, que nao e um no da tabela).
pub const FD_TMPDIR: usize = 24;
/// Socket AF_INET (Fase 4 item 15): `sock` = indice do socket na
/// tabela de `net.rs` (stream/dgram/raw-ICMP).
pub const FD_INET: usize = 25;
/// /dev/dsp (Fase 4 item 16): som AC97. Sem refcount (o driver e
/// global, como o FD_BLK); `off` nao usado.
pub const FD_SND: usize = 26;
/// /dev/usbhid (Fase 5 item 17): teclado USB HID via xHCI. Sem
/// refcount (o driver e global, como o FD_SND); `off` nao usado.
pub const FD_USB: usize = 27;
/// /dev/usbblk (Fase 5 item 17): pendrive USB (BOT+SCSI via xHCI).
/// Sem refcount (o driver e global, como o FD_BLK); `sock` = indice
/// da particao (0 = disco inteiro, 1..=4 = /dev/usbblkN, instalador
/// §2.8); `off` = offset em bytes dentro do disco/particao (u64 —
/// o teto de 4 GiB por fd caiu no instalador §2.5).
pub const FD_USBBLK: usize = 28;
/// Arquivo gerado do /proc (Fase 6 item 29): `sock` = pid (0 =
/// arquivo da raiz do /proc: meminfo, cpuinfo, ...); `spare` bits
/// 2..5 = kind do arquivo (ver procfs::PROC_FILE_* /
/// PROC_PID_*). Conteudo gerado a cada read (sem snapshot); o `off`
/// do fd e o offset de leitura. Sem refcount.
pub const FD_PROC: usize = 29;
/// Arquivo gerado do /sys dinamico (Fase 6 item 29, sysfs.rs):
/// `sock` = id do arquivo (area/filekind/a — ver sysfs::SYS_ID_*).
/// Mesmo modelo do FD_PROC: gerado a cada read.
pub const FD_SYSDYN: usize = 30;
/// /dev/urandom e /dev/random (item 32, o git precisa de bytes
/// aleatorios p/ os nomes dos arquivos temporarios).
pub const FD_URANDOM: usize = 31;
/// /dev/kernel (instalador §2.2): a propria imagem do kernel como
/// um ELF sintetizado (so leitura, so root, 0600). Sem refcount (o
/// conteudo e global, como o FD_BLK); `off` = offset em bytes (u64).
pub const FD_KERNEL: usize = 32;

/// Uma entrada da tabela de FDs (16 bytes).
/// `kind` = tipo (FD_FB0, FD_SOCKET, ...); `sock` = indice do objeto
/// (endpoint de socket, pool de memfd, arquivo do initramfs);
/// `off` = offset de leitura (arquivos) / tamanho (memfd) — u64
/// desde o instalador (§2.5): o teto de 4 GiB por fd caiu e o
/// pread/pwrite/lseek alem de 4 GiB funciona no caminho de I/O cru.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FdEntry {
    pub kind: u8,
    pub sock: u16,
    pub spare: u8,
    pub off: u64,
}

impl FdEntry {
    const fn none() -> Self {
        FdEntry {
            kind: 0,
            sock: 0,
            spare: 0,
            off: 0,
        }
    }
}

/// Tabela de FDs compartilhada (CLONE_FILES, 2026-12-10 — Miro, leva 2
/// do launch WebKitGTK/Surf).
///
/// Antes a tabela era um array inline no PCB e o `fork_current` a
/// COPIAVA p/ cada thread (o comentario do `fork_thread` documentava
/// isso como "CLONE_FILES aproximado"). Com a copia, um fd aberto por
/// uma thread DEPOIS do clone era invisivel p/ as outras: o GLib cria
/// o eventfd de wakeup do GMainContext dentro da thread do RunLoop
/// (`g_wakeup_new` -> eventfd) e a main acorda o poll dela escrevendo
/// nesse fd pelo NUMERO (`g_wakeup_signal`, via
/// `g_source_set_ready_time`) — no Linux as threads compartilham a
/// tabela e o write acorda o poll; aqui a main escrevia num fd que
/// nao era o eventfd (EBADF, ignorado silenciosamente pelo glib) e o
/// poll da thread do RunLoop nunca retornava: o Surf travava na
/// `BinarySemaphore::wait()` do `RunLoop::create` (prova: o teste
/// `clonefilestest` — T1 TRAVADO com `write(fd=6) rc=-1 errno=9` — e
/// o `/proc/<surf>/fd` mostrando a main SEM o fd 6 enquanto a thread
/// do RunLoop o tem; o controle `wake2` da leva 1, com o eventfd
/// criado ANTES do clone, ACORDOU).
///
/// A tabela vive num `FdTable` alocado no heap do kernel, com refcount:
/// - fork (sem CLONE_FILES): `fdtable_fork_copy` — tabela nova, copia
///   das entradas + add_ref nos objetos compartilhados (mesma
///   semantica de antes);
/// - clone com CLONE_FILES (0x400, ex.: pthread_create do musl):
///   `fdtable_share` — o filho aponta p/ a MESMA tabela (+1 ref);
/// - exit: `fdtable_release` — -1 ref; so quando chega a 0 os fds
///   sao fechados e a tabela liberada (uma thread saindo NAO fecha os
///   fds do grupo);
/// - execve: se a tabela e compartilhada (refs > 1), desanexa
///   (copia + solta a ref) — a nova imagem nao alia a tabela de
///   threads irmas (que o execve nao mata aqui).
///
/// Concorrencia: syscalls rodam atomicamente em relacao a outras
/// threads de usuario (a preempcao so acontece no retorno de IRQ p/
/// Ring 3 e na entrada da syscall — `maybe_resched` — nunca no meio
/// de uma syscall), entao alloc/close/dup da tabela nao precisam de
/// lock. Ressalva conhecida (documentada, nao resolvida aqui): uma
/// thread bloqueada num read/poll de um fd que outra thread fecha
/// pode, ao acordar, achar o objeto liberado ou o id reutilizado —
/// os lookups por id validam kind != 0 e devolvem erro limpo (sem
/// crash), mas sem o refcount de `struct file` do Linux o objeto
/// certo nao e garantido nesse caso patologico.
pub struct FdTable {
    pub refs: usize,
    pub entries: [FdEntry; FD_TABLE_SIZE],
}

/// Aloca uma tabela de FDs vazia (refs = 1). Null se o heap esgotar.
pub unsafe fn fdtable_alloc() -> *mut FdTable {
    let raw = alloc::alloc::alloc_zeroed(Layout::new::<FdTable>());
    let t = raw as *mut FdTable;
    if t.is_null() {
        return core::ptr::null_mut();
    }
    (*t).refs = 1;
    t
}

/// +1 ref numa tabela compartilhada (CLONE_FILES).
pub unsafe fn fdtable_share(t: *mut FdTable) {
    if !t.is_null() {
        (*t).refs = (*t).refs.wrapping_add(1);
    }
}

/// Solta a referencia de um objeto apontado por uma entrada da tabela
/// (o inverso do add_ref feito na copia/fork). Espelho exato do que o
/// `fd_close_pcb` fazia por entrada — usado por ele e pelo
/// `fdtable_release` (que nao tem PCB, so a tabela).
pub unsafe fn fd_entry_release(e: FdEntry) {
    let k = e.kind as usize;
    if k == FD_SOCKET {
        crate::socket::destroy(e.sock as usize);
    }
    if k == FD_PTY_MASTER {
        crate::pty::pty_destroy_by_master(e.sock as usize);
    }
    if k == FD_PTY_SLAVE {
        crate::socket::destroy(e.sock as usize);
    }
    if k == FD_DRI {
        crate::drm::file_close(e.sock as usize);
    }
    if k == FD_EVENTFD || k == FD_TIMERFD || k == FD_SIGNALFD || k == FD_INOTIFY {
        crate::fdobj::release(e.sock as usize);
    }
    if k == FD_TMP {
        crate::tmpfs::tmp_close_ref(e.sock as usize);
    }
    if k == FD_INET {
        crate::net::sock_destroy(e.sock as usize);
    }
    crate::input::on_fd_close(k);
}

/// -1 ref; quando chega a 0, fecha todos os fds (solta os objetos) e
/// libera a tabela. Chamar no exit do processo/thread.
pub unsafe fn fdtable_release(t: *mut FdTable) {
    if t.is_null() {
        return;
    }
    (*t).refs = (*t).refs.wrapping_sub(1);
    if (*t).refs != 0 {
        return;
    }
    for i in 0..FD_TABLE_SIZE {
        let e = (*t).entries[i];
        if e.kind as usize != FD_NONE {
            fd_entry_release(e);
        }
    }
    alloc::alloc::dealloc(t as *mut u8, Layout::new::<FdTable>());
}

/// Copia de tabela p/ o fork (sem CLONE_FILES): tabela nova com as
/// mesmas entradas + add_ref nos objetos compartilhados (a semantica
/// que o `fork_current` ja tinha, so que agora numa tabela propria).
/// Null se o heap esgotar.
pub unsafe fn fdtable_fork_copy(src: *mut FdTable) -> *mut FdTable {
    let t = fdtable_alloc();
    if t.is_null() {
        return core::ptr::null_mut();
    }
    if src.is_null() {
        return t;
    }
    (*t).entries = (*src).entries;
    for i in 0..FD_TABLE_SIZE {
        let e = (*t).entries[i];
        let k = e.kind as usize;
        if k == FD_SOCKET || k == FD_PTY_MASTER || k == FD_PTY_SLAVE {
            crate::socket::add_ref(e.sock as usize);
        }
        // pty (item 32): o filho herda o master — sem a ref, o close
        // do filho destruiria o pty do pai (ver master_refs).
        if k == FD_PTY_MASTER {
            crate::pty::pty_master_add_ref(e.sock as usize);
        }
        if k == FD_EVENTFD || k == FD_TIMERFD || k == FD_SIGNALFD || k == FD_INOTIFY {
            crate::fdobj::add_ref(e.sock as usize);
        }
        if k == FD_TMP {
            crate::tmpfs::tmp_open_ref(e.sock as usize);
        }
        if k == FD_INET {
            crate::net::sock_add_ref(e.sock as usize);
        }
    }
    t
}

/// Aceso rapido a tabela do PCB atual (null se o processo nao tem
/// tabela — ex.: PCB morto). As funcoes fd_* usam isto.
#[inline]
pub unsafe fn cur_fdtable() -> *mut FdTable {
    let pcb = current_pcb();
    if pcb.is_null() {
        core::ptr::null_mut()
    } else {
        (*pcb).fds
    }
}

/// Registradores guardados para o context switch.
/// O layout e um `repr(C)` com campos de 8 bytes, na ordem de declaracao —
/// deve casar exatamente com `context_switch.asm`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Regs {
    pub rax: usize,
    pub rbx: usize,
    pub rcx: usize,
    pub rdx: usize,
    pub rdi: usize,
    pub rsi: usize,
    pub rbp: usize,
    pub rsp: usize,
    pub r8: usize,
    pub r9: usize,
    pub r10: usize,
    pub r11: usize,
    pub r12: usize,
    pub r13: usize,
    pub r14: usize,
    pub r15: usize,
    pub rip: usize,
    pub rflags: usize,
    pub cs: usize,
    pub ss: usize,
    pub ds: usize,
    pub es: usize,
    pub fs: usize,
    pub gs: usize,
}

/// Tamanho da stack de cada processo (bytes).
pub const STACK_SIZE: usize = 4096;

/// PCB: descritor de processo.
/// Acao de um sinal (Fase 1 item 2 do roadmap): o que rt_sigaction
/// guarda por sinal. handler=0 => SIG_DFL, handler=1 => SIG_IGN,
/// senao endereco do handler em Ring 3.
#[derive(Clone, Copy)]
pub struct SigAction {
    pub handler: usize,
    pub flags: u64,
    pub restorer: usize,
    pub mask: u64,
}

pub struct PCB {
    pub pid: usize,
    pub ppid: usize,
    /// Thread-group id (getpid): = pid p/ processo normal; p/ thread
    /// (clone CLONE_THREAD) = pid do lider do grupo. O ORRA tem um so
    /// espaco de endereco, entao threads sao PCBs que compartilham a
    /// memoria — o tgid e o que distingue getpid (tgid) de gettid (pid).
    pub tgid: usize,
    /// Endereco do child_tidptr (CLONE_CHILD_CLEARTID): no exit da
    /// thread o kernel escreve 0 aqui (o pthread_join espera via
    /// futex nesse endereco). 0 = nao e thread / sem cleartid.
    pub clear_tid: usize,
    pub state: ProcState,
    pub is_user: bool,
    pub regs: Regs,
    pub heap: *mut u8,
    pub heap_size: usize,
    /// Tabela de FDs compartilhada (CLONE_FILES): ponteiro p/ um
    /// `FdTable` com refcount (ver `fdtable_alloc`/`fdtable_share`/
    /// `fdtable_release`). fork copia; clone com CLONE_FILES
    /// compartilha. Null so depois do exit (a tabela foi liberada).
    pub fds: *mut FdTable,
    pub next: *mut PCB,
    pub parent: *mut PCB,
    pub children: *mut PCB,
    pub name: [u8; 64],
    pub exit_code: usize,
    pub stack: [u8; STACK_SIZE],
    /// Entry point do userland (0 p/ threads do kernel).
    pub entry: usize,
    /// true quando o processo ja entrou em Ring 3 alguma vez (o
    /// scheduler usa context_switch normal a partir dai; antes disso
    /// usa iretq — ver `switch_to_user_first`).
    pub entered: bool,
    /// Stack do usuario (base + tamanho). P/ processos criados por
    /// `create_user_process` e a propria stack do PCB; p/ ELFs e uma
    /// regiao da arena 0x04000000.
    pub user_stack_base: usize,
    pub user_stack_size: usize,
    /// Espaco de endereco do processo (Fase 1 do roadmap): ponteiro
    /// p/ o AddrSpace (PML4 proprio). Nulo em threads de kernel. No
    /// fork cada processo tem o seu (copia total — ver addrspace.rs);
    /// em threads (clone CLONE_VM) o ponteiro e o MESMO do pai
    /// (refcount compartilhado). Com espacos separados, o rebase de
    /// ponteiros de stack do fork morreu: cada processo ve a SUA stack
    /// no MESMO VA (0x04000000) — o `args` do fvwm apontando p/ a
    /// stack continua valido no filho, porque a stack do filho foi
    /// copiada p/ o mesmo endereco virtual (o bug do IconMan recebendo
    /// fd 9 em vez de 7, de 2026-12-04, nao existe mais: nao ha mais
    /// memoria compartilhada implicita entre pai e filho).
    pub addrspace: *mut crate::addrspace::AddrSpace,
    /// Topo da stack de kernel propria do processo (arena 0x18000000,
    /// 8 KB). Cada processo user tem a sua: sem isso, dois processos
    /// user em syscall colidiriam na mesma TSS rsp0 (Fase 5).
    pub kernel_stack_top: usize,
    /// Heap do processo (brk): base e fim atual.
    pub brk_base: usize,
    pub brk_end: usize,
    /// Base do slot ET_DYN do processo (0 = ET_EXEC ou nativo, sem
    /// slot). Compartilhado no fork (+1 ref), liberado no exit e no
    /// execve (apos carregar a imagem nova). Ver elf.rs (slots).
    pub dyn_base: u64,
    /// Base do segmento FS (TLS) do processo, definida por arch_prctl
    /// SET_FS (compat Linux / musl). O escalonador programa o MSR
    /// FS_BASE a cada troca para um processo user (ver star.rs).
    pub fs_base: usize,
    /// Estado FPU/SSE do processo (FXSAVE, 512 bytes alinhados em 16;
    /// 528 p/ caber o alinhamento em runtime). Sem isto, um processo
    /// que usava XMM (o memcpy do musl usa; o HotSpot assume SSE2)
    /// tinha os registradores sobrescritos por outro na troca de
    /// contexto — GPF em movups no Toca Desktop, 2026-12-12 (ver o
    /// patch em ~/workspace/toca-desktop/integracao/kernel-correcoes.patch).
    /// Bloqueador 4 do Minecraft 1.7.10 (docs/minecraft-1.7.10-investigacao.md).
    pub fpu: [u8; 528],
    /// True depois do primeiro fpu_save: o estado salvo e valido.
    /// Processo novo recebe o estado padrao (fninit + MXCSR 0x1F80).
    pub fpu_ok: bool,
    /// Diretorio de trabalho (para openat relativo / getcwd).
    /// Sem FS real: comeca em "/" e so conhece diretorios do VFS.
    pub cwd: [u8; 64],
    pub cwd_len: usize,
    /// Frame da syscall Linux (`syscall`, nao `int 0x80`) salvo pelo
    /// stub em star.rs — POR PROCESSO. Antes era um `static mut`
    /// global (star::linux_frame): quando um processo bloqueava numa
    /// syscall (ex.: waitpid no Pclose do X) e o escalonador rodava
    /// outro processo, a syscall do outro SOBRESCREVIA o frame global
    /// e o primeiro processo voltava com registradores errados
    /// (o X crashava apos o waitpid do xkbcomp com rip/rsp lixo,
    /// 2026-12-04). O escalonador salva/restaura estes campos a cada
    /// troca, como ja faz com fs_base (TLS).
    pub linux_frame: [usize; 16],
    /// Handlers de sinais (Fase 1 item 2 do roadmap): um por sinal
    /// (1..=31). handler=0 => acao padrao (matar com 139 no SIGSEGV),
    /// handler=1 => SIG_IGN, senao endereco do handler em Ring 3.
    /// restorer = sa_restorer (o __restore_rt do musl, que chama o
    /// rt_sigreturn). mask = sa_mask. flags = sa_flags.
    pub sig_handlers: [SigAction; 32],
    /// Mascara de sinais bloqueados (rt_sigprocmask). Bit (n-1) = sinal n.
    pub sig_mask: u64,
    /// RIP/RFLAGS/RSP do usuario no momento da instrucao `syscall`
    /// (rcx/r11/rsp na entrada) — tambem por processo, pelo mesmo
    /// motivo (antes globais em star.rs / syscall_entry.asm).
    pub linux_user_rip: usize,
    pub linux_user_rflags: usize,
    pub linux_user_rsp: usize,
    /// Snapshot dos 5 qwords no topo da stack de kernel do processo
    /// (o frame de retorno da syscall: [RIP, CS, RFLAGS, RSP, SS] no
    /// `int 0x80`, [ret, a6, rsp, rflags, rip] no `syscall` Linux),
    /// tirado no switch-out. No switch-in o escalonador compara:
    /// enquanto o processo esta fora da CPU, NINGUEM pode escrever
    /// nesse frame — se mudou, alguem corrompeu o retorno da syscall
    /// e o `iretq`/`sysret` vai pular p/ lixo (crash EXC vec=6
    /// rip=0x0 do pid 5 no xstart, 2026-12-04: o frame virou
    /// [0, 0x8, 0x282, ...]).
    /// So 5 qwords (40 bytes), NAO 168: o `context_switch` faz
    /// `pushfq` abaixo do rsp corrente ao trocar, e o rsp de uma
    /// syscall Linux fica a ~40 bytes do topo — fotografar 168 bytes
    /// pegava o proprio RFLAGS do pushfq e dava falso positivo
    /// (pid 6, 2026-12-04: 1 qword 0x51410c0 -> 0x202).
    pub frame_snap: [usize; 5],
    pub frame_snap_valid: bool,
    /// Contador de preempção (Fase 1 item 3 do roadmap): >0 =
    /// preempção desabilitada para este processo (seção crítica do
    /// kernel). O `scheduler()` incrementa na entrada e decrementa
    /// na saída; o IRQ0 só preempta quando o contador é 0. Defesa
    /// em profundidade: o desenho já garante que o kernel nunca é
    /// preemptado no meio de uma seção crítica (a preempção só
    /// acontece quando o processo está em Ring 3, ou no fim de uma
    /// syscall — ver `maybe_resched`), mas o contador protege o
    /// próprio `scheduler()` contra reentrância por IRQ.
    pub preempt_count: u32,
    /// Quantum restante (em ticks de 1 ms do PIT). Recarregado com
    /// o quantum do nível MLFQ a cada switch-in; o IRQ0 decrementa
    /// e, ao zerar, marca NEED_RESCHED.
    pub ticks_left: u32,
    /// Nível do escalonador multinível (MLFQ, PR #86 do TipOS
    /// adaptado): 0 = mais alta. Sobe quando a tarefa esgota o
    /// quantum e desce quando cede cedo (tarefa de I/O). O quantum
    /// depende do nível (ver `sched_slice_ms`). Threads de kernel
    /// ficam sempre no 0 (não têm quantum).
    pub prio: u8,
    /// Quanta cheios seguidos (MLFQ suave): so desce de nivel
    /// apos 2 rajadas completas consecutivas; ceder cedo zera.
    pub sched_strikes: u8,
    /// ms do último switch-in (0 = nunca rodou). Serve p/ medir a
    /// rajada de CPU (contabilidade do MLFQ) e p/ o envelhecimento.
    pub last_run_ms: u64,
    /// Grupo de processos (setpgid/getpgid/getpgrp). = pid por padrão.
    pub pgid: usize,
    /// Identidades POSIX (Fase 8 item 30): uid/gid real, efetivo e
    /// salvo. Tudo nasce 0 (root) e o login/sudo os ajusta via
    /// setuid/setgid. O fork copia; o execve aplica o bit
    /// setuid/setgid do arquivo (ou reseta euid p/ ruid, como o
    /// Linux). A VFS impoe permissoes por uid e o kill checa EPERM
    /// por uid desde a Fase 8 item 23 (multiusuario) — ver
    /// `perm_ok` em compat/linux/syscalls.rs e `do_kill` em
    /// kernel/syscall.rs. Os campos existem p/ o login, o sudo, o
    /// `id`, o SO_PEERCRED e o /proc/<pid>/status ja reportarem
    /// valores reais.
    pub uid: u32,
    pub euid: u32,
    pub suid: u32,
    pub gid: u32,
    pub egid: u32,
    pub sgid: u32,
    /// Sessao (setsid/getsid, Fase 8 item 30): = pid na criacao;
    /// o fork herda a sessao do pai (como o Linux). O login faz
    /// setsid() de verdade ao abrir a sessao do usuario.
    pub sid: usize,
    /// "nice" do processo (getpriority/setpriority). 0 por padrão.
    pub nice: i32,
    /// Limites de recursos (getrlimit/setrlimit): [cur, max] por recurso.
    /// Índices RLIMIT_* do Linux (0..16). Padrão: NOFILE = FD_TABLE_SIZE,
    /// resto infinito (usize::MAX).
    pub rlimits: [[usize; 2]; 16],
    /// Tempo de CPU em ticks de 1 ms (getrusage): user / system.
    /// Contado no timer_tick: ticks em Ring 3 = utime, em Ring 0 = stime.
    pub utime_ticks: u64,
    pub stime_ticks: u64,
    /// Tempo de CPU dos filhos ja reapados (RUSAGE_CHILDREN): o
    /// free_zombie soma o utime/stime do filho aqui no pai.
    pub cutime_ticks: u64,
    pub cstime_ticks: u64,
    /// Sinais pendentes (bit n-1 = sinal n) + info por sinal (Fase 2
    /// item 9): entregues no retorno da syscall (ver syscall.rs
    /// `check_pending_signals`). Sem fila: se o mesmo sinal chega 2x
    /// antes da entrega, a 2ª ocorrência é coalescida (como o Linux
    /// p/ sinais padrão).
    pub sig_pending: u64,
    pub sig_info: [SigInfo; 32],
    /// Altstack (sigaltstack): base/tamanho/flags (SS_ONSTACK=1,
    /// SS_DISABLE=2). 0 = sem altstack.
    pub altstack_base: usize,
    pub altstack_size: usize,
    pub altstack_flags: u32,
    /// rt_sigsuspend: mascara anterior a suspensao + flag. O handler
    /// do sinal que acorda o sigsuspend roda com a mascara da
    /// suspensao; o rt_sigreturn restaura ESTA mascara (a anterior),
    /// nao a da suspensao (ver do_sigreturn).
    pub suspend_oldmask: u64,
    pub suspend_restore: bool,
    /// Sinal a entregar ao pai quando este processo morre
    /// (prctl PR_SET_PDEATHSIG). 0 = nenhum.
    pub pdeathsig: u8,
    /// Reaper de órfãos (prctl PR_SET_CHILD_SUBREAPER): órfãos são
    /// re-parentados p/ cá em vez de p/ o init.
    pub child_subreaper: bool,
    /// Dumpable (prctl PR_SET_DUMPABLE/PR_GET_DUMPABLE). 1 por padrão.
    pub dumpable: u32,
    /// No-new-privs (prctl PR_SET_NO_NEW_PRIVS).
    pub no_new_privs: bool,
    /// Capabilities POSIX (Fase 8 item 34): conjuntos efetivo,
    /// permitido, herdavel e limitante (mascara de 41 bits,
    /// CAP_LAST_CAP=40). O fork copia; o execve transforma (ver
    /// caps::apply_execve); o setuid p/ nao-root limpa permitido
    /// (+efetivo), salvo keep_caps. Processos novos nascem com
    /// tudo (root); o login limpa ao trocar de usuario.
    pub cap_effective: u64,
    pub cap_permitted: u64,
    pub cap_inheritable: u64,
    pub cap_bounding: u64,
    /// keepcaps (prctl PR_SET_KEEPCAPS): o setuid p/ nao-root
    /// preserva o conjunto permitido.
    pub keep_caps: bool,
    /// Seccomp (Fase 8 item 34): 0=desligado, 1=strict, 2=filter.
    /// Herdado no fork, mantido no execve.
    pub seccomp_mode: u32,
    /// Filtro seccomp instalado (Arc compartilhado no fork).
    pub seccomp_filter: Option<alloc::sync::Arc<crate::seccomp::SeccompFilter>>,
    /// Namespaces (Fase 8 item 34): indices nas tabelas de
    /// namespaces.rs (0 = iniciais). O fork compartilha (+1 ref);
    /// o unshare/clone cria novos.
    pub uts_ns: usize,
    pub mount_ns: usize,
    /// Timers POSIX por processo (setitimer): [REAL, VIRTUAL, PROF].
    /// next = tick absoluto do próximo disparo (0 = desligado);
    /// interval = período em ms (0 = one-shot).
    pub itimers: [Itimer; 3],
    /// Deadline do alarm() em ticks absolutos (0 = sem alarme).
    pub alarm_at: u64,
    /// Sinal que matou o processo (0 = saída normal via exit; != 0 =>
    /// waitpid devolve status = sinal, WIFSIGNALED, em vez de
    /// exit_code<<8). Preenchido por kill_signal().
    pub exit_sig: usize,
    /// Parado por SIGSTOP/SIGTSTP/SIGTTIN/SIGTTOU (job control, Fase 2
    /// item 9): o escalonador não seleciona o processo até um SIGCONT
    /// (ou SIGKILL, que o mata).
    pub stopped: bool,
    /// Instante de criacao do processo, em ms desde o boot
    /// (pit::now_ms() no create_process). /proc/<pid>/stat usa como
    /// starttime (USER_HZ); o fork cria um processo novo, entao o
    /// filho ganha o instante do fork (o execve NAO o muda — como
    /// no Linux, start_time e da criacao, nao do exec).
    pub start_ms: u64,
    /// Linha de comando do processo (argv unido por NUL, formato do
    /// /proc/<pid>/cmdline), ate 255 bytes. Preenchido no spawn_elf
    /// e no execve_load; o fork copia do pai (o filho nasce com a
    /// mesma imagem). Processos do kernel (sem exec) tem len 0.
    pub cmdline: [u8; 256],
    pub cmdline_len: usize,
    /// Segmentos PT_LOAD da imagem executavel (start, end, p_flags:
    /// PF_X=1, PF_W=2, PF_R=4, offset no arquivo), ate 8 — p/ o
    /// /proc/<pid>/maps. Preenchido no spawn_elf / execve_load a
    /// partir do Loaded; o fork copia do pai.
    pub segs: [(usize, usize, u8, u64); 8],
    pub nsegs: usize,
    /// Segmentos PT_LOAD do interpretador dinamico (ld-musl), mesmo
    /// formato; vazio (nisegs=0) p/ binario estatico.
    pub isegs: [(usize, usize, u8, u64); 8],
    pub nisegs: usize,
    /// Caminho do interpretador (ex.: /lib/ld-musl-x86_64.so.1),
    /// vazio se estatico — pathname das linhas do interpretador
    /// no /proc/<pid>/maps.
    pub interp_path: [u8; 64],
    pub interp_len: usize,
}

/// Info de um sinal pendente (campos do siginfo): si_code, si_pid
/// (remetente, 0 = kernel/timer), si_value/si_status, si_addr (só
/// SIGSEGV). Índice = número do sinal (1..=31); [0] não usado.
#[derive(Clone, Copy)]
pub struct SigInfo {
    pub code: i32,
    pub pid: i32,
    pub value: i64,
    pub addr: usize,
}

impl SigInfo {
    pub const fn empty() -> Self {
        SigInfo {
            code: 0,
            pid: 0,
            value: 0,
            addr: 0,
        }
    }
}

/// Um timer POSIX (setitimer): próximo disparo + intervalo.
#[derive(Clone, Copy)]
pub struct Itimer {
    pub next: u64,
    pub interval: u64,
}

impl Itimer {
    pub const fn empty() -> Self {
        Itimer { next: 0, interval: 0 }
    }
}

/// Quantum por processo (ticks de 1 ms do PIT 8254 = 10 ms).
/// É o quantum do nível 0 do MLFQ (ver `sched_slice_ms`).
pub const QUANTUM_TICKS: u32 = 10;

/// MLFQ (PR #86 do TipOS, adaptado p/ o OvsbK): 3 níveis de
/// prioridade. 0 = mais alta. O quantum dobra a cada nível
/// (10/20/40 ms) e quem espera demais envelhece de volta p/ o 0.
/// Por que é melhor que o round-robin puro: tarefa interativa
/// (X, shell, fvwm) bloqueia em I/O e cede cedo, então fica no
/// nível 0 e responde rápido; tarefa que come CPU (compilação,
/// loop) esgota o quantum e afunda p/ o nível 2, onde só roda
/// quando não há mais nada interativo. Sem envelhecimento, um
/// processo de CPU poderia morrer de fome — por isso quem está
/// parado há mais de SCHED_AGING_MS é tratado como nível 0 na
/// escolha. A contabilidade usa o relógio de parede
/// (last_run_ms), não o ticks_left: o tick recarrega o quantum
/// ao zerar, então ele não diz se a rajada foi completa.
pub const SCHED_LEVELS: u8 = 3;
const SCHED_AGING_MS: u64 = 150; // PC real: 1000ms deixava X/XDM rebaixados em rajadas de 1s atras da kpoll/yield-loops

/// Quantum (ms) do nível `prio`: 10/20/40.
fn sched_slice_ms(prio: u8) -> u64 {
    10 << core::cmp::min(prio, SCHED_LEVELS - 1) as u32
}

/// Há um pedido de reescalonamento pendente (quantum expirado).
/// Posto pelo IRQ0 (`timer_tick`) e atendido nos pontos seguros
/// (`maybe_resched`); qualquer troca satisfaz o pedido, então o
/// `scheduler()` limpa a flag ao trocar.
pub static NEED_RESCHED: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// Desabilita a preempção para o processo atual (seção crítica do
/// kernel). Aninhável (contador).
pub unsafe fn preempt_disable() {
    let pcb = current_pcb();
    if !pcb.is_null() {
        (*pcb).preempt_count = (*pcb).preempt_count.wrapping_add(1);
    }
}

/// Reabilita a preempção. NÃO reescalona aqui: o pedido pendente
/// (NEED_RESCHED) é atendido no próximo retorno de IRQ ou na
/// entrada da próxima syscall (tick_hook) — chamar o scheduler
/// daqui recursaria a cada switch.
pub unsafe fn preempt_enable() {
    let pcb = current_pcb();
    if !pcb.is_null() && (*pcb).preempt_count > 0 {
        (*pcb).preempt_count -= 1;
    }
}

/// Contador de preempção do processo atual (0 = preemptível).
pub unsafe fn preempt_count() -> u32 {
    let pcb = current_pcb();
    if pcb.is_null() {
        0
    } else {
        (*pcb).preempt_count
    }
}

/// Tick do timer (IRQ0): cobra 1 ms do quantum do processo atual
/// (só processos user — as threads de kernel não têm quantum) e
/// marca NEED_RESCHED ao expirar. Chamado pelo `irq_dispatch`; não
/// usa serial nem locks (mesma regra do handler do PIC).
/// `user_mode` = o contexto interrompido era Ring 3 (CS 0x1B):
/// conta o tick como utime; em Ring 0, como stime (getrusage).
/// Também dispara os timers POSIX do processo atual (alarm/setitimer,
/// Fase 2 item 9): ao expirar, enfileira o sinal (a entrega acontece
/// no próximo retorno p/ Ring 3 ou na próxima syscall).
/// Enfileira SIGALRM/itimers vencidos de TODOS os processos.
/// Antes so o corrente era checado: xdm dormindo no sigsuspend
/// nunca recebia o alarm do openDelay/openTimeout (PC real:
/// preso no serverPause, stipple sem greeter). Chamado do IRQ0
/// e do scheduler (se o IRQ0 nao chega, a kpoll ainda chama o
/// scheduler e o relogio TSC dispara os timers).
pub unsafe fn check_alarms() {
    let now = crate::drivers::pit::now_ns() / 1_000_000;
    if now == 0 {
        return;
    }
    let sigs = [14usize, 26, 27];
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        if (*p).is_user && (*p).state != ProcState::Zombie {
            if (*p).alarm_at != 0 && now >= (*p).alarm_at {
                (*p).alarm_at = 0;
                queue_signal(p, 14, -2, 0, 0, 0);
            }
            for i in 0..3usize {
                if (*p).itimers[i].next != 0 && now >= (*p).itimers[i].next {
                    let iv = (*p).itimers[i].interval;
                    (*p).itimers[i].next = if iv > 0 {
                        (*p).itimers[i].next.wrapping_add(iv)
                    } else {
                        0
                    };
                    queue_signal(p, sigs[i], -2, 0, 0, 0);
                }
            }
        }
        p = (*p).next;
    }
}

pub unsafe fn timer_tick(user_mode: bool) {
    check_alarms();
    let pcb = current_pcb();
    if pcb.is_null() || !(*pcb).is_user {
        return;
    }
    if user_mode {
        (*pcb).utime_ticks = (*pcb).utime_ticks.wrapping_add(1);
    } else {
        (*pcb).stime_ticks = (*pcb).stime_ticks.wrapping_add(1);
    }
    // Timers: check_alarms() acima (todos os processos).
    if (*pcb).ticks_left > 0 {
        (*pcb).ticks_left -= 1;
    }
    if (*pcb).ticks_left == 0 {
        // Recarrega com o quantum do nível atual (MLFQ): o
        // scheduler recarrega de novo no switch-in, mas o valor
        // aqui mantém o invariante "ticks_left = resto do quantum
        // do nível" entre o tick e a troca.
        (*pcb).ticks_left = sched_slice_ms((*pcb).prio) as u32;
        NEED_RESCHED.store(true, core::sync::atomic::Ordering::Relaxed);
    }
}

/// Se há um reescalonamento pendente e o processo atual pode ser
/// preemptado, cede a CPU. Chamado SÓ nos pontos seguros:
/// - retorno de IRQ que interrompeu Ring 3 (irq_dispatch);
/// - entrada de syscall (tick_hook), antes de qualquer trabalho.
/// NUNCA é chamado com um spin::Mutex segurado: em Ring 3 o processo
/// não segura lock de kernel, e na entrada da syscall nenhum lock
/// foi adquirido ainda. Por isso a preempção não pode causar o
/// deadlock clássico (processo preemptado segurando lock + outro
/// girando nele para sempre, num só núcleo).
pub unsafe fn maybe_resched() {
    if NEED_RESCHED.load(core::sync::atomic::Ordering::Relaxed) && preempt_count() == 0 {
        scheduler();
    }
}

/// Stacks de usuario (Fase 1 do roadmap): VA FIXA 0x04000000, 8 MB
/// por processo, mapeada em CADA AddrSpace (ver addrspace.rs:
/// `USER_STACK_VA`/`USER_STACK_SIZE`/`map_user_stack`). Antes era uma
/// arena global (NEXT_USER_STACK) com uma stack por processo em VAs
/// diferentes — com espacos separados, a stack fica no MESMO VA em
/// todos os processos (o conteudo e que e privado). Arena de stacks de
/// kernel: 0x18000000, slot de 20 KB (4 KB de guarda NAO MAPEADA +
/// 16 KB de stack — item 7 do roadmap, alargado em 2026-12-08: a stack
/// de 8 KB nao cabia o caminho do execve de binario dinamico
/// (dispatch 3256B + do_execve_linux 1320B + execve_load 1432B +
/// elf::load 2184B + load_segments 696B ≈ 8,9 KB > 8 KB — o kernel
/// parava com KSTACK-OVERFLOW no 1o execve dinamico, syslogd ou
/// xstart, e o desktop nunca subia); 104 slots cabem em
/// 0x18000000-0x18200000.
/// A arena era 0x0E000000 (2026-12-04, ~15 MB de folga p/ o kernel);
/// em 2026-12-13 o BSS cresceu (initramfs + rede + i915) e o
/// SCANOUT_PIXELS (BSS, 9,3 MB) passou a cobrir a arena — o padrao
/// de teste do VESA escrevia por cima do canario do PID 1 e o boot
/// morria em KSTACK-CANARY. A arena foi para 0x18000000, acima do
/// heap de 96 MB (que hoje termina ~0x14700000), com o assert de
/// link-time `__bss_end <= 0x18000000` em linker.ld p/ o BSS nunca
/// mais alcanca-la. Ver docs/i915-layout-fix.md.
pub const KERNEL_STACK_ARENA: usize = 0x1800_0000;
/// Tamanho do slot de stack de kernel: guarda (4 KB) + stack (16 KB).
pub const KERNEL_STACK_ARENA_SIZE: usize = 0x5000;
/// Pagina de guarda no inicio de cada slot: NAO MAPEADA (ver
/// `addrspace_new` — a PT da arena deixa essas paginas zeradas).
/// Um transbordo da stack cai nela e faulta (#PF supervisor,
/// nao-presente) em vez de corromper a stack do vizinho (o
/// FRAME-CORRUPT do item 2 era exatamente isso: um Box de 6,2 KB
/// numa stack de 8 KB zerava o frame de retorno do pid 6).
pub const KSTACK_GUARD_SIZE: usize = 0x1000;
/// Tamanho util da stack de kernel (16 KB).
pub const KERNEL_STACK_SIZE: usize = 0x4000;
/// Canario no inicio da regiao mapeada da stack (base da stack +
/// guarda): escrito no alloc, conferido a cada troca de contexto.
/// Defesa em profundidade atras da pagina de guarda: um salto por
/// cima da guarda (um unico frame gigante, > 4 KB) nao faulta, mas
/// esbarra no canario — ou o atravessa e cai na stack do vizinho,
/// onde o frame-snap do scheduler pega.
pub const KSTACK_CANARY: u64 = 0x4B535441434B5F47; // "KSTACK_G"
/// Fim da arena de stacks de kernel (2 MB = 104 slots de 20 KB). Acima
/// daqui volta a ser RAM livre do alocador de frames — entregar stacks
/// alem disso corromperia frames de usuario (o bump sem teto era o bug:
/// apos 256 processos criados, a proxima stack invadia a RAM livre).
/// Abaixo da arena fica RAM livre tambem (entre o fim da imagem do
/// kernel e 0x18000000); o alocador corta a arena no `mark_free_except`.
pub const KERNEL_STACK_ARENA_END: usize = 0x1820_0000;
/// Numero de slots na arena (2 MB / 20 KB).
pub const KERNEL_STACK_SLOTS: usize =
    (KERNEL_STACK_ARENA_END - KERNEL_STACK_ARENA) / KERNEL_STACK_ARENA_SIZE;
static mut NEXT_KERNEL_STACK: usize = KERNEL_STACK_ARENA;
/// Pilha de stacks livres (reuso, Fase 1 item 4 do roadmap): quando
/// um processo morre e e reapado, o topo da stack dele volta p/ ca.
/// Sem isso, sessoes longas (cada xkbcomp/popen cria um processo)
/// esgotariam a arena de 104 stacks.
static mut KSTACK_FREE: [usize; 256] = [0; 256];
static mut KSTACK_FREE_COUNT: usize = 0;

/// Base do slot (inicio da pagina de guarda) a partir do topo da stack.
fn kstack_slot_base(top: usize) -> usize {
    top - KERNEL_STACK_ARENA_SIZE
}

/// True se o endereco e uma pagina de guarda da arena de stacks
/// (primeiros 4 KB de um slot de 20 KB).
pub fn is_kstack_guard(addr: usize) -> bool {
    addr >= KERNEL_STACK_ARENA
        && addr < KERNEL_STACK_ARENA_END
        && (addr - KERNEL_STACK_ARENA) % KERNEL_STACK_ARENA_SIZE < KSTACK_GUARD_SIZE
}

/// PID dono da stack de kernel cujo topo e `top` (0 se nenhum — a
/// stack esta livre ou o topo e invalido). Usado pelo diagnostico de
/// overflow (#PF na guarda) em `isr_default`.
pub fn kstack_owner_pid(top: usize) -> usize {
    unsafe {
        let mut p = PROCESS_LIST;
        while !p.is_null() {
            if (*p).kernel_stack_top == top {
                return (*p).pid;
            }
            p = (*p).next;
        }
    }
    0
}

/// Confere o canario da stack de kernel do processo `pcb` (item 7 do
/// roadmap). True = intacto. Falso = transbordo por cima da guarda ou
/// escrita selvagem na base da stack.
pub unsafe fn kstack_canary_ok(pcb: *mut PCB) -> bool {
    if pcb.is_null() || (*pcb).kernel_stack_top == 0 {
        return true;
    }
    let top = (*pcb).kernel_stack_top;
    let canary_addr = (kstack_slot_base(top) + KSTACK_GUARD_SIZE) as *const u64;
    *canary_addr == KSTACK_CANARY
}

/// Arma o canario na stack (chamado no alloc; a stack reutilizada
/// volta limpa — o dono anterior pode ter escrito perto da base).
unsafe fn kstack_arm_canary(top: usize) {
    if top == 0 {
        return;
    }
    let canary_addr = (kstack_slot_base(top) + KSTACK_GUARD_SIZE) as *mut u64;
    *canary_addr = KSTACK_CANARY;
}

/// Aloca uma stack de kernel (16 KB uteis + 4 KB de guarda) na arena.
/// Reusa uma stack livre se houver; senao avanca o bump. Retorna 0 se
/// a arena esgotar (o chamador deve falhar a criacao do processo).
pub unsafe fn alloc_kernel_stack() -> usize {
    if KSTACK_FREE_COUNT > 0 {
        KSTACK_FREE_COUNT -= 1;
        let top = KSTACK_FREE[KSTACK_FREE_COUNT];
        kstack_arm_canary(top);
        return top;
    }
    if NEXT_KERNEL_STACK + KERNEL_STACK_ARENA_SIZE > KERNEL_STACK_ARENA_END {
        crate::serial_write_str("[KSTACK] arena esgotada (104 stacks)\n");
        return 0;
    }
    let top = NEXT_KERNEL_STACK + KERNEL_STACK_ARENA_SIZE;
    NEXT_KERNEL_STACK += KERNEL_STACK_ARENA_SIZE;
    kstack_arm_canary(top);
    top
}

/// Devolve uma stack de kernel p/ a lista de livres (chamado no reap
/// do processo — a stack nunca mais e usada depois que o processo
/// virou zombie e foi removido da lista).
pub unsafe fn free_kernel_stack(top: usize) {
    if top == 0 {
        return;
    }
    if KSTACK_FREE_COUNT < 256 {
        KSTACK_FREE[KSTACK_FREE_COUNT] = top;
        KSTACK_FREE_COUNT += 1;
    }
    // Lista cheia: vaza (nao acontece — no maximo 104 slots existem).
}

/// Diagnostico de canario corrompido (item 7 do roadmap): imprime o
/// dono da stack, o valor lido e para tudo (mesmo padrao do
/// FRAME-CORRUPT). O canario so morre por transbordo por cima da
/// guarda ou escrita selvagem na base da stack — em qualquer caso o
/// processo nao pode continuar: a stack dele ja nao e confiavel.
unsafe fn kstack_canary_fail(pcb: *mut PCB) -> ! {
    crate::serial_write_str("KSTACK-CANARY pid=");
    crate::serial_write_num((*pcb).pid);
    crate::serial_write_str(" name=");
    let n = (*pcb).name;
    let mut i = 0;
    while i < 64 && n[i] != 0 {
        crate::serial_write_byte(n[i]);
        i += 1;
    }
    let top = (*pcb).kernel_stack_top;
    crate::serial_write_str(" kstack_top=0x");
    crate::serial_write_hex(top);
    crate::serial_write_str(" canary=0x");
    crate::serial_write_hex(
        *((kstack_slot_base(top) + KSTACK_GUARD_SIZE) as *const u64) as usize,
    );
    crate::serial_write_str(" (esperado 0x");
    crate::serial_write_hex(KSTACK_CANARY as usize);
    crate::serial_write_str(")\n");
    crate::compat::linux::syscalls::dump_syscall_ring();
    sched_trace_dump();
    loop {
        core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
    }
}

// Lista global de processos (ponteiros crus — ver nota de concorrencia).
static mut PROCESS_LIST: *mut PCB = core::ptr::null_mut();
static mut NEXT_PID: usize = 1;
static mut CURRENT_PID: usize = 0;
static mut TOTAL_PROCESSES: usize = 0;

/// Scheduler ativo (2026-12-04): so vira true no `enter_userland`
/// (primeiro processo em Ring 3). Antes disso (kmain/init) nao ha
/// para onde ceder a CPU — o `vq_wait` do virtio-gpu nao deve chamar
/// o scheduler no init, ou ele tentaria trocar de contexto a partir
/// do boot (pilha errada). Leitores: `sched_active()`.
static mut SCHED_ACTIVE: bool = false;

/// True depois do `enter_userland` (scheduler rodando userland).
pub fn sched_active() -> bool {
    unsafe { SCHED_ACTIVE }
}

/// Trace das ultimas trocas do scheduler (anel de 64): (cur_pid,
/// next_pid, next_rip, cur_rip, next_rsp). Despejado no isr_default
/// quando ha EXC — sem inundar o serial a cada yield (o sleep_yield
/// do xstart faz 300k yields). Instrumentacao de depuracao do crash
/// EXC vec=6 rip=0x0 (2026-12-04). next_rsp: o context_switch faz
/// `mov rsp, r11` com ele — se estiver corrompido, o `ret` pula p/ 0.
static mut SCHED_TRACE: [(usize, usize, usize, usize, usize); 64] = [(0, 0, 0, 0, 0); 64];
static mut SCHED_TRACE_IDX: usize = 0;
static mut SCHED_TRACE_COUNT: usize = 0;

unsafe fn sched_trace_record(cur_pid: usize, next_pid: usize, next_rip: usize, cur_rip: usize, next_rsp: usize) {
    let i = SCHED_TRACE_IDX;
    SCHED_TRACE[i] = (cur_pid, next_pid, next_rip, cur_rip, next_rsp);
    SCHED_TRACE_IDX = (i + 1) % 64;
    SCHED_TRACE_COUNT += 1;
}

/// Despeja as ultimas 32 trocas (mais recente por ultimo).
pub fn sched_trace_dump() {
    unsafe {
        let total = SCHED_TRACE_COUNT;
        crate::serial_write_str("SCHED-TRACE total=");
        crate::serial_write_num(total);
        crate::serial_write_str("\n");
        let n = if total < 32 { total } else { 32 };
        let mut k = 0;
        while k < n {
            // i-esima mais antiga das ultimas n
            let idx = (SCHED_TRACE_IDX + 64 - n + k) % 64;
            let (c, nx, nrip, crip, nrsp) = SCHED_TRACE[idx];
            crate::serial_write_str("  ");
            crate::serial_write_num(c);
            crate::serial_write_str("->");
            crate::serial_write_num(nx);
            crate::serial_write_str(" next_rip=0x");
            crate::serial_write_hex(nrip);
            crate::serial_write_str(" cur_rip=0x");
            crate::serial_write_hex(crip);
            crate::serial_write_str(" next_rsp=0x");
            crate::serial_write_hex(nrsp);
            crate::serial_write_str("\n");
            k += 1;
        }
    }
}

/// Watchpoint de hardware (DR0/DR7) p/ cacar quem zera a stack de
/// kernel de um processo (crash xstart 2026-12-04). Arma um breakpoint
/// de escrita de 8 bytes em `addr`: qualquer escrita la gera #DB
/// PID do processo atual.
pub fn current_pid() -> usize {
    unsafe { CURRENT_PID }
}

/// Thread-group id do processo atual (getpid). = pid p/ processo
/// normal; = pid do lider p/ thread (clone CLONE_THREAD).
pub fn current_tgid() -> usize {
    unsafe {
        let pcb = current_pcb();
        if pcb.is_null() {
            return CURRENT_PID;
        }
        (*pcb).tgid
    }
}

/// Grupo de processos do processo atual (getpgrp/getpgid(0)).
pub fn current_pgid() -> usize {
    unsafe {
        let pcb = current_pcb();
        if pcb.is_null() {
            return CURRENT_PID;
        }
        (*pcb).pgid
    }
}

/// Identidades POSIX do processo atual (Fase 8 item 30).
pub fn current_uid() -> u32 {
    unsafe {
        let pcb = current_pcb();
        if pcb.is_null() {
            return 0;
        }
        (*pcb).uid
    }
}

pub fn current_euid() -> u32 {
    unsafe {
        let pcb = current_pcb();
        if pcb.is_null() {
            return 0;
        }
        (*pcb).euid
    }
}

pub fn current_gid() -> u32 {
    unsafe {
        let pcb = current_pcb();
        if pcb.is_null() {
            return 0;
        }
        (*pcb).gid
    }
}

pub fn current_egid() -> u32 {
    unsafe {
        let pcb = current_pcb();
        if pcb.is_null() {
            return 0;
        }
        (*pcb).egid
    }
}

pub fn current_sid() -> usize {
    unsafe {
        let pcb = current_pcb();
        if pcb.is_null() {
            return CURRENT_PID;
        }
        (*pcb).sid
    }
}

/// (uid, euid, gid, egid) de um pid qualquer — p/ o SO_PEERCRED
/// (o tmux lia 0/0 fixos; agora sao os ids reais do dono do peer).
/// None se o pid nao existe.
pub fn ids_of_pid(pid: usize) -> Option<(u32, u32, u32, u32)> {
    unsafe {
        let p = find_pid(pid);
        if p.is_null() {
            return None;
        }
        Some(((*p).uid, (*p).euid, (*p).gid, (*p).egid))
    }
}

/// (ruid, suid) de um pid qualquer — p/ a checagem de permissao do
/// kill (Fase 8 item 23): o remetente precisa ter euid 0 (CAP_KILL)
/// ou euid igual ao ruid ou ao suid do alvo (a regra do kill(2) do
/// Linux). None se o pid nao existe (ou e zumbi — o find_pid ja
/// exclui zumbis? nao: quem chama decide; aqui so le os campos).
pub fn ruid_suid_of_pid(pid: usize) -> Option<(u32, u32)> {
    unsafe {
        let p = find_pid(pid);
        if p.is_null() {
            return None;
        }
        Some(((*p).uid, (*p).suid))
    }
}

/// Checagem de permissao POSIX (Fase 8 item 23): `want` traz os bits
/// R=4, W=2, X=1 sobre (mode, uid, gid) do arquivo. O root passa
/// sempre — no Linux isso e CAP_DAC_OVERRIDE, nao o uid em si (um
/// processo com euid 0 mas sem a capability no efetivo NAO passa;
/// e um nao-root com CAP_DAC_OVERRIDE passa). Sem grupos
/// suplementares no PCB: o grupo considerado e so o egid — um
/// usuario que e membro de um grupo pelo /etc/group mas nao tem
/// aquele gid como primario/efetivo nao ganha o acesso de grupo
/// (limitacao documentada no PROGRESS.md do item 23; o `id` mostra
/// os grupos, mas o kernel nao os guarda).
pub fn perm_ok(mode: u32, uid: u32, gid: u32, want: u32) -> bool {
    // CAP_DAC_OVERRIDE (Fase 8 item 34): root com o efetivo cheio
    // passa, como antes; root que largou a capability nao passa.
    // CAP_DAC_READ_SEARCH cobre so leitura (o Linux nao da execucao
    // de arquivo por ela).
    if crate::caps::capable(crate::caps::CAP_DAC_OVERRIDE) {
        return true;
    }
    if want == 0o4 && crate::caps::capable(crate::caps::CAP_DAC_READ_SEARCH) {
        return true;
    }
    let euid = current_euid();
    let bits = if euid == uid {
        (mode >> 6) & 0o7
    } else if current_egid() == gid {
        (mode >> 3) & 0o7
    } else {
        mode & 0o7
    };
    bits & want == want
}

/// true se existe ao menos um processo vivo (nao-zumbi) no grupo
/// `pgid`. Usado pelo TIOCGPGRP: se o grupo em primeiro plano morreu,
/// o chamador volta a ser o primeiro plano em vez de tomar SIGTTIN
/// por um grupo morto.
pub fn pgid_alive(pgid: usize) -> bool {
    unsafe {
        let mut p = PROCESS_LIST;
        while !p.is_null() {
            if (*p).pgid == pgid && (*p).state != ProcState::Zombie {
                return true;
            }
            p = (*p).next;
        }
    }
    false
}

/// Aplica `f` ao AddrSpace de cada PCB vivo (threads de kernel tem
/// addrspace nulo e sao puladas). Usado por `addrspace::sync_mmio_windows`
/// (propagar janelas MMIO instaladas depois do spawn). Sem travas:
/// chamar so com o escalonador parado ou com a lista estavel.
pub fn for_each_addrspace(mut f: impl FnMut(*mut crate::addrspace::AddrSpace)) {
    unsafe {
        let mut p = PROCESS_LIST;
        while !p.is_null() {
            let sp = (*p).addrspace;
            if !sp.is_null() {
                f(sp);
            }
            p = (*p).next;
        }
    }
}

/// Define o PID atual (usado antes de `enter_userland`).
pub fn set_current_pid(pid: usize) {
    unsafe {
        CURRENT_PID = pid;
    }
}

/// Retorna o PCB do processo atual (pid == CURRENT_PID), ou nulo.
pub(crate) unsafe fn current_pcb_pub() -> *mut PCB {
    current_pcb()
}

unsafe fn current_pcb() -> *mut PCB {
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        if (*p).pid == CURRENT_PID {
            return p;
        }
        p = (*p).next;
    }
    core::ptr::null_mut()
}

/// Traduz um ponteiro de usuario que aponta p/ a stack do PAI (no
/// momento do fork) p/ o endereco correspondente na stack do processo
/// atual (filho do fork). Devolve o ponteiro inalterado se nao apontar
// File descriptor helpers compartilhados pelas syscalls.
pub unsafe fn fd_get(fd: usize) -> Option<FdEntry> {
    let pcb = current_pcb();
    if pcb.is_null() || fd >= FD_TABLE_SIZE {
        return None;
    }
    let t = (*pcb).fds;
    if t.is_null() {
        return None;
    }
    Some((*t).entries[fd])
}

pub unsafe fn fd_put(fd: usize, kind: u8, sock: u16) -> bool {
    let pcb = current_pcb();
    if pcb.is_null() || fd >= FD_TABLE_SIZE {
        return false;
    }
    let t = (*pcb).fds;
    if t.is_null() {
        return false;
    }
    (*t).entries[fd] = FdEntry {
        kind,
        sock,
        spare: 0,
        off: 0,
    };
    true
}

pub unsafe fn fd_alloc(kind: u8, sock: u16) -> Option<usize> {
    let pcb = current_pcb();
    if pcb.is_null() {
        return None;
    }
    // POSIX: open() devolve o MENOR fd livre (0, 1 e 2 incluidos).
    // Antes comecava em FD_FIRST=3 e o close(0/1/2) era no-op (ver
    // do_close) — o ash faz close(0)+open("/dev/null") esperando o
    // fd 0 e falhava ("can't open '/dev/null'", errno EROFS
    // residual) porque o open devolvia o fd 5. Com isso, NENHUM
    // job em background (`cmd &`) funcionava no ash. (Fase 1 item 3
    // do roadmap — o hog de teste do escalonador preemptivo nao
    // subia por causa disso.)
    let mut fd = 0;
    while fd < FD_TABLE_SIZE {
        if (*(*pcb).fds).entries[fd].kind as usize == FD_NONE {
            (*(*pcb).fds).entries[fd] = FdEntry {
                kind,
                sock,
                spare: 0,
                off: 0,
            };
            return Some(fd);
        }
        fd += 1;
    }
    None
}

/// Bit 0 de `FdEntry.spare`: O_NONBLOCK (fcntl F_SETFL / ioctl FIONBIO).
/// Sem ele o read de socket bloqueia para sempre e o servidor X morre
/// de fome servindo um so cliente (2026-12-04).
pub const FD_NONBLOCK: u8 = 1;
/// Bit 1 de `FdEntry.spare`: FD_CLOEXEC (O_CLOEXEC / EFD_CLOEXEC /
/// dup3 / pipe2 / epoll_create1 / inotify_init1). O execve fecha
/// estes fds (ver syscall.rs `execve_load`).
pub const FD_CLOEXEC: u8 = 2;
/// Bit 2 de `FdEntry.spare`: O_APPEND (Fase 8 item 23). So vale p/
/// FD_EXT2/FD_TMP — FD_PROC e FD_SYSDYN usam os bits 2..7 como id
/// do arquivo e nunca tem O_APPEND. O `fd_dup` copia o `spare`, entao
/// o flag sobrevive ao dup (como o Linux: o append e da descricao
/// aberta, compartilhada pelo dup). O `do_write` resolve o offset
/// p/ o fim do arquivo quando este bit esta ligado.
pub const FD_APPEND: u8 = 4;
/// Bits 2..7 de `FdEntry.spare`: id do arquivo p/ FD_PROC (o kind do
/// arquivo /proc, procfs::PF_*/PP_*) e FD_SYSDYN (o id do arquivo do
/// /sys e o devfn — ver sysfs::sys_file_id). O `sock` do fd guarda o
/// pid (FD_PROC) ou o id do arquivo (FD_SYSDYN). Os bits 0-1 (flags)
/// ficam livres p/ NONBLOCK/CLOEXEC, que so mexem neles.
pub const FD_ID_SHIFT: u8 = 2;

/// fd_alloc com `spare` inicial (bits 2..7 = id do arquivo, ver
/// FD_ID_SHIFT). Usado por FD_PROC e FD_SYSDYN, que precisam de mais
/// bits do que cabem no `sock` sozinho (pid + kind, id do sysfs).
pub unsafe fn fd_alloc_spare(kind: u8, sock: u16, spare: u8) -> Option<usize> {
    let fd = fd_alloc(kind, sock)?;
    let pcb = current_pcb();
    if !pcb.is_null() {
        (*(*pcb).fds).entries[fd].spare = spare;
    }
    Some(fd)
}

/// Marca/desmarca O_NONBLOCK num fd. Retorna false se o fd nao existe.
pub unsafe fn fd_set_nonblock(fd: usize, on: bool) -> bool {
    let pcb = current_pcb();
    if pcb.is_null() || fd >= FD_TABLE_SIZE {
        return false;
    }
    if on {
        (*(*pcb).fds).entries[fd].spare |= FD_NONBLOCK;
    } else {
        (*(*pcb).fds).entries[fd].spare &= !FD_NONBLOCK;
    }
    true
}

/// Marca/desmarca FD_CLOEXEC num fd. Retorna false se o fd nao existe.
pub unsafe fn fd_set_cloexec(fd: usize, on: bool) -> bool {
    let pcb = current_pcb();
    if pcb.is_null() || fd >= FD_TABLE_SIZE {
        return false;
    }
    if on {
        (*(*pcb).fds).entries[fd].spare |= FD_CLOEXEC;
    } else {
        (*(*pcb).fds).entries[fd].spare &= !FD_CLOEXEC;
    }
    true
}

/// Enfileira um sinal num processo (bit + info). Não entrega — a
/// entrega acontece nos retornos p/ Ring 3 (ver syscall.rs
/// `check_pending_signals`). Sinais padrão coalescem: se o mesmo sinal
/// chega 2x antes da entrega, a 2ª ocorrência é perdida (como o Linux
/// p/ sinais padrão; só sinais realtime enfileiram).
/// `code` = si_code, `pid` = remetente (si_pid, 0 = kernel/timer),
/// `value` = si_value/si_status, `addr` = si_addr (só SIGSEGV).
pub unsafe fn queue_signal(pcb: *mut PCB, sig: usize, code: i32, pid: i32, value: i64, addr: usize) {
    if pcb.is_null() || sig == 0 || sig > 31 {
        return;
    }
    (*pcb).sig_pending |= 1u64 << (sig - 1);
    (*pcb).sig_info[sig] = SigInfo {
        code,
        pid,
        value,
        addr,
    };
}

/// Ação padrão de um sinal no Linux (sem handler instalado):
/// 0 = Term (mata), 1 = Ign (ignora), 2 = Stop (para), 3 = Cont (retoma).
/// Core == Term aqui (não escrevemos core files).
pub fn sig_default_action(sig: usize) -> u8 {
    match sig {
        17 | 23 | 28 => 1, // SIGCHLD, SIGURG, SIGWINCH: ignorados
        18 => 3,          // SIGCONT
        19 | 20 | 21 | 22 => 2, // SIGSTOP, SIGTSTP, SIGTTIN, SIGTTOU
        _ => 0,            // resto: Term (inclui KILL, SEGV, TERM...)
    }
}

/// Cabeca da lista de processos (p/ iteracao externa, ex.: kill(-1)).
pub unsafe fn process_list_head() -> *mut PCB {
    PROCESS_LIST
}

/// Total de processos ja criados desde o boot (p/ /proc/stat e
/// /proc/loadavg). So cresce: o reap nao o decrementa (como o
/// `processes` do /proc/stat do Linux).
pub fn total_processes() -> usize {
    unsafe { TOTAL_PROCESSES }
}

/// Ultimo pid alocado (p/ o campo `last_pid` do /proc/loadavg).
pub fn last_pid() -> usize {
    unsafe { NEXT_PID.wrapping_sub(1) }
}

/// Numero de trocas de contexto registradas (p/ o campo `ctxt` do
/// /proc/stat). O anel SCHED_TRACE guarda as ultimas 64, mas o
/// contador e total (sem teto).
pub fn switch_count() -> usize {
    unsafe { SCHED_TRACE_COUNT }
}

/// Enfileira um sinal num processo por pid (kill/tkill). Retorna
/// true se o alvo existe (e nao e zombie). O sinal e entregue no
/// proximo retorno p/ Ring 3 (ou no proximo loop bloqueante). `code`
/// e o si_code (SI_USER=-1 p/ kill, SI_TKILL=-6 p/ tkill).
pub unsafe fn deliver_to_pid(pid: usize, sig: usize, code: i32) -> bool {
    let p = find_pid(pid);
    if p.is_null() || (*p).state == ProcState::Zombie {
        return false;
    }
    let from = current_pid() as i32;
    queue_signal(p, sig, code, from, 0, 0);
    // SIGCONT acorda um parado (o housekeeping tambem faz isso, mas
    // o kill pode chegar entre dois housekeepings).
    if sig == 18 {
        (*p).stopped = false;
        (*p).sig_pending &= !((1u64 << 17) | (1u64 << 18));
    }
    true
}

/// Enfileira um sinal em todos os processos do grupo `pgid`.
/// Retorna quantos receberam.
pub unsafe fn deliver_to_pgid(pgid: usize, sig: usize, code: i32) -> usize {
    let mut n = 0usize;
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        if (*p).pgid == pgid && (*p).state != ProcState::Zombie {
            let from = current_pid() as i32;
            queue_signal(p, sig, code, from, 0, 0);
            if sig == 18 {
                (*p).stopped = false;
                (*p).sig_pending &= !((1u64 << 17) | (1u64 << 18));
            }
            n += 1;
        }
        p = (*p).next;
    }
    n
}

/// Ancestral subreaper vivo mais próximo de `pid` (prctl
/// PR_SET_CHILD_SUBREAPER), ou 0 se não houver. Órfãos são
/// re-parentados p/ cá quando o pai morre (ver do_exit).
pub unsafe fn find_subreaper(pid: usize) -> usize {
    let mut p = find_pid(pid);
    // Sobe pela cadeia de ppid procurando um subreaper vivo.
    let mut guard = 0;
    while !p.is_null() && guard < 64 {
        guard += 1;
        let ppid = (*p).ppid;
        if ppid == 0 || ppid == pid {
            return 0;
        }
        let parent = find_pid(ppid);
        if parent.is_null() {
            return 0;
        }
        if (*parent).child_subreaper {
            return ppid;
        }
        p = parent;
    }
    0
}

/// Duplica um fd (dup): copia a entrada para o menor fd livre.
/// Retorna o fd novo ou None. Endpoints de socket ganham +1 ref.
/// Como no Linux, o fd novo NAO herda FD_CLOEXEC (o dup limpa o
/// flag; so o fcntl F_DUPFD_CLOEXEC o liga).
pub unsafe fn fd_dup(fd: usize) -> Option<usize> {
    let pcb = current_pcb();
    if pcb.is_null() || fd >= FD_TABLE_SIZE {
        return None;
    }
    let entry = (*(*pcb).fds).entries[fd];
    if entry.kind as usize == FD_NONE {
        return None;
    }
    let new_fd = fd_alloc(entry.kind, entry.sock)?;
    (*(*pcb).fds).entries[new_fd].off = entry.off;
    (*(*pcb).fds).entries[new_fd].spare = entry.spare & !FD_CLOEXEC;
    let k = entry.kind as usize;
    if k == FD_SOCKET || k == FD_PTY_MASTER || k == FD_PTY_SLAVE {
        crate::socket::add_ref(entry.sock as usize);
    }
    if k == FD_PTY_MASTER {
        crate::pty::pty_master_add_ref(entry.sock as usize);
    }
    // tmpfs (item 13): o dup compartilha o arquivo — incrementa a
    // ref (o close solta; unlink de arquivo aberto so libera o
    // conteudo no ultimo close).
    if k == FD_TMP {
        crate::tmpfs::tmp_open_ref(entry.sock as usize);
    }
    // AF_INET (item 15): o dup compartilha o socket.
    if k == FD_INET {
        crate::net::sock_add_ref(entry.sock as usize);
    }
    Some(new_fd)
}

/// Instala uma copia de `entry` (vinda por SCM_RIGHTS) na tabela do
/// processo atual, devolvendo o novo fd. Espelha o fd_dup (refs de
/// socket/pty/tmpfs/inet). Usado pelo recvmsg do peer (item 32).
pub unsafe fn fd_install(entry: FdEntry) -> Option<usize> {
    let new_fd = fd_alloc(entry.kind, entry.sock)?;
    let pcb = current_pcb();
    if pcb.is_null() {
        return None;
    }
    (*(*pcb).fds).entries[new_fd].off = entry.off;
    (*(*pcb).fds).entries[new_fd].spare = entry.spare;
    let k = entry.kind as usize;
    if k == FD_SOCKET || k == FD_PTY_MASTER || k == FD_PTY_SLAVE {
        crate::socket::add_ref(entry.sock as usize);
    }
    if k == FD_PTY_MASTER {
        crate::pty::pty_master_add_ref(entry.sock as usize);
    }
    if k == FD_TMP {
        crate::tmpfs::tmp_open_ref(entry.sock as usize);
    }
    if k == FD_INET {
        crate::net::sock_add_ref(entry.sock as usize);
    }
    Some(new_fd)
}

/// Duplica um fd para o menor fd livre >= `min` (fcntl F_DUPFD).
/// `cloexec`: true p/ F_DUPFD_CLOEXEC (liga FD_CLOEXEC no fd novo),
/// false p/ F_DUPFD (limpa o flag, como no Linux).
pub unsafe fn fd_dup_min(fd: usize, min: usize, cloexec: bool) -> Option<usize> {
    let pcb = current_pcb();
    if pcb.is_null() || fd >= FD_TABLE_SIZE || min >= FD_TABLE_SIZE {
        return None;
    }
    let entry = (*(*pcb).fds).entries[fd];
    if entry.kind as usize == FD_NONE {
        return None;
    }
    // POSIX: F_DUPFD devolve o menor fd livre >= min (sem clamp
    // p/ FD_FIRST=3 — o clamp era o mesmo bug do fd_alloc: um dup()
    // nunca devolvia 0/1/2).
    let mut new_fd = min;
    while new_fd < FD_TABLE_SIZE {
        if (*(*pcb).fds).entries[new_fd].kind as usize == FD_NONE {
            (*(*pcb).fds).entries[new_fd] = entry;
            (*(*pcb).fds).entries[new_fd].off = entry.off;
            if cloexec {
                (*(*pcb).fds).entries[new_fd].spare |= FD_CLOEXEC;
            } else {
                (*(*pcb).fds).entries[new_fd].spare &= !FD_CLOEXEC;
            }
            let k = entry.kind as usize;
            if k == FD_SOCKET || k == FD_PTY_MASTER || k == FD_PTY_SLAVE {
                crate::socket::add_ref(entry.sock as usize);
            }
            if k == FD_PTY_MASTER {
                crate::pty::pty_master_add_ref(entry.sock as usize);
            }
            if k == FD_TMP {
                crate::tmpfs::tmp_open_ref(entry.sock as usize);
            }
            if k == FD_INET {
                crate::net::sock_add_ref(entry.sock as usize);
            }
            return Some(new_fd);
        }
        new_fd += 1;
    }
    None
}

/// Duplica um fd para um numero fixo (dup2): fecha o destino antes
/// (QUALQUER fd, inclusive 0/1/2 — o fd_close e seguro p/ FD_STD e
/// libera o refcount de socket/pty do alvo. Sem isso, um dup2 p/
/// 0/1/2 vazava a referencia do endpoint antigo e o peer nunca via
/// EOF — bug do item 6 do roadmap, corrigido no item 4).
pub unsafe fn fd_dup2(fd: usize, newfd: usize) -> Option<usize> {
    let pcb = current_pcb();
    if pcb.is_null() || fd >= FD_TABLE_SIZE || newfd >= FD_TABLE_SIZE {
        return None;
    }
    if fd == newfd {
        if (*(*pcb).fds).entries[fd].kind as usize == FD_NONE {
            return None;
        }
        return Some(newfd);
    }
    let entry = (*(*pcb).fds).entries[fd];
    if entry.kind as usize == FD_NONE {
        return None;
    }
    fd_close(newfd);
    (*(*pcb).fds).entries[newfd] = entry;
    // dup2 tambem limpa o FD_CLOEXEC no destino (como o dup).
    (*(*pcb).fds).entries[newfd].spare &= !FD_CLOEXEC;
    let k = entry.kind as usize;
    if k == FD_SOCKET || k == FD_PTY_MASTER || k == FD_PTY_SLAVE {
        crate::socket::add_ref(entry.sock as usize);
    }
    if k == FD_PTY_MASTER {
        crate::pty::pty_master_add_ref(entry.sock as usize);
    }
    if k == FD_TMP {
        crate::tmpfs::tmp_open_ref(entry.sock as usize);
    }
    if k == FD_INET {
        crate::net::sock_add_ref(entry.sock as usize);
    }
    Some(newfd)
}

/// Fecha um fd de um PCB dado (não necessariamente o atual).
/// Usado pelo `fd_close` (processo atual) e pelo `kill_process_deferred`
/// (mata um processo parado — o fechamento tem que atingir a tabela
/// DELE, não a do chamador).
pub unsafe fn fd_close_pcb(pcb: *mut PCB, fd: usize) -> bool {
    if pcb.is_null() || fd >= FD_TABLE_SIZE {
        return false;
    }
    // Zombie (exit ja liberou a tabela): nada a fechar.
    if (*pcb).fds.is_null() {
        return false;
    }
    // Solta a ref do objeto (ver `fd_entry_release` — o espelho
    // disto e usado pelo `fdtable_release`, que nao tem PCB).
    let entry = (*(*pcb).fds).entries[fd];
    fd_entry_release(entry);
    (*(*pcb).fds).entries[fd] = FdEntry::none();
    true
}

pub unsafe fn fd_close(fd: usize) -> bool {
    let pcb = current_pcb();
    fd_close_pcb(pcb, fd)
}

/// Inicializa o gerenciador de processos.
pub unsafe fn process_init() {
    CURRENT_PID = 0;
    NEXT_PID = 1;
    PROCESS_LIST = core::ptr::null_mut();
    TOTAL_PROCESSES = 0;
}

/// Cria um novo processo (kernel). Retorna nulo se o heap estiver cheio.
pub unsafe fn create_process() -> *mut PCB {
    let pid = NEXT_PID;
    NEXT_PID += 1;
    let raw = alloc::alloc::alloc_zeroed(Layout::new::<PCB>());
    let pcb = raw as *mut PCB;
    if pcb.is_null() {
        return core::ptr::null_mut();
    }
    // Tabela de FDs propria (refs = 1; o fork copia, o clone com
    // CLONE_FILES compartilha — ver `fdtable_alloc`). Sem tabela o
    // processo nao nasce (o setup do stdio abaixo a dereferencia).
    let fds = fdtable_alloc();
    if fds.is_null() {
        alloc::alloc::dealloc(raw, Layout::new::<PCB>());
        return core::ptr::null_mut();
    }
    (*pcb).fds = fds;
    (*pcb).pid = pid;
    (*pcb).ppid = CURRENT_PID;
    (*pcb).tgid = pid;
    (*pcb).start_ms = crate::drivers::pit::now_ms();
    (*pcb).clear_tid = 0;
    (*pcb).state = ProcState::Running;
    (*pcb).is_user = false;
    (*pcb).entry = 0;
    (*pcb).entered = false;
    (*pcb).user_stack_base = 0;
    (*pcb).user_stack_size = 0;
    (*pcb).kernel_stack_top = 0;
    (*pcb).brk_base = 0;
    (*pcb).brk_end = 0;
    (*pcb).dyn_base = 0;
    (*pcb).fs_base = 0;
    (*pcb).preempt_count = 0;
    (*pcb).ticks_left = QUANTUM_TICKS;
    (*pcb).prio = 0;
    (*pcb).sched_strikes = 0;
    (*pcb).last_run_ms = 0;
    (*pcb).pgid = pid;
    (*pcb).sid = pid;
    (*pcb).uid = 0;
    (*pcb).euid = 0;
    (*pcb).suid = 0;
    (*pcb).gid = 0;
    (*pcb).egid = 0;
    (*pcb).sgid = 0;
    // Capabilities (Fase 8 item 34): processo novo nasce root com
    // tudo (o login/setuid limpa ao trocar de usuario; o execve
    // recalcula). Namespaces: os iniciais (0); seccomp desligado.
    (*pcb).cap_effective = crate::caps::CAP_FULL;
    (*pcb).cap_permitted = crate::caps::CAP_FULL;
    (*pcb).cap_inheritable = 0;
    (*pcb).cap_bounding = crate::caps::CAP_FULL;
    (*pcb).keep_caps = false;
    (*pcb).seccomp_mode = 0;
    (*pcb).seccomp_filter = None;
    (*pcb).uts_ns = 0;
    (*pcb).mount_ns = 0;
    (*pcb).dumpable = 1;
    // Limites padrão (getrlimit/setrlimit, Fase 2 item 9): NOFILE =
    // FD_TABLE_SIZE, resto infinito. O alloc_zeroed zerou tudo — sem
    // isso o getrlimit(RLIMIT_NOFILE) devolveria 0 e o musl acharia
    // que não pode abrir nenhum arquivo.
    for i in 0..16usize {
        (*pcb).rlimits[i] = [usize::MAX, usize::MAX];
    }
    (*pcb).rlimits[7] = [FD_TABLE_SIZE, FD_TABLE_SIZE]; // RLIMIT_NOFILE
    (*pcb).rlimits[3] = [8 * 1024 * 1024, 8 * 1024 * 1024]; // RLIMIT_STACK
    (*pcb).rlimits[9] = [1 << 30, 1 << 30]; // RLIMIT_AS
    (*pcb).addrspace = core::ptr::null_mut();
    (*pcb).cwd[0] = b'/';
    (*pcb).cwd_len = 1;
    (*pcb).regs = Regs {
        rflags: 0x202, // IF=1: IRQs do PIC chegam (Fase 4)
        cs: 0x18,
        ss: 0x20,
        ds: 0x20,
        es: 0x20,
        fs: 0x20,
        gs: 0x20,
        ..Default::default()
    };
    // Copia do nome via ponteiro cru (sem referencia implicita: o lint
    // `dangerous_implicit_autorefs` proibe autoref em deref de *mut).
    core::ptr::copy_nonoverlapping(
        b"child".as_ptr(),
        core::ptr::addr_of_mut!((*pcb).name).cast::<u8>(),
        5,
    );
    // Stack inicial: comeca no topo do array e cresce para baixo.
    // Alinha o RSP para 16 bytes (requisito da System V AMD64 ABI).
    (*pcb).regs.rsp =
        (core::ptr::addr_of!((*pcb).stack) as usize + STACK_SIZE) & !15usize;
    // stdio (fd 0/1/2) como FD_STD, com `sock` = o numero do fd.
    // Sem isso, um dup2(1, 10) copiava kind FD_NONE e o write no
    // fd 10 dava EBADF. O fork copia a tabela (e o refcount), entao
    // o filho herda os FD_STD do pai (2026-12-04).
    for i in 0..3usize {
        (*(*pcb).fds).entries[i] = FdEntry {
            kind: FD_STD as u8,
            sock: i as u16,
            spare: 0,
            off: 0,
        };
    }
    (*pcb).next = PROCESS_LIST;
    PROCESS_LIST = pcb;
    if CURRENT_PID != 0 {
        // Vincula o filho ao primeiro processo com pid == pcb.ppid.
        let mut p = PROCESS_LIST;
        while !p.is_null() {
            if (*p).pid == (*pcb).ppid {
                (*p).children = pcb;
                break;
            }
            p = (*p).next;
        }
    }
    TOTAL_PROCESSES += 1;
    pcb
}

/// Encontra um processo pelo PID (ou nulo).
pub unsafe fn find_pid(pid: usize) -> *mut PCB {
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        if (*p).pid == pid {
            return p;
        }
        p = (*p).next;
    }
    core::ptr::null_mut()
}

/// Remove um processo da lista (usado em exit, Fase 3).
/// NOTA: a memoria do PCB NAO e liberada aqui — a liberacao acontece
/// no `reap_child` (waitpid do pai), junto com a stack de kernel
/// (Fase 1 item 4 do roadmap). Liberar aqui seria inseguro: o
/// processo que esta saindo ainda esta rodando (na sua stack) ate o
/// scheduler trocar.
pub unsafe fn remove_process(p: *mut PCB) {
    if PROCESS_LIST.is_null() {
        return;
    }
    if PROCESS_LIST == p {
        PROCESS_LIST = (*p).next;
        return;
    }
    let mut cur = PROCESS_LIST;
    while !cur.is_null() {
        let nxt = (*cur).next;
        if !nxt.is_null() && nxt == p {
            (*cur).next = (*p).next;
            return;
        }
        cur = (*cur).next;
    }
}

/// Cria um processo userland (Ring 3) com uma stack de usuario dada.
/// Monta na stack um frame de iretq para `enter_userland_regs()`:
///   [rsp]=entry  [rsp+8]=CS 0x1B  [rsp+16]=RFLAGS 0x202
///   [rsp+24]=user_rsp  [rsp+32]=SS 0x23
/// `stack_top` e o topo da stack (o frame fica 40 bytes abaixo dele);
/// `user_rsp` e o RSP inicial do usuario (== stack_top, ou menor se o
/// carregador ELF ja empilhou argc/argv/auxv).
/// RFLAGS usa IF=1 (Fase 4: PIC remapeado, vetores 32+ validos).
/// `addrspace` e o espaco do processo (o chamador ja o criou e, se o
/// frame for escrito numa stack de usuario, ja esta sob o CR3 dele —
/// ver spawn_elf, que chama esta funcao dentro de `with_space`).
pub unsafe fn create_user_process_at(
    entry: usize,
    name: &str,
    stack_top: usize,
    stack_base: usize,
    stack_size: usize,
    addrspace: *mut crate::addrspace::AddrSpace,
) -> *mut PCB {
    // Stack de kernel ANTES do PCB: se a arena esgotou (0), falha
    // limpa sem criar o processo (Fase 1 item 4).
    let kstack = alloc_kernel_stack();
    if kstack == 0 {
        return core::ptr::null_mut();
    }
    let pcb = create_process();
    if pcb.is_null() {
        free_kernel_stack(kstack);
        return core::ptr::null_mut();
    }
    (*pcb).is_user = true;
    (*pcb).entry = entry;
    (*pcb).entered = false;
    (*pcb).addrspace = addrspace;
    (*pcb).user_stack_base = stack_base;
    (*pcb).user_stack_size = stack_size;
    (*pcb).kernel_stack_top = kstack;
    let n = core::cmp::min(name.len(), 63);
    core::ptr::copy_nonoverlapping(
        name.as_bytes().as_ptr(),
        core::ptr::addr_of_mut!((*pcb).name).cast::<u8>(),
        n,
    );
    (*pcb).name[n] = 0;

    let frame_rsp = stack_top - 40;
    let f = frame_rsp as *mut usize;
    f.write(entry); // RIP
    f.add(1).write(0x1B); // CS ring3 (0x18 | 3)
    f.add(2).write(0x202); // RFLAGS: IF=1
    f.add(3).write(stack_top); // RSP do usuario
    f.add(4).write(0x23); // SS ring3 (0x20 | 3)
    (*pcb).regs.rsp = frame_rsp;
    (*pcb).regs.rip = entry;
    (*pcb).regs.rflags = 0x202;
    (*pcb).regs.cs = 0x1B;
    (*pcb).regs.ss = 0x23;
    pcb
}

/// Cria um processo userland (Ring 3) cuja stack e a propria stack do
/// PCB (caso da Fase 3 / user_test).
pub unsafe fn create_user_process(entry: usize, name: &str) -> *mut PCB {
    // A stack do PCB ainda nao existe aqui (o PCB e alocado dentro de
    // create_user_process_at); por isso esta variante cria o PCB
    // primeiro e monta o frame na sua stack.
    // Stack de kernel ANTES do PCB (Fase 1 item 4): arena esgotada
    // (0) = falha limpa, sem criar o processo.
    let kstack = alloc_kernel_stack();
    if kstack == 0 {
        return core::ptr::null_mut();
    }
    let pcb = create_process();
    if pcb.is_null() {
        free_kernel_stack(kstack);
        return core::ptr::null_mut();
    }
    (*pcb).is_user = true;
    (*pcb).entry = entry;
    (*pcb).entered = false;
    // O user_test roda no espaco LEGADO (mapa identidade, imortal):
    // o codigo e a stack dele ficam DENTRO do kernel.
    (*pcb).addrspace = crate::addrspace::legacy_space();
    let stack_base = core::ptr::addr_of!((*pcb).stack) as usize;
    (*pcb).user_stack_base = stack_base;
    (*pcb).user_stack_size = STACK_SIZE;
    (*pcb).kernel_stack_top = kstack;
    let n = core::cmp::min(name.len(), 63);
    core::ptr::copy_nonoverlapping(
        name.as_bytes().as_ptr(),
        core::ptr::addr_of_mut!((*pcb).name).cast::<u8>(),
        n,
    );
    (*pcb).name[n] = 0;
    let top = (stack_base + STACK_SIZE) & !15usize;
    let frame_rsp = top - 40;
    let f = frame_rsp as *mut usize;
    f.write(entry);
    f.add(1).write(0x1B);
    f.add(2).write(0x202);
    f.add(3).write(top);
    f.add(4).write(0x23);
    (*pcb).regs.rsp = frame_rsp;
    (*pcb).regs.rip = entry;
    (*pcb).regs.rflags = 0x202;
    (*pcb).regs.cs = 0x1B;
    (*pcb).regs.ss = 0x23;
    pcb
}

/// fork(): clona o processo user atual.
/// `frame` e o frame da syscall (syscall.rs) e `ret_ctx` sao os 5
/// valores do frame de interrupcao da CPU (RIP/CS/RFLAGS/RSP/SS) que
/// ficam logo acima do frame (offset 128). O filho recebe um iretq
/// frame proprio apontando para o retorno da syscall (RIP apos o
/// `int 0x80`) e rax=0; o pai recebe o pid do filho. O filho entra
/// via `switch_to_user_first` (iretq), nunca via `context_switch`
/// (que faria `ret` para codigo user em Ring 0). `child_rsp`:
/// Some(stack) quando o chamador e clone() e passou a stack do filho
/// (a2) — o musl passa o argumento de __clone nela ([RSP] do filho =
/// arg; fn vai em r9). Sem isso o filho lia o "arg" da copia da stack
/// do pai (o endereco de retorno p/ posix_spawn) e o child() do
/// posix_spawn faultava em *(arg+0x98) (attr NULL). None = fork/vfork
/// normal (o RSP do filho e o MESMO do pai — a stack do filho esta no
/// mesmo VA, com o conteudo copiado).
/// `share_addrspace`: false = fork (copia total do espaco — ver
/// addrspace_fork_copy); true = thread real (CLONE_VM — compartilha
/// o espaco do pai, refcount). Retorna o pid do filho, ou 0 em falha.
pub unsafe fn fork_current(
    frame: &crate::syscall::Frame,
    ret_ctx: &[usize; 5],
    child_rsp: Option<usize>,
    share_addrspace: bool,
    share_fds: bool,
) -> usize {
    let parent = current_pcb();
    if parent.is_null() || !(*parent).is_user {
        return 0;
    }
    let child = create_process();
    if child.is_null() {
        return 0;
    }
    // Stack de kernel ANTES da copia do espaco (Fase 1 item 4): se a
    // arena esgotou (0), o filho morre antes de nascer, sem nada p/
    // desfazer (a copia cara nem comecou).
    let kstack = alloc_kernel_stack();
    if kstack == 0 {
        remove_process(child);
        return 0;
    }
    // Espaco de endereco (Fase 1 do roadmap): fork COPIA o espaco do
    // pai (cada processo com o seu; stack, heap e arena ficam no MESMO
    // VA no filho, com o conteudo copiado — ponteiros de stack herdados
    // continuam validos SEM rebase, e o filho nao ve mais a memoria do
    // pai). Thread (CLONE_VM) COMPARTILHA o espaco do pai (refcount).
    // Falha de copia (OOM) = o filho morre antes de nascer (PCB
    // removido — a copia vem ANTES de qualquer refcount compartilhado,
    // p/ a falha ser limpa).
    let space = if share_addrspace {
        crate::addrspace::addrspace_share((*parent).addrspace)
    } else {
        crate::addrspace::addrspace_fork_copy((*parent).addrspace)
    };
    if space.is_null() {
        free_kernel_stack(kstack);
        remove_process(child);
        return 0;
    }
    (*child).addrspace = space;
    (*child).is_user = true;
    (*child).ppid = (*parent).pid;
    (*child).tgid = (*child).pid; // fork: novo grupo de threads
    (*child).entry = (*parent).entry;
    (*child).entered = false;
    (*child).brk_base = (*parent).brk_base;
    (*child).brk_end = (*parent).brk_end;
    // Slot ET_DYN: o filho compartilha a imagem do pai (+1 ref).
    // Sem isso, o exit do filho liberaria o slot do pai e o proximo
    // ET_DYN sobrescreveria o pai vivo. O execve do filho libera a
    // sua ref apos carregar a imagem nova (ver execve_load).
    (*child).dyn_base = (*parent).dyn_base;
    if (*child).dyn_base != 0 {
        crate::compat::linux::elf::dyn_slot_share((*child).dyn_base);
    }
    (*child).fs_base = (*parent).fs_base;
    // FPU/SSE: o filho herda o estado do pai. O pai esta rodando, entao
    // salva o estado vivo antes de copiar (sem isso o filho nasceria
    // com o estado da ultima desescalada do pai). Threads (fork_thread)
    // passam por aqui e ganham area propria — cada thread HotSpot tem
    // o seu estado, sem vazar p/ a outra.
    fpu_save(parent);
    (*child).fpu = (*parent).fpu;
    (*child).fpu_ok = (*parent).fpu_ok;
    // Herança POSIX do fork (Fase 2 item 9 — antes não copiava nada
    // disto e o filho nascia com tudo zerado): handlers de sinais e
    // máscara, grupo, nice, limites, pdeathsig, subreaper, dumpable,
    // no_new_privs e altstack. NÃO herdam: sinais pendentes (o filho
    // nasce sem nenhum), timers/alarm (zerados no create_process) nem
    // tempos de CPU (zerados).
    (*child).sig_handlers = (*parent).sig_handlers;
    (*child).sig_mask = (*parent).sig_mask;
    (*child).pgid = (*parent).pgid;
    // Identidades POSIX (Fase 8 item 30): o fork herda uid/gid/sid
    // do pai (como o Linux — so o execve mexe neles, via setuid).
    (*child).uid = (*parent).uid;
    (*child).euid = (*parent).euid;
    (*child).suid = (*parent).suid;
    (*child).gid = (*parent).gid;
    (*child).egid = (*parent).egid;
    (*child).sgid = (*parent).sgid;
    (*child).sid = (*parent).sid;
    (*child).nice = (*parent).nice;
    (*child).rlimits = (*parent).rlimits;
    (*child).pdeathsig = (*parent).pdeathsig;
    // child_subreaper NAO herda (Linux: so o prctl PR_SET_CHILD_
    // SUBREAPER marca um processo; o filho nasce com false). Herdar
    // faria TODO descendente do init virar subreaper e o orfao
    // seria re-parentado p/ o ancestral mais proximo (ex.: o
    // inittest) em vez do init — a danca do orfao do item 28
    // falhava: o neto (pid 20) nunca chegava no waitpid do init.
    (*child).dumpable = (*parent).dumpable;
    (*child).no_new_privs = (*parent).no_new_privs;
    // Seguranca (Fase 8 item 34): capabilities, keepcaps e seccomp
    // herdam (como o Linux); namespaces sao compartilhados (+1 ref
    // em cada — o unshare/clone com NEWUTS/NEWNS troca depois, em
    // do_fork_linux_ns).
    (*child).cap_effective = (*parent).cap_effective;
    (*child).cap_permitted = (*parent).cap_permitted;
    (*child).cap_inheritable = (*parent).cap_inheritable;
    (*child).cap_bounding = (*parent).cap_bounding;
    (*child).keep_caps = (*parent).keep_caps;
    (*child).seccomp_mode = (*parent).seccomp_mode;
    (*child).seccomp_filter = (*parent).seccomp_filter.clone();
    (*child).uts_ns = crate::namespaces::share_uts((*parent).uts_ns);
    (*child).mount_ns = crate::namespaces::share_mount((*parent).mount_ns);
    (*child).altstack_base = (*parent).altstack_base;
    (*child).altstack_size = (*parent).altstack_size;
    (*child).altstack_flags = (*parent).altstack_flags;
    (*child).cwd = (*parent).cwd;
    (*child).cwd_len = (*parent).cwd_len;
    // /proc (Fase 6 item 29): o filho nasce com a imagem do pai —
    // cmdline, segmentos do maps e interpretador sao os mesmos ate
    // o execve (que os sobrescreve). start_ms NAO copia: o fork
    // cria um processo novo e o create_process() la em cima ja
    // marcou o instante do fork.
    (*child).cmdline = (*parent).cmdline;
    (*child).cmdline_len = (*parent).cmdline_len;
    (*child).segs = (*parent).segs;
    (*child).nsegs = (*parent).nsegs;
    (*child).isegs = (*parent).isegs;
    (*child).nisegs = (*parent).nisegs;
    (*child).interp_path = (*parent).interp_path;
    (*child).interp_len = (*parent).interp_len;

    // Tabela de FDs (CLONE_FILES, 2026-12-10): com `share_fds` o filho
    // aponta p/ a MESMA tabela do pai (+1 ref) — um fd aberto depois
    // do clone por qualquer thread do grupo aparece p/ todas (e o que
    // o wakeup do GMainContext do GLib exige: o eventfd criado na
    // thread do RunLoop e escrito pela main pelo numero). Sem ele
    // (fork), o filho ganha uma COPIA da tabela (a semantica antiga,
    // via `fdtable_fork_copy`). A tabela vazia que o `create_process`
    // deu ao filho e liberada nos dois casos (nunca teve entradas).
    fdtable_release((*child).fds);
    if share_fds {
        (*child).fds = (*parent).fds;
        fdtable_share((*child).fds);
    } else {
        let t = fdtable_fork_copy((*parent).fds);
        if t.is_null() {
            // OOM na copia da tabela: desfaz o filho (mesmo padrao do
            // `space.is_null()` acima; solta a ref do espaco ja
            // atribuido p/ nao vazar o AddrSpace).
            crate::addrspace::addrspace_release((*child).addrspace);
            (*child).addrspace = core::ptr::null_mut();
            free_kernel_stack(kstack);
            remove_process(child);
            return 0;        }
        (*child).fds = t;
    }
    let n = 63;
    core::ptr::copy_nonoverlapping(
        core::ptr::addr_of!((*parent).name).cast::<u8>(),
        core::ptr::addr_of_mut!((*child).name).cast::<u8>(),
        n,
    );
    // Stack do filho: MESMO VA do pai (0x04000000, 8 MB) — no fork a
    // copia do espaco ja copiou o conteudo da stack p/ o mesmo
    // endereco virtual; na thread o espaco e compartilhado e a stack e
    // a do pai. Nao ha copia de stack nem rebase de ponteiros (ver
    // addrspace_fork_copy e o comentario no campo `addrspace` do PCB).
    (*child).user_stack_base = crate::addrspace::USER_STACK_VA;
    (*child).user_stack_size = crate::addrspace::USER_STACK_SIZE;
    (*child).kernel_stack_top = kstack;
    // Tid no TLS do filho (fork, nao thread): o struct pthread do
    // filho e uma COPIA do do pai (tid = pid do pai, velho). O
    // escalonador NAO reescreve mais o tid a cada switch-in (ver
    // scheduler — o rewrite era p/ o TLS compartilhado, que nao existe
    // mais); escreve o pid do filho em FS:0x30 UMA VEZ, sob o CR3 do
    // filho (a stack/heap dele so existem nas tabelas dele). O musl
    // nao muda o tid depois do fork (o execve zera o FS de qualquer
    // forma). Na thread o espaco e compartilhado e o pai escreve o tid
    // via CLONE_PARENT_SETTID (visivel ao filho).
    if !share_addrspace && (*child).fs_base != 0 {
        let tid_addr = (*child).fs_base + 0x30;
        if crate::syscall::user_range_ok(tid_addr, 4) {
            let child_pid = (*child).pid;
            crate::addrspace::with_space((*child).addrspace, || {
                unsafe {
                    *(tid_addr as *mut u32) = child_pid as u32;
                }
            });
        }
    }
    // RSP do filho: clone() com stack (a2) usa a stack passada — o
    // filho do musl comeca nela (pop %rdi = arg; call *%r9 = fn).
    // A stack do filho fica no espaco copiado/compartilhado (ex.: o
    // topo do frame do posix_spawn, na arena do pai) e o pai fica
    // bloqueado no read do error-pipe ate o filho dar execve, entao o
    // pai nao destroi o frame antes do filho ler os args. fork()/vfork()
    // sem stack usam o MESMO RSP do pai (a stack do filho esta no
    // mesmo VA, com o conteudo copiado — sem translacao).
    let child_rsp = match child_rsp {
        Some(rsp) => rsp,
        None => ret_ctx[3],
    };
    // Frame de iretq 40 bytes abaixo do RSP do filho (area livre).
    // Escrito SOB O CR3 DO FILHO: a stack do filho so existe nas
    // tabelas dele (copia) — escrever sob o CR3 do pai escreveria na
    // stack do PAI. `with_space` troca o CR3, escreve e restaura (sem
    // ceder a CPU). Na thread o espaco e o mesmo do pai (no-op).
    let frame_rsp = child_rsp - 40;
    crate::addrspace::with_space((*child).addrspace, || {
        let f = frame_rsp as *mut usize;
        f.write(ret_ctx[0]); // RIP (apos o int 0x80)
        f.add(1).write(0x1B);
        f.add(2).write(ret_ctx[2]); // RFLAGS do pai
        f.add(3).write(child_rsp);
        f.add(4).write(0x23);
    });
    // Registradores do filho: copia do frame da syscall, rax=0.
    (*child).regs.rax = 0;
    (*child).regs.rbx = frame.rbx;
    (*child).regs.rcx = frame.rcx;
    (*child).regs.rdx = frame.rdx;
    (*child).regs.rdi = frame.rdi;
    (*child).regs.rsi = frame.rsi;
    (*child).regs.rbp = frame.rbp;
    (*child).regs.rsp = frame_rsp;
    (*child).regs.r8 = frame.r8;
    (*child).regs.r9 = frame.r9;
    (*child).regs.r10 = frame.r10;
    (*child).regs.r11 = frame.r11;
    (*child).regs.r12 = frame.r12;
    (*child).regs.r13 = frame.r13;
    (*child).regs.r14 = frame.r14;
    (*child).regs.r15 = frame.r15;
    (*child).regs.rip = ret_ctx[0];
    (*child).regs.rflags = ret_ctx[2];
    (*child).regs.cs = 0x1B;
    (*child).regs.ss = 0x23;
    (*child).pid
}

/// Cria uma thread real (clone CLONE_VM, ex.: pthread_create do musl).
/// Reaproveita `fork_current` com espaco COMPARTILHADO (refcount) e
/// ajusta o que e especifico de thread:
/// - TLS: fs_base = `tls` (CLONE_SETTLS), nao o do pai — cada thread
///   tem seu struct pthread (o pai escreve o tid via
///   CLONE_PARENT_SETTID, visivel a thread porque o espaco e o mesmo).
/// - tgid = tgid do pai (getpid da thread = pid do lider).
/// - CLONE_PARENT_SETTID: escreve o tid da thread em *parent_tidptr.
/// - CLONE_CHILD_CLEARTID: guarda `child_tidptr` p/ o exit zerar
///   (o pthread_join espera via futex nesse endereco).
/// - A stack e a passada (a2): o filho do musl retorna da syscall e
///   o wrapper `__clone` faz pop %rdi (arg) + call *%r9 (fn).
/// - CLONE_FILES (0x400): a thread compartilha a tabela de FDs do pai
///   (mesma tabela, refcount) — sem a flag, ganha uma copia (ver
///   `fork_current`). O brk e compartilhado via o lider do grupo (ver
///   do_brk).
pub unsafe fn fork_thread(
    frame: &crate::syscall::Frame,
    ret_ctx: &[usize; 5],
    child_stack: Option<usize>,
    tls: usize,
    parent_tidptr: usize,
    child_tidptr: usize,
    flags: usize,
) -> usize {
    const CLONE_SETTLS: usize = 0x80000;
    const CLONE_PARENT_SETTID: usize = 0x100000;
    const CLONE_CHILD_CLEARTID: usize = 0x200000;
    const CLONE_FILES: usize = 0x400;
    let parent = current_pcb();
    if parent.is_null() || !(*parent).is_user {
        return 0;
    }
    let parent_tgid = (*parent).tgid;
    // CLONE_FILES (2026-12-10): com a flag, a thread compartilha a
    // tabela de FDs do pai (mesma tabela, refcount) — sem ela, ganha
    // uma copia (o clone cru sem CLONE_FILES, ex.: o `clonemini`).
    let pid = fork_current(frame, ret_ctx, child_stack, true, flags & CLONE_FILES != 0);
    if pid == 0 {
        return 0;
    }
    let child = find_pid(pid);
    if child.is_null() {
        return 0;
    }
    if flags & CLONE_SETTLS != 0 && tls != 0 {
        // TLS da thread: o musl passa TP_ADJ(new) em `tls`, mas o
        // valor observado (0x10944770, heap, zerado) NAO e o struct
        // pthread — o struct de verdade esta no mapa da stack, em
        // `ptid - 0x30` (tid fica em FS:0x30 no musl x86-64; o struct
        // tem self/dtv/canary/tid=pid validos la). Sem isso o FS da
        // thread aponta p/ memoria zerada e o primeiro acesso a
        // pthread_setspecific faultava (EXC vec=14 cr2=lixo,
        // 2026-12-04). Derivar de ptid e o caminho robusto aqui.
        let mut fs = tls;
        if parent_tidptr != 0 && parent_tidptr >= 0x30 {
            let cand = parent_tidptr - 0x30;
            if crate::syscall::user_range_ok(cand, 8) {
                let self_ptr = unsafe { *(cand as *const usize) };
                if self_ptr == cand {
                    fs = cand;
                }
            }
        }
        (*child).fs_base = fs;
    }
    (*child).tgid = parent_tgid;
    if flags & CLONE_CHILD_CLEARTID != 0 {
        (*child).clear_tid = child_tidptr;
    }
    if flags & CLONE_PARENT_SETTID != 0 && parent_tidptr != 0 {
        if crate::syscall::user_range_ok(parent_tidptr, 4) {
            *(parent_tidptr as *mut u32) = pid as u32;
        }
    }
    pid
}

/// Reap de filho zombie (waitpid): retorna (pid, exit_code) ou None.
/// O reap LIBERA o processo morto (Fase 1 item 4 do roadmap): devolve
/// a stack de kernel p/ a lista de livres e libera o PCB p/ o heap.
/// Seguro aqui: o zombie nunca mais e escalonado (sai da lista no
/// remove) e ninguem guarda o ponteiro dele — `children`/`parent`
/// nunca sao lidos (so escritos na criacao; o `children` do pai e
/// limpo abaixo por higiene). Sem isso, cada processo que saia vazava
/// ~6 KB de PCB do heap de 1 MB + 16 KB de stack da arena de 256.
/// Zombies sem pai vivo (orfaos) nao sao reapados por ninguem e o PCB
/// deles vaza (mesmo comportamento do Unix classico — o init reapa;
/// aqui nao ha init reaper ainda). O AddrSpace deles NAO vaza: o
/// reaper (`reaper_run`, no scheduler) o destroi.
/// Re-parent de órfãos quando um processo morre (Fase 2 item 9).
/// Para cada filho vivo de `dying_pid`:
/// - se o filho tem pdeathsig, enfileira o sinal nele (o pai morreu);
/// - o filho é re-parentado p/ o ancestral subreaper vivo mais
///   próximo (prctl PR_SET_CHILD_SUBREAPER); sem subreaper, o ppid
///   continua apontando p/ o morto — o reaper de órfãos do scheduler
///   libera o zombie dele depois (fecha o débito do item 4).
pub unsafe fn reparent_children(dying_pid: usize) {
    let dying = find_pid(dying_pid);
    if dying.is_null() {
        return;
    }
    let grandparent = (*dying).ppid;
    let mut c = PROCESS_LIST;
    while !c.is_null() {
        if (*c).ppid == dying_pid && (*c).pid != dying_pid {
            if (*c).pdeathsig != 0 {
                // SI_USER (0): o sinal veio da morte do pai.
                queue_signal(c, (*c).pdeathsig as usize, 0, dying_pid as i32, 0, 0);
            }
            // Sobe a partir do avô (o pai morrendo não conta).
            let mut new_parent = 0usize;
            let mut anc = find_pid(grandparent);
            let mut guard = 0;
            while !anc.is_null() && guard < 64 {
                guard += 1;
                if (*anc).child_subreaper {
                    new_parent = (*anc).pid;
                    break;
                }
                let ppid = (*anc).ppid;
                if ppid == 0 || ppid == (*anc).pid {
                    break;
                }
                anc = find_pid(ppid);
            }
            if new_parent != 0 {
                (*c).ppid = new_parent;
            }
        }
        c = (*c).next;
    }
}
pub unsafe fn free_zombie(p: *mut PCB) {
    let kstack = (*p).kernel_stack_top;
    // Acumula o tempo de CPU do filho no pai (RUSAGE_CHILDREN).
    let parent = find_pid((*p).ppid);
    if !parent.is_null() {
        (*parent).cutime_ticks = (*parent)
            .cutime_ticks
            .wrapping_add((*p).utime_ticks)
            .wrapping_add((*p).cutime_ticks);
        (*parent).cstime_ticks = (*parent)
            .cstime_ticks
            .wrapping_add((*p).stime_ticks)
            .wrapping_add((*p).cstime_ticks);
    }
    // Limpa o `children` do pai, se apontava p/ este PCB.
    let mut q = PROCESS_LIST;
    while !q.is_null() {
        if (*q).children == p {
            (*q).children = core::ptr::null_mut();
        }
        q = (*q).next;
    }
    remove_process(p);
    free_kernel_stack(kstack);
    // PCB alocado com alloc_zeroed(Layout::new::<PCB>()) em
    // create_process — devolve com o mesmo layout.
    alloc::alloc::dealloc(p as *mut u8, Layout::new::<PCB>());
}

/// Reapa um filho zombie do `parent_pid` que case com o filtro:
/// `pid == usize::MAX` = qualquer filho; senao, o pid exato (ou, se
/// `pgid_match` for true, qualquer filho do grupo `pid`). Devolve
/// (pid, exit_code, exit_sig). Usado pelo waitid (o reap_child
/// simples so reapa o primeiro zombie).
pub unsafe fn reap_child_match(
    parent_pid: usize,
    pid: usize,
    pgid_match: bool,
) -> Option<(usize, usize, usize)> {
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        let ok = (*p).ppid == parent_pid
            && (*p).state == ProcState::Zombie
            && (pid == usize::MAX
                || (!pgid_match && (*p).pid == pid)
                || (pgid_match && (*p).pgid == pid));
        if ok {
            let cpid = (*p).pid;
            let code = (*p).exit_code;
            let sig = (*p).exit_sig;
            free_zombie(p);
            return Some((cpid, code, sig));
        }
        p = (*p).next;
    }
    None
}

pub unsafe fn reap_child(parent_pid: usize) -> Option<(usize, usize)> {
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        if (*p).ppid == parent_pid && (*p).state == ProcState::Zombie {
            let pid = (*p).pid;
            // Status no formato do waitpid: sinal que matou (low byte)
            // ou exit_code<<8 (saída normal). Ver PCB.exit_sig.
            let status = if (*p).exit_sig != 0 {
                (*p).exit_sig
            } else {
                (*p).exit_code << 8
            };
            free_zombie(p);
            return Some((pid, status));
        }
        p = (*p).next;
    }
    None
}

/// Housekeeping de sinais + órfãos, rodada no início de cada
/// `scheduler_inner` (Fase 2 item 9):
/// - processo parado com SIGCONT pendente: acorda (limpa `stopped` e
///   os bits SIGCONT/SIGSTOP pendentes — o SIGCONT descarta o SIGSTOP);
/// - processo parado com SIGKILL pendente: mata (o parado não tem
///   ponto de entrega — ninguém o escalona p/ morrer sozinho);
/// - zombie cujo pai não existe mais (morreu sem reapar): libera o
///   PCB — fecha o débito do item 4 ("zombies órfãos não são
///   reapados"). Zombie com pai vivo NÃO é tocado: o pai ainda vai
///   ler o status no waitpid.
unsafe fn signal_housekeeping() {
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        let next = (*p).next; // kill/free pode remover `p` da lista
        if (*p).stopped {
            // Parado com SIGKILL ou SIGCONT pendente: acorda — o
            // processo morre/retoma no próximo ponto de entrega
            // (retorno de syscall/IRQ ou loop bloqueante). Não matar
            // aqui: o housekeeping roda dentro do scheduler, que pode
            // estar em contexto de IRQ (limpeza de fds/espaço aqui
            // arriscaria deadlock com locks de syscall em andamento).
            if (*p).sig_pending & ((1u64 << 8) | (1u64 << 17)) != 0 {
                (*p).stopped = false;
                (*p).sig_pending &= !((1u64 << 17) | (1u64 << 18));
            }
        } else if (*p).state == ProcState::Zombie {
            let parent = find_pid((*p).ppid);
            if parent.is_null() || (*parent).state == ProcState::Zombie {
                free_zombie(p);
            }
        }
        p = next;
    }
}

/// Ha algum filho (vivo ou zombie) do pid dado?
pub unsafe fn has_child(parent_pid: usize) -> bool {
    let mut p = PROCESS_LIST;
    while !p.is_null() {
        if (*p).ppid == parent_pid && (*p).pid != parent_pid {
            return true;
        }
        p = (*p).next;
    }
    false
}

/// Escalonador round-robin (cooperativo nos yields + preemptivo por
/// timer, Fase 1 item 3 do roadmap).
///
/// O `scheduler()` (wrapper, logo abaixo) envolve o corpo com o
/// contador de preempção: a troca em si roda com a preempção
/// desabilitada (defesa contra reentrância por IRQ — o IRQ só
/// preempta em Ring 3, e o scheduler roda em Ring 0). O contador é
/// por PCB (na memória, não em registrador), então sobrevive ao
/// context switch: cada processo desabilita na entrada e reabilita
/// na saída da SUA chamada.
///
/// Seleciona o proximo processo RUNNING diferente do atual e faz a troca
/// de contexto. O `context_switch` salva o endereco de retorno do `call`
/// no PCB e RETORNA (push+ret) no proximo processo: quando o processo e
/// Round-robin de verdade: procura o próximo processo Running DEPOIS do
/// atual na lista (com wrap para o início), em vez de sempre o primeiro
/// elegível. O "primeiro elegível" fazia os processos do topo da lista
/// (os mais recentes — `create_process` faz prepend) monopolizarem a CPU
/// quando giram em `scheduler()` (ex.: `do_read` de socket bloqueante):
/// o servidor X (pid 4) travava no `yield` e nunca voltava, porque WM
/// (pid 5) e term (pid 6) ficavam se revezando no topo. Bug real,
/// encontrado 2026-12-03 23:52 ao depurar o servidor X11 mínimo.
/// Salva o frame da syscall Linux (estaticos globais em star.rs e
/// syscall_entry.asm) no PCB do processo dado. O escalonador chama
/// isto antes de trocar para outro processo, para que a syscall do
/// outro nao destrua o frame do processo atual (que pode estar
/// bloqueado numa syscall Linux, ex.: waitpid).
unsafe fn save_linux_frame(pcb: *mut PCB) {
    if pcb.is_null() {
        return;
    }
    core::ptr::copy_nonoverlapping(
        core::ptr::addr_of!(crate::compat::linux::star::linux_frame).cast::<u8>(),
        core::ptr::addr_of_mut!((*pcb).linux_frame).cast::<u8>(),
        16 * core::mem::size_of::<usize>(),
    );
    (*pcb).linux_user_rip = crate::compat::linux::star::linux_user_rip;
    (*pcb).linux_user_rflags = crate::compat::linux::star::linux_user_rflags;
    (*pcb).linux_user_rsp = crate::syscall::linux_user_rsp();
}

/// Restaura o frame da syscall Linux (estaticos globais) a partir do
/// PCB do processo dado. O escalonador chama isto ao trocar PARA um
/// processo, antes do context switch, para que ele retome a syscall
/// com os registradores certos.
unsafe fn restore_linux_frame(pcb: *mut PCB) {
    if pcb.is_null() {
        return;
    }
    core::ptr::copy_nonoverlapping(
        core::ptr::addr_of!((*pcb).linux_frame).cast::<u8>(),
        core::ptr::addr_of_mut!(crate::compat::linux::star::linux_frame).cast::<u8>(),
        16 * core::mem::size_of::<usize>(),
    );
    crate::compat::linux::star::linux_user_rip = (*pcb).linux_user_rip;
    crate::compat::linux::star::linux_user_rflags = (*pcb).linux_user_rflags;
    crate::syscall::set_linux_user_rsp((*pcb).linux_user_rsp);
}

/// Endereco alinhado em 16 da area FXSAVE do PCB.
unsafe fn fpu_area(pcb: *mut PCB) -> *mut u8 {
    let base = core::ptr::addr_of_mut!((*pcb).fpu) as usize;
    ((base + 15) & !15) as *mut u8
}

/// Salva FPU/SSE (x87 + XMM0-15 + MXCSR) do processo que sai da CPU.
/// Chamada no escalonador, antes da troca (ver scheduler_inner).
/// Caveat honesto: entre a saida do Ring 3 e este ponto o kernel ja
/// rodou codigo Rust, que pode usar XMM (memcpy) — o estado salvo
/// aqui pode ja estar parcialmente clobberado pelo kernel. Na pratica
/// o teste de FPU (userland/javatest.c) diz se basta: se ele falhar,
/// o save tem de descer p/ os stubs de entrada de syscall/IRQ, antes
/// de qualquer codigo Rust (o que o Linux faz com XSAVE na troca).
pub unsafe fn fpu_save(pcb: *mut PCB) {
    if pcb.is_null() {
        return;
    }
    core::arch::asm!("fxsave64 [{0}]", in(reg) fpu_area(pcb), options(nostack, preserves_flags));
    (*pcb).fpu_ok = true;
}

/// Restaura FPU/SSE do processo que entra. Processo novo (nunca salvo)
/// recebe o estado padrao: FCW 0x037F e MXCSR 0x1F80 (excecoes mascaradas).
pub unsafe fn fpu_restore(pcb: *mut PCB) {
    if pcb.is_null() {
        return;
    }
    if (*pcb).fpu_ok {
        core::arch::asm!("fxrstor64 [{0}]", in(reg) fpu_area(pcb), options(nostack, preserves_flags));
    } else {
        let mxcsr: u32 = 0x1F80;
        core::arch::asm!("fninit", "ldmxcsr [{0}]", in(reg) &mxcsr, options(nostack));
    }
}

/// Ponto de entrada do escalonador (ver o comentário no topo): o
/// wrapper desabilita a preempção na entrada e reabilita na saída.
pub unsafe fn scheduler() {
    preempt_disable();
    scheduler_inner();
    preempt_enable();
}

/// Reaper de espacos de endereco (Fase 1 item 4 do roadmap).
///
/// Quando o ultimo thread de um processo sai, `addrspace_release`
/// enfileira o espaco aqui em vez de destrui-lo na hora: destruir o
/// espaco do processo que esta saindo, com o CR3 dele ainda carregado,
/// e inseguro — o PML4 liberado poderia ser realocado e o proximo
/// page walk (ex.: numa IRQ) leria lixo como tabela. O reaper roda no
/// inicio do `scheduler_inner` (com a preempcao desabilitada) e so
/// destroi espacos cujo CR3 NAO e o atual (`space.cr3 != read_cr3()`):
/// o espaco do processo que acabou de morrer e pulado nessa rodada
/// (o CR3 dele ainda esta carregado) e destruido na proxima, ja sob o
/// CR3 de outro processo. Sem isso o espaco vazava para sempre (o brk
/// de 4 MB, a stack de 8 MB, os segmentos e a arena inteira por
/// processo morto — o vazamento de brk do roadmap).
const MAX_DEAD_SPACES: usize = 256;
static mut DEAD_SPACES: [(*mut crate::addrspace::AddrSpace, usize); MAX_DEAD_SPACES] =
    [(core::ptr::null_mut(), 0); MAX_DEAD_SPACES];
static mut DEAD_COUNT: usize = 0;
static mut REAPED_TOTAL: usize = 0;

/// Enfileira um espaco para o reaper destruir (refcount chegou a 0).
/// Chamado por `addrspace_release`. Se a fila estiver cheia, o espaco
/// vaza (com aviso no serial) — nao acontece na pratica: o reaper
/// roda a cada troca de contexto.
pub unsafe fn reaper_enqueue(space: *mut crate::addrspace::AddrSpace) {
    if space.is_null() {
        return;
    }
    if DEAD_COUNT < MAX_DEAD_SPACES {
        DEAD_SPACES[DEAD_COUNT] = (space, current_pid());
        DEAD_COUNT += 1;
    } else {
        crate::serial_write_str("[REAPER] fila cheia: espaco vazado\n");
    }
}

/// Destroi os espacos mortos cujo CR3 nao e o atual. Chamado no inicio
/// do `scheduler_inner` (preempcao desabilitada). Resumo a cada 16
/// destruicoes (frames livres) p/ o teste de estresse de memoria.
unsafe fn reaper_run() {
    let mut i = 0;
    while i < DEAD_COUNT {
        let (space, _owner) = DEAD_SPACES[i];
        if space.is_null() || (*space).legacy {
            // Slot vazio ou legado (nunca destruido): remove da fila.
            DEAD_SPACES[i] = DEAD_SPACES[DEAD_COUNT - 1];
            DEAD_COUNT -= 1;
            continue;
        }
        if (*space).cr3 == crate::addrspace::read_cr3() {
            // CR3 deste espaco ainda carregado (o processo que morreu
            // ainda e o atual — o scheduler ainda nao trocou): pula
            // nesta rodada; a proxima troca resolve.
            i += 1;
            continue;
        }
        crate::addrspace::addrspace_destroy(space);
        REAPED_TOTAL += 1;
        DEAD_SPACES[i] = DEAD_SPACES[DEAD_COUNT - 1];
        DEAD_COUNT -= 1;
        // Resumo na 1a destruicao e a cada 16 (frames livres): a 1a
        // serve de linha de base p/ o teste de estresse (o boot gera
        // poucos destroys — sem ela, o primeiro resumo so apareceria
        // no meio da corrida e nao haveria base pre-teste).
        if REAPED_TOTAL == 1 || REAPED_TOTAL % 16 == 0 {
            crate::serial_write_str("[REAPER] destruidos=");
            crate::serial_write_num(REAPED_TOTAL);
            crate::serial_write_str(" livres=");
            crate::serial_write_num(crate::addrspace::frame_free_count());
            crate::serial_write_str(" na_fila=");
            crate::serial_write_num(DEAD_COUNT);
            crate::serial_write_str("\n");
        }
    }
}

/// Corpo do escalonador: seleciona o próximo processo RUNNING e faz
/// a troca de contexto.
unsafe fn scheduler_inner() {
    let cur_pcb = current_pcb();
    if cur_pcb.is_null() {
        return;
    }
    // Reaper (Fase 1 item 4): destroi os espacos dos processos que
    // morreram desde a ultima troca (so os cujo CR3 nao e o atual).
    reaper_run();
    // Housekeeping de sinais + órfãos (Fase 2 item 9): acorda/mata
    // parados com SIGCONT/SIGKILL e libera zombies sem pai.
    signal_housekeeping();
    check_alarms();
    // MLFQ (PR #86 do TipOS, adaptado): contabiliza o processo que
    // está saindo e escolhe o próximo pelo menor nível (maior
    // prioridade), com round-robin entre os empatados.
    let now = crate::drivers::pit::now_ms();
    // Contabilidade do processo que sai (só user — thread de kernel
    // não tem quantum e fica no nível 0):
    // - esgotou o quantum 2x seguidas → desce um nível;
    // - cedeu antes de esgotar (yield voluntario/bloqueio) → sobe.
    // (MLFQ suave, regressao A/B 2026-12-13: no ORRA nao ha
    // estado Bloqueado, todo processo vivo e yield-loop de
    // nivel 0; rebaixar numa rajada so — ou exigir slice/4 p/
    // recuperar — deixava fvwm3/X atras dos yield-loops p/
    // sempre sob TCG. Hog puro nunca cede: acumula strikes,
    // afunda e fica embaixo.)
    // last_run_ms == 0 = nunca rodou (sem conta).
    if (*cur_pcb).is_user && (*cur_pcb).last_run_ms != 0 {
        let ran = now.wrapping_sub((*cur_pcb).last_run_ms);
        let slice = sched_slice_ms((*cur_pcb).prio);
        if ran >= slice {
            (*cur_pcb).sched_strikes = (*cur_pcb).sched_strikes.saturating_add(1);
            if (*cur_pcb).sched_strikes >= 2 {
                (*cur_pcb).sched_strikes = 0;
                if (*cur_pcb).prio + 1 < SCHED_LEVELS {
                    (*cur_pcb).prio += 1;
                }
            }
        } else {
            (*cur_pcb).sched_strikes = 0;
            if (*cur_pcb).prio > 0 {
                (*cur_pcb).prio -= 1;
            }
        }
    }
    // Escolha: menor nível efetivo entre os Running, mantendo o
    // round-robin dos empatados (começa depois do atual e dá a
    // volta). O envelhecimento entra na mesma passada: quem está
    // parado há mais de SCHED_AGING_MS é tratado como nível 0.
    let mut next: *mut PCB = core::ptr::null_mut();
    let mut next_prio = u8::MAX;
    let mut p = (*cur_pcb).next;
    let mut pass = 0;
    loop {
        while !p.is_null() && (pass == 0 || p != cur_pcb) {
            if (*p).pid != CURRENT_PID
                && (*p).state == ProcState::Running
                && !(*p).stopped
            {
                // Thread de kernel (kpoll) nao compete em prio 0 com
                // o desktop: nivel efetivo 1 (input ainda <= quantum).
                let mut pr = if (*p).is_user { (*p).prio } else { 1 };
                if (*p).last_run_ms != 0
                    && now.wrapping_sub((*p).last_run_ms) > SCHED_AGING_MS
                {
                    pr = 0;
                }
                if pr < next_prio {
                    next_prio = pr;
                    next = p;
                }
            }
            p = (*p).next;
        }
        if pass == 1 {
            break;
        }
        pass = 1;
        p = PROCESS_LIST;
    }
    if next.is_null() {
        return; // só o atual está Running; permanece em idle
    }
    (*next).prio = next_prio; // aplica o envelhecimento
    (*next).last_run_ms = now;

    // Atende o pedido de reescalonamento (Fase 1 item 3): qualquer
    // troca — cooperativa ou preemptiva — satisfaz o NEED_RESCHED,
    // então limpa a flag aqui. Se outro quantum expirar durante a
    // troca, o IRQ0 a marca de novo. E recarrega o quantum do
    // próximo processo com o quantum do seu nível (MLFQ, 10/20/40
    // ms): cada rodada na CPU começa com o quantum cheio do nível
    // (um processo que cedeu cedo não perde o resto do quantum —
    // comportamento padrão de round-robin).
    NEED_RESCHED.store(false, core::sync::atomic::Ordering::Relaxed);
    (*next).ticks_left = sched_slice_ms((*next).prio) as u32;

    // Frame da syscall Linux por processo (ver o comentario no PCB):
    // salva o frame global (do processo atual, que esta numa syscall
    // Linux e pode ter bloqueado) no PCB dele e restaura o do proximo
    // processo, ANTES da troca. Sem isso, a syscall do proximo
    // processo sobrescreveria o frame global e o processo atual
    // voltaria com registradores errados (crash do X apos o waitpid
    // do xkbcomp, 2026-12-04).
    unsafe {
        save_linux_frame(cur_pcb);
        restore_linux_frame(next);
        // FPU/SSE por processo (bloqueador 4 do Minecraft): salva o
        // estado do processo que sai e restaura o do que entra, ANTES
        // da troca (context_switch ou switch_to_user_first). Sem isto,
        // XMM de um processo vazava p/ o outro.
        fpu_save(cur_pcb);
        fpu_restore(next);
    }

    // Verificacao GLOBAL dos snapshots (2026-12-04): a cada troca, confere
    // o frame de retorno (topo, 40 bytes) de TODOS os processos user com
    // snapshot valido — nao so do proximo. Assim a corrupcao e pega no
    // PRIMEIRO scheduler() apos acontecer, e o `cur` da vez e o processo
    // que acabou de rodar (o culpado). Sem isso, so se detecta quando o
    // processo corrompido volta a CPU (tarde demais p/ saber quem foi).
    {
        let mut p = PROCESS_LIST;
        while !p.is_null() {
            if (*p).is_user && (*p).entered && (*p).frame_snap_valid && (*p).kernel_stack_top != 0
                && p != cur_pcb
            {
                let top = (*p).kernel_stack_top;
                let live = (top - 40) as *const usize;
                let mut diff = false;
                let mut i = 0;
                while i < 5 {
                    if *live.add(i) != (*p).frame_snap[i] {
                        diff = true;
                        break;
                    }
                    i += 1;
                }
                if diff {
                    crate::serial_write_str("FRAME-CORRUPT-ALL pid=");
                    crate::serial_write_num((*p).pid);
                    crate::serial_write_str(" apos cur=");
                    crate::serial_write_num(CURRENT_PID);
                    crate::serial_write_str("\n snap:");
                    let mut j = 0;
                    while j < 5 {
                        crate::serial_write_str(" 0x");
                        crate::serial_write_hex((*p).frame_snap[j]);
                        j += 1;
                    }
                    crate::serial_write_str("\n live:");
                    let mut k = 0;
                    while k < 5 {
                        crate::serial_write_str(" 0x");
                        crate::serial_write_hex(*live.add(k));
                        k += 1;
                    }
                    crate::serial_write_str("\n");
                    // Extensao do zeramento: desce ate achar o 1o qword
                    // nao-zero (o zeramento pode comecar abaixo da arena
                    // de stacks, na cauda da arena anon — o tamanho
                    // denuncia o escritor) e sobe do topo idem.
                    let arena_lo = 0x0700_0000usize;
                    let arena_hi = 0x0801_0000usize;
                    let mut lo = top;
                    while lo > arena_lo {
                        if *(lo as *const usize).sub(1) != 0 {
                            break;
                        }
                        lo -= 8;
                    }
                    let mut hi = top;
                    while hi < arena_hi {
                        if *(hi as *const usize) != 0 {
                            break;
                        }
                        hi += 8;
                    }
                    crate::serial_write_str(" zero-range [0x");
                    crate::serial_write_hex(lo);
                    crate::serial_write_str(" .. 0x");
                    crate::serial_write_hex(hi);
                    crate::serial_write_str(") abaixo:");
                    let mut m = 0;
                    while m < 4 && lo - (m + 1) * 8 >= arena_lo {
                        crate::serial_write_str(" 0x");
                        crate::serial_write_hex(*(lo as *const usize).sub(m + 1));
                        m += 1;
                    }
                    crate::serial_write_str(" acima:");
                    let mut n = 0;
                    while n < 4 && hi + n * 8 < arena_hi {
                        crate::serial_write_str(" 0x");
                        crate::serial_write_hex(*(hi as *const usize).add(n));
                        n += 1;
                    }
                    crate::serial_write_str("\n");
                    crate::compat::linux::syscalls::dump_syscall_ring();
                    sched_trace_dump();
                    loop {
                        core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
                    }
                }
            }
            p = (*p).next;
        }
    }

    // Canarios das stacks de kernel (item 7 do roadmap): a cada
    // troca, confere o canario de TODOS os processos user. O
    // transbordo pode ter acontecido ha varias trocas (quem escreveu
    // foi outro processo rodando depois) — por isso a verificacao e
    // global, como a do frame-snap, e nao so do processo atual. O
    // canario pega o transbordo que saltou por cima da pagina de
    // guarda (um unico frame gigante, > 4 KB); a guarda pega o resto.
    {
        let mut p = PROCESS_LIST;
        while !p.is_null() {
            if (*p).is_user && (*p).kernel_stack_top != 0 && !kstack_canary_ok(p) {
                kstack_canary_fail(p);
            }
            p = (*p).next;
        }
    }

    // Snapshot do frame de retorno da syscall do processo atual
    // (switch-out) + verificacao do frame do proximo (switch-in):
    // enquanto um processo user esta fora da CPU, o topo da stack de
    // kernel dele (Frame + frame da CPU, 168 bytes) NAO pode mudar.
    // Se mudou, algum outro contexto escreveu na stack dele e o
    // `iretq` de retorno vai pular p/ lixo (crash EXC vec=6 rip=0x0
    // do pid 5 no xstart). O snapshot so vale p/ processo ja entrado
    // (entered): na 1a entrada nao ha frame ainda.
    if (*cur_pcb).is_user && (*cur_pcb).entered && (*cur_pcb).kernel_stack_top != 0 {
        let top = (*cur_pcb).kernel_stack_top;
        core::ptr::copy_nonoverlapping(
            (top - 40) as *const usize,
            core::ptr::addr_of_mut!((*cur_pcb).frame_snap).cast::<usize>(),
            5,
        );
        (*cur_pcb).frame_snap_valid = true;
    }
    if (*next).is_user && (*next).entered && (*next).frame_snap_valid && (*next).kernel_stack_top != 0 {
        let top = (*next).kernel_stack_top;
        let live = (top - 40) as *const usize;
        let mut diff = false;
        let mut i = 0;
        while i < 5 {
            if *live.add(i) != (*next).frame_snap[i] {
                diff = true;
                break;
            }
            i += 1;
        }
        if diff {
            crate::serial_write_str("FRAME-CORRUPT pid=");
            crate::serial_write_num((*next).pid);
            crate::serial_write_str(" cur=");
            crate::serial_write_num(CURRENT_PID);
            crate::serial_write_str("\n snap:");
            let mut j = 0;
            while j < 5 {
                crate::serial_write_str(" 0x");
                crate::serial_write_hex((*next).frame_snap[j]);
                j += 1;
            }
            crate::serial_write_str("\n live:");
            let mut k = 0;
            while k < 5 {
                crate::serial_write_str(" 0x");
                crate::serial_write_hex(*live.add(k));
                k += 1;
            }
            crate::serial_write_str("\n");
            sched_trace_dump();
            loop {
                core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
            }
        }
    }

    // Guarda de depuracao (crash EXC vec=6 rip=0x0, 2026-12-04): trocar
    // para um processo com regs.rip==0 faz o context_switch dar `ret`
    // para o endereco 0 em Ring 0. Se disparar, o log mostra quem e.
    // (O guarda de rip nao disparou no repro 2026-12-04 — o crash vem
    // depois da troca, no retorno; por isso o trace registra tambem o
    // regs.rsp do proximo, para checar o `mov rsp, r11` do switch.)
    if (*next).regs.rip == 0 {
        crate::serial_write_str("SCHED-BAD-RIP cur=");
        crate::serial_write_num(CURRENT_PID);
        crate::serial_write_str(" next=");
        crate::serial_write_num((*next).pid);
        crate::serial_write_str(" entered=");
        crate::serial_write_num((*next).entered as usize);
        crate::serial_write_str(" is_user=");
        crate::serial_write_num((*next).is_user as usize);
        crate::serial_write_str("\n");
        sched_trace_dump();
        loop {
            unsafe {
                core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
            }
        }
    }
    sched_trace_record(
        CURRENT_PID,
        (*next).pid,
        (*next).regs.rip,
        (*cur_pcb).regs.rip,
        (*next).regs.rsp,
    );

    // Atualiza o PID atual para o do proximo processo antes do switch.
    CURRENT_PID = (*next).pid;

    // Troca de espaco de endereco (Fase 1 do roadmap): carrega o CR3
    // do proximo processo ANTES de restaurar os registradores dele /
    // entrar em Ring 3. Threads de kernel (addrspace nulo) mantem o
    // CR3 atual. O CR3 do processo atual fica guardado no PCB dele
    // (campo `addrspace` — o PML4 nao muda, so o CR3 ativo). A metade
    // do kernel e identica em todos os espacos, entao o codigo do
    // scheduler continua valido sob o CR3 novo.
    if (*next).is_user {
        let next_cr3 = crate::addrspace::space_cr3((*next).addrspace);
        if next_cr3 != 0 && next_cr3 != crate::addrspace::read_cr3() {
            crate::addrspace::load_cr3(next_cr3);
        }
    }

    if (*next).is_user {
        // Cada processo user tem a sua stack de kernel: a TSS rsp0 e o
        // stub `syscall` (STAR) passam a usa-la. Sem isso, dois users
        // em syscall colidiriam na mesma stack de IRQ.
        crate::tss::set_kernel_stack((*next).kernel_stack_top);
        crate::compat::linux::star::set_linux_stack((*next).kernel_stack_top);
        // TLS do processo (arch_prctl SET_FS): o FS_BASE e por
        // processo; sem reprogramar aqui, um processo herdaria o TLS
        // do anterior (o musl do BusyBox leria errno/TLS errado).
        crate::compat::linux::star::set_fs_base((*next).fs_base);
        // (O rewrite do tid do musl em FS:0x30 a cada switch-in MORREU
        // aqui: ele existia porque o fork compartilhava o TLS do pai
        // com o filho (um so espaco de endereco). Com espacos separados
        // cada processo tem a SUA copia do struct pthread, e o fork
        // escreve o pid do filho em FS:0x30 uma vez (ver fork_current);
        // na thread o pai escreve via CLONE_PARENT_SETTID, visivel
        // porque o espaco e compartilhado. Reescrever a cada switch-in
        // era um workaround — e escrever no TLS de outro processo sob o
        // CR3 errado seria corrupcao.)
        if !(*next).entered {
            // Primeira entrada: iretq (nunca `ret` para codigo user).
            // Primeira entrada: iretq (nunca `ret` para codigo user).
            // O `switch_to_user_first` salva o contexto do processo
            // atual com rip = endereco apos o call (ver abaixo): quando
            // o processo atual for escalonado de volta via
            // `context_switch`, ele "retorna" para o `return` logo
            // abaixo — e NAO para um trap de unreachable. Por isso a
            // funcao e declarada como retornavel (sem `-> !`): se
            // fosse `-> !`, o compilador poria um `int3` apos o call e
            // o processo retomado cairia nele (#BP vec=3 — bug da
            // Fase 5, shell/fork).
            (*next).entered = true;
            switch_to_user_first(
                &mut (*cur_pcb).regs as *mut Regs,
                &(*next).regs as *const Regs,
            );
            // Ponto de retomada do processo atual (ver comentario
            // acima): na ida, nunca se chega aqui (o switch entra em
            // Ring 3 via iretq); na volta, retorna do scheduler para
            // quem o chamou (do_yield/do_read/do_waitpid).
            return;
        }
    }

    // context_switch e definido em context_switch.asm.
    // rdi = &PCB atual (campo `regs`), rsi = &PCB proximo (campo `regs`).
    context_switch(
        &mut (*cur_pcb).regs as *mut Regs,
        &(*next).regs as *const Regs,
    );
}

// Context switch em assembly (src/kernel/context_switch.asm).
extern "C" {
    fn context_switch(cur: *mut Regs, next: *const Regs);
    fn enter_userland_regs(regs: *const Regs) -> !;
    // Sem `-> !` de proposito: o `switch_to_user_first` salva o
    // rip do processo atual como o endereco apos o call (o `return`
    // do scheduler) — ver o comentario no scheduler. Declarar `-> !`
    // faria o compilador emitir `int3` ali e o processo retomado
    // cairia no trap (#BP).
    fn switch_to_user_first(cur: *mut Regs, next: *const Regs);
}

/// Entrada no Ring 3 via iretq, restaurando os registradores do PCB
/// (context_switch.asm). Nunca retorna.
pub unsafe fn enter_userland(pcb: *mut PCB) -> ! {
    (*pcb).entered = true;
    // A partir daqui o scheduler esta ativo (ha userland rodando);
    // e seguro ceder a CPU (ex.: vq_wait do virtio-gpu).
    SCHED_ACTIVE = true;
    if (*pcb).is_user && (*pcb).kernel_stack_top != 0 {
        crate::tss::set_kernel_stack((*pcb).kernel_stack_top);
        crate::compat::linux::star::set_linux_stack((*pcb).kernel_stack_top);
    }
    // Espaco de endereco do primeiro processo (Fase 1): ativa o CR3
    // dele antes do iretq (o kmain roda sob o CR3 do bootstrap).
    crate::addrspace::activate((*pcb).addrspace);
    // FPU limpa p/ o primeiro processo user (fninit + MXCSR padrao).
    fpu_restore(pcb);
    enter_userland_regs(&(*pcb).regs as *const Regs)
}

/// Espaco de endereco do processo ATUAL (nulo p/ threads de kernel).
/// Usado pelos wrappers de arena/memfd (anon.rs) e pelo do_mmap.
pub unsafe fn current_addrspace() -> *mut crate::addrspace::AddrSpace {
    let pcb = current_pcb();
    if pcb.is_null() {
        return core::ptr::null_mut();
    }
    (*pcb).addrspace
}
