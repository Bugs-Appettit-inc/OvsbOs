//! pty minimo (/dev/ptmx + /dev/pts/N) para o terminal st (Fase 6).
//!
//! Um pty e um par de endpoints de socket cruzados (como o pipe):
//! o que o master escreve aparece no read do slave e vice-versa.
//! Reutiliza `socket::create` / `finish_connect` / `read_from` /
//! `write_to` / `peer_alive` — nao ha ring buffer proprio aqui.
//!
//! Fluxo do musl `openpty()` (usado pelo st):
//! 1. `posix_openpt` -> open("/dev/ptmx") -> fd master (pty_create).
//! 2. `unlockpt` -> ioctl TIOCSPTLCK(0) -> 0 (no-op).
//! 3. `ptsname` -> ioctl TIOCGPTN -> numero N -> "/dev/pts/N".
//! 4. open("/dev/pts/N") -> fd slave.
//! O filho (shell) faz setsid + TIOCSCTTY no slave + dup p/ 0/1/2.
//! TCGETS/TCSETS no slave devolvem um termios padrao (o ash so
//! precisa que nao falhem; a disciplina de linha real e do TTY).
//!
//! **Caminho do Codigo:** `src/kernel/pty.rs`
//! **Depende de:** [socket.rs](socket.rs) (endpoints)
//! **E dependencia de:** [syscalls.rs](../compat/linux/syscalls.rs)
//!   (open /dev/ptmx, /dev/pts/N, ioctls) e
//!   [syscall.rs](syscall.rs) (read/write bloqueante).

use spin::Mutex;

pub const MAX_PTYS: usize = 8;

#[derive(Clone, Copy)]
struct Pty {
    used: bool,
    master_ep: usize,
    slave_ep: usize,
    // Tamanho da janela (linhas, colunas): o st poe via TIOCSWINSZ
    // no master (ttyresize) e o shell le via TIOCGWINSZ no slave.
    // Padrao 24x80 (o que o ioctl do slave devolvia fixo antes).
    rows: u16,
    cols: u16,
    // c_oflag do termios do slave (output processing). Padrao
    // OPOST|ONLCR (0x3): o `\n` que o ash escreve vira `\r\n` no
    // master, e o st (emulador de terminal) volta a coluna 0 — sem
    // isso o cursor desce mas nao volta, e a saida sai deslocada
    // p/ a direita (bug 2026-12-04, print desktop-input-3).
    // O TCSETS do slave atualiza; o TCGETS devolve.
    oflag: u32,
    // c_lflag do termios do slave (ISIG|ICANON|ECHO|...). Padrao
    // 0xA3B (o que o TCGETS do slave ja reportava fixo): ISIG
    // ligado, entao o VINTR gera sinal. O TCSETS do slave atualiza
    // (antes o lflag era descartado no TCSETS e o TCGETS devolvia
    // o fixo — o ash nao conseguia desligar o ISIG no pty).
    lflag: u32,
    // VINTR (c_cc[0]) do termios do slave. Padrao 0x03 (Ctrl-C).
    // O TCSETS do slave atualiza; o TCGETS devolve.
    vintr: u8,
    // c_iflag do termios do slave (input processing). Padrao
    // BRKINT|ICRNL|IXON (0x500) — o que o TCGETS reporta. O ICRNL
    // (0x100) traduz CR -> NL na entrada: o st manda '\r' quando
    // o usuario aperta Enter, e sem a traducao o `fgets` (que
    // espera '\n') nunca retorna — o login travava no "Password: "
    // (bug 2026-12-07, item 30). O TCSETS do slave atualiza.
    iflag: u32,
    // Grupo de processos em primeiro plano do pty (job control,
    // Fase 2 item 10 — mesmo modelo do console em tty.rs). 0 =
    // nenhum registrado: o grupo do chamador e o primeiro plano.
    fg_pgrp: usize,
    // Referencias ao master (fork/dup/SCM_RIGHTS compartilham o
    // fd): o pty so e destruido quando a ULTIMA some. Sem isso o
    // close(master) do filho (herdado do fork) destruia o pty
    // inteiro — fg_pgrp, lflag e vintr sumiam enquanto o pai
    // ainda segurava o master — e o 0x03 escrito depois era
    // descartado sem sinal (o vintrtest do item 32 falhava mesmo
    // com fg=64 registrado; o TIOCGPGRP devolvia 64 pelo fallback
    // p/ current_pgid(), nao por registro). Mesmo modelo do
    // refcount de socket (socket::add_ref/destroy).
    master_refs: usize,
}

impl Pty {
    const fn empty() -> Self {
        Pty {
            used: false,
            master_ep: usize::MAX,
            slave_ep: usize::MAX,
            rows: 24,
            cols: 80,
            oflag: 0x3, // OPOST|ONLCR
            iflag: 0x500, // BRKINT|ICRNL|IXON
            lflag: 0xA3B, // ISIG|ICANON|ECHO|... (ver campo)
            vintr: 0x03, // Ctrl-C
            fg_pgrp: 0, // nenhum grupo registrado
            master_refs: 0,
        }
    }
}

static PTYS: Mutex<[Pty; MAX_PTYS]> = Mutex::new([Pty::empty(); MAX_PTYS]);
static NEXT_NUM: Mutex<u8> = Mutex::new(0);

/// Cria um par pty (master + slave). Retorna (master_ep, slave_ep, num).
/// O numero e sequencial (0..); reusa o menor livre quando acaba.
pub fn pty_create() -> Option<(usize, usize, u8)> {
    let master = crate::socket::create()?;
    let slave = match crate::socket::create() {
        Some(e) => e,
        None => {
            crate::socket::destroy(master);
            return None;
        }
    };
    crate::socket::finish_connect(master, slave);
    let mut ptys = PTYS.lock();
    // Aloca o primeiro slot livre; o numero e o indice do slot.
    for (i, p) in ptys.iter_mut().enumerate() {
        if !p.used {
            *p = Pty {
                used: true,
                master_ep: master,
                slave_ep: slave,
                rows: 24,
                cols: 80,
                oflag: 0x3, // OPOST|ONLCR
                iflag: 0x500, // BRKINT|ICRNL|IXON
                lflag: 0xA3B, // ISIG|ICANON|ECHO|... (ver campo)
                vintr: 0x03, // Ctrl-C
                fg_pgrp: 0, // nenhum grupo registrado
                master_refs: 1, // o fd master do criador
            };
            let num = i as u8;
            *NEXT_NUM.lock() = (i as u8 + 1) % MAX_PTYS as u8;
            return Some((master, slave, num));
        }
    }
    crate::socket::destroy(master);
    crate::socket::destroy(slave);
    None
}

/// Endpoint slave de um pty pelo numero (p/ open("/dev/pts/N")).
pub fn pty_slave_ep(num: u8) -> Option<usize> {
    let ptys = PTYS.lock();
    if (num as usize) < MAX_PTYS && ptys[num as usize].used {
        return Some(ptys[num as usize].slave_ep);
    }
    None
}

/// Numero do pty dado o endpoint master (p/ TIOCGPTN).
pub fn pty_num_for_master(master_ep: usize) -> Option<u8> {
    let ptys = PTYS.lock();
    for (i, p) in ptys.iter().enumerate() {
        if p.used && p.master_ep == master_ep {
            return Some(i as u8);
        }
    }
    None
}

/// Numero do pty dado o endpoint slave (p/ o readlink de
/// /proc/<pid>/fd/N, Fase 6 item 29).
pub fn pty_num_for_slave(slave_ep: usize) -> Option<u8> {
    let ptys = PTYS.lock();
    for (i, p) in ptys.iter().enumerate() {
        if p.used && p.slave_ep == slave_ep {
            return Some(i as u8);
        }
    }
    None
}

/// Tamanho da janela (linhas, colunas) de um pty, dado qualquer um
/// dos endpoints. Default 24x80 se o pty nao existir.
pub fn pty_winsize(ep: usize) -> (u16, u16) {
    let ptys = PTYS.lock();
    for p in ptys.iter() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            return (p.rows, p.cols);
        }
    }
    (24, 80)
}

/// Poe o tamanho da janela (linhas, colunas) de um pty, dado qualquer
/// um dos endpoints. O st poe via TIOCSWINSZ no master.
pub fn pty_set_winsize(ep: usize, rows: u16, cols: u16) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            p.rows = rows;
            p.cols = cols;
            return;
        }
    }
}

/// c_oflag do termios do slave de um pty, dado qualquer um dos
/// endpoints. Default OPOST|ONLCR (0x3) se o pty nao existir.
pub fn pty_oflag(ep: usize) -> u32 {
    let ptys = PTYS.lock();
    for p in ptys.iter() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            return p.oflag;
        }
    }
    0x3
}

/// Poe o c_oflag do termios do slave (via TCSETS no slave).
pub fn pty_set_oflag(ep: usize, oflag: u32) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            p.oflag = oflag;
            return;
        }
    }
}

/// c_iflag do termios do slave de um pty, dado qualquer um dos
/// endpoints. Default BRKINT|ICRNL|IXON (0x500) se o pty nao existir.
pub fn pty_iflag(ep: usize) -> u32 {
    let ptys = PTYS.lock();
    for p in ptys.iter() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            return p.iflag;
        }
    }
    0x500
}

/// Poe o c_iflag do termios do slave (via TCSETS no slave).
pub fn pty_set_iflag(ep: usize, iflag: u32) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            p.iflag = iflag;
            return;
        }
    }
}

/// c_lflag do termios do slave de um pty, dado qualquer um dos
/// endpoints. Default 0xA3B (ISIG|ICANON|ECHO|...) se o pty nao existir.
pub fn pty_lflag(ep: usize) -> u32 {
    let ptys = PTYS.lock();
    for p in ptys.iter() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            return p.lflag;
        }
    }
    0xA3B
}

/// Poe o c_lflag do termios do slave (via TCSETS no slave).
pub fn pty_set_lflag(ep: usize, lflag: u32) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            p.lflag = lflag;
            return;
        }
    }
}

/// VINTR (c_cc[0]) do termios do slave, dado qualquer um dos
/// endpoints. Default 0x03 (Ctrl-C) se o pty nao existir.
pub fn pty_vintr(ep: usize) -> u8 {
    let ptys = PTYS.lock();
    for p in ptys.iter() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            return p.vintr;
        }
    }
    0x03
}

/// Poe o VINTR do termios do slave (via TCSETS no slave).
pub fn pty_set_vintr(ep: usize, vintr: u8) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            p.vintr = vintr;
            return;
        }
    }
}

/// Filtra a entrada do master p/ o slave (VINTR + ICRNL), em blocos
/// de ate 512 bytes (o buffer `out` tem 512; o do_write chama em
/// blocos de 512). Devolve os bytes validos em `out`:
/// - ISIG ligado (lflag & 0x1) e byte == VINTR: SIGINT p/ o grupo
///   em primeiro plano do pty (deliver_to_pgid) e o byte e
///   DESCARTADO — nao entra na fila de entrada do slave. E o que
///   faz o Ctrl-C do st/harness matar o programa em primeiro plano
///   (antes o 0x03 ficava parado na fila e nada destravava — o
///   toolstest nao le o stdin, entao o byte nunca era consumido).
/// - ICRNL ligado: CR -> NL (mesmo comportamento de antes).
/// - ISIG desligado (modo raw, ex.: vim/nano): o byte passa como
///   dado — o programa le o 0x03 e trata ele mesmo.
/// Sem byte de sinal e sem ICRNL, e uma copia pura.
pub fn pty_filter_input(ep: usize, chunk: &[u8], out: &mut [u8; 512]) -> usize {
    let (lflag, vintr, icrnl) = {
        let ptys = PTYS.lock();
        let mut lflag = 0xA3Bu32;
        let mut vintr = 0x03u8;
        let mut icrnl = true;
        for p in ptys.iter() {
            if p.used && (p.master_ep == ep || p.slave_ep == ep) {
                lflag = p.lflag;
                vintr = p.vintr;
                icrnl = p.iflag & 0x100 != 0;
                break;
            }
        }
        (lflag, vintr, icrnl)
    };
    let isig = lflag & 0x1 != 0;
    let mut n = 0usize;
    for &b in chunk {
        if isig && b == vintr {
            // So sinaliza se ha grupo registrado e vivo (ver
            // pty_fg_pgrp_if_set): sem ele, o fallback seria o
            // grupo do st — o Ctrl-C mataria o terminal.
            if let Some(fg) = pty_fg_pgrp_if_set(ep) {
                unsafe {
                    crate::process::deliver_to_pgid(fg, 2, 0);
                }
            }
            continue;
        }
        if n >= 512 {
            break;
        }
        out[n] = if icrnl && b == b'\r' { b'\n' } else { b };
        n += 1;
    }
    n
}

/// true se a entrada do master deve traduzir CR -> NL (ICRNL,
/// 0x100, ligado por padrao no c_iflag).
pub fn pty_icrnl(ep: usize) -> bool {
    pty_iflag(ep) & 0x100 != 0
}

/// true se a saida do slave deve traduzir `\n` -> `\r\n` (ONLCR):
/// OPOST (0x1) e ONLCR (0x2) ligados no c_oflag.
pub fn pty_onlcr(ep: usize) -> bool {
    pty_oflag(ep) & 0x3 == 0x3
}

/// Grupo em primeiro plano do pty (TIOCGPGRP no slave): o registrado,
/// ou o grupo do chamador quando nao ha nenhum (ou o grupo morreu —
/// mesmo modelo do console em tty.rs).
pub fn pty_fg_pgrp(ep: usize) -> usize {
    if let Some(fg) = pty_fg_pgrp_if_set(ep) {
        return fg;
    }
    crate::process::current_pgid()
}

/// Grupo em primeiro plano REGISTRADO do pty (TIOCSPGRP/TIOCSCTTY),
/// se houver um vivo; 0 se nenhum foi registrado (ou morreu). O
/// VINTR usa este (e nao o pty_fg_pgrp): sem grupo registrado, o
/// fallback "grupo do chamador" seria o grupo de quem ESCREVE no
/// master (o st) — o Ctrl-C mataria o proprio terminal em vez do
/// programa em primeiro plano. Sem grupo, o byte e descartado sem
/// sinal (ainda nao ha sessao p/ sinalizar).
pub fn pty_fg_pgrp_if_set(ep: usize) -> Option<usize> {
    let ptys = PTYS.lock();
    for p in ptys.iter() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            if p.fg_pgrp != 0 && crate::process::pgid_alive(p.fg_pgrp) {
                return Some(p.fg_pgrp);
            }
            return None;
        }
    }
    None
}
pub fn pty_set_fg_pgrp(ep: usize, pgid: usize) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && (p.master_ep == ep || p.slave_ep == ep) {
            p.fg_pgrp = pgid;
            return;
        }
    }
}

/// Libera um pty (quando o master fecha). Destroi o endpoint master
/// e remove o pty da tabela (novos open de /dev/pts/N falham). O
/// endpoint slave NAO e destruido aqui: um slave ja aberto (no shell)
/// continua valido e ve EOF (peer morto) no read / EPIPE no write —
/// e o proprio close do slave que o destroi (ver fd_close).
/// Mais uma referencia ao master (fork/dup/dup2/SCM_RIGHTS
/// compartilham o fd — ver os mesmos pontos do socket::add_ref
/// em process.rs). Sem isso o primeiro close destruiria o pty.
pub fn pty_master_add_ref(master_ep: usize) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && p.master_ep == master_ep {
            p.master_refs = p.master_refs.saturating_add(1);
            return;
        }
    }
}

pub fn pty_destroy_by_master(master_ep: usize) {
    let mut ptys = PTYS.lock();
    for p in ptys.iter_mut() {
        if p.used && p.master_ep == master_ep {
            // Refcount: so destroi quando a ultima referencia
            // ao master fecha (o filho do fork fecha a copia
            // herdada e o pty do pai sobrevive — ver o campo
            // master_refs). O socket::destroy tambem e
            // refcounted, entao o endpoint so some junto.
            if p.master_refs > 1 {
                p.master_refs -= 1;
                return;
            }
            crate::socket::destroy(p.master_ep);
            *p = Pty::empty();
            return;
        }
    }
}
