// OvsbOS ORRA - Objetos de fd (Fase 2 item 9 do roadmap).
//
// eventfd(2)/timerfd(2)/signalfd(4)/inotify(7): fds que nao sao
// arquivos nem sockets — vivem numa tabela propria, referenciados
// pelo campo `sock` do FdEntry (indice do objeto) e pelo `kind`.
// O fork compartilha o objeto (refcount); o close solta a ref.
//
// Semantica (Linux):
// - eventfd: contador u64. write(8 bytes) soma; read(8 bytes) devolve
//   o contador e zera (modo semaphore: devolve 1 e decrementa 1).
//   Contador cheio (0xffffffffffffffff) no write -> EAGAIN.
// - timerfd: dispara no instante absoluto/relativo; read devolve o
//   numero de expiracoes (u64) e zera. Intervalo 0 = one-shot.
// - signalfd: read devolve struct signalfd_siginfo (128 bytes) do
//   primeiro sinal pendente cuja mascara cobre o sinal (o sinal tem
//   que estar bloqueado no processo — senao o kernel o entrega
//   normalmente e o signalfd nunca o ve). O sinal e consumido.
// - inotify: o FS do ORRA e estatico (initramfs) e o tmpfs nao
//   notifica — os watches nunca disparam eventos de conteudo. O que
//   existe de verdade: inotify_add_watch devolve um wd, e
//   inotify_rm_watch (ou o close) entrega IN_IGNORED p/ aquele wd.
//   E honesto: um watch que nunca dispara num FS sem escrita.

use crate::drivers::pit;
use crate::process;
use crate::syscall::user_range_ok;

pub const MAX_OBJ: usize = 64;
pub const MAX_WATCH: usize = 8;

pub const KIND_EVENTFD: u8 = 1;
pub const KIND_TIMERFD: u8 = 2;
pub const KIND_SIGNALFD: u8 = 3;
pub const KIND_INOTIFY: u8 = 4;

/// Evento IN_IGNORED (watch removido).
pub const IN_IGNORED: u32 = 0x0000_8000;
/// IN_CLOSE_WRITE etc. nao existem aqui (sem notificacao de conteudo).

#[derive(Clone, Copy)]
pub struct InotifyWatch {
    pub wd: i32,
    pub path: [u8; 64],
    pub len: usize,
    pub mask: u32,
}

impl InotifyWatch {
    const fn empty() -> Self {
        InotifyWatch {
            wd: 0,
            path: [0; 64],
            len: 0,
            mask: 0,
        }
    }
}

pub struct EvObj {
    pub kind: u8,
    pub refs: u16,
    /// eventfd: contador. timerfd: expiracoes acumuladas (nao lidas).
    pub val: u64,
    /// eventfd: EFD_SEMAPHORE (1) / EFD_NONBLOCK (0x800).
    /// timerfd/signalfd/inotify: flags de criacao (p/ fcntl F_GETFL).
    pub flags: u32,
    /// timerfd: intervalo entre expiracoes (ns), 0 = one-shot.
    pub it_interval_ns: u64,
    /// timerfd: proxima expiracao (ns desde o boot), 0 = desarmado.
    pub it_next_ns: u64,
    /// timerfd: clockid (0 = MONOTONIC, 1 = REALTIME — ambos sao o
    /// relogio do boot aqui; nao ha RTC).
    pub clockid: u32,
    /// signalfd: mascara de sinais (bit sig-1).
    pub mask: u64,
    /// inotify: watches ativos.
    pub watches: [InotifyWatch; MAX_WATCH],
    pub nwatch: usize,
    pub next_wd: i32,
    /// inotify: wds com IN_IGNORED pendente (fila de eventos).
    pub ignored: [i32; MAX_WATCH],
    pub nignored: usize,
}

impl EvObj {
    const fn empty() -> Self {
        EvObj {
            kind: 0,
            refs: 0,
            val: 0,
            flags: 0,
            it_interval_ns: 0,
            it_next_ns: 0,
            clockid: 0,
            mask: 0,
            watches: [InotifyWatch::empty(); MAX_WATCH],
            nwatch: 0,
            next_wd: 1,
            ignored: [0; MAX_WATCH],
            nignored: 0,
        }
    }
}

static mut OBJS: [EvObj; MAX_OBJ] = [const { EvObj::empty() }; MAX_OBJ];

/// Aloca um objeto do kind dado. Retorna o indice ou None (tabela cheia).
fn alloc(kind: u8) -> Option<usize> {
    unsafe {
        for i in 0..MAX_OBJ {
            if OBJS[i].kind == 0 {
                OBJS[i] = EvObj::empty();
                OBJS[i].kind = kind;
                OBJS[i].refs = 1;
                return Some(i);
            }
        }
    }
    None
}

/// Solta uma referencia (fork compartilha, close solta). Em 0, o
/// objeto volta p/ a tabela livre.
pub unsafe fn release(idx: usize) {
    if idx >= MAX_OBJ || OBJS[idx].kind == 0 {
        return;
    }
    if OBJS[idx].refs > 0 {
        OBJS[idx].refs -= 1;
    }
    if OBJS[idx].refs == 0 {
        OBJS[idx] = EvObj::empty();
    }
}

/// Adiciona uma referencia (fork/dup).
pub unsafe fn add_ref(idx: usize) {
    if idx < MAX_OBJ && OBJS[idx].kind != 0 {
        OBJS[idx].refs = OBJS[idx].refs.saturating_add(1);
    }
}

/// eventfd(initval, flags): EFD_SEMAPHORE=1, EFD_CLOEXEC=0x80000,
/// EFD_NONBLOCK=0x800.
pub fn eventfd_create(init: u64, flags: u32) -> Option<usize> {
    let idx = alloc(KIND_EVENTFD)?;
    unsafe {
        OBJS[idx].val = init;
        OBJS[idx].flags = flags;
    }
    Some(idx)
}

/// timerfd_create(clockid, flags): clockid 0 (MONOTONIC) ou 1
/// (REALTIME); outros -> EINVAL (o chamador valida).
pub fn timerfd_create(clockid: u32, flags: u32) -> Option<usize> {
    let idx = alloc(KIND_TIMERFD)?;
    unsafe {
        OBJS[idx].clockid = clockid;
        OBJS[idx].flags = flags;
    }
    Some(idx)
}

/// Le um timespec do usuario (16 bytes: sec i64, nsec i64).
fn read_timespec(ptr: usize) -> Option<(i64, i64)> {
    if !user_range_ok(ptr, 16) {
        return None;
    }
    unsafe {
        let sec = *(ptr as *const i64);
        let nsec = *((ptr + 8) as *const i64);
        Some((sec, nsec))
    }
}

/// timerfd_settime(fd, flags, new_value, old_value): new_value aponta
/// p/ struct itimerspec {it_interval (16), it_value (16)}. flags:
/// TFD_TIMER_ABSTIME=1 (it_value absoluto). Retorna 0 ou -errno.
pub fn timerfd_settime(idx: usize, flags: u32, new_ptr: usize, old_ptr: usize) -> i32 {
    if idx >= MAX_OBJ || unsafe { OBJS[idx].kind } != KIND_TIMERFD {
        return -9; // EBADF
    }
    if new_ptr != 0 {
        let (int_sec, int_nsec) = match read_timespec(new_ptr) {
            Some(t) => t,
            None => return -14, // EFAULT
        };
        let (val_sec, val_nsec) = match read_timespec(new_ptr + 16) {
            Some(t) => t,
            None => return -14,
        };
        if int_nsec < 0 || int_nsec >= 1_000_000_000 || val_nsec < 0 || val_nsec >= 1_000_000_000 {
            return -22; // EINVAL
        }
        if (int_sec < 0) || (val_sec < 0) {
            return -22;
        }
        let interval_ns = (int_sec as u64).saturating_mul(1_000_000_000)
            .saturating_add(int_nsec as u64);
        let value_ns = (val_sec as u64).saturating_mul(1_000_000_000)
            .saturating_add(val_nsec as u64);
        unsafe {
            // old_value: devolve o estado anterior (it_interval +
            // it_value restante), como o Linux.
            if old_ptr != 0 && user_range_ok(old_ptr, 32) {
                let now = pit::now_ns();
                let rem = if OBJS[idx].it_next_ns == 0 {
                    0
                } else if OBJS[idx].it_next_ns > now {
                    OBJS[idx].it_next_ns - now
                } else {
                    0
                };
                let int = OBJS[idx].it_interval_ns;
                *(old_ptr as *mut i64) = (int / 1_000_000_000) as i64;
                *((old_ptr + 8) as *mut i64) = (int % 1_000_000_000) as i64;
                *((old_ptr + 16) as *mut i64) = (rem / 1_000_000_000) as i64;
                *((old_ptr + 24) as *mut i64) = (rem % 1_000_000_000) as i64;
            }
            OBJS[idx].it_interval_ns = interval_ns;
            if value_ns == 0 {
                // it_value zero = desarma.
                OBJS[idx].it_next_ns = 0;
                OBJS[idx].val = 0;
            } else if flags & 1 != 0 {
                // ABSTIME: it_value e absoluto (ns desde o boot).
                OBJS[idx].it_next_ns = value_ns;
            } else {
                OBJS[idx].it_next_ns = pit::now_ns().saturating_add(value_ns);
            }
        }
    }
    0
}

/// timerfd_gettime(fd, curr_value): preenche struct itimerspec.
pub fn timerfd_gettime(idx: usize, ptr: usize) -> i32 {
    if idx >= MAX_OBJ || unsafe { OBJS[idx].kind } != KIND_TIMERFD {
        return -9;
    }
    if !user_range_ok(ptr, 32) {
        return -14;
    }
    unsafe {
        let now = pit::now_ns();
        let rem = if OBJS[idx].it_next_ns == 0 {
            0
        } else if OBJS[idx].it_next_ns > now {
            OBJS[idx].it_next_ns - now
        } else {
            0
        };
        let int = OBJS[idx].it_interval_ns;
        *(ptr as *mut i64) = (int / 1_000_000_000) as i64;
        *((ptr + 8) as *mut i64) = (int % 1_000_000_000) as i64;
        *((ptr + 16) as *mut i64) = (rem / 1_000_000_000) as i64;
        *((ptr + 24) as *mut i64) = (rem % 1_000_000_000) as i64;
    }
    0
}

/// Atualiza as expiracoes do timerfd (chamado por read/ready).
unsafe fn timerfd_update(idx: usize) {
    if OBJS[idx].kind != KIND_TIMERFD || OBJS[idx].it_next_ns == 0 {
        return;
    }
    let now = pit::now_ns();
    if now < OBJS[idx].it_next_ns {
        return;
    }
    if OBJS[idx].it_interval_ns == 0 {
        // One-shot: 1 expiracao e desarma.
        OBJS[idx].val = OBJS[idx].val.saturating_add(1);
        OBJS[idx].it_next_ns = 0;
    } else {
        let elapsed = now - OBJS[idx].it_next_ns;
        let n = elapsed / OBJS[idx].it_interval_ns + 1;
        OBJS[idx].val = OBJS[idx].val.saturating_add(n);
        OBJS[idx].it_next_ns += n * OBJS[idx].it_interval_ns;
    }
}

/// signalfd(mask): cria um signalfd com a mascara dada.
pub fn signalfd_create(mask: u64, flags: u32) -> Option<usize> {
    let idx = alloc(KIND_SIGNALFD)?;
    unsafe {
        OBJS[idx].mask = mask;
        OBJS[idx].flags = flags;
    }
    Some(idx)
}

/// Troca a mascara de um signalfd existente (signalfd4 com fd valido).
pub fn signalfd_setmask(idx: usize, mask: u64) -> i32 {
    if idx >= MAX_OBJ || unsafe { OBJS[idx].kind } != KIND_SIGNALFD {
        return -9;
    }
    unsafe {
        OBJS[idx].mask = mask;
    }
    0
}

/// inotify_init(flags).
pub fn inotify_init(flags: u32) -> Option<usize> {
    let idx = alloc(KIND_INOTIFY)?;
    unsafe {
        OBJS[idx].flags = flags;
    }
    Some(idx)
}

/// inotify_add_watch(fd, path, mask): devolve o wd (>= 1). O path e
/// so guardado p/ referencia (o FS nao notifica conteudo); o wd e
/// unico por instancia. Sem espaco p/ watches -> ENOSPC.
pub fn inotify_add_watch(idx: usize, path: &[u8], mask: u32) -> i32 {
    if idx >= MAX_OBJ || unsafe { OBJS[idx].kind } != KIND_INOTIFY {
        return -9;
    }
    unsafe {
        if OBJS[idx].nwatch >= MAX_WATCH {
            return -28; // ENOSPC
        }
        let wd = OBJS[idx].next_wd;
        OBJS[idx].next_wd += 1;
        let w = &mut OBJS[idx].watches[OBJS[idx].nwatch];
        let n = core::cmp::min(path.len(), 63);
        w.path[..n].copy_from_slice(&path[..n]);
        w.path[n] = 0;
        w.len = n;
        w.mask = mask;
        w.wd = wd;
        OBJS[idx].nwatch += 1;
        wd
    }
}

/// inotify_rm_watch(fd, wd): remove o watch e enfileira IN_IGNORED
/// p/ ele (o Linux entrega IN_IGNORED quando o watch e removido
/// explicitamente). wd inexistente -> EINVAL.
pub fn inotify_rm_watch(idx: usize, wd: i32) -> i32 {
    if idx >= MAX_OBJ || unsafe { OBJS[idx].kind } != KIND_INOTIFY {
        return -9;
    }
    unsafe {
        let mut pos: Option<usize> = None;
        for i in 0..OBJS[idx].nwatch {
            if OBJS[idx].watches[i].wd == wd {
                pos = Some(i);
                break;
            }
        }
        let pos = match pos {
            Some(p) => p,
            None => return -22, // EINVAL
        };
        OBJS[idx].watches[pos] = OBJS[idx].watches[OBJS[idx].nwatch - 1];
        OBJS[idx].nwatch -= 1;
        if OBJS[idx].nignored < MAX_WATCH {
            OBJS[idx].ignored[OBJS[idx].nignored] = wd;
            OBJS[idx].nignored += 1;
        }
        0
    }
}

/// Pronto p/ leitura? (poll/epoll: (leitura, escrita)).
/// eventfd: contador > 0. timerfd: expirou. signalfd: algum sinal da
/// mascara pendente (e bloqueado). inotify: IN_IGNORED pendente.
pub unsafe fn ready(idx: usize) -> (bool, bool) {
    if idx >= MAX_OBJ || OBJS[idx].kind == 0 {
        return (false, false);
    }
    match OBJS[idx].kind {
        KIND_EVENTFD => (OBJS[idx].val > 0, true),
        KIND_TIMERFD => {
            timerfd_update(idx);
            (OBJS[idx].val > 0, true)
        }
        KIND_SIGNALFD => {
            let pcb = process::current_pcb_pub();
            if pcb.is_null() {
                return (false, false);
            }
            // O sinal so aparece no signalfd se estiver bloqueado
            // (senao o kernel o entrega normalmente).
            let pend = (*pcb).sig_pending & (*pcb).sig_mask & OBJS[idx].mask;
            (pend != 0, false)
        }
        KIND_INOTIFY => (OBJS[idx].nignored > 0, true),
        _ => (false, false),
    }
}

/// Le do objeto. Retorna Ok(n) ou Err(errno negativo).
/// - eventfd: precisa de len >= 8; devolve o contador (8 bytes).
/// - timerfd: precisa de len >= 8; devolve expiracoes (8 bytes).
/// - signalfd: precisa de len >= 128; devolve struct signalfd_siginfo.
/// - inotify: devolve eventos IN_IGNORED pendentes (16 bytes cada).
/// Sem dado: Err(-11) EAGAIN (o chamador bloqueia se quiser).
pub unsafe fn read(idx: usize, buf: *mut u8, len: usize) -> Result<usize, i32> {
    if idx >= MAX_OBJ || OBJS[idx].kind == 0 {
        return Err(-9);
    }
    match OBJS[idx].kind {
        KIND_EVENTFD => {
            if len < 8 {
                return Err(-22);
            }
            if OBJS[idx].val == 0 {
                return Err(-11);
            }
            let v = OBJS[idx].val;
            if OBJS[idx].flags & 1 != 0 {
                // EFD_SEMAPHORE: le 1, decrementa 1.
                *(buf as *mut u64) = 1;
                OBJS[idx].val -= 1;
            } else {
                *(buf as *mut u64) = v;
                OBJS[idx].val = 0;
            }
            Ok(8)
        }
        KIND_TIMERFD => {
            if len < 8 {
                return Err(-22);
            }
            timerfd_update(idx);
            if OBJS[idx].val == 0 {
                return Err(-11);
            }
            *(buf as *mut u64) = OBJS[idx].val;
            OBJS[idx].val = 0;
            Ok(8)
        }
        KIND_SIGNALFD => {
            if len < 128 {
                return Err(-22);
            }
            let pcb = process::current_pcb_pub();
            if pcb.is_null() {
                return Err(-9);
            }
            let pend = (*pcb).sig_pending & (*pcb).sig_mask & OBJS[idx].mask;
            if pend == 0 {
                return Err(-11);
            }
            // Menor sinal pendente primeiro.
            let mut sig = 1usize;
            while sig <= 31 {
                if pend & (1u64 << (sig - 1)) != 0 {
                    break;
                }
                sig += 1;
            }
            if sig > 31 {
                return Err(-11);
            }
            let info = (*pcb).sig_info[sig];
            // Consome o sinal (como se tivesse sido entregue).
            (*pcb).sig_pending &= !(1u64 << (sig - 1));
            // struct signalfd_siginfo (128 bytes): ssi_signo@0,
            // ssi_errno@4, ssi_code@8, ssi_pid@12, ssi_uid@16,
            // ssi_fd@20, ssi_tid@24, ssi_band@28, ssi_overrun@32,
            // ssi_trapno@36, ssi_status@40, ssi_int@44, ssi_ptr@48,
            // ssi_utime@56, ssi_stime@64, ssi_addr@72.
            for i in 0..128 {
                *buf.add(i) = 0;
            }
            *(buf as *mut u32) = sig as u32;
            *((buf.add(4)) as *mut i32) = 0;
            *((buf.add(8)) as *mut i32) = info.code;
            *((buf.add(12)) as *mut u32) = info.pid as u32;
            *((buf.add(16)) as *mut u32) = 0; // uid (single-user)
            *((buf.add(72)) as *mut u64) = info.addr as u64;
            Ok(128)
        }
        KIND_INOTIFY => {
            if OBJS[idx].nignored == 0 {
                return Err(-11);
            }
            // struct inotify_event: wd@0, mask@4, cookie@8, len@12.
            let mut n = 0usize;
            while OBJS[idx].nignored > 0 && n + 16 <= len {
                let wd = OBJS[idx].ignored[0];
                // Desloca a fila.
                for i in 1..OBJS[idx].nignored {
                    OBJS[idx].ignored[i - 1] = OBJS[idx].ignored[i];
                }
                OBJS[idx].nignored -= 1;
                let ev = buf.add(n);
                *(ev as *mut i32) = wd;
                *((ev.add(4)) as *mut u32) = IN_IGNORED;
                *((ev.add(8)) as *mut u32) = 0;
                *((ev.add(12)) as *mut u32) = 0;
                n += 16;
            }
            Ok(n)
        }
        _ => Err(-9),
    }
}

/// Escreve no objeto. So eventfd aceita write (8 bytes, soma ao
/// contador). timerfd/signalfd/inotify: EINVAL.
pub unsafe fn write(idx: usize, buf: *const u8, len: usize) -> Result<usize, i32> {
    if idx >= MAX_OBJ || OBJS[idx].kind == 0 {
        return Err(-9);
    }
    match OBJS[idx].kind {
        KIND_EVENTFD => {
            if len < 8 {
                return Err(-22);
            }
            let v = *(buf as *const u64);
            // Contador maximo do Linux: 0xffffffffffffffff - 1.
            if v > 0xffff_ffff_ffff_fffe - OBJS[idx].val {
                return Err(-11); // EAGAIN: transbordaria
            }
            OBJS[idx].val += v;
            Ok(8)
        }
        _ => Err(-22),
    }
}

/// Flags de criacao do objeto (p/ fcntl F_GETFL: O_NONBLOCK).
pub unsafe fn get_flags(idx: usize) -> u32 {
    if idx < MAX_OBJ {
        OBJS[idx].flags
    } else {
        0
    }
}

/// Marca/desmarca O_NONBLOCK no objeto (fcntl F_SETFL).
pub unsafe fn set_nonblock(idx: usize, on: bool) {
    if idx < MAX_OBJ {
        if on {
            OBJS[idx].flags |= 0x800;
        } else {
            OBJS[idx].flags &= !0x800;
        }
    }
}