// OvsbOS ORRA - Sockets Unix (AF_UNIX, stream) em kernel (Fase 5).
//
// Transporte simples para o servidor X falar com os clientes (e para
// o shell/testes): cada endpoint tem um ring buffer de 4 KB e um peer.
// `socket()` cria um endpoint; `bind()` registra um caminho;
// `listen()` marca o endpoint como ouvinte; `connect()` procura o
// ouvinte pelo caminho e cria o par (endpoint aceito + endpoint do
// cliente); `accept()` bloqueia (yield) ate haver um cliente.
// `read`/`write` em fds de socket copiam pelo ring buffer do peer.
//
// Sem FS real: os caminhos vivem so nesta tabela (max 64 bytes).
// Sem `shutdown`/`poll` de escrita: write bloqueia (yield) ate haver
// espaco. Single-core cooperativo: tudo sob um `spin::Mutex`.
//
// **Caminho do Codigo:** `src/kernel/socket.rs`
// **Depende de:** [process.rs](process.rs.md) (scheduler p/ bloqueio)
// **E dependencia de:** [syscall.rs](syscall.rs.md) (socket/bind/
//   listen/accept/connect/read/write/poll)

use spin::Mutex;

use crate::process::FdEntry;

const MAX_ENDPOINTS: usize = 256;
const BUF_SIZE: usize = 4096;
const MAX_PATH: usize = 64;
/// Fila de accept por ouvinte. 16 (era 4): o desktop conecta varios
/// clientes quase ao mesmo tempo (fvwm + modulos + st) e com 4 a
/// 5a conexao ja era recusada (ECONNREFUSED) antes do X aceitar.
const MAX_PENDING: usize = 16;

#[derive(Clone, Copy)]
struct Endpoint {
    used: bool,
    /// Quantidade de fds referenciando este endpoint (dup compartilha).
    refs: u16,
    listener: bool,
    /// Datagrama (SOCK_DGRAM, Fase 8 item 30): sem conexao, com
    /// fronteira de mensagem. O /dev/log (syslog) usa datagrama: o
    /// musl faz socket(AF_UNIX, SOCK_DGRAM) + connect("/dev/log") +
    /// send(). Sem isso o syslog() caia no vazio (connect sem
    /// ouvinte stream) e nenhuma mensagem chegava ao syslogd.
    dgram: bool,
    /// Fila de comprimentos das mensagens pendentes (FIFO, ate 16):
    /// o ring `buf` guarda os bytes em sequencia e `msg_lens` diz
    /// onde cada mensagem termina. Sem ela o recv nao saberia a
    /// fronteira (datagrama != stream).
    msg_lens: [u16; 16],
    msg_head: usize,
    msg_count: usize,
    path: [u8; MAX_PATH],
    path_len: usize,
    /// PID do processo que fez o bind (0 = ninguem). Serve p/ o
    /// bind liberar um ouvinte velho cujo dono morreu (o X
    // respawnado precisa rebindar /tmp/.X11-unix/X0 depois que o X
    // anterior foi morto por SIGKILL — sem isso o endpoint fica
    // preso (refs>1 por um filho herdado) e o X novo morre com
    // "Cannot establish any listening sockets", em loop).
    owner: usize,
    /// PID que criou o endpoint (p/ o SO_PEERCRED: o dono do peer).
    creator: usize,
    peer: Option<usize>,
    buf: [u8; BUF_SIZE],
    head: usize,
    tail: usize,
    /// Fila de clientes esperando accept (endpoints do servidor).
    pending: [usize; MAX_PENDING],
    pending_count: usize,
    /// SO_PASSCRED (SOL_SOCKET=1, optname=16): com o flag, o recvmsg
    /// do dono anexa um cmsg SCM_CREDENTIALS com a credencial de quem
    /// enviou a ultima mensagem (ver `last_sender`).
    passcred: bool,
    /// Credencial (pid, uid, gid) de quem enviou a ultima mensagem
    /// p/ este endpoint (None = ninguem enviou ainda). Registrada no
    /// sendmsg do peer (ver `note_sender`).
    last_sender: Option<(u32, u32, u32)>,
    /// Fds recebidos por SCM_RIGHTS (sendmsg) e ainda nao entregues
    /// por recvmsg. Max 4 por endpoint (o tmux manda 1 por mensagem
    /// e drena logo). A entrega e em ordem FIFO, igual a dos dados.
    fds: [FdEntry; 4],
    fds_count: usize,
}

impl Endpoint {
    const fn empty() -> Self {
        Endpoint {
            used: false,
            refs: 0,
            listener: false,
            dgram: false,
            msg_lens: [0; 16],
            msg_head: 0,
            msg_count: 0,
            path: [0; MAX_PATH],
            path_len: 0,
            owner: 0,
            creator: 0,
            peer: None,
            buf: [0; BUF_SIZE],
            head: 0,
            tail: 0,
            pending: [0; MAX_PENDING],
            pending_count: 0,
            passcred: false,
            last_sender: None,
            fds: [FdEntry {
                kind: 0,
                sock: 0,
                spare: 0,
                off: 0,
            }; 4],
            fds_count: 0,
        }
    }

    fn available(&self) -> usize {
        (self.head + BUF_SIZE - self.tail) % BUF_SIZE
    }

    fn free_space(&self) -> usize {
        BUF_SIZE - 1 - self.available()
    }
}

static ENDPOINTS: Mutex<[Endpoint; MAX_ENDPOINTS]> = Mutex::new([Endpoint::empty(); MAX_ENDPOINTS]);

fn path_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x == y)
}

/// Censo de endpoints por categoria (diagnostico, Fase 10): (usados,
/// ouvintes, datagramas, stream com peer, stream sem peer nem ouvinte).
/// O "sem peer" inclui os endpoints do servidor esperando accept na
/// fila do ouvinte, os clientes ainda nao conectados e as pontas de
/// pipe cujo peer fechou — e onde um vazamento apareceria.
pub fn census() -> (usize, usize, usize, usize, usize) {
    let eps = ENDPOINTS.lock();
    let (mut used, mut listeners, mut dgram, mut peered, mut idle) = (0, 0, 0, 0, 0);
    for ep in eps.iter() {
        if !ep.used {
            continue;
        }
        used += 1;
        if ep.listener {
            listeners += 1;
        } else if ep.dgram {
            dgram += 1;
        } else if ep.peer.is_some() {
            peered += 1;
        } else {
            idle += 1;
        }
    }
    (used, listeners, dgram, peered, idle)
}

/// Quem segura sockets: uma linha por processo com >= 1 fd de socket
/// (pid, nome, nº de fds socket). Deduplica tabelas compartilhadas
/// (CLONE_FILES: a InputThread do X compartilha a tabela do Xfbdev —
/// sem isso o X contaria dobrado). Diagnostico (Fase 10): diz onde
/// estao os endpoints quando a tabela enche.
pub fn print_socket_holders() {
    let mut seen: [*mut crate::process::FdTable; 32] =
        [core::ptr::null_mut(); 32];
    let mut nseen = 0;
    let mut p = unsafe { crate::process::process_list_head() };
    while !p.is_null() {
        let fds = unsafe { (*p).fds };
        if !fds.is_null() {
            let mut dup = false;
            for i in 0..nseen {
                if seen[i] == fds {
                    dup = true;
                    break;
                }
            }
            if !dup {
                if nseen < 32 {
                    seen[nseen] = fds;
                    nseen += 1;
                }
                let mut n = 0;
                for fd in 0..crate::process::FD_TABLE_SIZE {
                    let e = unsafe { (*fds).entries[fd] };
                    if e.kind as usize == crate::process::FD_SOCKET
                        || e.kind as usize == crate::process::FD_INET
                    {
                        n += 1;
                    }
                }
                if n > 0 {
                    crate::serial_write_str("[SOCK] holder pid=");
                    crate::serial_write_num(unsafe { (*p).pid });
                    crate::serial_write_str(" ");
                    let name = unsafe { &(*p).name };
                    for b in name.iter() {
                        if *b == 0 {
                            break;
                        }
                        crate::serial_write_byte(*b);
                    }
                    crate::serial_write_str(" nsock=");
                    crate::serial_write_num(n);
                    crate::serial_write_str("\n");
                }
            }
        }
        p = unsafe { (*p).next };
    }
}

/// Imprime o censo no serial (uma linha). Chamado nos caminhos de
/// falha, com o lock ja solto (o serial_write pega o lock do klog).
pub fn print_census() {
    let (used, listeners, dgram, peered, idle) = census();
    crate::serial_write_str("[SOCK] censo: usados=");
    crate::serial_write_num(used);
    crate::serial_write_str(" ouvintes=");
    crate::serial_write_num(listeners);
    crate::serial_write_str(" dgram=");
    crate::serial_write_num(dgram);
    crate::serial_write_str(" peer=");
    crate::serial_write_num(peered);
    crate::serial_write_str(" sem-peer=");
    crate::serial_write_num(idle);
    crate::serial_write_str("\n");
    print_socket_holders();
}

/// Cria um endpoint. Retorna o indice ou None (tabela cheia).
/// Diagnostico (Fase 10, limite de clientes X): a tabela cheia
/// imprime no serial — sem isso o connect() falhava com
/// ECONNREFUSED e ninguem sabia por que (o sintoma era o cliente X
/// travar no XOpenDisplay, via fallback TCP da libxcb).
pub fn create() -> Option<usize> {
    let found = {
        let mut eps = ENDPOINTS.lock();
        let mut found = None;
        for (i, ep) in eps.iter_mut().enumerate() {
            if !ep.used {
                *ep = Endpoint::empty();
                ep.used = true;
                ep.refs = 1;
                ep.creator = crate::process::current_pid();
                found = Some(i);
                break;
            }
        }
        found
    };
    if found.is_none() {
        crate::serial_write_str("[SOCK] create: tabela cheia (256 endpoints)\n");
        print_census();
    }
    found
}

/// Cria um endpoint de datagrama (SOCK_DGRAM, Fase 8 item 30).
pub fn create_dgram() -> Option<usize> {
    let idx = create()?;
    let mut eps = ENDPOINTS.lock();
    eps[idx].dgram = true;
    Some(idx)
}

/// O endpoint e de datagrama?
pub fn is_dgram(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    idx < MAX_ENDPOINTS && eps[idx].used && eps[idx].dgram
}

/// Mais uma referencia a um endpoint (fd_dup/dup2 compartilham).
pub fn add_ref(idx: usize) {
    let mut eps = ENDPOINTS.lock();
    if idx < MAX_ENDPOINTS && eps[idx].used {
        eps[idx].refs = eps[idx].refs.saturating_add(1);
    }
}

/// Libera um endpoint (e desvincula o peer, se houver). Com refcount:
/// so libera de verdade quando a ultima referencia fecha.
pub fn destroy(idx: usize) {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return;
    }
    if eps[idx].refs > 1 {
        eps[idx].refs -= 1;
        return;
    }
    if let Some(peer) = eps[idx].peer {
        if peer < MAX_ENDPOINTS {
            eps[peer].peer = None;
        }
    }
    eps[idx] = Endpoint::empty();
}

/// Registra um caminho num endpoint (bind). False se o caminho ja
/// existir ou for grande demais. Um ouvinte velho cujo dono morreu
/// (ex.: o X anterior, morto por SIGKILL, com o endpoint preso por
/// refs>1 de um filho herdado) e liberado p/ o novo bind — sem isso
/// o X respawnado nunca consegue rebindar /tmp/.X11-unix/X0.
pub fn bind(idx: usize, path: &[u8]) -> bool {
    if path.is_empty() || path.len() >= MAX_PATH {
        return false;
    }
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return false;
    }
    for i in 0..MAX_ENDPOINTS {
        if eps[i].used && eps[i].path_len > 0 && path_eq(&eps[i].path[..eps[i].path_len], path) {
            // Caminho ja registrado: e um ouvinte velho do qual o
            // dono morreu? Libera e deixa o novo bind passar.
            // (Ouvinte sem dono vivo nao serve p/ ninguem — o
            // listener morreu junto com o processo que o criou.)
            // Vale p/ listener stream e p/ socket de datagrama com
            // bind (ex.: o /dev/log do syslogd morto — Fase 8 item
            // 30); um bind simples sem dono vivo tambem nao serve.
            if eps[i].owner != 0 {
                let owner = eps[i].owner;
                let p = unsafe { crate::process::find_pid(owner) };
                let owner_gone = p.is_null()
                    || unsafe { (*p).state == crate::process::ProcState::Zombie };
                if owner_gone {
                    eps[i] = Endpoint::empty();
                } else {
                    return false;
                }
            } else {
                return false;
            }
        }
    }
    eps[idx].path[..path.len()].copy_from_slice(path);
    eps[idx].path_len = path.len();
    eps[idx].owner = crate::process::current_pid();
    true
}

pub fn listen(idx: usize) -> bool {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return false;
    }
    eps[idx].listener = true;
    true
}

/// Conecta ao ouvinte do caminho: cria o endpoint do lado do servidor
/// (que o accept vai devolver) e liga os peers. Retorna o indice do
/// endpoint do servidor, ou None sem ouvinte.
/// Diagnostico (Fase 10, limite de clientes X): a falha imprime o
/// motivo no serial (1 = sem ouvinte no caminho, 2 = fila de accept
/// cheia, 3 = sem endpoint livre) — o chamador (do_connect) so via
/// ECONNREFUSED e o sintoma no cliente era travar no XOpenDisplay.
pub fn connect(path: &[u8]) -> Option<usize> {
    // Motivo da falha (0 = ok): calculado sob o lock, impresso
    // depois de solta-lo (o serial_write pega o lock do klog).
    // 1 = sem ouvinte no caminho, 2 = fila de accept cheia,
    // 3 = sem endpoint livre.
    let (result, reason): (Option<usize>, u8) = 'c: {
        let mut eps = ENDPOINTS.lock();
        let mut listener = None;
        for (i, ep) in eps.iter().enumerate() {
            if ep.used && ep.listener && ep.path_len > 0 && path_eq(&ep.path[..ep.path_len], path) {
                listener = Some(i);
                break;
            }
        }
        let listener = match listener {
            Some(l) => l,
            None => break 'c (None, 1),
        };
        // Endpoint do servidor (lado do accept).
        let mut server = None;
        for (i, ep) in eps.iter_mut().enumerate() {
            if !ep.used {
                *ep = Endpoint::empty();
                ep.used = true;
                ep.refs = 1;
                ep.creator = crate::process::current_pid();
                server = Some(i);
                break;
            }
        }
        let server = match server {
            Some(s) => s,
            None => break 'c (None, 3),
        };
        // O endpoint do cliente e quem chamou connect: ele e o `peer`
        // do servidor; o cliente completa o par em `finish_connect`.
        let pc = eps[listener].pending_count;
        if pc >= MAX_PENDING {
            eps[server] = Endpoint::empty();
            (None, 2)
        } else {
            eps[listener].pending[pc] = server;
            eps[listener].pending_count = pc + 1;
            (Some(server), 0)
        }
    };
    if result.is_none() {
        crate::serial_write_str("[SOCK] connect falhou (motivo=");
        crate::serial_write_num(reason as usize);
        crate::serial_write_str(") path=");
        for b in path {
            crate::serial_write_byte(*b);
        }
        crate::serial_write_str("\n");
        if reason == 2 || reason == 3 {
            print_census();
        }
    }
    result
}

/// Completa o connect do lado do cliente: liga o endpoint do cliente
/// ao endpoint do servidor criado por `connect`. Chamar com o indice
/// do endpoint do cliente e o indice devolvido por `connect`.
pub fn finish_connect(client: usize, server: usize) {
    let mut eps = ENDPOINTS.lock();
    if client < MAX_ENDPOINTS && server < MAX_ENDPOINTS {
        eps[client].peer = Some(server);
        eps[server].peer = Some(client);
    }
}

// --- Datagramas AF_UNIX (SOCK_DGRAM, Fase 8 item 30) ---

/// Conecta um socket de datagrama ao endpoint com bind no caminho
/// (ex.: /dev/log): sem fila de accept, sem endpoint de servidor —
/// o peer do cliente passa a ser o proprio endpoint do servidor e
/// o send entrega a mensagem direto na fila dele. False sem bind.
pub fn dgram_connect(client: usize, path: &[u8]) -> bool {
    let mut eps = ENDPOINTS.lock();
    if client >= MAX_ENDPOINTS || !eps[client].used || !eps[client].dgram {
        return false;
    }
    for i in 0..MAX_ENDPOINTS {
        if eps[i].used && eps[i].dgram && eps[i].path_len > 0
            && path_eq(&eps[i].path[..eps[i].path_len], path)
        {
            eps[client].peer = Some(i);
            return true;
        }
    }
    false
}

/// Envia UMA mensagem inteira (atomica) p/ o peer do datagrama.
/// Devolve os bytes enviados, ou negativo: -11 (EAGAIN, sem espaco
/// p/ a mensagem inteira — o chamador espera e tenta de novo),
/// -32 (EPIPE, sem peer), -107 (ENOTCONN, socket nao conectado),
/// -90 (EMSGSIZE, mensagem maior que o buffer inteiro: nunca cabe).
pub fn dgram_send(idx: usize, data: &[u8]) -> isize {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used || !eps[idx].dgram {
        return -9; // EBADF: nao e datagrama
    }
    if data.len() > BUF_SIZE - 1 {
        return -90; // EMSGSIZE
    }
    let peer = match eps[idx].peer {
        Some(p) => p,
        None => return -107, // ENOTCONN
    };
    if peer >= MAX_ENDPOINTS || !eps[peer].used {
        return -32; // EPIPE: peer morreu
    }
    if eps[peer].msg_count >= 16 {
        return -11; // EAGAIN: fila de mensagens cheia
    }
    let free = eps[peer].free_space();
    if data.len() > free {
        return -11; // EAGAIN: sem espaco p/ a mensagem inteira
    }
    for b in data {
        let pos = eps[peer].head;
        eps[peer].buf[pos] = *b;
        eps[peer].head = (pos + 1) % BUF_SIZE;
    }
    let tail = (eps[peer].msg_head + eps[peer].msg_count) % 16;
    eps[peer].msg_lens[tail] = data.len() as u16;
    eps[peer].msg_count += 1;
    data.len() as isize
}

/// Recebe UMA mensagem inteira do datagrama (ou o que couber em
/// `out` — o resto da mensagem e descartado, como no Linux).
/// Devolve os bytes copiados, ou -11 (EAGAIN, sem mensagem).
pub fn dgram_recv(idx: usize, out: &mut [u8]) -> isize {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used || !eps[idx].dgram {
        return -9; // EBADF
    }
    if eps[idx].msg_count == 0 {
        return -11; // EAGAIN
    }
    let len = eps[idx].msg_lens[eps[idx].msg_head] as usize;
    let n = core::cmp::min(len, out.len());
    for i in 0..len {
        let pos = eps[idx].tail;
        if i < n {
            out[i] = eps[idx].buf[pos];
        }
        eps[idx].tail = (pos + 1) % BUF_SIZE;
    }
    eps[idx].msg_head = (eps[idx].msg_head + 1) % 16;
    eps[idx].msg_count -= 1;
    n as isize
}

/// Recebe uma mensagem direto p/ um endereco de usuario (mesmo
/// motivo do `read_from_raw`: sem temporario de 4 KB na stack).
pub fn dgram_recv_raw(idx: usize, dst: *mut u8, max: usize) -> isize {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used || !eps[idx].dgram {
        return -9; // EBADF
    }
    if eps[idx].msg_count == 0 {
        return -11; // EAGAIN
    }
    let len = eps[idx].msg_lens[eps[idx].msg_head] as usize;
    let n = core::cmp::min(len, max);
    for i in 0..len {
        let pos = eps[idx].tail;
        if i < n {
            unsafe {
                *dst.add(i) = eps[idx].buf[pos];
            }
        }
        eps[idx].tail = (pos + 1) % BUF_SIZE;
    }
    eps[idx].msg_head = (eps[idx].msg_head + 1) % 16;
    eps[idx].msg_count -= 1;
    n as isize
}

/// Ha mensagem pendente neste datagrama?
pub fn dgram_readable(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    idx < MAX_ENDPOINTS && eps[idx].used && eps[idx].dgram && eps[idx].msg_count > 0
}

/// O peer de um datagrama CONECTADO morreu? Socket nao conectado
/// (servidor, ex.: o syslogd no /dev/log) nunca "morre" por aqui —
/// ele recebe de qualquer um.
pub fn dgram_peer_gone(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used || !eps[idx].dgram {
        return false;
    }
    match eps[idx].peer {
        Some(p) => p >= MAX_ENDPOINTS || !eps[p].used,
        None => false,
    }
}

/// Accept: retira o cliente pendente do ouvinte. Retorna o indice do
/// endpoint do servidor (o fd do accept) ou None sem cliente.
/// O `creator` do endpoint aceito passa a ser quem aceitou (o
/// servidor): o endpoint foi criado pelo `connect()` no cliente, e
/// o SO_PEERCRED do cliente precisa ver o pid do servidor — nao o
/// dele mesmo (Fase 8 item 30).
pub fn accept(listener: usize) -> Option<usize> {
    let mut eps = ENDPOINTS.lock();
    if listener >= MAX_ENDPOINTS || !eps[listener].used || !eps[listener].listener {
        return None;
    }
    if eps[listener].pending_count == 0 {
        return None;
    }
    let server = eps[listener].pending[0];
    for i in 1..eps[listener].pending_count {
        eps[listener].pending[i - 1] = eps[listener].pending[i];
    }
    eps[listener].pending_count -= 1;
    eps[server].creator = crate::process::current_pid();
    Some(server)
}

/// Ha cliente esperando accept neste ouvinte?
pub fn has_pending(listener: usize) -> bool {
    let eps = ENDPOINTS.lock();
    listener < MAX_ENDPOINTS && eps[listener].used && eps[listener].pending_count > 0
}

/// Escreve bytes no buffer do peer (o peer le depois). Retorna os
/// bytes escritos (0 sem peer ou sem espaco).
/// NOTA (2026-12-04): retornar -EAGAIN aqui quebrou o Xfbdev (heap
/// corrompido no musl, GPF em 0x6a7ac3) — em investigacao; por ora volta
/// a retornar 0. O loop de writev do X e contido pelo tick_hook().
pub fn write_to(idx: usize, data: &[u8]) -> usize {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return 0;
    }
    let peer = match eps[idx].peer {
        Some(p) => p,
        None => return 0,
    };
    if peer >= MAX_ENDPOINTS || !eps[peer].used {
        return 0;
    }
    let free = eps[peer].free_space();
    let n = core::cmp::min(data.len(), free);
    for i in 0..n {
        let pos = eps[peer].head;
        eps[peer].buf[pos] = data[i];
        eps[peer].head = (pos + 1) % BUF_SIZE;
    }
    n
}

/// Le bytes do buffer deste endpoint. Retorna os bytes lidos.
pub fn read_from(idx: usize, out: &mut [u8]) -> usize {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return 0;
    }
    let avail = eps[idx].available();
    let n = core::cmp::min(out.len(), avail);
    for i in 0..n {
        let pos = eps[idx].tail;
        out[i] = eps[idx].buf[pos];
        eps[idx].tail = (pos + 1) % BUF_SIZE;
    }
    n
}

/// Le bytes do buffer deste endpoint direto p/ um endereco (em geral
/// o buffer do usuario, ja validado pelo chamador). Retorna os bytes
/// lidos. Existe porque o `do_read` copiava via `tmp = [0u8; 4096]`
/// na stack de kernel: a cadeia do `read` (stub + dispatch + do_read)
/// ja usa ~4,2 KB da stack de 8 KB e o `tmp` estourava o fundo em
/// 168 bytes, zerando o topo da stack vizinha (watchpoint no ptyio,
/// 2026-12-04: memset 4096 bytes em 0x0E003F58, base da stack do pid 5).
/// Sem o `tmp`, o caminho do `read` usa ~200 bytes de stack.
pub fn read_from_raw(idx: usize, dst: *mut u8, max: usize) -> usize {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return 0;
    }
    let avail = eps[idx].available();
    let n = core::cmp::min(max, avail);
    for i in 0..n {
        let pos = eps[idx].tail;
        unsafe {
            *dst.add(i) = eps[idx].buf[pos];
        }
        eps[idx].tail = (pos + 1) % BUF_SIZE;
    }
    n
}

/// Ha espaco para escrever neste endpoint (peer vivo e com espaco)?
/// Usado pelo poll() p/ POLLOUT. Um listener (sem peer) nao e gravavel.
/// Datagrama: peer vivo e algum espaco livre (a mensagem pode nao
/// caber inteira — o send devolve EAGAIN nesse caso).
pub fn writable(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return false;
    }
    if eps[idx].dgram {
        return match eps[idx].peer {
            Some(p) => p < MAX_ENDPOINTS && eps[p].used && eps[p].free_space() > 0,
            None => false,
        };
    }
    match eps[idx].peer {
        Some(p) => p < MAX_ENDPOINTS && eps[p].used && eps[p].free_space() > 0,
        None => false,
    }
}

/// O peer deste endpoint morreu (foi destruido)? Um listener (peer
/// None por natureza) nunca conta como morto. Um datagrama sem peer
/// (servidor) tambem nao: ele recebe de qualquer cliente.
/// BUG (Fase 8 item 33): o destroy() zera o peer do outro lado
/// (eps[peer].peer = None) — com `None => false` o poll() nunca
/// reportava POLLHUP e um daemon single-threaded por poll (audiod,
/// dbus-daemon) nunca via o cliente fechar: o slot vazava ate os 16
/// acabarem (o audiod chegou a 14 conectados e 0 liberados num boot).
/// Um endpoint stream nao-ouvinte sem peer e um peer morto (ou nunca
/// conectado — o poll do Linux tambem reporta POLLERR nesse caso).
/// O peer_alive() ja tratava peer None como morto (o read bloqueante
/// retorna EOF) — o peer_died estava inconsistente com ele.
pub fn peer_died(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used || eps[idx].listener {
        return false;
    }
    if eps[idx].dgram {
        return false;
    }
    match eps[idx].peer {
        Some(p) => p >= MAX_ENDPOINTS || !eps[p].used,
        None => true,
    }
}
pub fn peer_alive(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return false;
    }
    if eps[idx].dgram {
        // Datagrama sem peer (servidor) esta "vivo" — o read bloqueia
        // esperando mensagem, nao retorna EOF.
        return match eps[idx].peer {
            Some(p) => p < MAX_ENDPOINTS && eps[p].used,
            None => true,
        };
    }
    match eps[idx].peer {
        Some(p) => p < MAX_ENDPOINTS && eps[p].used,
        None => false,
    }
}

/// Ha dados para ler neste endpoint?
/// Datagrama: mensagem pendente na fila (o byte count nao basta —
/// uma mensagem pode estar la com 0 bytes uteis? nao: msg_count).
pub fn readable(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return false;
    }
    if eps[idx].dgram {
        return eps[idx].msg_count > 0;
    }
    eps[idx].available() > 0
}

/// Credenciais do peer p/ SO_PEERCRED (getsockopt, item 32):
/// (pid, uid, gid). O pid e o `creator` do endpoint do peer (quem
/// criou o socketpair ou aceitou a conexao — p/ o tmux, o cliente);
/// o uid/gid sao os do processo dono (Fase 8 item 30: antes eram
/// 0/0 fixos — "tudo roda como root" — agora sao os ids reais do
/// PCB do dono). Sem peer: None.
/// (O getsockopt era um stub que devolvia 0 sem escrever nada: o
/// getpeereid do musl lia lixo da pilha como uid e o tmux negava o
/// cliente no server_acl_join — "server exited unexpectedly".)
pub fn peer_cred(idx: usize) -> Option<(usize, u32, u32)> {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return None;
    }
    let peer = eps[idx].peer?;
    if peer >= MAX_ENDPOINTS || !eps[peer].used {
        return None;
    }
    let pid = eps[peer].creator;
    match crate::process::ids_of_pid(pid) {
        Some((_uid, euid, _gid, egid)) => Some((pid, euid, egid)),
        None => Some((pid, 0, 0)),
    }
}

/// Credencial (pid, uid, gid) do ultimo remetente p/ o endpoint
/// `idx` (None = ninguem enviou ainda). O recvmsg usa p/ montar o
/// cmsg SCM_CREDENTIALS quando o receptor ligou SO_PASSCRED.
pub fn sender_cred(idx: usize) -> Option<(u32, u32, u32)> {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return None;
    }
    eps[idx].last_sender
}

/// Liga/desliga SO_PASSCRED no endpoint `idx`.
pub fn set_passcred(idx: usize, on: bool) {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return;
    }
    eps[idx].passcred = on;
}

/// SO_PASSCRED ligado no endpoint `idx`?
pub fn passcred(idx: usize) -> bool {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return false;
    }
    eps[idx].passcred
}

/// Registra a credencial do remetente no endpoint DESTINO (o peer de
/// quem escreveu): o recvmsg dele a entrega via SCM_CREDENTIALS.
/// Chamado pelo sendmsg quando pelo menos 1 byte foi escrito.
pub fn note_sender(idx: usize, cred: (u32, u32, u32)) {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return;
    }
    eps[idx].last_sender = Some(cred);
}

/// Indice do peer de `idx`, se conectado.
pub fn peer_of(idx: usize) -> Option<usize> {
    let eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return None;
    }
    eps[idx].peer
}

/// Enfileira fds recebidos por SCM_RIGHTS no endpoint `idx` (o peer
/// de quem enviou). False se nao couber (o sendmsg vira EAGAIN).
pub fn enqueue_fds(idx: usize, fds: &[FdEntry]) -> bool {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return false;
    }
    let ep = &mut eps[idx];
    if ep.fds_count + fds.len() > 4 {
        return false;
    }
    for f in fds {
        ep.fds[ep.fds_count] = *f;
        ep.fds_count += 1;
    }
    true
}

/// Retira ate `out.len()` fds da fila do endpoint `idx`.
pub fn dequeue_fds(idx: usize, out: &mut [FdEntry]) -> usize {
    let mut eps = ENDPOINTS.lock();
    if idx >= MAX_ENDPOINTS || !eps[idx].used {
        return 0;
    }
    let ep = &mut eps[idx];
    let n = core::cmp::min(out.len(), ep.fds_count);
    for i in 0..n {
        out[i] = ep.fds[i];
    }
    for i in n..ep.fds_count {
        ep.fds[i - n] = ep.fds[i];
    }
    ep.fds_count -= n;
    n
}
