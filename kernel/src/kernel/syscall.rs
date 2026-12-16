// OvsbOS ORRA - Syscalls nativas (Fase 3).
// Porte de syscall.zig do Redondo para Rust puro.
//
// ABI (via int 0x80):
//   rax = numero, rdi/rsi/rdx/r10/r8/r9 = args 1..6
//   retorno em rax (negativo = -errno: -1 generico, -9 EBADF, -14 EFAULT,
//   -38 ENOSYS)
//
// Numeros (binder nativo do Redondo — compat Linux vive em
// src/compat/linux/, ver Reboot.md §8):
//   1 = exit(code)             5 = mmap(...)      9  = bind(fd, path, len)
//   2 = write(fd, buf, count)  6 = ioctl(...)     10 = listen(fd, backlog)
//   3 = read(fd, buf, count)   7 = close(fd)      11 = accept(fd)
//   4 = open(path, flags)      8 = socket(...)    15 = unlink(path)
//                                             17 = yield()
//
// O frame e montado por syscall_entry.asm; ver o layout la (espelhado em Frame).

use crate::keyboard;
use crate::process;
use crate::{serial_write_num, serial_write_str};

pub const SYS_CONNECT: usize = 12;
pub const SYS_POLL: usize = 13;
pub const SYS_MEMFD_CREATE: usize = 14;
pub const SYS_MUNMAP: usize = 16;
pub const SYS_FCNTL: usize = 18;
pub const SYS_BRK: usize = 19;
pub const SYS_WAITPID: usize = 20;
pub const SYS_FORK: usize = 21;
pub const SYS_EXECVE: usize = 22;
pub const SYS_GETPID: usize = 23;
pub const SYS_SOCKETPAIR: usize = 25;
pub const SYS_FTRUNCATE: usize = 26;
pub const SYS_DUP: usize = 27;
pub const SYS_DUP2: usize = 28;
pub const SYS_PIPE: usize = 29;
pub const SYS_LSEEK: usize = 30;
pub const SYS_KILL: usize = 31;

pub const SYS_EXIT: usize = 1;
pub const SYS_WRITE: usize = 2;
pub const SYS_READ: usize = 3;
pub const SYS_OPEN: usize = 4;
pub const SYS_MMAP: usize = 5;
pub const SYS_IOCTL: usize = 6;
pub const SYS_CLOSE: usize = 7;
pub const SYS_SOCKET: usize = 8;
pub const SYS_BIND: usize = 9;
pub const SYS_LISTEN: usize = 10;
pub const SYS_ACCEPT: usize = 11;
pub const SYS_UNLINK: usize = 15;
pub const SYS_YIELD: usize = 17;

// ioctl em /dev/fb0: publica o scanout no host (TRANSFER + FLUSH).
pub const FB_FLUSH: usize = 0x4601;

/// Frame montado por syscall_entry.asm.
// Ordem crescente a partir de rsp, igual aos pushes do stub.
#[repr(C)]
pub struct Frame {
    pub r15: usize,
    pub r14: usize,
    pub r13: usize,
    pub r12: usize,
    pub r11: usize,
    pub r10: usize,
    pub r9: usize,
    pub r8: usize,
    pub rdi: usize,
    pub rsi: usize,
    pub rbp: usize,
    pub rbx: usize,
    pub rdx: usize,
    pub rcx: usize,
    pub rax: usize,
    pub vector: usize,
}

fn errno(e: isize) -> usize {
    e as usize
}

/// Valida um intervalo de memoria do userland: comeco >= 4096 (endereco
/// nulo/baixo nunca e valido) e fim dentro do mapa identidade de 1 GB,
/// sem overflow. Qualquer falha -> o chamador retorna EFAULT; o kernel
/// NUNCA toca um ponteiro invalido (nunca Page Fault por culpa do userland).
/// DESVIO DO REDONDO: o Redondo so checava `buf < 4096`; aqui tambem se
/// valida o fim do intervalo (`checked_add` + limite de 1 GB).
/// Fase 1 do roadmap: com espacos de endereco por processo, o intervalo
/// tambem tem de estar MAPEADO no espaco do processo ATUAL (o CR3
/// ativo) — antes qualquer VA < 1 GB era valido porque tudo era
/// identidade. Um ponteiro p/ uma pagina nao mapeada (ex.: NULL-deref
/// do filho, stack de outro processo) da EFAULT em vez de faultar o
/// kernel. Antes do physmap_init, cai p/ o comportamento antigo
/// (identidade — o boot ainda nao tem espacos).
pub fn user_range_ok(ptr: usize, len: usize) -> bool {
    if ptr < 4096 {
        return false;
    }
    // Teto = fim do VA de usuario (2 GB, ver addrspace::USER_VA_LIMIT):
    // a extensao da arena vive em [1 GB, 2 GB) e buffers la dentro sao
    // validos — o `range_mapped` confere pagina a pagina se o VA esta
    // mapeado p/ o usuario, entao o teto maior nao abre buraco.
    match ptr.checked_add(len) {
        // ensure_user_range (nao range_mapped): buffer em stack/arena
        // demand-paged ainda nao tocado e memoria valida — faulta a
        // pagina zerada em vez de devolver EFAULT.
        Some(end) if end <= crate::addrspace::USER_VA_LIMIT => {
            crate::addrspace::ensure_user_range(ptr, len)
        }
        _ => false,
    }
}

/// Compara uma string C do userland com o esperado, sem ler alem de
/// `MAX_PATH` bytes e sem sair do mapa identidade. Retorna false se nao
/// houver NUL dentro da janela (o Redondo lia sem limite — aqui o limite
/// impede ler alem do mapa).
fn user_cstr_eq(ptr: usize, expected: &[u8]) -> bool {
    const MAX_PATH: usize = 256;
    if ptr < 4096 {
        return false;
    }
    // Mesmo cuidado do user_cstr_copy: valida pagina a pagina (a janela
    // de 256 inteira pode invadir memoria nao mapeada no fim de uma
    // regiao e dar falso-negativo).
    let mut i = 0;
    while i < MAX_PATH {
        if i == 0 || (ptr + i) & !4095 != (ptr + i - 1) & !4095 {
            if !user_range_ok(ptr + i, 1) {
                return false;
            }
        }
        let b = unsafe { *(ptr as *const u8).add(i) };
        if b == 0 {
            return i == expected.len();
        }
        if i >= expected.len() || b != expected[i] {
            return false;
        }
        i += 1;
    }
    false
}

/// Le um usize do userland (ex.: elemento de argv). None se invalido.
pub fn user_ptr_read(ptr: usize) -> Option<usize> {
    if !user_range_ok(ptr, 8) {
        return None;
    }
    Some(unsafe { *(ptr as *const usize) })
}

/// Copia uma string C do userland para `buf` (sem o NUL).
/// Retorna o tamanho ou None (ponteiro invalido / sem NUL em 256 bytes).
pub fn user_cstr_copy(ptr: usize, buf: &mut [u8]) -> Option<usize> {
    if ptr < 4096 {
        return None;
    }
    let max = core::cmp::min(buf.len(), 1024);
    // Valida pagina a pagina, a medida que le (NAO o range inteiro de
    // 256 de uma vez): uma string perto do fim de uma regiao mapeada
    // (ex.: envp no topo da stack do X, fim do .rodata) tem a janela de
    // 256 bytes invadindo memoria nao mapeada, e o user_range_ok(ptr,
    // 256) daria EFAULT espurio (bug 2026-12-06: o envp do X falhava,
    // o popen/xkbcomp saia 127 e o desktop nao subia). O NUL pode estar
    // a poucos bytes do fim da regiao — so a pagina do byte lido
    // precisa estar mapeada.
    let mut i = 0;
    while i < max {
        // Checa a pagina do byte atual (so quando cruza de pagina).
        if i == 0 || (ptr + i) & !4095 != (ptr + i - 1) & !4095 {
            if !user_range_ok(ptr + i, 1) {
                return None;
            }
        }
        let b = unsafe { *(ptr as *const u8).add(i) };
        if b == 0 {
            return Some(i);
        }
        buf[i] = b;
        i += 1;
    }
    None
}

/// Copia uma string C do userland e devolve como &str (buffer estatico).
pub(crate) fn user_path_str(ptr: usize) -> Option<&'static str> {
    static mut BUF: [u8; 256] = [0; 256];
    unsafe {
        let buf = &mut *(&raw mut BUF);
        let len = user_cstr_copy(ptr, buf)?;
        core::str::from_utf8(&BUF[..len]).ok()
    }
}

// RSP do usuario salvo pelo stub `syscall` (syscall_entry.asm).
// Lido pelo tradutor Linux (star::user_ret_ctx) para o fork.
extern "C" {
    static mut saved_user_rsp: usize;
}

pub fn linux_user_rsp() -> usize {
    unsafe { saved_user_rsp }
}

/// Escreve o RSP do usuario salvo pelo stub `syscall` (o escalonador
/// restaura este valor por processo ao trocar — ver process::scheduler).
pub fn set_linux_user_rsp(v: usize) {
    unsafe {
        saved_user_rsp = v;
    }
}

/// Le o contexto de retorno da syscall (frame de interrupcao da CPU,
/// logo acima do Frame): [RIP, CS, RFLAGS, RSP, SS].
fn ret_ctx(frame: *const Frame) -> [usize; 5] {
    let base = frame as *const usize;
    unsafe {
        [
            *base.add(16),
            *base.add(17),
            *base.add(18),
            *base.add(19),
            *base.add(20),
        ]
    }
}

/// Escreve o contexto de retorno (execve: troca o RIP/RSP do user).
fn set_ret_ctx(frame: *mut Frame, ctx: [usize; 5]) {
    let base = frame as *mut usize;
    unsafe {
        *base.add(16) = ctx[0];
        *base.add(17) = ctx[1];
        *base.add(18) = ctx[2];
        *base.add(19) = ctx[3];
        *base.add(20) = ctx[4];
    }
}

/// Janela (offset base, tamanho) de um fd de bloco: disco inteiro
/// (`sock` = 0) ou particao (`sock` = 1..=4, instalador §2.8).
/// None se a particao nao existe mais no cache (a tabela mudou
/// depois do open — o fd segue o cache atual, nao fixa o LBA do
/// open; o fluxo do instalador abre, usa e fecha sem partprobe no
/// meio). O I/O cru num no de particao ja vem com o offset dela:
/// o mkfs.ext2 formata /dev/usbblk1 direto, sem argumento de
/// offset.
pub(crate) fn blk_window(kind: usize, sock: u16) -> Option<(u64, u64)> {
    let disk = if kind == process::FD_USBBLK {
        crate::mbr::Disk::Usb
    } else {
        crate::mbr::Disk::Vda
    };
    if sock == 0 {
        return Some((0, disk.capacity_bytes()));
    }
    let p = crate::mbr::partition(disk, sock as u8)?;
    Some((p.offset_bytes(), p.size_bytes()))
}

/// Write (fd 1) — com O_APPEND (ver do_write_inner).
pub(crate) fn do_write(fd: usize, buf_addr: usize, count: usize) -> usize {
    do_write_inner(fd, buf_addr, count, false, true)
}

/// Write ignorando O_APPEND — p/ pread/pwrite e sendfile, que usam
/// offset explicito (o Linux ignora O_APPEND no pwrite).
pub(crate) fn do_write_noappend(fd: usize, buf_addr: usize, count: usize) -> usize {
    do_write_inner(fd, buf_addr, count, true, true)
}

/// Write ignorando O_APPEND e sem validar o buffer como ponteiro de
/// usuario. So p/ uso interno do kernel (ex.: sendfile), cujo buffer
/// e da stack/heap do kernel e nao passa no user_range_ok. Nunca
/// chamar com ponteiro vindo do userland sem validar antes.
pub(crate) fn do_write_noappend_kbuf(fd: usize, buf_addr: usize, count: usize) -> usize {
    do_write_inner(fd, buf_addr, count, true, false)
}

pub(crate) fn do_write_inner(
    fd: usize,
    buf_addr: usize,
    count: usize,
    ignore_append: bool,
    check_user: bool,
) -> usize {
    // fd fechado (close real, ver do_close): EBADF. Sem isso, um
    // write no fd 1 fechado cairia no `is_std_out` la embaixo
    // (fd == 1) e iria p/ o serial — o dado sumiria no lugar errado.
    if let Some(e) = unsafe { process::fd_get(fd) } {
        if e.kind as usize == process::FD_NONE {
            return errno(-9);
        }
    }
    // Socket e pty (master/slave): escrevem no ring buffer do peer.
    // O pty reutiliza os endpoints de socket (ver pty.rs).
    // eventfd/timerfd/signalfd/inotify (item 9): so o eventfd aceita
    // write (soma ao contador); os outros dao EINVAL.
    if let Some(entry) = unsafe { process::fd_get(fd) } {
        let k = entry.kind as usize;
        if k == process::FD_EVENTFD
            || k == process::FD_TIMERFD
            || k == process::FD_SIGNALFD
            || k == process::FD_INOTIFY
        {
            if check_user && !user_range_ok(buf_addr, core::cmp::min(count, 8)) {
                return errno(-14);
            }
            return match unsafe {
                crate::fdobj::write(entry.sock as usize, buf_addr as *const u8, count)
            } {
                Ok(n) => n,
                Err(e) => errno(e as isize),
            };
        }
        // AF_INET (Fase 4 item 15): write = send no socket
        // conectado (TCP/UDP/RAW). O bloqueio (yield) vive no
        // tcp_send; em O_NONBLOCK, sem espaco/ACK, volta EAGAIN.
        if k == process::FD_INET {
            if check_user && !user_range_ok(buf_addr, count) {
                return errno(-14);
            }
            let data = unsafe {
                core::slice::from_raw_parts(buf_addr as *const u8, core::cmp::min(count, 4096))
            };
            let nonblock = entry.spare & process::FD_NONBLOCK != 0;
            return match crate::net::sock_send(entry.sock as usize, data, nonblock) {
                Ok(n) => n,
                Err(e) => errno(e as isize),
            };
        }
        if k == process::FD_SOCKET || k == process::FD_PTY_MASTER || k == process::FD_PTY_SLAVE {
            if check_user && !user_range_ok(buf_addr, count) {
                return errno(-14);
            }
            let data = unsafe {
                core::slice::from_raw_parts(buf_addr as *const u8, core::cmp::min(count, 4096))
            };
            // Datagrama AF_UNIX (Fase 8 item 30): UMA mensagem atomica
            // por send. O loop de stream faria write parcial e
            // quebraria a fronteira (o syslog chegaria fatiado).
            if crate::socket::is_dgram(entry.sock as usize) {
                let nonblock = entry.spare & process::FD_NONBLOCK != 0;
                loop {
                    let n = crate::socket::dgram_send(entry.sock as usize, data);
                    if n >= 0 {
                        return n as usize;
                    }
                    if n == -90 {
                        return errno(-90); // EMSGSIZE: nunca cabe
                    }
                    if n == -107 {
                        return errno(-107); // ENOTCONN
                    }
                    if n == -32 {
                        return errno(-32); // EPIPE: peer morreu
                    }
                    if nonblock {
                        return errno(-11); // EAGAIN
                    }
                    if unsafe { check_blocked() } {
                        return errno(-4); // EINTR
                    }
                    unsafe {
                        process::scheduler();
                    }
                }
            }
            // Entrada do pty master (VINTR + ICRNL): o st (emulador
            // de terminal) escreve aqui o que o usuario digitou. O
            // pty_filter_input descarta o VINTR (0x03, ISIG ligado)
            // gerando SIGINT p/ o grupo em primeiro plano — sem isso
            // o Ctrl-C ficava parado na fila de entrada e nada
            // destravava (o toolstest nao le o stdin, entao o byte
            // nunca era consumido; bug do item 32) — e traduz CR ->
            // NL quando o ICRNL esta ligado (o login travava no
            // "Password: " sem isso, bug 2026-12-07, item 30).
            // Devolve os bytes do usuario consumidos (data.len()).
            if k == process::FD_PTY_MASTER {
                let mut fb: [u8; 512] = [0; 512];
                let mut off = 0usize;
                while off < data.len() {
                    let chunk = core::cmp::min(512, data.len() - off);
                    let n = crate::pty::pty_filter_input(
                        entry.sock as usize,
                        &data[off..off + chunk],
                        &mut fb,
                    );
                    let mut woff = 0usize;
                    while woff < n {
                        let wn =
                            crate::socket::write_to(entry.sock as usize, &fb[woff..n]);
                        if wn > 0 {
                            woff += wn;
                            continue;
                        }
                        if !crate::socket::peer_alive(entry.sock as usize) {
                            return errno(-32); // EPIPE: peer fechou
                        }
                        unsafe {
                            process::scheduler();
                        }
                    }
                    off += chunk;
                }
                return data.len();
            }
            // ONLCR (saida do pty slave): o ash escreve "\n" e o st
            // (emulador de terminal) interpreta LF so como "desce
            // uma linha" — sem o "\r" o cursor nao volta a coluna 0
            // e a saida sai deslocada p/ a direita (bug 2026-12-04,
            // print desktop-input-3). Expande "\n" -> "\r\n" em
            // blocos de 512 bytes (buffer de 1024 na stack; 4096
            // estouraria a stack de kernel — ver o fix do do_read).
            // Devolve os bytes do usuario consumidos (data.len()).
            if k == process::FD_PTY_SLAVE
                && crate::pty::pty_onlcr(entry.sock as usize)
            {
                let mut exp: [u8; 1024] = [0; 1024];
                let mut off = 0usize;
                while off < data.len() {
                    let chunk = core::cmp::min(512, data.len() - off);
                    let mut elen = 0usize;
                    let mut i = 0usize;
                    while i < chunk {
                        let b = data[off + i];
                        if b == b'\n' {
                            exp[elen] = b'\r';
                            elen += 1;
                        }
                        exp[elen] = b;
                        elen += 1;
                        i += 1;
                    }
                    let mut woff = 0usize;
                    while woff < elen {
                        let n =
                            crate::socket::write_to(entry.sock as usize, &exp[woff..elen]);
                        if n > 0 {
                            woff += n;
                            continue;
                        }
                        if !crate::socket::peer_alive(entry.sock as usize) {
                            return errno(-32); // EPIPE: peer fechou
                        }
                        unsafe {
                            process::scheduler();
                        }
                    }
                    off += chunk;
                }
                return data.len();
            }
            // Socket/pipe: bloqueia (yield) ate haver espaco no buffer
            // do peer, como o read bloqueia ate haver dado (2026-12-04).
            // Antes retornava 0 sem espaco e o X girava em writev
            // (~2M syscalls/s), matando de fome o init_thread (flush do
            // display) e a sessao (sleep_yield do xstart). Peer morto
            // (sem peer) -> EPIPE, nao 0. Nao retornar -EAGAIN: o X usa
            // sockets bloqueantes e o -EAGAIN corrompia o heap do musl
            // (revertido em 2026-12-04). O kernel nao tem O_NONBLOCK.
            loop {
                let n = crate::socket::write_to(entry.sock as usize, data);
                if n > 0 {
                    return n;
                }
                if !crate::socket::peer_alive(entry.sock as usize) {
                    return errno(-32); // EPIPE: peer fechou
                }
                // Item 22 (aberto, nao e o hang do tar): este loop
                // NAO checa sinais (check_blocked) — um escritor
                // preso aqui e ininterrompivel por SIGTERM.
                unsafe {
                    process::scheduler();
                }
            }
        }
        if entry.kind as usize == process::FD_NULL {
            return count; // /dev/null: descarta
        }
        if entry.kind as usize == process::FD_URANDOM {
            return count; // /dev/urandom: escrita descartada
        }
        // stdio duplicado (dup2): `sock` = fd original (0/1/2).
        // Escreve no serial se for stdout/stderr; stdin -> EBADF.
        if entry.kind as usize == process::FD_STD {
            if entry.sock as usize == 1 || entry.sock as usize == 2 {
                // Cai no caminho do serial abaixo (fd 1/2).
                // (Nao retorna aqui: o codigo do serial usa `fd`.)
            } else {
                return errno(-9); // stdin nao e gravavel
            }
        }
        if entry.kind as usize == process::FD_TTY {
            return count; // /dev/tty0: descarta (o X escreve pouco)
        }
        if entry.kind as usize == process::FD_DIR {
            return errno(-21); // EISDIR
        }
        if entry.kind as usize == process::FD_TMPDIR {
            return errno(-21); // EISDIR (diretorio do tmpfs)
        }
        if entry.kind as usize == process::FD_TMP {
            // Arquivo gravavel do tmpfs (/tmp/): escreve no offset do fd.
            // O_APPEND (Fase 8 item 23): com o bit FD_APPEND, o offset
            // e o tamanho atual do arquivo (o quirk do item 33 era o
            // write ignorar o O_APPEND e escrever sempre no off do fd).
            if check_user && !user_range_ok(buf_addr, count) {
                return errno(-14);
            }
            let idx = entry.sock as usize;
            let off = if !ignore_append && entry.spare & process::FD_APPEND != 0 {
                crate::tmpfs::tmp_len(idx)
            } else {
                entry.off as usize
            };
            let wlen = core::cmp::min(count, 4096);
            let data = unsafe { core::slice::from_raw_parts(buf_addr as *const u8, wlen) };
            let n = crate::tmpfs::tmp_write(idx, off, data);
            if n == 0 && wlen > 0 {
                return errno(-28); // ENOSPC: teto do tmpfs
            }
            unsafe {
                let pcb = process::current_pcb_pub();
                if !pcb.is_null() {
                    (*(*pcb).fds).entries[fd].off = (off + n) as u64;
                }
            }
            return n;
        }
        if entry.kind as usize == process::FD_EXT2 {
            // Arquivo do ext2 montado em /home (Fase 3 item 12).
            // O_APPEND (Fase 8 item 23): ver o ramo FD_TMP acima.
            let n = core::cmp::min(count, 4096);
            if check_user && !user_range_ok(buf_addr, n) {
                return errno(-14);
            }
            let ino = entry.sock as u32;
            let off = if !ignore_append && entry.spare & process::FD_APPEND != 0 {
                match crate::ext2::stat_ino(ino) {
                    Ok(inode) => inode.size as usize,
                    Err(_) => entry.off as usize,
                }
            } else {
                entry.off as usize
            };
            match crate::ext2::write(ino, off, buf_addr, n) {
                Ok(w) => {
                    unsafe {
                        let pcb = process::current_pcb_pub();
                        if !pcb.is_null() {
                            (*(*pcb).fds).entries[fd].off = (off + w) as u64;
                        }
                    }
                    return w;
                }
                Err(e) => return errno(e as isize),
            }
        }
        if entry.kind as usize == process::FD_BLK {
            // Disco virtio-blk (Fase 3 item 11): escreve no offset do
            // fd (bytes; tem que ser multiplo de 512). No de
            // particao (/dev/vdaN, §2.8): o offset ja vem com a base
            // da particao e a escrita nao passa do fim dela.
            let n = core::cmp::min(count, 4096);
            if check_user && !user_range_ok(buf_addr, n) {
                return errno(-14);
            }
            let (base, cap) = match blk_window(process::FD_BLK, entry.sock) {
                Some(v) => v,
                None => return errno(-5), // EIO: particao sumiu
            };
            let off = entry.off;
            if n > 0 && (off >= cap || off + n as u64 > cap) {
                return errno(-28); // ENOSPC: alem da particao/disco
            }
            match crate::block::write_user(base + off, buf_addr, n) {
                Ok(w) => {
                    unsafe {
                        let pcb = process::current_pcb_pub();
                        if !pcb.is_null() {
                            (*(*pcb).fds).entries[fd].off = off + w as u64;
                        }
                    }
                    return w;
                }
                Err(e) => return errno(e as isize),
            }
        }
        if entry.kind as usize == process::FD_USBBLK {
            // Pendrive USB (Fase 5 item 17): mesmo contrato do
            // /dev/vda (multiplos de 512, ENOSPC alem da cap.).
            // No de particao (/dev/usbblkN, §2.8): idem.
            let n = core::cmp::min(count, 4096);
            if check_user && !user_range_ok(buf_addr, n) {
                return errno(-14);
            }
            let (base, cap) = match blk_window(process::FD_USBBLK, entry.sock) {
                Some(v) => v,
                None => return errno(-5), // EIO: particao sumiu
            };
            let off = entry.off;
            if n > 0 && (off >= cap || off + n as u64 > cap) {
                return errno(-28); // ENOSPC: alem da particao/disco
            }
            match crate::drivers::xhci::usbblk_write_user(base + off, buf_addr, n) {
                Ok(w) => {
                    unsafe {
                        let pcb = process::current_pcb_pub();
                        if !pcb.is_null() {
                            (*(*pcb).fds).entries[fd].off = off + w as u64;
                        }
                    }
                    return w;
                }
                Err(e) => return errno(e as isize),
            }
        }
        if entry.kind as usize == process::FD_KERNEL {
            // /dev/kernel (instalador §2.2): so leitura — a imagem
            // exportada nao e gravavel.
            return errno(-22); // EINVAL
        }
        if entry.kind as usize == process::FD_SND {
            // Som AC97 (Fase 4 item 16): /dev/dsp, PCM S16 stereo
            // 48 kHz. O write bloqueia (yield) ate o anel ter espaco
            // e consome frames inteiros de 4 B (count 1..3 -> EINVAL).
            let n = core::cmp::min(count, 4096);
            if check_user && !user_range_ok(buf_addr, n) {
                return errno(-14);
            }
            if n & 3 != 0 && n < 4 {
                return errno(-22); // EINVAL: menos que um frame
            }
            let data = unsafe { core::slice::from_raw_parts(buf_addr as *const u8, n) };
            let w = crate::drivers::ac97::write_pcm(data);
            if w == 0 && n > 0 {
                return errno(-5); // EIO: dispositivo sumiu
            }
            return w;
        }
        if entry.kind as usize == process::FD_USB {
            // USB HID (Fase 5 item 17): /dev/usbhid e so leitura
            // (reports de teclado) — sem escrita.
            return errno(-22); // EINVAL
        }
    }
    // stdout (fd 1) e stderr (fd 2) vao para o serial: o BusyBox
    // escreve o usage (bare `busybox`) no fd 2, e sem isso ele
    // sai 0 sem imprimir nada. Um fd duplicado de stdout/stderr
    // (FD_STD, sock 1/2) tambem vai p/ o serial (dup2 p/ fd alto).
    // O check e por KIND, nao por numero: com o close real + o
    // fd_alloc a partir de 0, um arquivo pode estar no fd 1 — e
    // escrever nele nao pode ir p/ o serial (um FD_FILE cai no
    // EBADF logo abaixo, como ja acontecia p/ fd >= 3).
    let is_std_out = match unsafe { process::fd_get(fd) } {
        Some(e) => {
            e.kind as usize == process::FD_STD && (e.sock as usize == 1 || e.sock as usize == 2)
        }
        None => false,
    };
    let is_dup_std_out = match unsafe { process::fd_get(fd) } {
        Some(e) => {
            e.kind as usize == process::FD_STD
                && (e.sock as usize == 1 || e.sock as usize == 2)
        }
        None => false,
    };
    if !is_std_out && !is_dup_std_out {
        return errno(-9); // so stdout/stderr (serial) por ora
    }
    if count == 0 {
        return 0;
    }
    let n = if count > 4096 { 4096 } else { count };
    if check_user && !user_range_ok(buf_addr, n) {
        return errno(-14); // EFAULT: evita Page Fault
    }
    let buf = buf_addr as *const u8;
    let mut i = 0;
    while i < n {
        let b = unsafe { *buf.add(i) };
        // Saida de userspace: byte cru, SEM entrar no anel de log do
        // kernel (Fase 8 item 30 — o dmesg so mostra printk).
        crate::serial_outb_raw(b);
        // TTY: rastreia o cursor e detecta o DSR `ESC[6n` na saída
        // (o ash espera a resposta `ESC[{row};{col}R` na entrada).
        crate::tty::on_output_byte(b);
        i += 1;
    }
    n
}

// stdin (fd 0): le do driver de teclado PS/2. Bloqueia (yield) ate
// haver pelo menos 1 byte — o shell espera na prompt.
pub(crate) fn do_read(fd: usize, buf_addr: usize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let max = if count > 4096 { 4096 } else { count };
    if !user_range_ok(buf_addr, max) {
        return errno(-14);
    }
    do_read_buf(fd, buf_addr, max)
}

/// Leitura sem validar o buffer como ponteiro de usuario.
/// So p/ uso interno do kernel (ex.: sendfile), cujo buffer e
/// da stack/heap do kernel e nao passa no user_range_ok (paginas
/// do kernel nao tem PTE_USER). Nunca chamar com ponteiro vindo
/// do userland sem validar antes (usar do_read nesse caso).
/// `max` ja vem limitado (<= 4096).
pub(crate) fn do_read_buf(fd: usize, buf_addr: usize, max: usize) -> usize {
    // fd fechado (close real, ver do_close): EBADF. Sem isso, um
    // read no fd 0 fechado cairia no caminho do teclado — o
    // `if fd != 0` la embaixo nao barra o fd 0, e o processo leria
    // o teclado por um fd que nao existe mais. (O close(0/1/2)
    // no-op escondia esse caso.)
    if let Some(e) = unsafe { process::fd_get(fd) } {
        if e.kind as usize == process::FD_NONE {
            return errno(-9);
        }
    }
    let buf = buf_addr as *mut u8;
    // Arquivos do initramfs: le do offset do fd (sem bloquear).
    if let Some(entry) = unsafe { process::fd_get(fd) } {
        match entry.kind as usize {
            k if k == process::FD_TMP => {
                // Arquivo gravavel do tmpfs (/tmp/): le do offset do fd.
                let idx = entry.sock as usize;
                let off = entry.off as usize;
                let ubuf = unsafe { core::slice::from_raw_parts_mut(buf, max) };
                let n = crate::tmpfs::tmp_read(idx, off, ubuf);
                unsafe {
                    let pcb = process::current_pcb_pub();
                    if !pcb.is_null() {
                        (*(*pcb).fds).entries[fd].off = (off + n) as u64;
                    }
                }
                return n;
            }
            k if k == process::FD_EXT2 => {
                // Arquivo do ext2 montado em /home (Fase 3 item 12).
                let ino = entry.sock as u32;
                let off = entry.off as usize;
                match crate::ext2::read(ino, off, buf as usize, max) {
                    Ok(n) => {
                        unsafe {
                            let pcb = process::current_pcb_pub();
                            if !pcb.is_null() {
                                (*(*pcb).fds).entries[fd].off = (off + n) as u64;
                            }
                        }
                        return n;
                    }
                    Err(e) => return errno(e as isize),
                }
            }
            k if k == process::FD_BLK => {
                // Disco virtio-blk (Fase 3 item 11): le do offset do
                // fd (bytes; tem que ser multiplo de 512). No de
                // particao (/dev/vdaN, §2.8): base da particao
                // somada, leitura grampeada no fim dela (EOF).
                let (base, cap) = match blk_window(process::FD_BLK, entry.sock) {
                    Some(v) => v,
                    None => return errno(-5), // EIO: particao sumiu
                };
                let off = entry.off;
                if off >= cap {
                    return 0; // EOF
                }
                let n = core::cmp::min(max as u64, cap - off) as usize;
                match crate::block::read_user(base + off, buf as usize, n) {
                    Ok(r) => {
                        unsafe {
                            let pcb = process::current_pcb_pub();
                            if !pcb.is_null() {
                                (*(*pcb).fds).entries[fd].off = off + r as u64;
                            }
                        }
                        return r;
                    }
                    Err(e) => return errno(e as isize),
                }
            }
            k if k == process::FD_USBBLK => {
                // Pendrive USB (Fase 5 item 17): mesmo contrato do
                // /dev/vda (multiplos de 512, EOF alem da capacidade).
                // No de particao (/dev/usbblkN, §2.8): idem.
                let (base, cap) = match blk_window(process::FD_USBBLK, entry.sock) {
                    Some(v) => v,
                    None => return errno(-5), // EIO: particao sumiu
                };
                let off = entry.off;
                if off >= cap {
                    return 0; // EOF
                }
                let n = core::cmp::min(max as u64, cap - off) as usize;
                match crate::drivers::xhci::usbblk_read_user(base + off, buf as usize, n) {
                    Ok(r) => {
                        unsafe {
                            let pcb = process::current_pcb_pub();
                            if !pcb.is_null() {
                                (*(*pcb).fds).entries[fd].off = off + r as u64;
                            }
                        }
                        return r;
                    }
                    Err(e) => return errno(e as isize),
                }
            }
            k if k == process::FD_KERNEL => {
                // /dev/kernel (instalador §2.2): ELF sintetizado da
                // propria imagem (header + segmentos; a .data vem do
                // backup pristino — ver kernelimg.rs).
                let off = entry.off;
                match crate::kernelimg::read_at(off, buf, max) {
                    Ok(n) => {
                        unsafe {
                            let pcb = process::current_pcb_pub();
                            if !pcb.is_null() {
                                (*(*pcb).fds).entries[fd].off = off + n as u64;
                            }
                        }
                        return n;
                    }
                    Err(e) => return errno(e as isize),
                }
            }
            k if k == process::FD_SND => {
                // Som AC97 (Fase 4 item 16): /dev/dsp e so escrita
                // (playback) — sem captura.
                return errno(-22); // EINVAL
            }
            k if k == process::FD_USB => {
                // USB HID (Fase 5 item 17): /dev/usbhid — um report
                // de 8 bytes por read (bloqueia ate ~2 s; sem
                // report, -EAGAIN).
                let n = crate::drivers::xhci::read_report(buf, max);
                if n < 0 {
                    return errno(n);
                }
                return n as usize;
            }
            k if k == process::FD_FILE => {
                let idx = entry.sock as usize;
                if idx >= crate::initramfs::FILES.len() {
                    return errno(-9);
                }
                let data = crate::initramfs::FILES[idx].data;
                let off = entry.off as usize;
                if off >= data.len() {
                    return 0;
                }
                let n = core::cmp::min(max, data.len() - off);
                unsafe {
                    core::ptr::copy_nonoverlapping(data.as_ptr().add(off), buf, n);
                }
                unsafe {
                    let pcb = process::current_pcb_pub();
                    if !pcb.is_null() {
                        (*(*pcb).fds).entries[fd].off = (off + n) as u64;
                    }
                }
                return n;
            }
            k if k == process::FD_SYS => {
                // /sys minimo (Fase 7): conteudo estatico da tabela.
                let data = crate::compat::linux::syscalls::sys_content(entry.sock as u8);
                let off = entry.off as usize;
                if off >= data.len() {
                    return 0;
                }
                let n = core::cmp::min(max, data.len() - off);
                unsafe {
                    core::ptr::copy_nonoverlapping(data.as_ptr().add(off), buf, n);
                }
                unsafe {
                    let pcb = process::current_pcb_pub();
                    if !pcb.is_null() {
                        (*(*pcb).fds).entries[fd].off = (off + n) as u64;
                    }
                }
                return n;
            }
            k if k == process::FD_PROC => {
                // /proc (Fase 6 item 29): conteudo gerado a cada
                // read (sem slice estatico). O sock e o pid (0 =
                // arquivo da raiz) e o kind vai no spare.
                let mut cbuf = [0u8; 2048];
                let pid = entry.sock as usize;
                let kind = (entry.spare >> process::FD_ID_SHIFT) & 0xF;
                let clen = if pid == 0 {
                    crate::procfs::root_file_content(kind, &mut cbuf)
                } else {
                    crate::procfs::pid_file_content(pid, kind, &mut cbuf)
                };
                let off = entry.off as usize;
                if off >= clen {
                    return 0;
                }
                let n = core::cmp::min(max, clen - off);
                unsafe {
                    core::ptr::copy_nonoverlapping(cbuf.as_ptr().add(off), buf, n);
                }
                unsafe {
                    let pcb = process::current_pcb_pub();
                    if !pcb.is_null() {
                        (*(*pcb).fds).entries[fd].off = (off + n) as u64;
                    }
                }
                return n;
            }
            k if k == process::FD_SYSDYN => {
                // /sys dinamico (Fase 6 item 29): conteudo gerado a
                // cada read; o id do arquivo vai no sock.
                let mut cbuf = [0u8; 512];
                let clen = crate::sysfs::file_content(entry.sock, &mut cbuf);
                let off = entry.off as usize;
                if off >= clen {
                    return 0;
                }
                let n = core::cmp::min(max, clen - off);
                unsafe {
                    core::ptr::copy_nonoverlapping(cbuf.as_ptr().add(off), buf, n);
                }
                unsafe {
                    let pcb = process::current_pcb_pub();
                    if !pcb.is_null() {
                        (*(*pcb).fds).entries[fd].off = (off + n) as u64;
                    }
                }
                return n;
            }
            k if k == process::FD_INPUT_EVENT1 => {
                // /dev/input/mice: bytes crus do mouse (nao bloqueia).
                let mut i = 0;
                while i < max {
                    match crate::mouse::MOUSE.read_raw() {
                        Some(b) => {
                            unsafe { *buf.add(i) = b; }
                            i += 1;
                        }
                        None => break,
                    }
                }
                return i;
            }
            k if k == process::FD_INPUT_EVENT2 => {
                // /dev/input/event1 (mouse evdev): struct input_event
                // (24 bytes) — so eventos inteiros, nunca parcial.
                let mut i = 0;
                while i + 24 <= max {
                    match crate::input::pop_mouse() {
                        Some(ev) => {
                            unsafe {
                                core::ptr::copy_nonoverlapping(
                                    &ev as *const crate::input::InputEvent as *const u8,
                                    buf.add(i),
                                    24,
                                );
                            }
                            i += 24;
                        }
                        None => break,
                    }
                }
                return i;
            }
            k if k == process::FD_INPUT_EVENT0 => {
                // /dev/input/event0 (teclado evdev): struct input_event
                // (24 bytes) — EV_KEY + EV_SYN; so eventos inteiros.
                // Antes devolvia scancodes crus de 1 byte e o KDrive
                // lia 24 scancodes como 1 evento (lixo) — 2026-12-04.
                let mut i = 0;
                while i + 24 <= max {
                    match crate::input::pop_kbd() {
                        Some(ev) => {
                            unsafe {
                                core::ptr::copy_nonoverlapping(
                                    &ev as *const crate::input::InputEvent as *const u8,
                                    buf.add(i),
                                    24,
                                );
                            }
                            i += 24;
                        }
                        None => break,
                    }
                }
                return i;
            }
            k if k == process::FD_INET => {
                // Socket AF_INET (item 15): bloqueia (yield) ate haver
                // dado, EOF (FIN) ou morte — EXCETO em O_NONBLOCK
                // (EAGAIN). Le direto p/ o buffer do usuario.
                let nonblock = entry.spare & process::FD_NONBLOCK != 0;
                let ubuf = unsafe { core::slice::from_raw_parts_mut(buf, max) };
                return match crate::net::sock_recv(entry.sock as usize, ubuf, nonblock) {
                    Ok(n) => n,
                    Err(e) => errno(e as isize),
                };
            }
            k if k == process::FD_SOCKET
                || k == process::FD_PTY_MASTER
                || k == process::FD_PTY_SLAVE =>
            {
                // Socket e pty: bloqueiam (yield) ate haver dado ou o
                // peer fechar — EXCETO se o fd esta em O_NONBLOCK
                // (fcntl F_SETFL / ioctl FIONBIO): ai sem dado retorna
                // -EAGAIN na hora. Sem isso o servidor X (que poe os
                // sockets dos clientes em non-blocking) travava no
                // recvmsg de um cliente ocioso e nunca aceitava o
                // proximo (st) — 2026-12-04.
                let nonblock = entry.spare & process::FD_NONBLOCK != 0;
                // Datagrama AF_UNIX (Fase 8 item 30): UMA mensagem
                // por recv (o read_from_raw de stream leria bytes
                // crus e a fronteira sumiria). O peer de um datagrama
                // servidor (sem connect) nunca "morre" — o read
                // bloqueia esperando mensagem.
                if crate::socket::is_dgram(entry.sock as usize) {
                    loop {
                        let n =
                            crate::socket::dgram_recv_raw(entry.sock as usize, buf, max);
                        if n >= 0 {
                            return n as usize;
                        }
                        if crate::socket::dgram_peer_gone(entry.sock as usize) {
                            return 0;
                        }
                        if nonblock {
                            return errno(-11); // EAGAIN
                        }
                        if unsafe { check_blocked() } {
                            return errno(-4); // EINTR
                        }
                        unsafe {
                            process::scheduler();
                        }
                    }
                }
                loop {
                    // Le direto p/ o buffer do usuario (validado na
                    // entrada do do_read): o `tmp = [0u8; 4096]` antigo
                    // estourava a stack de kernel de 8 KB (ver
                    // socket::read_from_raw).
                    let n = crate::socket::read_from_raw(entry.sock as usize, buf, max);
                    if n > 0 {
                        return n;
                    }
                    if !crate::socket::peer_alive(entry.sock as usize) {
                        return 0;
                    }
                    if nonblock {
                        return errno(-11); // EAGAIN
                    }
                    // Sinal pendente (ex.: SIGKILL p/ um processo
                    // parado no read): aborta com -EINTR — sem isso
                    // o processo nunca morre ate chegar dado (o
                    // respawn do shell do item 28 travava aqui).
                    if unsafe { check_blocked() } {
                        return errno(-4); // EINTR
                    }
                    unsafe {
                        process::scheduler();
                    }
                }
            }
            k if k == process::FD_NULL => return 0,
            k if k == process::FD_URANDOM => {
                // /dev/urandom e /dev/random: sempre prontos, nunca EOF.
                let ubuf = unsafe { core::slice::from_raw_parts_mut(buf, max) };
                fill_random(ubuf);
                return max;
            }
            k if k == process::FD_DIR => return errno(-21), // EISDIR
            k if k == process::FD_TMPDIR => return errno(-21), // EISDIR
            k if k == process::FD_DRI => return errno(-11), // EAGAIN: sem eventos
            k if k == process::FD_EVENTFD
                || k == process::FD_TIMERFD
                || k == process::FD_SIGNALFD
                || k == process::FD_INOTIFY =>
            {
                // eventfd/timerfd/signalfd/inotify (item 9): bloqueia
                // (yield) ate haver dado — EXCETO em O_NONBLOCK.
                let nonblock = entry.spare & process::FD_NONBLOCK != 0;
                loop {
                    match unsafe {
                        crate::fdobj::read(entry.sock as usize, buf, max)
                    } {
                        Ok(n) => return n,
                        Err(e) => {
                            if e == -11 && !nonblock {
                                if unsafe { check_blocked() } {
                                    return errno(-4);
                                }
                                unsafe {
                                    process::scheduler();
                                }
                                continue;
                            }
                            return errno(e as isize);
                        }
                    }
                }
            }
            k if k == process::FD_STD => {
                // stdio duplicado (dup2): sock = fd original.
                // stdin (0) le do teclado; stdout/stderr -> EBADF.
                if entry.sock as usize == 0 {
                    // Cai no caminho do teclado abaixo (fd 0).
                } else {
                    return errno(-9);
                }
            }
            _ => {}
        }
    }
    if fd != 0 {
        // fd duplicado de stdin (FD_STD, sock 0): tambem le do
        // teclado — o check `fd != 0` acima nao pode barrar o dup.
        let is_dup_stdin = match unsafe { process::fd_get(fd) } {
            Some(e) => {
                e.kind as usize == process::FD_STD && e.sock as usize == 0
            }
            None => false,
        };
        if !is_dup_stdin {
            return errno(-9);
        }
    }
    // Respostas injetadas (ex.: DSR `ESC[{row};{col}R`) vão primeiro,
    // sem esperar o teclado.
    let mut i = 0;
    while i < max {
        match crate::tty::pop_injected() {
            Some(b) => {
                unsafe {
                    *buf.add(i) = b;
                }
                i += 1;
            }
            None => break,
        }
    }
    if i > 0 {
        return i;
    }
    // TTY raw (ICANON limpo, via TCSETS): o ash faz o próprio line
    // editing e precisa dos bytes imediatamente, sem esperar `\n`.
    // Retorna o que houver (até `max`), cedendo a CPU se não houver
    // nada. ECHO (se setado) ecoa o byte no serial.
    if !crate::tty::is_canonical() {
        loop {
            // 1. Drena injetados (respostas ao DSR) primeiro.
            while i < max {
                match crate::tty::pop_injected() {
                    Some(b) => {
                        unsafe {
                            *buf.add(i) = b;
                        }
                        i += 1;
                    }
                    None => break,
                }
            }
            if i > 0 {
                return i;
            }
            // 2. Teclado.
            keyboard::keyboard_poll();
            match keyboard::keyboard_pop() {
                Some(ch) => {
                    if crate::tty::is_echo() {
                        crate::serial_outb_raw(ch);
                    }
                    unsafe {
                        *buf.add(i) = ch;
                    }
                    i += 1;
                    // Drena o resto que já está no buffer, sem
                    // bloquear por mais.
                    while i < max {
                        match keyboard::keyboard_pop() {
                            Some(c2) => {
                                if crate::tty::is_echo() {
                                    crate::serial_outb_raw(c2);
                                }
                                unsafe {
                                    *buf.add(i) = c2;
                                }
                                i += 1;
                            }
                            None => break,
                        }
                    }
                    return i;
                }
                None => {
                    // Sinal pendente (ex.: SIGKILL p/ um processo
                    // parado no read): aborta com -EINTR — sem isso
                    // o processo nunca morre ate chegar uma tecla (o
                    // respawn do shell do item 28 travava aqui).
                    if unsafe { check_blocked() } {
                        return errno(-4); // EINTR
                    }
                    unsafe {
                        process::scheduler();
                    }
                },
            }
        }
    }
    // TTY canonico (linha): acumula ate `\n` (incluido) ou `max` bytes,
    // cedendo a CPU enquanto espera. E o que o shell e o `sh` do
    // BusyBox esperam de um read(0): uma linha por chamada. Backspace
    // (0x08/0x7F) apaga o ultimo caractere da linha.
    let mut i = 0;
    loop {
        keyboard::keyboard_poll();
        match keyboard::keyboard_pop() {
            Some(ch) => {
                if ch == b'\n' || ch == b'\r' {
                    unsafe {
                        *buf.add(i) = b'\n';
                    }
                    return i + 1;
                }
                if ch == 0x08 || ch == 0x7F {
                    if i > 0 {
                        i -= 1;
                    }
                    continue;
                }
                if i < max {
                    unsafe {
                        *buf.add(i) = ch;
                    }
                    i += 1;
                    if i >= max {
                        return i;
                    }
                }
            }
            None => {
                // Sinal pendente: aborta com -EINTR (mesmo motivo do
                // raw acima — o shell estacionado precisa morrer no
                // SIGKILL p/ o init respawna-lo).
                if unsafe { check_blocked() } {
                    return errno(-4); // EINTR
                }
                unsafe {
                    process::scheduler();
                }
            }, // sem tecla: cede a CPU e tenta de novo
        }
    }
}

pub(crate) fn do_open(path_addr: usize) -> usize {
    if path_addr < 4096 {
        return errno(-14);
    }
    if user_cstr_eq(path_addr, b"/dev/fb0") {
        match unsafe { process::fd_alloc(process::FD_FB0 as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24), // EMFILE
        }
    }
    if user_cstr_eq(path_addr, b"/dev/input/mice") {
        match unsafe { process::fd_alloc(process::FD_INPUT_EVENT1 as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/input/event0") {
        match unsafe { process::fd_alloc(process::FD_INPUT_EVENT0 as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/input/event1") {
        match unsafe { process::fd_alloc(process::FD_INPUT_EVENT2 as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/null") {
        match unsafe { process::fd_alloc(process::FD_NULL as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/vda") {
        // Disco virtio-blk (Fase 3 item 11): sem disco, ENODEV.
        if !crate::block::ready() {
            return errno(-19);
        }
        match unsafe { process::fd_alloc(process::FD_BLK as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/dsp") {
        // Som AC97 (Fase 4 item 16): sem dispositivo, ENODEV.
        if !crate::drivers::ac97::ready() {
            return errno(-19);
        }
        match unsafe { process::fd_alloc(process::FD_SND as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/usbhid") {
        // USB HID (Fase 5 item 17): sem xHCI, ENODEV.
        if !crate::drivers::xhci::ready() {
            return errno(-19);
        }
        match unsafe { process::fd_alloc(process::FD_USB as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/usbblk") {
        // Pendrive USB (Fase 5 item 17): sem pendrive, ENODEV.
        if !crate::drivers::xhci::usbblk_ready() {
            return errno(-19);
        }
        match unsafe { process::fd_alloc(process::FD_USBBLK as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    if user_cstr_eq(path_addr, b"/dev/kernel") {
        // Propria imagem do kernel (instalador §2.2): so root,
        // 0600 — como o /dev/usbblk (item 23).
        if process::current_euid() != 0 {
            return errno(-13);
        }
        match unsafe { process::fd_alloc(process::FD_KERNEL as u8, 0) } {
            Some(fd) => return fd,
            None => return errno(-24),
        }
    }
    // Nos de particao (instalador §2.8): /dev/usbblk1..4 e
    // /dev/vda1..4 — so existem se a particao esta no cache
    // (devtmpfs); sem ela, ENOENT como no Linux. So root, 0600.
    if let Some(path) = user_path_str(path_addr) {
        let part = if let Some(rest) = path.strip_prefix("/dev/usbblk") {
            rest.parse::<u8>()
                .ok()
                .map(|n| (crate::mbr::Disk::Usb, n, process::FD_USBBLK))
        } else if let Some(rest) = path.strip_prefix("/dev/vda") {
            rest.parse::<u8>()
                .ok()
                .map(|n| (crate::mbr::Disk::Vda, n, process::FD_BLK))
        } else {
            None
        };
        if let Some((disk, n, kind)) = part {
            if n == 0 || n > 4 || crate::mbr::partition(disk, n).is_none() {
                return errno(-2); // ENOENT: sem essa particao
            }
            if process::current_euid() != 0 {
                return errno(-13);
            }
            match unsafe { process::fd_alloc(kind as u8, n as u16) } {
                Some(fd) => return fd,
                None => return errno(-24),
            }
        }
    }
    // Arquivos do initramfs (/bin/shell, /bin/hello, ...).
    if let Some(path) = user_path_str(path_addr) {
        for (i, f) in crate::initramfs::FILES.iter().enumerate() {
            if f.path == path {
                match unsafe { process::fd_alloc(process::FD_FILE as u8, i as u16) } {
                    Some(fd) => return fd,
                    None => return errno(-24),
                }
            }
        }
    }
    errno(-2) // ENOENT
}

pub(crate) fn do_mmap(
    addr: usize,
    len: usize,
    prot: usize,
    flags: usize,
    fd: usize,
    off: usize,
) -> usize {
    // fd anonimo: o Linux decide pelo flag MAP_ANONYMOUS (0x20), nao
    // pelo fd — e o fd -1 chega em duas larguras: a musl passa
    // (long)-1 = usize::MAX, a glibc passa (int)-1 zero-extendido =
    // 0xFFFFFFFF. So checar fd==usize::MAX fazia o mmap anonimo da
    // glibc cair em EBADF (o posix_spawn dela mapeia a stack do filho
    // assim: __mmap64(..., MAP_PRIVATE|MAP_ANONYMOUS|MAP_STACK, -1, 0)
    // -> do_mmap caia no `_ => errno(-9)` -> __spawnix retornava 9
    // sem nem tentar o clone; musl nao sofria porque sign-estende).
    // (Miro 2026-12-10, causa raiz do EBADF do posix_spawn.)
    let anon = fd == usize::MAX || fd == 0xFFFF_FFFF || flags & 0x20 != 0;
    if anon {
        if len == 0 {
            return errno(-22); // EINVAL (o Linux rejeita len 0)
        }
        // MAP_FIXED (0x10) anonimo: honra o endereco pedido dentro
        // das janelas da arena (commit/reserva do HotSpot). Fora
        // delas ou ocupado: ENOMEM honesto, nao outro endereco.
        let base = if flags & 0x10 != 0 && addr != 0 {
            let space = unsafe { process::current_addrspace() };
            if space.is_null()
                || !unsafe { (*space).arena_alloc_fixed(addr, len) }
            {
                return errno(-12);
            }
            addr
        } else {
            crate::anon::alloc(len)
        };
        if base == 0 {
            return errno(-12); // ENOMEM — NUNCA devolver 0 como
            // "sucesso": o musl trataria 0 como mapeamento valido e
            // usaria o endereco 0 (fisico 0 / dado do kernel) como
            // memoria do processo (bug real 2026-12-04: arena exausta
            // -> mmap 0x8b000 do X devolveu 0 -> enframe/hlt).
        }
        // Prot do mmap vale desde ja (PROT_NONE = reserva que
        // faulta no toque; ver addrspace::mprotect_range). Quem
        // pede RW (o comum) nao paga tabela: so registra != RW.
        if prot & 7 != 3 {
            let space = unsafe { process::current_addrspace() };
            if !space.is_null() {
                unsafe {
                    (*space).mprotect_range(base, len, (prot & 7) as u8);
                }
            }
        }
        return base;
    }
    match unsafe { process::fd_get(fd) } {
        Some(entry) if entry.kind as usize == process::FD_FB0 => {
            // Fase 6 item 35: display reivindicado pelo X — so o dono
            // (o servidor X) mapeia o fb0. Qualquer outro userspace
            // recebe -EBUSY (o musl traduz p/ MAP_FAILED + errno).
            if !crate::drivers::vesa::fb_allowed(process::current_pid() as u32) {
                return errno(-16); // EBUSY
            }
            let va = crate::drivers::vesa::mmap(off, len);
            // Framebuffer virtio (SCANOUT_PIXELS, BSS do kernel, VA <
            // 0x40000000): liga o mapeamento USER|SHARED no espaco do
            // processo (ver map_fb_user) — sem isso o X faultaria ao
            // escrever no fb (a pagina e do kernel, supervisor). O fb
            // VBE (VA >= 1 GB) ja e visivel via PDP[3] compartilhado.
            if va != 0 && va < 0x4000_0000 {
                let space = unsafe { process::current_addrspace() };
                if !space.is_null() {
                    crate::addrspace::map_fb_user(space);
                }
            }
            va
        }
        Some(entry) if entry.kind as usize == process::FD_DRI => {
            // Fase 7: o offset veio do VIRTGPU_MAP e codifica
            // (slot do arquivo, handle GEM); mapeia o BO no espaco
            // do chamador (SHARED) e devolve o VA.
            crate::drm::mmap_lookup(off, len)
        }
        Some(entry) if entry.kind as usize == process::FD_MEMPOOL => {
            // memfd: garante o tamanho, mapeia o pool no espaco do
            // processo (SHARED) e devolve o VA (+ offset).
            let va = crate::anon::memfd_map_current(entry.sock as usize, len + off);
            if va == 0 {
                errno(-12) // ENOMEM (nunca 0; ver acima)
            } else {
                va + off
            }
        }
        Some(entry) if entry.kind as usize == process::FD_FILE => {
            // Arquivo: copia para a arena e devolve o endereco.
            // Aloca o `len` INTEIRO pedido (nao so o conteudo do
            // arquivo) e zera o resto: o mmap(2) garante que a regiao
            // mapeada tem `len` bytes (o que passa do fim do arquivo
            // e zero). Antes alocava so `n` e quem lia [n, len) lia
            // a memoria vizinha (heap de outro processo) — o
            // freetype lia lixo como dado de fonte e corrompia o heap
            // do Xfbdev (enframe/hlt ao criar a janela do st,
            // 2026-12-04).
            let idx = entry.sock as usize;
            if idx >= crate::initramfs::FILES.len() {
                return errno(-9);
            }
            let data = crate::initramfs::FILES[idx].data;
            // off alem do EOF: mapeamento zerado de `len` bytes (o
            // Linux permite; acessar alem do EOF daria SIGBUS — aqui
            // devolve zeros). Antes retornava 0 ("sucesso" no
            // endereco 0); e o `data.len() - off` abaixo daria
            // underflow sem este guarda.
            let n = if off >= data.len() {
                0
            } else {
                core::cmp::min(len, data.len() - off)
            };
            let base = crate::anon::alloc(len);
            if base == 0 || !crate::addrspace::ensure_user_range(base, len) {
                return errno(-12); // ENOMEM (nunca 0; ver acima)
            }
            unsafe {
                core::ptr::copy_nonoverlapping(data.as_ptr().add(off), base as *mut u8, n);
                if len > n {
                    core::ptr::write_bytes((base as *mut u8).add(n), 0, len - n);
                }
            }
            let _ = flags;
            base
        }
        Some(entry) if entry.kind as usize == process::FD_TMP => {
            // Arquivo do tmpfs: mesma semantica do FD_FILE (copia
            // p/ a arena, resto zerado). O git faz mmap do .git/config
            // (e dos packs) — sem este braco caia em EBADF (item 32:
            // "unable to mmap ... Bad file descriptor").
            // MAP_SHARED com escrita NAO e write-through: a copia e
            // privada, como no FD_FILE (documentado).
            let idx = entry.sock as usize;
            let base = crate::anon::alloc(len);
            if base == 0 || !crate::addrspace::ensure_user_range(base, len) {
                return errno(-12);
            }
            let n = unsafe {
                let dst = core::slice::from_raw_parts_mut(base as *mut u8, len);
                crate::tmpfs::tmp_read(idx, off, dst)
            };
            if n < len {
                unsafe {
                    core::ptr::write_bytes((base as *mut u8).add(n), 0, len - n);
                }
            }
            let _ = flags;
            base
        }
        Some(entry) if entry.kind as usize == process::FD_EXT2 => {
            // Arquivo do ext2 (/home): mesma semantica do FD_FILE.
            let ino = entry.sock as u32;
            let base = crate::anon::alloc(len);
            if base == 0 || !crate::addrspace::ensure_user_range(base, len) {
                return errno(-12);
            }
            let n = match crate::ext2::read(ino, off, base, len) {
                Ok(n) => n,
                Err(_) => 0,
            };
            if n < len {
                unsafe {
                    core::ptr::write_bytes((base as *mut u8).add(n), 0, len - n);
                }
            }
            let _ = flags;
            base
        }
        _ => errno(-9),
    }
}

/// mprotect(addr, len, prot) de verdade: PTEs presentes mudam na
/// hora (PROT_NONE vira supervisor, RO perde RW, sem EXEC ganha
/// NX) e a faixa fica registrada p/ o demand paging respeitar.
/// Era no-op: guard page e polling page de safepoint do HotSpot
/// nunca traparam (bloqueador do Java no OVSB).
pub(crate) fn do_mprotect(addr: usize, len: usize, prot: usize) -> usize {
    if addr & 4095 != 0 {
        return errno(-22); // EINVAL: addr nao alinhado
    }
    if len == 0 {
        return 0;
    }
    let space = unsafe { process::current_addrspace() };
    if space.is_null() {
        return errno(-12);
    }
    if unsafe { (*space).mprotect_range(addr, len, (prot & 7) as u8) } {
        0
    } else {
        errno(-12)
    }
}

/// exit_group(code): mata o grupo inteiro (todas as threads do
/// tgid), nao so a thread atual. As outras recebem SIGKILL e
/// morrem no proximo retorno p/ ring 3; a atual sai ja.
pub(crate) fn do_exit_group(code: usize) -> usize {
    let pid = process::current_pid();
    let pcb = unsafe { process::find_pid(pid) };
    if !pcb.is_null() {
        let tgid = unsafe { (*pcb).tgid };
        let mut p = unsafe { process::process_list_head() };
        while !p.is_null() {
            let next = unsafe { (*p).next };
            if unsafe { (*p).tgid == tgid && (*p).pid != pid } {
                unsafe {
                    process::queue_signal(p, 9, -1, pid as i32, 0, 0);
                }
            }
            p = next;
        }
    }
    do_exit(code)
}

/// munmap(addr, len): libera a faixa da arena anonima (parcial ou
/// total — ver arena_free_range). fb/memfd e arquivos: sem liberacao
/// (documentado). Nunca falha p/ o chamador (compat. com o
/// comportamento antigo, que tambem sempre retornava 0).
pub(crate) fn do_munmap(addr: usize, len: usize) -> usize {
    let _ = crate::anon::free_range(addr, len);
    0
}

/// brk(addr): 0 = consulta; senao, ajusta o fim do heap do processo.
/// O heap do processo vive na arena anonima (max 16 MB por processo).
/// (Era 1 MB: o Xfbdev estourava o heap no InitFonts e o malloc do
/// musl abortava com a_crash (EXC vec=13 rip=0x6a7ac3, deterministico,
/// apos os warnings _FontTransOpen). 16 MB cabem na regiao livre
/// abaixo dos stacks (0x04000000) e dentro de um slot ET_DYN de 32 MB
/// p/ os programas atuais — verificado em 2026-12-04.)
/// Tamanho maximo do heap (brk) por processo, reservado de uma vez na
/// primeira chamada (ver do_brk). 4 MB: o Xfbdev estourava 1 MB no
/// InitFonts; 4 MB cabem ~6 heaps na arena anonima de 32 MB junto com
/// os mmaps (a arena e compartilhada — se anon::alloc falhar, o brk
/// retorna ENOMEM e o musl usa mmap p/ blocos grandes).
/// Teto do heap (brk) por processo. 4 MB: o do_brk reserva o teto
/// INTEIRO de uma vez na arena anon, e o heap do X precisa de mais
/// de 2 MB (com 2 MB o st morria com BadAlloc no CreatePixmap).
/// A arena anon tem 48 MB (0x05000000-0x08000000) e 7 processos
/// concorrentes no desktop reservam 28 MB — cabe com o pixmap do
/// wallpaper (4 MB) + mmaps de fontes. (Ver anon.rs.)
const BRK_MAX: usize = crate::addrspace::BRK_MAX;

pub(crate) fn do_brk(addr: usize) -> usize {
    unsafe {
        let mut pcb = process::current_pcb_pub();
        if pcb.is_null() {
            return errno(-9);
        }
        // Threads compartilham o heap do grupo: o brk vive no PCB do
        // lider (tgid). Sem isso, thread e pai estendiam o brk cada um
        // no seu PCB e as alocacoes se sobrepunham (o espaco de
        // endereco e unico — um so pml4).
        if (*pcb).tgid != (*pcb).pid {
            let leader = process::find_pid((*pcb).tgid);
            if !leader.is_null() {
                pcb = leader;
            }
        }
        if addr == 0 {
            return (*pcb).brk_end;
        }
        if (*pcb).brk_base == 0 {
            // Primeira chamada: reserva a regiao INTEIRA do heap
            // (BRK_MAX) de uma vez. Antes era so 4096 bytes e o heap
            // podia crescer ate 16 MB, INVADINDO a regiao do proximo
            // processo (brk_base a 4096 bytes) ou um mmap — o malloc
            // do Xfbdev corrompia e o `enframe` abortava com `hlt`
            // (EXC vec=13, 2026-12-04, ao criar a janela do st).
            // Reservar tudo upfront impede qualquer overlap: o bump
            // allocator nunca entrega essa faixa a outro uso.
            let base = crate::anon::alloc(BRK_MAX);
            if base == 0 {
                return errno(-12); // ENOMEM
            }
            (*pcb).brk_base = base;
            (*pcb).brk_end = base;
            let space = process::current_addrspace();
            if !space.is_null() {
                (*space).brk_base = base;
            }
        }
        if addr < (*pcb).brk_base || addr > (*pcb).brk_base + BRK_MAX {
            return errno(-12);
        }
        // Fase 1 do roadmap: com espacos por processo, as paginas do
        // heap (apos o .bss, a partir de brk_base) NAO estao mapeadas
        // — o mapa identidade global as cobria, e o loader so mapeia
        // as paginas dos segmentos. Mapeia as paginas NOVAS do
        // crescimento (do brk_end atual ate addr) como anonimas zeradas
        // (USER) no espaco do processo. So mapeia paginas ainda nao
        // mapeadas: `from` e a primeira fronteira de pagina em/ apos
        // old_end (a pagina que contem old_end, se nao alinhado, ja
        // esta mapeada — remapear por cima perderia o conteudo e
        // vazaria o frame). Sem isso, o malloc do musl faultava no
        // primeiro chunk (__malloc_alloc_meta escrevendo o header em
        // brk_base+0x10, EXC vec=14 err=0x6, e o X/fvwm/st morriam
        // com 139 antes do desktop subir, 2026-12-06).
        // Item 4 do roadmap: map_anon_keep, NAO map_anon — a
        // arena_alloc ja mapeou a reserva INTEIRA do brk (BRK_MAX)
        // na primeira chamada; o map_anon aqui sobrescrevia as PTEs
        // das paginas ja mapeadas sem liberar os frames antigos
        // (map_page nao libera o frame anterior) — cada crescimento
        // de brk vazava os frames das paginas tocadas, ate 4 MB por
        // processo, PARA SEMPRE (o destroy do espaco so libera os
        // frames que estao nas PTEs). O _keep preserva as paginas
        // ja mapeadas e so aloca as novas.
        let old_end = (*pcb).brk_end;
        // Demand paging: a faixa do brk ([brk_base, +BRK_MAX),
        // registrada no AddrSpace no execve/spawn) nasce zerada no
        // primeiro toque (#PF) ou no ensure_user_range de um buffer
        // de syscall. Antes o crescimento mapeava eager aqui e a
        // reserva inicial mapeava os 4 MB inteiros — frames reais
        // quase todos zero, duplicados a cada fork.
        let _ = old_end;
        (*pcb).brk_end = addr;
        addr
    }
}

pub(crate) fn do_close(fd: usize) -> usize {
    // close() REAL (POSIX): fecha ate os fds 0/1/2. Antes era no-op
    // p/ fd <= 2 ("stdin/stdout/stderr sempre abertos") — e o
    // `fd_alloc` nunca os reutilizava, entao o ash nao conseguia
    // fazer close(0)+open("/dev/null") p/ jobs em background (ver
    // fd_alloc). O fd_close() ja trata a liberacao por kind
    // (socket/pty/DRM/evdev) p/ qualquer fd.
    if let Some(entry) = unsafe { process::fd_get(fd) } {
        if entry.kind as usize == process::FD_EPOLL {
            crate::epoll::epoll_destroy(fd);
        }
    }
    unsafe {
        process::fd_close(fd);
    }
    0
}

// ioctl(fd, cmd, arg): em /dev/fb0, FB_FLUSH publica o scanout
// (virtio-gpu: TRANSFER+FLUSH; VBE: no-op, a memoria ja e o scanout)
// e FB_INFO escreve um FbInfo (ver vesa.rs) no ponteiro do userland.
pub(crate) fn do_ioctl(fd: usize, cmd: usize, arg: usize) -> usize {
    // Como no do_ioctl_linux: o request e 32 bits; mascara p/ nao
    // depender de como o userland estende p/ 64 bits.
    let cmd = cmd as u32 as usize;
    match unsafe { process::fd_get(fd) } {
        Some(entry) if entry.kind as usize == process::FD_FB0 => {
            if cmd == FB_FLUSH {
                // Fase 6 item 35: com o display reivindicado, so o
                // dono pede flush (o resto nem mapeia o fb, entao nao
                // tem o que publicar; o flush periodico do kernel —
                // tick_hook/init_thread — nao passa por aqui).
                if !crate::drivers::vesa::fb_allowed(process::current_pid() as u32) {
                    return errno(-16); // EBUSY
                }
                if crate::drivers::vesa::flush() == 0 {
                    0
                } else {
                    errno(-5) // EIO
                }
            } else if cmd == crate::drivers::vesa::FB_CLAIM_DISPLAY {
                // Fase 6 item 35 (caminho nativo; o xstart usa o
                // caminho Linux): arg = pid do dono (X).
                let r = crate::drivers::vesa::fb_claim(arg as u32, process::current_pid() as u32);
                if r == 0 {
                    0
                } else {
                    errno(r as isize)
                }
            } else if cmd == crate::drivers::vesa::FB_RELEASE_DISPLAY {
                crate::drivers::vesa::fb_release(process::current_pid() as u32);
                0
            } else if cmd == crate::drivers::vesa::FB_OWNER_QUERY {
                // Correcao gb/gbx (2026-12-08): devolve o pid do dono
                // do display no retorno (0 = livre). Sem arg; o open
                // de /dev/fb0 nao e barrado pela reivindicacao, entao
                // qualquer processo pode perguntar.
                crate::drivers::vesa::fb_owner() as usize
            } else if cmd == crate::drivers::vesa::FB_INFO {
                if !user_range_ok(arg, core::mem::size_of::<crate::drivers::vesa::FbInfo>()) {
                    return errno(-14);
                }
                let info = crate::drivers::vesa::info();
                unsafe {
                    core::ptr::write(arg as *mut crate::drivers::vesa::FbInfo, info);
                }
                0
            } else {
                errno(-38)
            }
        }
        Some(e) if e.kind as usize == process::FD_NONE => errno(-9), // fd fechado
        Some(e)
            if e.kind as usize == process::FD_STD
                || e.kind as usize == process::FD_PTY_SLAVE =>
        {
            // stdio original (FD_STD) ou pty slave (o ash tem o pty
            // como stdio): ioctls de TTY (TCGETS/TCSETS/TIOCGWINSZ/
            // ...) vao p/ o ioctl_tty do compat Linux — o mesmo que
            // o do_ioctl_linux faz no final. E o que poe o stdin do
            // shell em modo raw (o ash faz o mesmo pelo caminho
            // Linux); sem isso o shell nao consegue ecoar o que e
            // digitado ao digitar (bug 2026-12-05: o usuario digitava
            // e nada aparecia ate o Enter — o read canonico nao ecoa
            // no framebuffer, e o backspace era engolido pela edicao
            // canonica do kernel). (A primeira versao deste fix
            // colocou o roteamento no braco None — codigo morto.)
            // O check e por KIND: com o close real + o fd_alloc a
            // partir de 0, um arquivo pode estar no fd 0/1/2 — e um
            // ioctl nele e ENOTTY, nao um ioctl de TTY.
            crate::compat::linux::syscalls::ioctl_tty(fd, cmd, arg) as usize
        }
        Some(e) if e.kind as usize == process::FD_SND => {
            // Som AC97 (Fase 4 item 16): ioctls OSS do /dev/dsp.
            // Formato fixo 48 kHz S16 stereo: os SET* so aceitam o
            // valor do formato (qualquer outro -> EINVAL) e devolvem
            // o valor aceito no ponteiro, como o OSS.
            const SNDCTL_DSP_SYNC: usize = 0x5001;
            const SNDCTL_DSP_SPEED: usize = 0xC0045002;
            const SNDCTL_DSP_STEREO: usize = 0xC0045003;
            const SNDCTL_DSP_GETBLKSIZE: usize = 0x80045004;
            const SNDCTL_DSP_SETFMT: usize = 0xC0045005;
            const SNDCTL_DSP_CHANNELS: usize = 0xC0045006;
            const SNDCTL_DSP_GETOSPACE: usize = 0x8010500C;
            if cmd == SNDCTL_DSP_SYNC {
                // Drena: espera tudo tocar e para o canal. Timeout
                // (TCG lento) -> EIO; o sndtest trata como FAIL.
                if crate::drivers::ac97::drain() {
                    0
                } else {
                    errno(-5)
                }
            } else if cmd == SNDCTL_DSP_GETOSPACE {
                // audio_buf_info { fragments, fragstotal, fragsize, bytes }
                if !user_range_ok(arg, 16) {
                    return errno(-14);
                }
                let free = crate::drivers::ac97::free_space();
                unsafe {
                    let p = arg as *mut i32;
                    core::ptr::write(p, (free / 2048) as i32);
                    core::ptr::write(p.add(1), 32); // fragstotal
                    core::ptr::write(p.add(2), 2048); // fragsize
                    core::ptr::write(p.add(3), free as i32); // bytes
                }
                0
            } else if cmd == SNDCTL_DSP_GETBLKSIZE {
                if !user_range_ok(arg, 4) {
                    return errno(-14);
                }
                unsafe {
                    core::ptr::write(arg as *mut i32, 2048);
                }
                0
            } else if cmd == SNDCTL_DSP_SETFMT {
                // AFMT_S16_LE = 0x10: unico formato aceito.
                if !user_range_ok(arg, 4) {
                    return errno(-14);
                }
                let v = unsafe { core::ptr::read(arg as *const i32) };
                if v == 0x10 {
                    unsafe {
                        core::ptr::write(arg as *mut i32, 0x10);
                    }
                    0
                } else {
                    errno(-22)
                }
            } else if cmd == SNDCTL_DSP_SPEED {
                if !user_range_ok(arg, 4) {
                    return errno(-14);
                }
                let v = unsafe { core::ptr::read(arg as *const i32) };
                if v == 48000 {
                    unsafe {
                        core::ptr::write(arg as *mut i32, 48000);
                    }
                    0
                } else {
                    errno(-22)
                }
            } else if cmd == SNDCTL_DSP_CHANNELS || cmd == SNDCTL_DSP_STEREO {
                if !user_range_ok(arg, 4) {
                    return errno(-14);
                }
                let v = unsafe { core::ptr::read(arg as *const i32) };
                let want = if cmd == SNDCTL_DSP_CHANNELS { 2 } else { 1 };
                if v == want {
                    unsafe {
                        core::ptr::write(arg as *mut i32, want);
                    }
                    0
                } else {
                    errno(-22)
                }
            } else {
                errno(-25) // ENOTTY
            }
        }
        Some(e) if e.kind as usize == process::FD_USB => {
            // USB HID (Fase 5 item 17): lista de dispositivos.
            const USBHID_GET_COUNT: usize = 0x5501;
            const USBHID_GET_DEVICES: usize = 0x5502;
            if cmd == USBHID_GET_COUNT {
                crate::drivers::xhci::device_count()
            } else if cmd == USBHID_GET_DEVICES {
                // UsbDevList: count u32 + 8 x 13 u32 = 420 B.
                if !user_range_ok(arg, 420) {
                    return errno(-14);
                }
                crate::drivers::xhci::fill_dev_list(arg as *mut u8, 420)
            } else {
                errno(-25) // ENOTTY
            }
        }
        Some(_) => errno(-25), // ENOTTY
        None => errno(-9),
    }
}

pub(crate) fn do_socket() -> usize {
    match crate::socket::create() {
        Some(ep) => match unsafe { process::fd_alloc(process::FD_SOCKET as u8, ep as u16) } {
            Some(fd) => fd,
            None => {
                crate::socket::destroy(ep);
                errno(-24)
            }
        },
        None => errno(-24),
    }
}

/// socket(AF_UNIX, SOCK_DGRAM): endpoint de datagrama (Fase 8 item 30).
pub(crate) fn do_socket_dgram() -> usize {
    match crate::socket::create_dgram() {
        Some(ep) => match unsafe { process::fd_alloc(process::FD_SOCKET as u8, ep as u16) } {
            Some(fd) => fd,
            None => {
                crate::socket::destroy(ep);
                errno(-24)
            }
        },
        None => errno(-24),
    }
}

fn fd_socket_ep(fd: usize) -> Option<usize> {
    match unsafe { process::fd_get(fd) } {
        Some(e) if e.kind as usize == process::FD_SOCKET => Some(e.sock as usize),
        _ => None,
    }
}

pub(crate) fn do_bind(fd: usize, path_addr: usize, len: usize) -> usize {
    let ep = match fd_socket_ep(fd) {
        Some(e) => e,
        None => return errno(-9),
    };
    if len == 0 || len > 64 || !user_range_ok(path_addr, len) {
        return errno(-14);
    }
    let path = unsafe { core::slice::from_raw_parts(path_addr as *const u8, len) };
    if crate::socket::bind(ep, path) {
        0
    } else {
        errno(-98) // EADDRINUSE
    }
}

pub(crate) fn do_listen(fd: usize, _backlog: usize) -> usize {
    match fd_socket_ep(fd) {
        Some(ep) if crate::socket::listen(ep) => 0,
        _ => errno(-9),
    }
}

pub(crate) fn do_accept(fd: usize) -> usize {
    let ep = match fd_socket_ep(fd) {
        Some(e) => e,
        None => return errno(-9),
    };
    loop {
        if let Some(server_ep) = crate::socket::accept(ep) {
            match unsafe { process::fd_alloc(process::FD_SOCKET as u8, server_ep as u16) } {
                Some(new_fd) => return new_fd,
                None => {
                    crate::socket::destroy(server_ep);
                    return errno(-24);
                }
            }
        }
        unsafe {
            process::scheduler();
        }
    }
}

pub(crate) fn do_connect(fd: usize, path_addr: usize, len: usize) -> usize {
    let ep = match fd_socket_ep(fd) {
        Some(e) => e,
        None => return errno(-9),
    };
    if len == 0 || len > 64 || !user_range_ok(path_addr, len) {
        return errno(-14);
    }
    let path = unsafe { core::slice::from_raw_parts(path_addr as *const u8, len) };
    match crate::socket::connect(path) {
        Some(server_ep) => {
            crate::socket::finish_connect(ep, server_ep);
            0
        }
        None => errno(-111), // ECONNREFUSED
    }
}

/// socketpair(domain, type, protocol, sv): o sv e o 4o argumento.
/// Bug real (item 32): os dois dispatchers passavam o 1o argumento
/// (domain=AF_UNIX=1) como ponteiro do sv — user_range_ok(1, 8)
/// falhava e o tmux morria com "socketpair failed: Bad address".
pub(crate) fn do_socketpair(domain: usize, typ: usize, _proto: usize, fds_addr: usize) -> usize {
    if domain != 1 {
        return errno(-97); // EAFNOSUPPORT: so AF_UNIX
    }
    // STREAM, DGRAM e SEQPACKET (base 1, 2 e 5 — o socket do kernel
    // e stream; DGRAM/SEQPACKET sao tratados como stream, sem
    // fronteira de mensagem); flags SOCK_NONBLOCK/SOCK_CLOEXEC
    // ignoradas.
    let base = typ & 0xFF;
    if base != 1 && base != 2 && base != 5 {
        return errno(-22);
    }
    if !user_range_ok(fds_addr, 8) {
        return errno(-14);
    }
    let a = match crate::socket::create() {
        Some(e) => e,
        None => return errno(-24),
    };
    let b = match crate::socket::create() {
        Some(e) => e,
        None => {
            crate::socket::destroy(a);
            return errno(-24);
        }
    };
    crate::socket::finish_connect(a, b);
    let fa = match unsafe { process::fd_alloc(process::FD_SOCKET as u8, a as u16) } {
        Some(f) => f,
        None => {
            crate::socket::destroy(a);
            crate::socket::destroy(b);
            return errno(-24);
        }
    };
    let fb = match unsafe { process::fd_alloc(process::FD_SOCKET as u8, b as u16) } {
        Some(f) => f,
        None => {
            unsafe {
                process::fd_close(fa);
            }
            crate::socket::destroy(a);
            crate::socket::destroy(b);
            return errno(-24);
        }
    };
    unsafe {
        *(fds_addr as *mut i32) = fa as i32;
        *(fds_addr as *mut i32).add(1) = fb as i32;
    }
    0
}

/// Enche `out` com bytes pseudoaleatorios (xorshift64*). Usado pelo
/// getrandom (318) e pela leitura de /dev/urandom e /dev/random
/// (item 32: o git precisa de bytes aleatorios p/ os nomes dos
/// arquivos temporarios). Sem fonte de entropia de hardware no ORRA
/// — suficiente p/ tempfiles, nao p/ chaves criptograficas.
static mut RNG_STATE: u64 = 0;

pub(crate) fn fill_random(out: &mut [u8]) {
    unsafe {
        if RNG_STATE == 0 {
            RNG_STATE = 0x9E3779B97F4A7C15;
        }
        for b in out.iter_mut() {
            let mut x = RNG_STATE;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            RNG_STATE = x;
            *b = (x.wrapping_mul(0x2545F4914F6CDD1D) >> 56) as u8;
        }
    }
}

/// poll(fds, nfds, timeout_ms): fds = pollfd {fd:i32, events:i16, revents:i16}.
/// Retorna o numero de fds prontos (POLLIN=1). Timeout cooperativo
/// aproximado: cada iteracao cede a CPU uma vez (ate timeout/10 + 1).
/// poll(2) p/ ponteiro de USUARIO: valida o array com
/// `user_range_ok` (EFAULT se fora do espaco do processo) e delega
/// ao `do_poll_inner`.
pub(crate) fn do_poll(fds_addr: usize, nfds: usize, timeout_ms: usize) -> usize {
    if nfds == 0 || nfds > 64 {
        return 0;
    }
    if !user_range_ok(fds_addr, nfds * 8) {
        return errno(-14);
    }
    do_poll_inner(fds_addr, nfds, timeout_ms)
}

/// Nucleo do poll, SEM validacao do ponteiro: o chamador garante que
/// o array e valido. O `do_select_linux` passa o `pfds` que ele
/// mesmo montou NA STACK DO KERNEL — validar esse endereco com
/// `user_range_ok` (que exige bit USER, item 7) dava EFAULT sempre e
/// o select do fvwm/X nunca voltava (o desktop nascia com o st vazio
/// e a barra vazia). O `poll`/`ppoll`/`SYS_POLL` continuam usando o
/// `do_poll` (ponteiro de usuario, validado).
pub(crate) fn do_poll_inner(fds_addr: usize, nfds: usize, timeout_ms: usize) -> usize {
    if nfds == 0 || nfds > 64 {
        return 0;
    }
    let max_iter = if timeout_ms == 0 { 1 } else { timeout_ms / 10 + 1 };
    for _ in 0..max_iter {
        // Drena a rede (item 15): sem isso, um processo parado no
        // poll() nunca ve dado chegar — o RX so era drenado pelos
        // loops de espera da propria pilha (DHCP/connect/recv), e o
        // poll() girava ate o timeout com o quadro parado no anel RX
        // do virtio-net (o ping falhava assim: o reply chegava e o
        // poll nao o via). A trava POLLING impede reentrancia.
        crate::net::net_poll();
        let mut ready = 0;
        for i in 0..nfds {
            let base = fds_addr + i * 8;
            let fd = unsafe { *(base as *const i32) } as usize;
            // pollfd: fd@0 (i32), events@4 (i16), revents@6 (i16).
            let events_req = unsafe { *(base as *const i16).add(2) } as u16;
            let mut revents: i16 = 0;
            let is_socket = matches!(unsafe { process::fd_get(fd) },
                Some(e) if e.kind as usize == process::FD_SOCKET
                    || e.kind as usize == process::FD_PTY_MASTER
                    || e.kind as usize == process::FD_PTY_SLAVE);
            // AF_INET (item 15): socket de rede.
            let is_inet = matches!(unsafe { process::fd_get(fd) },
                Some(e) if e.kind as usize == process::FD_INET);
            let is_ready = match unsafe { process::fd_get(fd) } {
                Some(e)
                    if e.kind as usize == process::FD_SOCKET
                        || e.kind as usize == process::FD_PTY_MASTER
                        || e.kind as usize == process::FD_PTY_SLAVE =>
                {
                    crate::socket::readable(e.sock as usize)
                        || crate::socket::has_pending(e.sock as usize)
                }
                Some(e) if e.kind as usize == process::FD_INET => {
                    // AF_INET (item 15): dado no buffer, handshake
                    // completo no ouvinte, FIN ou morte.
                    crate::net::sock_readable(e.sock as usize)
                        || crate::net::sock_has_pending(e.sock as usize)
                }
                Some(e) if e.kind as usize == process::FD_INPUT_EVENT1 => {
                    crate::mouse::MOUSE.raw_available()
                }
                Some(e) if e.kind as usize == process::FD_INPUT_EVENT2 => {
                    crate::input::mouse_available()
                }
                Some(e) if e.kind as usize == process::FD_INPUT_EVENT0 => {
                    crate::input::kbd_available()
                }
                _ => {
                    // Despacho por KIND (nao por numero): com o close
                    // real + o fd_alloc a partir de 0, o fd 0 pode ser
                    // um arquivo — e o teclado nao tem nada a ver com
                    // ele. Antes era `fd == 0` (o fd 0 era sempre o
                    // stdin).
                    // /dev/null: a leitura retorna EOF na hora
                    // (sempre pronto). Arquivo regular / diretorio /
                    // tmpfs / /sys / fb0 / tty: sempre pronto. stdio
                    // (FD_STD sock 0): teclado ou resposta injetada
                    // (DSR) — sem isso o ash faz poll, ve "nada
                    // pronto" e nunca chama read().
                    match unsafe { process::fd_get(fd) } {
                        Some(e)
                            if e.kind as usize == process::FD_NULL
                                || e.kind as usize == process::FD_URANDOM =>
                        {
                            true
                        }
                        Some(e)
                            if e.kind as usize == process::FD_STD
                                && e.sock as usize == 0 =>
                        {
                            keyboard::keyboard_available()
                                || crate::tty::injected_available()
                        }
                        Some(e)
                            if e.kind as usize == process::FD_FILE
                                || e.kind as usize == process::FD_DIR
                                || e.kind as usize == process::FD_TMP
                                || e.kind as usize == process::FD_SYS
                                || e.kind as usize == process::FD_PROC
                                || e.kind as usize == process::FD_SYSDYN
                                || e.kind as usize == process::FD_FB0
                                || e.kind as usize == process::FD_TTY =>
                        {
                            true
                        }
                        Some(e)
                            if e.kind as usize == process::FD_EVENTFD
                                || e.kind as usize == process::FD_TIMERFD
                                || e.kind as usize == process::FD_SIGNALFD
                                || e.kind as usize == process::FD_INOTIFY =>
                        {
                            // eventfd/timerfd/signalfd/inotify (item 9).
                            unsafe {
                                crate::fdobj::ready(e.sock as usize).0
                            }
                        }
                        _ => false,
                    }
                }
            };
            if is_ready && (events_req & 0x1) != 0 {
                revents |= 1; // POLLIN
            }
            // POLLOUT p/ arquivo regular / tmpfs / /proc / /sys /
            // fb0 / tty / /dev/null / urandom / stdio (item 32, tmux):
            // o poll so reportava POLLOUT p/ socket/inet/som/usb —
            // um arquivo nunca ficava "gravavel" e o bufferevent do
            // libevent (que o cliente tmux usa p/ despejar a saida
            // do `ls` no stdout) nunca disparava: o `tmux ls`
            // ficava com "51 bytes left" para sempre. Arquivo
            // regular nao bloqueia na escrita no ORRA, entao e
            // sempre gravavel (igual ao POLLIN do ramo acima).
            if (events_req & 0x4) != 0 {
                let file_like = matches!(unsafe { process::fd_get(fd) },
                    Some(e) if e.kind as usize == process::FD_FILE
                        || e.kind as usize == process::FD_DIR
                        || e.kind as usize == process::FD_TMP
                        || e.kind as usize == process::FD_SYS
                        || e.kind as usize == process::FD_PROC
                        || e.kind as usize == process::FD_SYSDYN
                        || e.kind as usize == process::FD_FB0
                        || e.kind as usize == process::FD_TTY
                        || e.kind as usize == process::FD_NULL
                        || e.kind as usize == process::FD_URANDOM
                        || e.kind as usize == process::FD_STD
                        || e.kind as usize == process::FD_EXT2);
                if file_like {
                    revents |= 0x4; // POLLOUT
                }
            }
            if is_socket {
                let sock = match unsafe { process::fd_get(fd) } {
                    Some(e) => e.sock as usize,
                    None => usize::MAX,
                };
                // POLLOUT (2026-12-04, bug do desktop): o poll() nunca
                // reportava escrita — os clientes X (libxcb) pedem
                // POLLIN|POLLOUT (events=5) apos o connect e o poll
                // girava para sempre, sem nunca escrever o setup. Um
                // socket conectado com espaco no buffer do peer e
                // gravavel (igual ao `w = true` do epoll).
                if (events_req & 0x4) != 0 && crate::socket::writable(sock) {
                    revents |= 0x4; // POLLOUT
                }
                // Peer morto: erro/hangup (sempre reportado, mesmo sem
                // ter sido pedido) — sem isso o poll nao retorna quando
                // o outro lado fecha.
                if crate::socket::peer_died(sock) {
                    revents |= 0x8 | 0x10; // POLLERR|POLLHUP
                }
            }
            if is_inet {
                // AF_INET (item 15): POLLOUT = TCP estabelecido (ou
                // UDP/RAW, sempre); POLLERR|POLLHUP = RST/timeout.
                let sock = match unsafe { process::fd_get(fd) } {
                    Some(e) => e.sock as usize,
                    None => usize::MAX,
                };
                if (events_req & 0x4) != 0 && crate::net::sock_writable(sock) {
                    revents |= 0x4; // POLLOUT
                }
                if crate::net::sock_dead(sock) {
                    revents |= 0x8 | 0x10; // POLLERR|POLLHUP
                }
            }
            // Som AC97 (item 16): /dev/dsp so escreve — POLLOUT
            // quando o anel tem espaco livre; nunca POLLIN.
            let is_snd = matches!(unsafe { process::fd_get(fd) },
                Some(e) if e.kind as usize == process::FD_SND);
            if is_snd && (events_req & 0x4) != 0 && crate::drivers::ac97::free_space() > 0 {
                revents |= 0x4; // POLLOUT
            }
            // USB HID (item 17): /dev/usbhid — POLLIN quando ha
            // report enfileirado (o has_report faz um poll do
            // event ring antes); nunca POLLOUT.
            let is_usb = matches!(unsafe { process::fd_get(fd) },
                Some(e) if e.kind as usize == process::FD_USB);
            if is_usb && (events_req & 0x1) != 0 && crate::drivers::xhci::has_report() {
                revents |= 0x1; // POLLIN
            }
            if revents != 0 {
                ready += 1;
            }
            unsafe {
                // pollfd: fd@0 (i32), events@4 (i16), revents@6 (i16).
                // add(3) sobre *mut i16 = +6 bytes = revents. Antes
                // estava add(2) (+4), que sobrescrevia `events` e
                // deixava revents zerado — o poll do BusyBox via
                // sempre 0 (Fase 5).
                *(base as *mut i16).add(3) = revents;
            }
        }
        if ready > 0 {
            return ready;
        }
        if timeout_ms == 0 {
            return 0;
        }
        // Sinal com handler pendente: aborta com -EINTR (o hook de
        // retorno da syscall entrega o sinal). Fatal: morre aqui.
        if unsafe { check_blocked() } {
            return errno(-4);
        }
        unsafe {
            process::scheduler();
        }
    }
    0
}

pub(crate) fn do_memfd_create() -> usize {
    match crate::anon::memfd_create() {
        Some(idx) => match unsafe { process::fd_alloc(process::FD_MEMPOOL as u8, idx as u16) } {
            Some(fd) => fd,
            None => errno(-24),
        },
        None => errno(-24),
    }
}

pub(crate) fn do_ftruncate(fd: usize, len: usize) -> usize {
    match unsafe { process::fd_get(fd) } {
        Some(e) if e.kind as usize == process::FD_MEMPOOL => {
            if crate::anon::memfd_resize(e.sock as usize, len) {
                0
            } else {
                errno(-12)
            }
        }
        Some(e) if e.kind as usize == process::FD_EXT2 => {
            match crate::ext2::truncate(e.sock as u32, len) {
                Ok(()) => 0,
                Err(e) => errno(e as isize),
            }
        }
        Some(e) if e.kind as usize == process::FD_TMP => {
            // tmpfs (item 13): truncate/ftruncate de verdade
            // (encolhe ou estende com zeros).
            if crate::tmpfs::tmp_set_len(e.sock as usize, len) {
                0
            } else if len > crate::tmpfs::TMP_MAX_FILE {
                errno(-27) // EFBIG: acima do teto por arquivo
            } else {
                errno(-28) // ENOSPC: teto total do tmpfs
            }
        }
        _ => errno(-9),
    }
}

/// waitpid(pid, status_ptr, options): pid=-1 = qualquer filho.
/// Retorna o pid do filho ou -ECHILD (-10) sem filhos / 0 com WNOHANG.
/// O pid pedido e respeitado (o reap e filtrado): o waitpid(fvwm)
/// do xsession retornava o pid do xfocus — o reap_child sem filtro
/// devolvia o PRIMEIRO zombie e o do_waitpid o retornava mesmo nao
/// sendo o pedido (o comentario admitia: "nao implementado"). Com
/// isso o xsession encerrava a sessao achando que o fvwm tinha
/// morrido (bug 2026-12-08, item 23, RERUN2e). O reap_child_match
/// (filtrado) ja existia p/ o waitid; o waitpid agora usa ele.
/// pid==0 vira "qualquer filho" (o POSIX pede o grupo do chamador;
/// o ORRA nao filtra por pgid no waitpid — o comportamento antigo
/// ja devolvia o primeiro zombie p/ pid==0). Pid de grupo negativo
/// (pid < -1, i.e. waitpid(-pgid)) nao e suportado: vira ECHILD se
/// nao for filho direto.
pub(crate) fn do_waitpid(pid: usize, status_addr: usize, options: usize) -> usize {
    let cur = process::current_pid();
    loop {
        // Reap filtrado: so o pid pedido (ou qualquer um, se -1/0).
        let wanted = if pid == usize::MAX || pid == 0 {
            usize::MAX
        } else {
            pid
        };
        let found = unsafe { process::reap_child_match(cur, wanted, false) };
        if let Some((cpid, code, sig)) = found {
            // Status no formato do waitpid: sinal que matou (low
            // byte) ou exit_code<<8 (saida normal) — igual ao
            // reap_child simples.
            let status = if sig != 0 { sig } else { code << 8 };
            if status_addr != 0 {
                if !user_range_ok(status_addr, 4) {
                    return errno(-14);
                }
                unsafe {
                    *(status_addr as *mut i32) = status as i32;
                }
            }
            return cpid;
        }
        if options & 1 != 0 {
            // WNOHANG: so devolve 0 ("nenhum filho saiu AINDA") se
            // HA filhos vivos p/ esperar. Sem filhos, o Linux
            // devolve -ECHILD mesmo com WNOHANG — o ORRA devolvia
            // 0 antes do teste de filhos, e o laco WNOHANG do
            // busybox (check_errors_in_children, do tar/dpkg-deb)
            // girava para sempre: o wait retornava 0, o status
            // ficava 0 (do reap anterior) e o `if (status == 0)
            // continue` nunca saia (hang do tar -tzf/dpkg-deb -x,
            // item 22 — SPIN pid=58 num=61). Ordem certa: ECHILD
            // primeiro, WNOHANG so com filho vivo.
            if !unsafe { process::has_child(cur) } {
                return errno(-10); // ECHILD
            }
            if wanted != usize::MAX {
                let is_child = unsafe {
                    let p = process::find_pid(pid);
                    !p.is_null() && (*p).ppid == cur
                };
                if !is_child {
                    return errno(-10);
                }
            }
            return 0; // WNOHANG
        }
        if !unsafe { process::has_child(cur) } {
            return errno(-10); // ECHILD
        }
        // Pid especifico que nao e filho (nem vivo nem zombie):
        // ECHILD em vez de esperar para sempre — o POSIX exige.
        if wanted != usize::MAX {
            let is_child = unsafe {
                let p = process::find_pid(pid);
                !p.is_null() && (*p).ppid == cur
            };
            if !is_child {
                return errno(-10);
            }
        }
        // Sinal com handler pendente: aborta com -EINTR (o hook de
        // retorno da syscall entrega o sinal). Fatal: morre aqui.
        if unsafe { check_blocked() } {
            return errno(-4);
        }
        unsafe {
            process::scheduler();
        }
    }
}

/// fork(): clona o processo user atual (ver process::fork_current).
pub(crate) fn do_fork(frame: *mut Frame) -> usize {
    let ctx = ret_ctx(frame);
    let f = unsafe { &*frame };
    match unsafe { process::fork_current(f, &ctx, None, false, false) } {
        0 => errno(-12), // ENOMEM
        pid => pid,
    }
}

/// Copia argv/envp do userland. `ptr==0` = vazio (execve com envp
/// NULL e comum). Retorna as fatias (buffers estaticos do elf.rs).
pub(crate) fn copy_user_vec(
    ptr: usize,
    slot: usize,
) -> Option<([&'static [u8]; 64], usize)> {
    if ptr == 0 {
        return Some(([&[]; 64], 0));
    }
    crate::compat::linux::elf::copy_user_argv(ptr, slot)
}

/// Trava dos buffers estaticos de argv/envp do execve (ver
/// `elf::copy_user_argv`: BUFS_A/BUFS_B sao estaticos e compartilhados
/// por TODOS os execves).
///
/// Corrida real (2026-12-10, rodadas 24-25 do launch WebKitGTK/Surf):
/// o `execve_load` bloqueia em I/O de disco (virtio-blk/ext2 chamam
/// `scheduler()`) DEPOIS de copiar argv/envp p/ os buffers estaticos
/// e ANTES de consumi-los no `build_stack` — um execve concorrente
/// (o Surf spawnando o WebProcess de 170 MB enquanto o script do
/// probe executa os testes em paralelo) sobrescrevia os buffers e o
/// loader lia caminhos/argv misturados ("`/home/surfit2gtk-4.1/
/// WebKitWebProcess`", "`/bin/shllo-probe.log`", "`/home/glibcclon`").
/// Na rodada 24 a corrida explodiu: os 9 testes falharam com
/// "not found" e o Surf nem subiu. O WebProcess morrendo com
/// "cannot open display: " (vazio) e o mesmo defeito no envp: o
/// DISPLAY=:0 existe no env do pai (provado pelo `envtest`, rodada
/// 25) e se perde/corrompe na copia concorrente.
///
/// A trava serializa os tres pontos de entrada do execve (nativo,
/// Linux e execveat). Quem espera CEDE a CPU (`scheduler()`) em vez
/// de girar — girar travaria o unico nucleo, porque a preempcao nao
/// acontece no meio de uma syscall e o dono da trava precisa da CPU
/// p/ completar o I/O. O caminho (path) nao precisa da trava: cada
/// execve o copia p/ um buffer local logo no inicio (ver
/// `user_path_owned`), antes de qualquer I/O.
static EXECVE_ARG_LOCK_OWNER: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);

pub(crate) fn execve_arg_lock() {
    // Dono = pid (0 = livre). Se o processo morrer segurando a trava
    // (sinal no meio do execve), o do_exit a solta (ver
    // `execve_arg_release_on_exit`).
    let pid = crate::process::current_pid();
    while EXECVE_ARG_LOCK_OWNER
        .compare_exchange(
            0,
            pid,
            core::sync::atomic::Ordering::Acquire,
            core::sync::atomic::Ordering::Relaxed,
        )
        .is_err()
    {
        // Cede a CPU (nao gira): o dono pode estar bloqueado em I/O.
        unsafe { crate::process::scheduler(); }
    }
}

pub(crate) fn execve_arg_unlock() {
    EXECVE_ARG_LOCK_OWNER.store(0, core::sync::atomic::Ordering::Release);
}

/// Chamado pelo `do_exit`: se o processo que esta morrendo e o dono
/// da trava do execve, solta-a — senao todos os execves futuros
/// travariam para sempre. Seguro: pids nao sao reutilizados de
/// imediato, entao `owner == pid` so acontece se o morto e o dono.
pub(crate) fn execve_arg_release_on_exit(pid: usize) {
    if EXECVE_ARG_LOCK_OWNER.load(core::sync::atomic::Ordering::Relaxed) == pid
        && pid != 0
    {
        EXECVE_ARG_LOCK_OWNER.store(0, core::sync::atomic::Ordering::Release);
    }
}

/// Copia um caminho do usuario p/ um buffer local. `user_path_str`
/// usa UM buffer estatico — sem a copia, um execve/open concorrente
/// sobrescreve o caminho no meio do resolve/load (a mesma corrida
/// dos buffers de argv/envp, so que p/ o path).
pub(crate) fn user_path_owned(ptr: usize) -> Option<([u8; 256], usize)> {
    let p = user_path_str(ptr)?;
    let b = p.as_bytes();
    let n = core::cmp::min(b.len(), 255);
    let mut a = [0u8; 256];
    a[..n].copy_from_slice(&b[..n]);
    Some((a, n))
}

/// Carrega um ELF do initramfs, monta a pilha nova (argv/envp) e
/// atualiza o PCB atual (entry, stack, brk, nome, fs_base zerado).
/// Retorna (entry, rsp) ou None (ELF invalido / sem memoria).
/// Compartilhado pelo execve nativo (do_execve, que reescreve o frame
/// de interrupcao) e pelo execve Linux (syscalls.rs, que registra o
/// alvo para o stub `syscall` fazer sysret para ele).
/// Fase 1 do roadmap: o execve cria um espaco de endereco NOVO para o
/// processo e carrega o ELF LA (sob o CR3 novo). O espaco antigo e
/// destruido (ou tem a ref solta, se compartilhado com threads — as
/// outras threads do grupo ficam com ele ate sairem). Se o load falhar,
/// volta p/ o espaco antigo e o processo continua na imagem antiga
/// (o POSIX exige: execve falhado nao mata o processo).
pub(crate) fn execve_load(
    path: &str,
    argv: &[&[u8]],
    envp: &[&[u8]],
) -> Option<(usize, usize)> {
    let pcb = unsafe { process::current_pcb_pub() };
    if pcb.is_null() {
        return None;
    }
    // Backstop do check de execucao (Fase 8 item 23): o arquivo tem
    // que ser regular e executavel p/ o usuario (bit X p/
    // dono/grupo/outro; root passa sempre). O pre-check em
    // do_execve_linux/do_execveat_linux devolve EACCES; aqui a
    // falha vira None (ENOENT p/ quem chama) — a defesa e p/ o
    // execve nativo, que nao passa pelo pre-check.
    let (fmode, fuid, fgid) = crate::compat::linux::syscalls::file_owner_ids(path);
    if fmode & 0o170000 == 0o040000
        || !crate::process::perm_ok(fmode, fuid, fgid, 0o1)
    {
        return None;
    }
    // Suporte a `#!` (Fase 8 item 23, fix do item 36): se o arquivo
    // for um script, o programa carregado e o interpretador e o argv
    // e reescrito como [interp, opt-arg?, script, argv[1..]]. A
    // resolucao acontece ANTES de criar o espaco novo (so le
    // arquivos; nao toca no PCB nem no addrspace atual). O argv
    // reescrito ganha no max 2 entradas (interp + opt-arg) sobre
    // as 64 dos callers — o buffer fixo de 66 cobre.
    let (load_path_owned, argv_owned) =
        match crate::compat::linux::elf::resolve_shebang(path, argv) {
            Some(t) => t,
            None => return None,
        };
    let path = match core::str::from_utf8(&load_path_owned) {
        Ok(s) => s,
        Err(_) => return None,
    };
    let mut argv_refs: [&[u8]; 66] = [&[]; 66];
    if argv_owned.len() > 66 {
        return None;
    }
    for i in 0..argv_owned.len() {
        argv_refs[i] = &argv_owned[i];
    }
    let argv: &[&[u8]] = &argv_refs[..argv_owned.len()];
    let old_space = unsafe { (*pcb).addrspace };
    let new_space = crate::addrspace::addrspace_new();
    if new_space.is_null() {
        return None;
    }
    // Restaura o CR3 antigo e destroi o espaco novo (falha de load).
    // O espaco antigo nunca e nulo num processo de usuario — o
    // fallback p/ o CR3 do bootstrap existe so p/ nao destruir um
    // espaco que ainda e o CR3 ativo.
    // Devolve o `addrspace` do PCB junto (ver o comentario no
    // `activate(new_space)` abaixo): sem isso, apos uma falha o PCB
    // apontaria p/ o espaco novo destruido e o proximo switch-in
    // carregaria um CR3 liberado. O `pcb` vem por parametro (nao
    // capturado) p/ nao conflitar com a atribuicao abaixo.
    let restore_old = |pcb: *mut crate::process::PCB,
                       old: *mut crate::addrspace::AddrSpace,
                       new: *mut crate::addrspace::AddrSpace| {
        unsafe {
            (*pcb).addrspace = old;
            if old.is_null() {
                let bc = crate::addrspace::bootstrap_cr3();
                if bc != 0 {
                    crate::addrspace::load_cr3(bc);
                }
            } else {
                crate::addrspace::activate(old);
            }
            crate::addrspace::addrspace_destroy(new);
        }
    };
    // Troca p/ o espaco novo ANTES de carregar: os segmentos e a stack
    // sao escritos nos VAs do espaco novo (o load() e o build_stack()
    // escrevem em VAs de usuario — sob o CR3 antigo escreveriam na
    // imagem antiga).
    // BUG REAL 2026-12-08 (toybox no Gentoo): o `addrspace` do PCB
    // so era trocado p/ o novo NO FIM do execve_load. Se o scheduler
    // rodasse no meio do load — a leitura do arquivo no ext2 cede a
    // CPU (Ext2Guard com yield cooperativo / vq_wait) e o IRQ0
    // preempta —, o switch-in carregava o CR3 do `addrspace` do PCB
    // (ainda o ANTIGO, ver o scheduler) e a copia dos segmentos em
    // 0x400000 faultava em Ring 0 (EXC vec=14 err=0x2 cr2=0x400000,
    // no memcpy) e o kernel entrava em panic. Por isso o PCB ja
    // aponta p/ o espaco novo AQUI: qualquer switch-in no meio do
    // load restaura o CR3 novo e a copia funciona. O `restore_old`
    // devolve o antigo se o load falhar.
    unsafe {
        crate::addrspace::activate(new_space);
        (*pcb).addrspace = new_space;
    }
    let loaded = crate::compat::linux::elf::load(path, new_space);
    let loaded = match loaded {
        Some(l) => l,
        None => {
            // Diagnostico item 21: onde o load do collect2 falha.
            // Frames livres juntos: um binario grande falha no
            // map_anon_keep por falta de RAM (e nao por bug do
            // loader) — o numero aqui decide entre as duas causas.
            crate::serial_write_str("[EXEC] load fail path=");
            crate::serial_write_str(path);
            crate::serial_write_str(" free_frames=");
            crate::serial_write_num(crate::addrspace::frame_free_count());
            crate::serial_write_str("\n");
            // Falha: volta p/ o espaco antigo e destroi o novo.
            restore_old(pcb, old_space, new_space);
            return None;
        }
    };
    let (base, top) = crate::addrspace::map_user_stack(new_space);
    if base == 0 {
        crate::serial_write_str("[EXEC] stack fail (sem frames p/ topo da stack)\n");
        if loaded.dyn_base != 0 {
            crate::compat::linux::elf::dyn_slot_release(loaded.dyn_base);
        }
        restore_old(pcb, old_space, new_space);
        return None;
    }
    let rsp = crate::compat::linux::elf::build_stack(
        top,
        argv,
        envp,
        loaded.entry,
        loaded.at_entry,
        loaded.phdr,
        loaded.phnum,
        loaded.at_base,
    );
    // Diagnostico item 22 (T7, GPF no exit do busybox glibc): rsp
    // inicial e os 4 primeiros qwords do frame (argc, argv[0],
    // argv[1]/NULL, envp[0]) — p/ comparar com o rip da falta
    // (0x47ffdb8) e ver se o frame esta onde deveria.
    crate::serial_write_str("[EXEC] rsp=0x");
    crate::serial_write_hex(rsp);
    crate::serial_write_str(" frame:");
    unsafe {
        for i in 0..4 {
            crate::serial_write_str(" 0x");
            crate::serial_write_hex(*(rsp as *const usize).add(i));
        }
    }
    crate::serial_write_str("\n");
    if rsp == 0 {
        crate::serial_write_str("[EXEC] build_stack fail argc=");
        crate::serial_write_hex(argv.len());
        crate::serial_write_str(" envc=");
        crate::serial_write_hex(envp.len());
        crate::serial_write_str("\n");
        if loaded.dyn_base != 0 {
            crate::compat::linux::elf::dyn_slot_release(loaded.dyn_base);
        }
        restore_old(pcb, old_space, new_space);
        return None;
    }
    unsafe {
        // Sucesso: destroi o espaco antigo (ja nao e o CR3 atual). Se
        // ele for compartilhado com threads (refcount > 1), so solta a
        // referencia — as outras threads ficam com ele.
        if !old_space.is_null() {
            if (*old_space).refcount > 1 {
                crate::addrspace::addrspace_release(old_space);
            } else {
                crate::addrspace::addrspace_destroy(old_space);
            }
        }
        (*pcb).addrspace = new_space;
        (*pcb).entry = loaded.entry as usize;
        (*pcb).user_stack_base = base;
        (*pcb).user_stack_size = crate::addrspace::USER_STACK_SIZE;
        (*pcb).brk_base = (loaded.brk_base + 4095) & !4095;
        (*pcb).brk_end = (*pcb).brk_base;
        // Demand paging do brk: registra a faixa no espaco novo.
        (*new_space).brk_base = (*pcb).brk_base;
        // Slot ET_DYN: a imagem nova ja pegou o slot dela no load();
        // libera a ref do slot antigo (que o fork pode ter compartilhado
        // com o pai — o pai mantem a dele). So depois do load OK: se o
        // load falhasse, o processo continuaria na imagem antiga.
        let old_dyn = (*pcb).dyn_base;
        if old_dyn != 0 {
            crate::compat::linux::elf::dyn_slot_release(old_dyn);
        }
        (*pcb).dyn_base = loaded.dyn_base;
        // FPU/SSE: imagem nova comeca com o estado padrao (fninit +
        // MXCSR 0x1F80 no proximo fpu_restore — como o Linux, que
        // reseta o estado de FP no execve). Sem isto, um programa que
        // mexeu no MXCSR/FCW contaminaria a imagem seguinte.
        (*pcb).fpu_ok = false;
        // /proc (Fase 6 item 29): cmdline novo + segmentos do maps
        // novo (o execve troca a imagem — o cmdline/maps velho nao
        // pode ficar). start_ms NAO muda (e da criacao do processo).
        crate::compat::linux::elf::pcb_set_cmdline(pcb, argv);
        crate::compat::linux::elf::pcb_set_maps(pcb, &loaded);
        // Nova imagem: sem TLS ate o proximo arch_prctl SET_FS.
        (*pcb).fs_base = 0;
        crate::compat::linux::star::set_fs_base(0);
        // FD_CLOEXEC (Fase 2 item 9): fds marcados com O_CLOEXEC
        // fecham no execve (o musl usa isso em pipe2/eventfd2/etc.).
        // CLONE_FILES: se a tabela e compartilhada com outras threads
        // (refs > 1), o execve desanexa — a nova imagem ganha uma
        // copia propria (o execve nao mata as threads irmas aqui, e a
        // tabela compartilhada ficaria aliada a elas).
        if !(*pcb).fds.is_null() && (*(*pcb).fds).refs > 1 {
            let t = process::fdtable_fork_copy((*pcb).fds);
            if !t.is_null() {
                process::fdtable_release((*pcb).fds);
                (*pcb).fds = t;
            }
        }
        for i in 0..process::FD_TABLE_SIZE {
            if (*(*pcb).fds).entries[i].spare & process::FD_CLOEXEC != 0 {
                process::fd_close(i);
            }
        }
        // Semântica POSIX do execve (Fase 2 item 9 — antes não resetava
        // nada disto): handlers instalados voltam p/ SIG_DFL (os
        // SIG_IGN ficam ignorados), sinais pendentes somem, pdeathsig
        // e altstack somem, timers/alarm desligam, dumpable volta a 1.
        // Preservados: máscara de sinais, pgid, nice, rlimits,
        // no_new_privs.
        for i in 0..32usize {
            if (*pcb).sig_handlers[i].handler > 1 {
                (*pcb).sig_handlers[i].handler = 0;
                (*pcb).sig_handlers[i].flags = 0;
                (*pcb).sig_handlers[i].restorer = 0;
                (*pcb).sig_handlers[i].mask = 0;
            }
        }
        (*pcb).sig_pending = 0;
        for i in 0..32usize {
            (*pcb).sig_info[i] = crate::process::SigInfo::empty();
        }
        (*pcb).pdeathsig = 0;
        (*pcb).altstack_base = 0;
        (*pcb).altstack_size = 0;
        (*pcb).altstack_flags = 0;
        (*pcb).suspend_restore = false;
        (*pcb).suspend_oldmask = 0;
        for i in 0..3usize {
            (*pcb).itimers[i] = crate::process::Itimer::empty();
        }
        (*pcb).alarm_at = 0;
        (*pcb).dumpable = 1;
        // Bits setuid/setgid do arquivo (Fase 8 item 30): o execve
        // aplica o dono do arquivo como euid/egid — e o que faz o
        // /bin/sudo (04755, root) sair do uid 1000 e poder virar
        // root. Sem o bit, euid volta p/ ruid (e suid acompanha o
        // euid novo). Com no_new_privs, os bits sao ignorados e os
        // ids efetivos ficam como estao (como o Linux).
        let (fmode, fuid, fgid) =
            crate::compat::linux::syscalls::file_owner_ids(path);
        if !(*pcb).no_new_privs {
            if fmode & 0o4000 != 0 {
                (*pcb).euid = fuid;
            } else {
                (*pcb).euid = (*pcb).uid;
            }
            if fmode & 0o2000 != 0 {
                (*pcb).egid = fgid;
            } else {
                (*pcb).egid = (*pcb).gid;
            }
            (*pcb).suid = (*pcb).euid;
            (*pcb).sgid = (*pcb).egid;
        }
        // Capabilities no execve (Fase 8 item 34): root (ruid/euid
        // 0, ex.: binario setuid-root) ganha o efetivo cheio;
        // senao, permitido' = herdavel & limitante e efetivo' = 0;
        // com no_new_privs, permitido' = permitido & limitante.
        crate::caps::apply_execve(pcb);
        // Nome do processo = caminho (truncado a 63).
        let n = core::cmp::min(path.len(), 63);
        core::ptr::copy_nonoverlapping(
            path.as_ptr(),
            core::ptr::addr_of_mut!((*pcb).name).cast::<u8>(),
            n,
        );
        (*pcb).name[n] = 0;
    }
    Some((loaded.entry as usize, rsp))
}

/// execve(path, argv, envp): carrega o ELF do initramfs e REESCREVE
/// o frame de retorno da syscall para o entry point novo (mesmo pid,
/// como no POSIX). Retorna 0 (nunca observado em sucesso) ou -errno.
/// A trava `execve_arg_lock` serializa com os outros execves (os
/// buffers de argv/envp sao estaticos e compartilhados — ver o
/// comentario na trava); o caminho vai p/ um buffer local.
pub(crate) fn do_execve(
    frame: *mut Frame,
    path_addr: usize,
    argv_addr: usize,
    envp_addr: usize,
) -> usize {
    execve_arg_lock();
    let r = do_execve_inner(frame, path_addr, argv_addr, envp_addr);
    execve_arg_unlock();
    r
}

fn do_execve_inner(
    frame: *mut Frame,
    path_addr: usize,
    argv_addr: usize,
    envp_addr: usize,
) -> usize {
    // Caminho p/ buffer local (nao o estatico do user_path_str).
    let (path_buf, path_len) = match user_path_owned(path_addr) {
        Some(t) => t,
        None => return errno(-14),
    };
    let path = match core::str::from_utf8(&path_buf[..path_len]) {
        Ok(s) => s,
        Err(_) => return errno(-14),
    };
    // Check de execucao (Fase 8 item 23): sem bit X p/ o usuario,
    // EACCES — ver o pre-check do execve Linux em syscalls.rs.
    {
        let (fmode, fuid, fgid) =
            crate::compat::linux::syscalls::file_owner_ids(path);
        if fmode & 0o170000 == 0o040000
            || !crate::process::perm_ok(fmode, fuid, fgid, 0o1)
        {
            return errno(-13);
        }
    }
    let (argv, argc) = match copy_user_vec(argv_addr, 0) {
        Some(t) => t,
        None => return errno(-14),
    };
    let (envp, envc) = match copy_user_vec(envp_addr, 1) {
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
    let (entry, rsp) = match execve_load(path, &argv_refs[..argc], &envp_refs[..envc]) {
        Some(t) => t,
        None => return errno(-2), // ENOENT / ENOEXEC / ENOMEM
    };
    // Reescreve o frame de interrupcao: o iretq do isr_common vai
    // para o entry point novo, em Ring 3, com a pilha nova.
    set_ret_ctx(frame, [entry, 0x1B, 0x202, rsp, 0x23]);
    // Estado de registradores do execve (ABI do Linux): a imagem
    // nova comeca com os GPRs zerados. O frame de retorno da
    // syscall carrega os registradores do processo ANTIGO (o shell
    // que chamou o execve: %rdx = envp, um endereco da stack dele).
    // A glibc (_start) passa o %rdx como rtld_fini p/ o
    // __libc_start_main, que o registra via __cxa_atexit — e no exit
    // o __run_exit_handlers pula p/ esse endereco de stack e morre
    // com SIGSEGV (rip no stack, addr=0x4 — visto no bigbin de
    // 100 MB, que rodava o main e morria so no exit). O musl ignora
    // o rtld_fini, por isso os binarios do ORRA nunca viram o
    // buraco. No Linux o %rdx na entrada e 0 p/ estatico (o
    // endereco do ld.so p/ dinamico — o ORRA nao tem ld.so
    // separado; 0 aqui). O spawn_elf nao precisa disto (PCB novo,
    // regs zerados); so o execve reusa o PCB e o frame.
    unsafe {
        (*frame).rax = 0;
        (*frame).rbx = 0;
        (*frame).rcx = 0;
        (*frame).rdx = 0;
        (*frame).rsi = 0;
        (*frame).rdi = 0;
        (*frame).rbp = 0;
        (*frame).r8 = 0;
        (*frame).r9 = 0;
        (*frame).r10 = 0;
        (*frame).r11 = 0;
        (*frame).r12 = 0;
        (*frame).r13 = 0;
        (*frame).r14 = 0;
        (*frame).r15 = 0;
    }
    0
}

/// dup(fd): duplica para o menor fd livre.
pub(crate) fn do_dup(fd: usize) -> usize {
    match unsafe { process::fd_dup(fd) } {
        Some(n) => n,
        None => errno(-9),
    }
}

/// dup2(oldfd, newfd).
pub(crate) fn do_dup2(oldfd: usize, newfd: usize) -> usize {
    match unsafe { process::fd_dup2(oldfd, newfd) } {
        Some(n) => n,
        None => errno(-9),
    }
}

/// pipe(fds) / pipe2(fds, flags): dois fds sobre o transporte AF_UNIX
/// (ring buffer do socket.rs). Na pratica o par e bidirecional; o uso
/// como pipe (escrita num fd, leitura no outro) funciona (ver
/// syscalls.rs). `flags` (so p/ pipe2): O_NONBLOCK (0x800) e
/// O_CLOEXEC (0x80000) — antes eram ignorados e o pipe2 voltava com
/// fds bloqueantes: o libevent (evutil_make_internal_pipe_) usa
/// pipe2(O_NONBLOCK|O_CLOEXEC) p/ o par de sinais e o event_assign
/// abortava no assert de O_NONBLOCK (corrida 21 do evtest2, rc=-6).
pub(crate) fn do_pipe(fds_addr: usize, flags: usize) -> usize {
    if !user_range_ok(fds_addr, 8) {
        return errno(-14);
    }
    let a = match crate::socket::create() {
        Some(e) => e,
        None => return errno(-24),
    };
    let b = match crate::socket::create() {
        Some(e) => e,
        None => {
            crate::socket::destroy(a);
            return errno(-24);
        }
    };
    crate::socket::finish_connect(a, b);
    let fa = match unsafe { process::fd_alloc(process::FD_SOCKET as u8, a as u16) } {
        Some(f) => f,
        None => {
            crate::socket::destroy(a);
            crate::socket::destroy(b);
            return errno(-24);
        }
    };
    let fb = match unsafe { process::fd_alloc(process::FD_SOCKET as u8, b as u16) } {
        Some(f) => f,
        None => {
            unsafe {
                process::fd_close(fa);
            }
            crate::socket::destroy(a);
            crate::socket::destroy(b);
            return errno(-24);
        }
    };
    if flags & 0x800 != 0 {
        unsafe {
            process::fd_set_nonblock(fa, true);
            process::fd_set_nonblock(fb, true);
        }
    }
    if flags & 0x80000 != 0 {
        unsafe {
            process::fd_set_cloexec(fa, true);
            process::fd_set_cloexec(fb, true);
        }
    }
    unsafe {
        *(fds_addr as *mut i32) = fa as i32;
        *(fds_addr as *mut i32).add(1) = fb as i32;
    }
    0
}

/// lseek(fd, offset, whence): arquivos do initramfs e memfd.
/// Retorna o offset novo, ou -ESPIPE (29) se nao for seekable.
pub(crate) fn do_lseek(fd: usize, offset: usize, whence: usize) -> usize {
    let entry = match unsafe { process::fd_get(fd) } {
        Some(e) => e,
        None => return errno(-9),
    };
    let size = match entry.kind as usize {
        k if k == process::FD_TMP => crate::tmpfs::tmp_len(entry.sock as usize),
        k if k == process::FD_FILE => {
            let idx = entry.sock as usize;
            if idx >= crate::initramfs::FILES.len() {
                return errno(-9);
            }
            crate::initramfs::FILES[idx].data.len()
        }
        k if k == process::FD_SYS => {
            crate::compat::linux::syscalls::sys_content(entry.sock as u8).len()
        }
        // /proc e /sys dinamico (Fase 6 item 29): tamanho 0 no /proc
        // (convencao do Linux) e 4096 no /sys (convencao do sysfs).
        k if k == process::FD_PROC => 0,
        k if k == process::FD_SYSDYN => 4096,
        k if k == process::FD_MEMPOOL => {
            match crate::anon::memfd_info(entry.sock as usize) {
                Some((_, sz)) => sz,
                None => return errno(-9),
            }
        }
        k if k == process::FD_BLK => match blk_window(process::FD_BLK, entry.sock) {
            Some((_, cap)) => cap as usize,
            None => return errno(-5), // EIO: particao sumiu
        },
        k if k == process::FD_USBBLK => match blk_window(process::FD_USBBLK, entry.sock) {
            Some((_, cap)) => cap as usize,
            None => return errno(-5), // EIO: particao sumiu
        },
        k if k == process::FD_KERNEL => crate::kernelimg::total_size() as usize,
        k if k == process::FD_EXT2 => match crate::ext2::stat_ino(entry.sock as u32) {
            Ok(inode) => inode.size as usize,
            Err(_) => return errno(-9),
        },
        _ => return errno(-29), // ESPIPE
    };
    let off = entry.off as isize;
    let new_off = match whence {
        0 => offset as isize,          // SEEK_SET
        1 => off + offset as isize,    // SEEK_CUR
        2 => size as isize + offset as isize, // SEEK_END
        _ => return errno(-22),        // EINVAL
    };
    // tmpfs (item 13): o Linux permite seek alem do EOF — o proximo
    // write cria um buraco de zeros (o tmp_write ja zera o gap). O
    // teto e o tamanho maximo de um arquivo tmpfs (TMP_MAX_FILE);
    // alem dele, EINVAL. O ext2 (item 21) segue o mesmo contrato: o
    // ld escreve a saida buscando alem do EOF (o arquivo nasce com
    // tamanho 0 e a 1a secao vai p/ alem dos headers) — com o teto
    // em `size` o seek dava EINVAL e o ld falhava com "file
    // truncated". O write alem do EOF ja cria buraco (blocos nao
    // alocados leem zero). Teto: 4 GiB-1 (u32, o alcance do
    // inode.size); alem disso o write falha com EFBIG. Bloco
    // (/dev/vda, pendrive), /dev/kernel, initramfs e memfd mantem
    // o teto em `size` (dispositivo nao estende; initramfs e so
    // leitura).
    let limit = if entry.kind as usize == process::FD_TMP {
        crate::tmpfs::TMP_MAX_FILE
    } else if entry.kind as usize == process::FD_EXT2 {
        0xFFFF_FFFFusize
    } else {
        size
    };
    if new_off < 0 || new_off as usize > limit {
        return errno(-22);
    }
    unsafe {
        let pcb = process::current_pcb_pub();
        if !pcb.is_null() {
            (*(*pcb).fds).entries[fd].off = new_off as u64;
        }
    }
    new_off as usize
}

/// Metadados de um fd para fstat: (tamanho, modo, e_diretorio).
/// Modo no formato Unix (tipo + permissoes).
pub(crate) fn fd_stat(fd: usize) -> Option<(usize, u32, bool)> {
    // Despacho por KIND (nao por numero): com o close real + o
    // fd_alloc a partir de 0, um arquivo pode estar no fd 0/1/2.
    // Antes era `if fd <= 2 { char device }` — um arquivo no fd 0
    // voltava como char device.
    let entry = unsafe { process::fd_get(fd) }?;
    match entry.kind as usize {
        k if k == process::FD_STD => Some((0, 0o020666, false)), // stdio: char device
        k if k == process::FD_PTY_MASTER => Some((0, 0o020666, false)), // pty: char device
        k if k == process::FD_PTY_SLAVE => Some((0, 0o020666, false)),
        k if k == process::FD_TTY => Some((0, 0o020600, false)), // /dev/tty0: char device
        k if k == process::FD_FILE => {
            let idx = entry.sock as usize;
            if idx >= crate::initramfs::FILES.len() {
                return None;
            }
            let f = &crate::initramfs::FILES[idx];
            let mode = if f.path.ends_with(".elf") { 0o100755 } else { 0o100644 };
            Some((f.data.len(), mode, false))
        }
        k if k == process::FD_SYS => {
            // /sys minimo (Fase 7): arquivo regular somente-leitura.
            let data = crate::compat::linux::syscalls::sys_content(entry.sock as u8);
            Some((data.len(), 0o100444, false))
        }
        // /proc e /sys dinamico (Fase 6 item 29): arquivo gerado,
        // tamanho 0 no /proc e 4096 no /sys (convencao do sysfs).
        k if k == process::FD_PROC => Some((0, 0o100444, false)),
        k if k == process::FD_SYSDYN => Some((4096, 0o100444, false)),
        k if k == process::FD_FB0 => Some((0, 0o020600, false)),
        k if k == process::FD_BLK => Some((
            blk_window(process::FD_BLK, entry.sock).map(|(_, cap)| cap as usize).unwrap_or(0),
            0o060600,
            false,
        )),
        k if k == process::FD_USBBLK => Some((
            blk_window(process::FD_USBBLK, entry.sock).map(|(_, cap)| cap as usize).unwrap_or(0),
            0o060600,
            false,
        )),
        k if k == process::FD_KERNEL => Some((
            crate::kernelimg::total_size() as usize,
            0o020600,
            false,
        )),
        k if k == process::FD_SOCKET => Some((0, 0o140777, false)),
        k if k == process::FD_MEMPOOL => {
            let (_, sz) = crate::anon::memfd_info(entry.sock as usize)?;
            Some((sz, 0o100644, false))
        }
        k if k == process::FD_NULL => Some((0, 0o020666, false)),
        k if k == process::FD_URANDOM => Some((0, 0o020666, false)),
        k if k == process::FD_INPUT_EVENT0 => Some((0, 0o020600, false)),
        k if k == process::FD_INPUT_EVENT1 => Some((0, 0o020600, false)),
        k if k == process::FD_INPUT_EVENT2 => Some((0, 0o020600, false)),
        k if k == process::FD_DIR => Some((4096, 0o040755, true)),
        // tmpfs (item 13): diretorio aninhado; `sock` = indice do no.
        k if k == process::FD_TMPDIR => Some((
            4096,
            crate::tmpfs::tmp_node_mode(entry.sock as usize),
            true,
        )),
        k if k == process::FD_EXT2 => {
            let inode = match crate::ext2::stat_ino(entry.sock as u32) {
                Ok(i) => i,
                Err(_) => return None,
            };
            Some((
                inode.size as usize,
                inode.mode as u32,
                inode.mode & 0o170000 == 0o040000,
            ))
        }
        _ => None,
    }
}

pub(crate) fn do_getpid() -> usize {
    process::current_pid()
}

pub(crate) fn do_yield() -> usize {
    // Sem flush aqui: o compositor publica a tela so quando is_dirty
    // (ioctl FB_FLUSH). Yield apenas cede a CPU.
    unsafe {
        process::scheduler();
    }
    0
}

/// kill(pid, sig) — compartilhado pela syscall Linux 62 e pela
/// nativa 31 (Fase 6 item 28: o shell precisa mandar sinais p/ o PID 1
/// — poweroff/reboot/halt — e a ABI nativa nao tinha kill).
/// sig=0 = so testa a existencia. pid>0: o pid; pid=0: o grupo do
/// chamador; pid=-1: todos menos o chamador E menos o PID 1 (o Linux
/// exclui o init; aqui o pid 1 e o init de verdade, mata-lo com
/// SIGKILL seria panic do kernel — ver do_exit); pid<-1: o grupo -pid.
///
/// Permissao (Fase 8 item 23): o remetente precisa ter euid 0
/// (CAP_KILL) ou euid igual ao ruid ou ao suid do alvo — a regra do
/// kill(2) do Linux. Sem permissao: -EPERM (-1). Vale tambem p/
/// sig=0 (o Linux retorna EPERM no teste de existencia). Em grupo
/// (pid 0/-1/<-1) os alvos sem permissao sao pulados em silencio; se
/// nenhum alvo recebeu mas havia alvos vivos, retorna -EPERM (se nao
/// havia alvo nenhum, -ESRCH como antes). O init (euid 0) nao e
/// afetado: o desligamento usa kill(-1) como root.
pub(crate) fn do_kill(pid: i64, sig: usize) -> usize {
    if sig > 31 {
        return errno(-22);
    }
    let cur = process::current_pid();
    let my_euid = process::current_euid();
    let my_pgid = unsafe {
        let pcb = process::current_pcb_pub();
        if pcb.is_null() {
            cur
        } else {
            (*pcb).pgid
        }
    };
    // O remetente pode sinalizar o alvo?
    let permitted = |target: usize| -> bool {
        if my_euid == 0 || crate::caps::capable(crate::caps::CAP_KILL) {
            return true;
        }
        match process::ruid_suid_of_pid(target) {
            Some((ruid, suid)) => my_euid == ruid || my_euid == suid,
            None => false,
        }
    };
    let (mut delivered, mut existed) = (0usize, 0usize);
    unsafe {
        if pid > 0 {
            let target = pid as usize;
            let p = process::find_pid(target);
            if !p.is_null() && (*p).state != process::ProcState::Zombie {
                existed = 1;
                if permitted(target) {
                    if sig == 0 {
                        delivered = 1;
                    } else if process::deliver_to_pid(target, sig, -1) {
                        delivered = 1;
                    }
                }
            }
        } else if pid == 0 || pid < -1 {
            // Grupo do chamador (pid 0) ou grupo -pid.
            let pgid = if pid == 0 { my_pgid } else { (-pid) as usize };
            let mut p = process::process_list_head();
            while !p.is_null() {
                if (*p).pgid == pgid && (*p).state != process::ProcState::Zombie
                {
                    existed += 1;
                    if permitted((*p).pid) {
                        if sig == 0 {
                            delivered += 1;
                        } else {
                            process::queue_signal(p, sig, -1, cur as i32, 0, 0);
                            if sig == 18 {
                                (*p).stopped = false;
                                (*p).sig_pending &= !((1u64 << 17) | (1u64 << 18));
                            }
                            delivered += 1;
                        }
                    }
                }
                p = (*p).next;
            }
        } else {
            // pid == -1: todos menos o chamador e menos o PID 1 (init).
            let mut p = process::process_list_head();
            while !p.is_null() {
                let ppid = (*p).pid;
                if ppid != cur && ppid != 1 && (*p).state != process::ProcState::Zombie
                {
                    existed += 1;
                    if permitted(ppid) {
                        if sig != 0 {
                            process::queue_signal(p, sig, -1, cur as i32, 0, 0);
                        }
                        delivered += 1;
                    }
                }
                p = (*p).next;
            }
        }
    };
    if delivered > 0 {
        0
    } else if existed > 0 {
        errno(-1) // EPERM: havia alvo vivo, mas sem permissao
    } else {
        errno(-3) // ESRCH: nenhum alvo
    }
}

pub(crate) fn do_exit(code: usize) -> usize {
    let pid = process::current_pid();
    // Trava do execve: se o processo morre segurando-a (sinal no meio
    // do execve), solta-a — senao os proximos execves travariam.
    execve_arg_release_on_exit(pid);
    // O PID 1 (init) nunca pode morrer: sem ele nao ha quem reapa os
    // orfaos nem quem reinicie os servicos (Fase 6 item 28). Igual ao
    // Linux, que da panic quando o init morre.
    if pid == 1 {
        panic!("PID 1 (init) morreu — o sistema nao pode continuar (Fase 6 item 28)");
    }
    // Fase 6 item 35: se o processo que morre e o supervisor que
    // reivindicou o display (xstart), libera a reivindicacao — senao
    // o proximo X nao conseguiria mapear o fb0.
    crate::drivers::vesa::fb_clear_on_exit(pid as u32);
    serial_write_str("exit pid=");
    serial_write_num(pid);
    serial_write_str(" code=");
    serial_write_num(code);
    let pcb = unsafe { process::find_pid(pid) };
    if !pcb.is_null() {
        unsafe {
            // Thread (CLONE_CHILD_CLEARTID): zera o tid no endereco
            // guardado — o pthread_join do pai espera via futex nesse
            // endereco (o WAIT faz polling do valor, entao basta zerar).
            if (*pcb).clear_tid != 0
                && crate::syscall::user_range_ok((*pcb).clear_tid, 4)
            {
                *((*pcb).clear_tid as *mut u32) = 0;
            }
            // Solta a tabela de FDs (CLONE_FILES): -1 ref; so quando
            // chega a 0 os fds sao fechados (libera endpoints de socket
            // — refcount: sem isso o peer de um pipe nunca via o EOF e
            // o leitor (ex.: popen) bloqueava para sempre). Uma thread
            // saindo NAO fecha os fds do grupo — as outras threads
            // continuam usando a mesma tabela. O ponteiro e anulado
            // p/ o /proc de um zombie nao dereferenciar tabela morta.
            process::fdtable_release((*pcb).fds);
            (*pcb).fds = core::ptr::null_mut();
            // Slot ET_DYN: libera a ref deste processo. O fork pode ter
            // compartilhado o slot com o pai — o refcount protege o pai.
            if (*pcb).dyn_base != 0 {
                crate::compat::linux::elf::dyn_slot_release((*pcb).dyn_base);
                (*pcb).dyn_base = 0;
            }
            // Seguranca (Fase 8 item 34): solta os namespaces (o
            // ultimo processo de um namespace de montagem com /home
            // desmonta o ext2 de verdade) e o filtro seccomp.
            crate::namespaces::release_current();
            (*pcb).seccomp_filter = None;
            (*pcb).seccomp_mode = 0;
            // Espaco de endereco (Fase 1 do roadmap): solta a
            // referencia — em falta de ref (0) o espaco e enfileirado
            // p/ o reaper destruir no scheduler (item 4; ver
            // addrspace_release/process::reaper_run). O snapshot do
            // frame de retorno deixa de valer (o processo morreu).
            (*pcb).frame_snap_valid = false;
            let sp = (*pcb).addrspace;
            crate::addrspace::addrspace_release(sp);
            (*pcb).addrspace = core::ptr::null_mut();
            // Órfãos (Fase 2 item 9): pdeathsig nos filhos + re-parent
            // p/ o subreaper mais próximo (ou ficam com o pai morto e
            // o reaper de órfãos do scheduler libera o zombie depois).
            process::reparent_children(pid);
            (*pcb).exit_code = code;
            (*pcb).state = process::ProcState::Zombie;
            // SIGCHLD p/ o pai (Fase 8 item 23, fix do RERUN2f): o
            // kernel nunca avisava o pai da morte do filho — um pai
            // bloqueado em sigsuspend (o xdm, em WaitForChild)
            // dormia para sempre e o display nunca reiniciava apos
            // a sessao (o greeter nao voltava; o pai nem morria, so
            // ficava parado). O waitpid bloqueante (por polling) nao
            // precisava do sinal, por isso ninguem notou. Sem handler
            // o sinal e descartado (pending_action descarta CHLD por
            // padrao); com handler (xdm) ele acorda o sigsuspend e o
            // pai reapa e reinicia o display. si_code: CLD_EXITED (1)
            // ou CLD_KILLED (2).
            let ppid = (*pcb).ppid;
            if ppid != 0 && ppid != pid {
                let parent = process::find_pid(ppid);
                if !parent.is_null() {
                    let sicode = if (*pcb).exit_sig != 0 { 2 } else { 1 };
                    process::queue_signal(parent, 17, sicode, pid as i32, 0, 0);
                }
            }
        }
        serial_write_str(" found\n");
    } else {
        serial_write_str(" NOTFOUND\n");
    }
    // Nunca retorna: o scheduler troca para o proximo processo RUNNING.
    unsafe {
        process::scheduler();
    }
    // Se nao houver outro processo RUNNING, o scheduler volta — halt.
    loop {
        unsafe {
            core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
        }
    }
}

/// Gancho chamado no inicio de cada syscall (nativa e Linux).
/// A cada 200.000 syscalls: cede a CPU via `scheduler()` (preempcao
/// cooperativa — sem isso um processo em loop de syscalls mata de fome
/// os outros processos) e, no virtio-gpu, empurra o framebuffer para o
/// host (`vesa::flush()`). Motivo do flush aqui: o Xfbdev (KDrive) nunca
/// emite FBIOPAN_DISPLAY — ele so pinta na memoria do fb — entao o unico
/// jeito do screendump do QEMU ver o X e flushar periodicamente.
/// Custo: 1 TRANSFER de 4 MB por chamada; a ~10 Hz sao ~40 MB/s.
static mut SYSCALL_TICK: u64 = 0;

pub(crate) fn tick_hook() {
    unsafe {
        SYSCALL_TICK = SYSCALL_TICK.wrapping_add(1);
        // Preempção (Fase 1 item 3): se o quantum do processo
        // expirou enquanto ele estava numa syscall (a IRQ0 não pode
        // preemptar Ring 0), cede a CPU aqui, na entrada da syscall
        // — antes de qualquer trabalho e sem nenhum lock segurado.
        // É o que preempta um processo em loop de syscalls (o
        // tick_hook já cedia a cada 200k syscalls; agora cede a cada
        // quantum expirado).
        crate::process::maybe_resched();
        // Fallback de quantum sem IRQ0 (PC real, 2026-12-16): se o
        // relogio (TSC) andou >= 50 ms e IRQ_TICKS nao avancou, o
        // timer nao esta sendo entregue — sem isto um processo em
        // loop de syscalls monopoliza a CPU (NEED_RESCHED so vem
        // do IRQ0). Com IRQ0 vivo, IRQ_TICKS avanca ~50 no periodo
        // e o fallback nunca dispara.
        if SYSCALL_TICK % 1024 == 0 {
            static mut LAST_CHECK_MS: u64 = 0;
            static mut LAST_IRQ_TICKS: u64 = 0;
            let now_ms = crate::drivers::pit::now_ms();
            let irq_ticks = crate::drivers::pic::IRQ_TICKS
                .load(core::sync::atomic::Ordering::Relaxed);
            if now_ms.wrapping_sub(LAST_CHECK_MS) >= 50 {
                if irq_ticks == LAST_IRQ_TICKS && LAST_CHECK_MS != 0 {
                    crate::process::NEED_RESCHED
                        .store(true, core::sync::atomic::Ordering::Relaxed);
                    crate::process::maybe_resched();
                }
                LAST_CHECK_MS = now_ms;
                LAST_IRQ_TICKS = irq_ticks;
            }
        }
        // Flush do fb no contexto da syscall (2026-12-04): o flush
        // periodico do init_thread NAO atualiza o display (o screendump
        // fica no padrao da Fase 4 mesmo com o fb contendo o stipple e
        // os comandos TRANSFER+FLUSH completando com OK); o flush no
        // tick_hook funcionava (02:27, screendump com o stipple do X).
        // O try_lock em scanout_flush impede a concorrencia entre dois
        // contextos flushando ao mesmo tempo (o motivo da remocao
        // anterior). So no virtio. O Xfbdev nunca emite FBIOPAN_DISPLAY.
        if SYSCALL_TICK % 200_000 == 0 {
            crate::process::scheduler();
            if crate::drivers::vesa::is_virtio() {
                let _ = crate::drivers::vesa::flush();
            }
        }
    }
}

/// Chamado por syscall_entry.asm quando frame.vector == 0x80.
/// Escreve o valor de retorno de volta em frame.rax.
#[no_mangle]
pub extern "C" fn syscall_dispatch(frame: *mut Frame) {
    // Gancho de preempcao cooperativa + flush do fb (Fase 6, 2026-12-04):
    // um processo em loop de syscalls (ex.: Xfbdev em writev) nunca cede
    // a CPU e o escalonador cooperativo nunca roda init/child; sem isso o
    // flush periodico do fb nunca acontecia e o screendump ficava parado.
    tick_hook();
    let f = unsafe { &mut *frame };
    let result: usize = match f.rax {
        SYS_EXIT => do_exit(f.rdi),
        SYS_WRITE => do_write(f.rdi, f.rsi, f.rdx),
        SYS_READ => do_read(f.rdi, f.rsi, f.rdx),
        SYS_OPEN => do_open(f.rdi),
        SYS_MMAP => do_mmap(f.rdi, f.rsi, f.rdx, f.r10, f.r8, f.r9),
        SYS_IOCTL => do_ioctl(f.rdi, f.rsi, f.rdx),
        SYS_CLOSE => do_close(f.rdi),
        SYS_SOCKET => do_socket(),
        SYS_BIND => do_bind(f.rdi, f.rsi, f.rdx),
        SYS_LISTEN => do_listen(f.rdi, f.rsi),
        SYS_ACCEPT => do_accept(f.rdi),
        SYS_CONNECT => do_connect(f.rdi, f.rsi, f.rdx),
        SYS_POLL => do_poll(f.rdi, f.rsi, f.rdx),
        SYS_MEMFD_CREATE => do_memfd_create(),
        SYS_UNLINK => 0,
        SYS_MUNMAP => do_munmap(f.rdi, f.rsi),
        SYS_YIELD => do_yield(),
        SYS_FCNTL => 0, // fcntl: no-op por ora (flags ignoradas)
        SYS_BRK => do_brk(f.rdi),
        SYS_WAITPID => do_waitpid(f.rdi, f.rsi, f.rdx),
        SYS_FORK => do_fork(frame),
        SYS_EXECVE => do_execve(frame, f.rdi, f.rsi, f.rdx),
        SYS_GETPID => do_getpid(),
        SYS_SOCKETPAIR => do_socketpair(f.rdi, f.rsi, f.rdx, f.r10),
        SYS_FTRUNCATE => do_ftruncate(f.rdi, f.rsi),
        SYS_DUP => do_dup(f.rdi),
        SYS_DUP2 => do_dup2(f.rdi, f.rsi),
        SYS_PIPE => do_pipe(f.rdi, 0),
        SYS_LSEEK => do_lseek(f.rdi, f.rsi, f.rdx),
        SYS_KILL => do_kill(f.rdi as i64, f.rsi),
        _ => errno(-38), // -ENOSYS
    };
    f.rax = result;
    // Sinais pendentes no retorno p/ Ring 3 (item 9): o iretq do
    // stub pula p/ o handler. Se a syscall foi exit/execve, o
    // processo já não é o mesmo (ou é zombie) e o hook é no-op.
    unsafe {
        deliver_pending_frame(frame);
    }
}

/// Despacho de IRQ do PIC (vetores 0x20..0x2F), chamado por
/// `irq_common` (syscall_entry.asm) com o frame em rdi. Delega para
/// `pic::irq_dispatch`, que so marca flags/contadores e faz EOI —
/// nunca usa serial nem locks (ver pic.rs).
///
/// Preempção por timer (Fase 1 item 3 do roadmap): no IRQ0, cobra
/// o quantum do processo atual (`timer_tick`) e, se expirou,
/// preempta — mas SÓ se a IRQ interrompeu Ring 3 (CS==0x1B no frame
/// da CPU, que fica logo acima do `Frame`: RIP@+128, CS@+136, ou
/// seja, o qword 17 a partir da base do frame). Interrompeu Ring 0
/// (syscall, kernel): o kernel nunca é preemptado no meio de uma
/// seção crítica (spin::Mutex) — o pedido fica pendente (NEED_RESCHED)
/// e o `tick_hook`, na entrada da próxima syscall, atende.
#[no_mangle]
pub extern "C" fn irq_dispatch(frame: *mut Frame) {
    let vec = unsafe { (*frame).vector };
    crate::drivers::pic::irq_dispatch(vec);
    if vec == crate::drivers::pic::IRQ0_VECTOR {
        unsafe {
            // CS do contexto interrompido (frame da CPU, +136 bytes).
            let cs = *(frame as *const usize).add(17);
            crate::process::timer_tick(cs == 0x1B);
            if cs == 0x1B {
                crate::process::maybe_resched();
                // Sinais pendentes no retorno de IRQ p/ Ring 3
                // (item 9): o iretq do stub pula p/ o handler.
                crate::syscall::deliver_pending_frame(frame);
            }
        }
    }
}

/// Excecoes da CPU sem handler especifico: loga e para (halt).
/// frame.vector e o numero do vetor (syscall_entry.asm ja empurrou).
/// Sinais (Fase 1 item 2 do roadmap): entrega real de SIGSEGV.
pub const SIGSEGV: usize = 11;
/// Tamanho do frame rt de sinal no stack do usuario: pretcode (8) +
/// ucontext (848) + siginfo (128).
const SIGFRAME_SIZE: usize = 984;
const UCTX_OFF: usize = 8;
const SIGINFO_OFF: usize = 8 + 848;
/// Offsets do gregset dentro do ucontext (uc_mcontext em +40, relativo
/// a base do ucontext — NAO incluir o UCTX_OFF aqui, pois o `uc` ja
/// aponta p/ sp+8).
/// REG_RIP=16, REG_RSP=15, REG_EFL=17, REG_ERR=19, REG_TRAPNO=20,
/// REG_CR2=22 (ordem do gregset x86-64: r8 r9 r10 r11 r12 r13 r14 r15
/// rdi rsi rbp rbx rdx rax rcx rsp rip eflags csgsfs err trapno
/// oldmask cr2).
fn greg_off(reg: usize) -> usize {
    40 + reg * 8
}

unsafe fn w64_user(addr: usize, v: usize) {
    *(addr as *mut usize) = v;
}
unsafe fn w32_user(addr: usize, v: u32) {
    *(addr as *mut u32) = v;
}

/// Contexto de usuário interrompido, p/ construir o frame rt de um
/// sinal. É o que o Frame (ISR) e o linux_frame (syscall) carregam,
/// normalizado: registradores gerais + retorno (rip/cs/rflags/rsp/ss)
/// + erro/trapno da falta (só p/ #PF).
struct SigCtx {
    r8: usize,
    r9: usize,
    r10: usize,
    r11: usize,
    r12: usize,
    r13: usize,
    r14: usize,
    r15: usize,
    rdi: usize,
    rsi: usize,
    rbp: usize,
    rbx: usize,
    rdx: usize,
    rcx: usize,
    rax: usize,
    rip: usize,
    cs: usize,
    rflags: usize,
    rsp: usize,
    err: usize,
    trapno: usize,
}

/// Constrói o frame rt de um sinal no stack do usuário (pretcode +
/// ucontext + siginfo, 984 bytes) e devolve (rip_handler, rsp_novo,
/// rdi, rsi, rdx) p/ o chamador redirecionar o retorno. `info` são
/// os dados do siginfo (si_code/si_pid/si_value/si_addr).
/// Usa o altstack do processo se o handler tem SA_ONSTACK e houver
/// altstack válido (e o processo não já estiver nele).
/// Retorna None se o stack for inválido (o sinal fica pendente).
/// `old_mask` (saída) = máscara antes da entrega — o rt_sigreturn a
/// restaura; o chamador bloqueia o sinal (+ sa_mask) no PCB depois.
unsafe fn build_signal_frame(
    pcb: *mut crate::process::PCB,
    sig: usize,
    info: crate::process::SigInfo,
    act: crate::process::SigAction,
    ctx: &SigCtx,
) -> Option<(usize, usize, usize, usize, usize)> {
    // Stack: altstack se SA_ONSTACK (0x08000000) e houver altstack
    // válido e o rsp atual não estiver dentro dele.
    let on_alt = act.flags & 0x0800_0000 != 0
        && (*pcb).altstack_base != 0
        && (*pcb).altstack_flags & 2 == 0
        && (ctx.rsp < (*pcb).altstack_base
            || ctx.rsp >= (*pcb).altstack_base.wrapping_add((*pcb).altstack_size));
    let base_rsp = if on_alt {
        (*pcb).altstack_base.wrapping_add((*pcb).altstack_size)
    } else {
        ctx.rsp
    };
    // Frame rt no stack: redzone de 128 bytes abaixo do rsp (System V)
    // + frame de 984, alinhado a 16.
    let sp = (base_rsp.wrapping_sub(128).wrapping_sub(SIGFRAME_SIZE)) & !15usize;
    if !user_range_ok(sp, SIGFRAME_SIZE) {
        return None;
    }
    // pretcode: o restorer (sa_restorer, __restore_rt do musl).
    let restorer = if act.restorer != 0 { act.restorer } else { 0 };
    w64_user(sp, restorer);
    // ucontext (848 bytes): zera tudo e preenche os campos usados.
    let uc = sp + UCTX_OFF;
    for i in 0..(848 / 8) {
        w64_user(uc + i * 8, 0);
    }
    // uc_stack (ss_sp@16, ss_flags@24, ss_size@32): o altstack, se usado.
    if on_alt {
        w64_user(uc + 16, (*pcb).altstack_base);
        w64_user(uc + 24, 1); // SS_ONSTACK
        w64_user(uc + 32, (*pcb).altstack_size);
    }
    // gregset: contexto interrompido.
    let g = |r: usize, v: usize| w64_user(uc + greg_off(r), v);
    g(0, ctx.r8);
    g(1, ctx.r9);
    g(2, ctx.r10);
    g(3, ctx.r11);
    g(4, ctx.r12);
    g(5, ctx.r13);
    g(6, ctx.r14);
    g(7, ctx.r15);
    g(8, ctx.rdi);
    g(9, ctx.rsi);
    g(10, ctx.rbp);
    g(11, ctx.rbx);
    g(12, ctx.rdx);
    g(13, ctx.rax);
    g(14, ctx.rcx);
    g(15, ctx.rsp);
    g(16, ctx.rip);
    g(17, ctx.rflags);
    g(18, ctx.cs);
    g(19, ctx.err);
    g(20, ctx.trapno);
    // oldmask (g(21)) = máscara ANTES da entrega — o rt_sigreturn a
    // restaura (o código antigo escrevia 0 aqui e o sigreturn só
    // limpava o bit do SIGSEGV, o que deixava a máscara errada p/
    // qualquer outro sinal).
    g(21, (*pcb).sig_mask as usize);
    g(22, info.addr);
    // uc_sigmask (offset 296 no ucontext) = máscara antes da entrega.
    w64_user(uc + 296, (*pcb).sig_mask as usize);
    // siginfo (128 bytes): zera e preenche si_signo/si_code/campos.
    let si = sp + SIGINFO_OFF;
    for i in 0..(128 / 8) {
        w64_user(si + i * 8, 0);
    }
    w32_user(si, sig as u32);
    w32_user(si + 4, 0); // si_errno
    w32_user(si + 8, info.code as u32);
    if sig == SIGSEGV {
        w64_user(si + 16, info.addr); // si_addr
    } else {
        w32_user(si + 16, info.pid as u32); // si_pid
        w32_user(si + 20, 0); // si_uid (root)
        w64_user(si + 24, info.value as usize); // si_status / si_value
    }
    // Args do handler: rdi=signo, rsi=siginfo, rdx=ucontext.
    Some((act.handler, sp, sig, si, uc))
}

/// Tenta entregar um sinal pendente ao processo `pcb`, no contexto
/// `ctx`. Se houver handler instalado (e não bloqueado), constrói o
/// frame rt, limpa o bit pendente, bloqueia o sinal durante o handler
/// (salvo SA_NODEFER) + sa_mask, e devolve o redirecionamento.
/// Sem handler, bloqueado ou stack inválido: None (o sinal fica
/// pendente — p/ bloqueado, a entrega acontece quando desbloquear).
/// SA_RESETHAND (0x80000000): reseta o handler p/ SIG_DFL após a entrega.
unsafe fn try_deliver_signal(
    pcb: *mut crate::process::PCB,
    sig: usize,
    ctx: &SigCtx,
) -> Option<(usize, usize, usize, usize, usize)> {
    // SIGKILL (9) e SIGSTOP (19) não podem ser capturados — nunca
    // chegam a um handler (pending_action os trata antes); esta
    // guarda é defesa em profundidade.
    if sig == 9 || sig == 19 {
        return None;
    }
    let act = (*pcb).sig_handlers[sig];
    if act.handler <= 1 {
        return None; // SIG_DFL (0) ou SIG_IGN (1): sem entrega
    }
    // SIGKILL/SIGSTOP não podem ser bloqueados — a máscara é ignorada
    // p/ eles (o rt_sigprocmask também recusa bloqueá-los).
    if sig != 9 && sig != 19 && (*pcb).sig_mask & (1u64 << (sig - 1)) != 0 {
        return None;
    }
    let info = (*pcb).sig_info[sig];
    let redir = build_signal_frame(pcb, sig, info, act, ctx)?;
    // Limpa o pendente e bloqueia o sinal durante o handler (+ sa_mask),
    // salvo SA_NODEFER (0x40000000).
    (*pcb).sig_pending &= !(1u64 << (sig - 1));
    if act.flags & 0x4000_0000 == 0 {
        (*pcb).sig_mask |= 1u64 << (sig - 1);
    }
    (*pcb).sig_mask |= act.mask;
    if act.flags & 0x8000_0000 != 0 {
        // SA_RESETHAND: volta p/ SIG_DFL após a entrega.
        (*pcb).sig_handlers[sig].handler = 0;
        (*pcb).sig_handlers[sig].flags = 0;
        (*pcb).sig_handlers[sig].restorer = 0;
        (*pcb).sig_handlers[sig].mask = 0;
    }
    Some(redir)
}

/// Ação a tomar p/ um sinal pendente não-bloqueado do processo atual.
pub enum PendAct {
    None,
    Deliver(usize),
    Die(usize),
    Stop,
    Cont,
}

/// Próxima ação p/ os sinais pendentes do processo atual (Fase 2
/// item 9). Menor número primeiro (ordem do Linux). SIGKILL/SIGSTOP
/// não podem ser bloqueados — a máscara é ignorada p/ eles. Sinais
/// com SIG_IGN são descartados; com ação padrão Ign (CHLD/URG/WINCH),
/// também. Retorna None se não há nada entregável agora.
pub unsafe fn pending_action() -> PendAct {
    let pcb = crate::process::current_pcb_pub();
    if pcb.is_null() || !(*pcb).is_user {
        return PendAct::None;
    }
    // SIGKILL (9) e SIGSTOP (19) passam por cima da máscara.
    if (*pcb).sig_pending & (1u64 << 8) != 0 {
        return PendAct::Die(9);
    }
    if (*pcb).sig_pending & (1u64 << 18) != 0 {
        return PendAct::Stop;
    }
    let unblocked = (*pcb).sig_pending & !(*pcb).sig_mask;
    let mut sig = 1usize;
    while sig <= 31 {
        if unblocked & (1u64 << (sig - 1)) != 0 {
            let act = (*pcb).sig_handlers[sig];
            if act.handler == 1 {
                // SIG_IGN: descarta o pendente.
                (*pcb).sig_pending &= !(1u64 << (sig - 1));
            } else if act.handler > 1 {
                return PendAct::Deliver(sig);
            } else {
                match crate::process::sig_default_action(sig) {
                    1 => {
                        // Ign por padrão (CHLD/URG/WINCH): descarta.
                        (*pcb).sig_pending &= !(1u64 << (sig - 1));
                    }
                    2 => return PendAct::Stop,
                    3 => return PendAct::Cont,
                    _ => return PendAct::Die(sig),
                }
            }
        }
        sig += 1;
    }
    PendAct::None
}

/// Mata o processo atual com um sinal (não retorna): registra
/// exit_sig (p/ o waitpid devolver status = sinal, WIFSIGNALED) e
/// sai com código 0 (o status vem do exit_sig, não do código).
pub unsafe fn die_by_signal(sig: usize) -> ! {
    let pcb = crate::process::current_pcb_pub();
    if !pcb.is_null() {
        (*pcb).exit_sig = sig;
        serial_write_str("SIGNAL pid=");
        serial_write_num((*pcb).pid);
        serial_write_str(" sig=");
        serial_write_num(sig);
        serial_write_str("\n");
    }
    do_exit(0);
    loop {
        core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
    }
}

/// Chamado dentro de loops de espera bloqueante (poll/waitpid/futex/
/// epoll). Retorna true se o chamador deve abortar a espera com
/// -EINTR (há um sinal com handler pendente — o hook de retorno da
/// syscall o entrega). Sinal fatal: morre aqui (não retorna). SIGSTOP:
/// para o processo e cede a CPU (a espera recomeça ao retomar com
/// SIGCONT). SIGCONT: retoma. Nada pendente: false.
pub unsafe fn check_blocked() -> bool {
    match pending_action() {
        PendAct::None => false,
        PendAct::Die(sig) => die_by_signal(sig),
        PendAct::Deliver(_) => true,
        PendAct::Stop => {
            let pcb = crate::process::current_pcb_pub();
            if !pcb.is_null() {
                (*pcb).stopped = true;
            }
            crate::process::scheduler();
            false
        }
        PendAct::Cont => {
            let pcb = crate::process::current_pcb_pub();
            if !pcb.is_null() {
                (*pcb).stopped = false;
                (*pcb).sig_pending &= !((1u64 << 17) | (1u64 << 18));
            }
            false
        }
    }
}

/// Entrega o próximo sinal pendente no retorno p/ Ring 3 pelo caminho
/// `syscall` Linux. `ret` = valor de retorno da syscall (rax) — fica
/// salvo no ucontext (greg rax) p/ o rt_sigreturn restaurar, então o
/// processo vê o resultado da syscall depois do handler. Redireciona
/// os globais do stub (linux_user_rip/rsp/rflags + linux_frame) E as
/// cópias do PCB (o escalonador sincroniza os dois).
/// Retorna o valor a devolver ao stub (o mesmo `ret`).
pub unsafe fn deliver_pending_linux(ret: u64) -> u64 {
    let pcb = crate::process::current_pcb_pub();
    if pcb.is_null() || !(*pcb).is_user {
        return ret;
    }
    // Processo morto (exit/exit_group acabou de rodar): não entrega.
    if (*pcb).state == crate::process::ProcState::Zombie {
        return ret;
    }
    loop {
        match pending_action() {
            PendAct::None => return ret,
            PendAct::Die(sig) => die_by_signal(sig),
            PendAct::Stop => {
                (*pcb).stopped = true;
                crate::process::scheduler();
            }
            PendAct::Cont => {
                (*pcb).stopped = false;
                (*pcb).sig_pending &= !((1u64 << 17) | (1u64 << 18));
            }
            PendAct::Deliver(sig) => {
                // Contexto = linux_frame + linux_user_*; rax = resultado
                // da syscall (o ucontext o guarda p/ o sigreturn).
                let f = &crate::compat::linux::star::linux_frame;
                let ctx = SigCtx {
                    r15: f[0],
                    r14: f[1],
                    r13: f[2],
                    r12: f[3],
                    r11: f[4],
                    r10: f[5],
                    r9: f[6],
                    r8: f[7],
                    rdi: f[8],
                    rsi: f[9],
                    rbp: f[10],
                    rbx: f[11],
                    rdx: f[12],
                    rcx: f[13],
                    rax: ret as usize,
                    rip: crate::compat::linux::star::linux_user_rip,
                    cs: 0x2B,
                    rflags: crate::compat::linux::star::linux_user_rflags,
                    rsp: linux_user_rsp(),
                    err: 0,
                    trapno: 0,
                };
                let (rip, rsp, rdi, rsi, rdx) = match try_deliver_signal(pcb, sig, &ctx) {
                    Some(r) => r,
                    None => return ret,
                };
                // Redireciona o sysret pelo mecanismo do rt_sigreturn
                // (linux_sigreturn_pending): o stub `syscall` IGNORA
                // os globais linux_user_rip/rsp/rflags no retorno
                // normal — ele desempilha o RIP/RFLAGS/RSP salvos na
                // entrada (syscall_entry.asm, .Lnoexec). So o caminho
                // linux_sigreturn_pending desvia o sysret. A primeira
                // versao deste codigo so atualizava os globais e o
                // handler NUNCA rodava (o sinal ficava pendente para
                // sempre). Reutilizar o mecanismo do sigreturn aqui e
                // seguro: o wrapper pula a entrega p/ num==15
                // (rt_sigreturn) e o execve limpa os pendentes.
                // linux_frame[14] (rax) = retorno da syscall (o stub
                // restaura o rax dele no caminho do sigreturn).
                unsafe {
                    crate::compat::linux::star::linux_frame[8] = rdi;
                    crate::compat::linux::star::linux_frame[9] = rsi;
                    crate::compat::linux::star::linux_frame[12] = rdx;
                    crate::compat::linux::star::linux_frame[14] = ret as usize;
                    crate::compat::linux::star::linux_sigreturn_rip = rip;
                    crate::compat::linux::star::linux_sigreturn_rsp = rsp;
                    crate::compat::linux::star::linux_sigreturn_rflags =
                        crate::compat::linux::star::linux_user_rflags;
                    crate::compat::linux::star::linux_sigreturn_pending = 1;
                    // Copias do PCB (o escalonador sincroniza os dois).
                    (*pcb).linux_frame = crate::compat::linux::star::linux_frame;
                    (*pcb).linux_user_rip = rip;
                    (*pcb).linux_user_rsp = rsp;
                }
                return ret;
            }
        }
    }
}

/// Entrega o próximo sinal pendente no retorno p/ Ring 3 pelo caminho
/// nativo (`int 0x80`) ou de IRQ/exceção: o contexto é o Frame (o
/// redirecionamento é igual ao do SIGSEGV). Usado por
/// `syscall_dispatch` (saída da syscall nativa) e por `irq_dispatch`
/// (retorno de IRQ p/ Ring 3).
pub unsafe fn deliver_pending_frame(frame: *mut Frame) {
    let pcb = crate::process::current_pcb_pub();
    if pcb.is_null() || !(*pcb).is_user {
        return;
    }
    if (*pcb).state == crate::process::ProcState::Zombie {
        return;
    }
    loop {
        match pending_action() {
            PendAct::None => return,
            PendAct::Die(sig) => die_by_signal(sig),
            PendAct::Stop => {
                (*pcb).stopped = true;
                crate::process::scheduler();
            }
            PendAct::Cont => {
                (*pcb).stopped = false;
                (*pcb).sig_pending &= !((1u64 << 17) | (1u64 << 18));
            }
            PendAct::Deliver(sig) => {
                let base = frame as *const usize;
                let ctx = SigCtx {
                    r15: (*frame).r15,
                    r14: (*frame).r14,
                    r13: (*frame).r13,
                    r12: (*frame).r12,
                    r11: (*frame).r11,
                    r10: (*frame).r10,
                    r9: (*frame).r9,
                    r8: (*frame).r8,
                    rdi: (*frame).rdi,
                    rsi: (*frame).rsi,
                    rbp: (*frame).rbp,
                    rbx: (*frame).rbx,
                    rdx: (*frame).rdx,
                    rcx: (*frame).rcx,
                    rax: (*frame).rax,
                    rip: *base.add(16),
                    cs: *base.add(17),
                    rflags: *base.add(18),
                    rsp: *base.add(19),
                    err: 0,
                    trapno: 0,
                };
                let (rip, rsp, rdi, rsi, rdx) = match try_deliver_signal(pcb, sig, &ctx) {
                    Some(r) => r,
                    None => return,
                };
                (*frame).rdi = rdi;
                (*frame).rsi = rsi;
                (*frame).rdx = rdx;
                let base_mut = frame as *mut usize;
                *base_mut.add(16) = rip;
                *base_mut.add(19) = rsp;
                return;
            }
        }
    }
}

/// Tenta entregar o SIGSEGV ao processo atual (falha #PF em Ring 3).
/// Se houver handler instalado (e nao bloqueado), constroi o frame rt
/// no stack do usuario (pretcode + ucontext + siginfo), redireciona o
/// Frame/CPU frame p/ o handler e retorna true — o iretq do
/// isr_common_err pula p/ o handler. Sem handler (ou stack invalida),
/// retorna false e o chamador mata o processo com 139.
/// `err` = error code da #PF, `cr2` = endereco da falta.
unsafe fn try_deliver_sigsegv(frame: *mut Frame, err: usize, cr2: usize) -> bool {
    let pcb = crate::process::current_pcb_pub();
    if pcb.is_null() {
        return false;
    }
    let base = frame as *const usize;
    let ctx = SigCtx {
        r15: (*frame).r15,
        r14: (*frame).r14,
        r13: (*frame).r13,
        r12: (*frame).r12,
        r11: (*frame).r11,
        r10: (*frame).r10,
        r9: (*frame).r9,
        r8: (*frame).r8,
        rdi: (*frame).rdi,
        rsi: (*frame).rsi,
        rbp: (*frame).rbp,
        rbx: (*frame).rbx,
        rdx: (*frame).rdx,
        rcx: (*frame).rcx,
        rax: (*frame).rax,
        // CPU frame (com error code): [ERR,RIP,CS,RFLAGS,RSP,SS] em base+16.
        rip: *base.add(17),
        cs: *base.add(18),
        rflags: *base.add(19),
        rsp: *base.add(20),
        err,
        trapno: 14, // #PF
    };
    // si_code: SEGV_MAPERR (1) se a pagina nao estava presente,
    // SEGV_ACCERR (2) se era violacao de protecao.
    let code: i32 = if err & 1 == 0 { 1 } else { 2 };
    (*pcb).sig_info[SIGSEGV] = crate::process::SigInfo {
        code,
        pid: 0,
        value: 0,
        addr: cr2,
    };
    let (rip, rsp, rdi, rsi, rdx) = match try_deliver_signal(pcb, SIGSEGV, &ctx) {
        Some(r) => r,
        None => return false,
    };
    (*frame).rdi = rdi;
    (*frame).rsi = rsi;
    (*frame).rdx = rdx;
    let base_mut = frame as *mut usize;
    *base_mut.add(17) = rip;
    *base_mut.add(20) = rsp;
    true
}

#[no_mangle]
pub extern "C" fn isr_default(frame: *mut Frame) {
    let vec = unsafe { (*frame).vector };
    // Demand paging: #PF de pagina nao-presente em stack/arena/brk
    // mapeia a pagina zerada e repete a instrucao, sem dump.
    // (err bit 0 = 0: nao-presente; protecao segue p/ o dump.)
    if vec == 14 {
        let base0 = frame as *const usize;
        let err0 = unsafe { *base0.add(16) };
        if err0 & 1 == 0 {
            let cr2: usize;
            unsafe {
                core::arch::asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags));
            }
            if crate::addrspace::handle_demand_fault(cr2) {
                return;
            }
        }
    }
    serial_write_str("EXC vec=");
    serial_write_num(vec);
    // Excecoes com codigo de erro da CPU (8, 10..14, 17): o erro esta
    // logo acima do Frame e o RIP falho logo depois dele. Sem error
    // code, o que esta acima do Frame e o proprio RIP.
    let base = frame as *const usize;
    let (err, rip) = match vec {
        8 | 10 | 11 | 12 | 13 | 14 | 17 => unsafe { (*base.add(16), *base.add(17)) },
        _ => (0, unsafe { *base.add(16) }),
    };
    serial_write_str(" err=0x");
    crate::serial_write_hex(err);
    serial_write_str(" rip=0x");
    crate::serial_write_hex(rip);
    // Page fault (vec 14): CR2 = endereco linear que falhou. Sem ele
    // nao da p/ saber se a thread leu heap, stack, TLS ou mmap.
    if vec == 14 {
        let cr2: usize;
        unsafe {
            core::arch::asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags));
        }
        serial_write_str(" cr2=0x");
        crate::serial_write_hex(cr2);
    }
    // CS/RFLAGS do frame: distinguem falha em Ring 0 (CS=0x08, o kernel
    // pulou p/ lugar errado) de falha em Ring 3 (CS=0x1B/0x2B, o user
    // executou lixo). Sem error code o frame e [RIP,CS,RFLAGS,RSP,SS]
    // a partir de base+16; com error code, 1 qword a mais no meio.
    let (cs, rflags) = match vec {
        8 | 10 | 11 | 12 | 13 | 14 | 17 => unsafe { (*base.add(18), *base.add(19)) },
        _ => unsafe { (*base.add(17), *base.add(18)) },
    };
    serial_write_str(" cs=0x");
    crate::serial_write_hex(cs);
    serial_write_str(" rflags=0x");
    crate::serial_write_hex(rflags);
    // Diagnostico item 22: bytes da instrucao que falhou (Ring 3).
    // So le se o rip esta na stack de usuario (regiao mapeada de
    // 8 MB — ler fora dela aqui faultaria de novo). Sem os bytes nao
    // da p/ saber se o processo pulou p/ dado (lixo) ou se a
    // instrucao em si e privilegiada.
    if (cs & 3) == 3 {
        let stack_lo = crate::addrspace::USER_STACK_VA;
        let stack_hi = stack_lo + crate::addrspace::USER_STACK_SIZE;
        if rip >= stack_lo && rip + 16 <= stack_hi {
            serial_write_str(" bytes@rip:");
            unsafe {
                for i in 0..16 {
                    serial_write_str(" ");
                    crate::serial_write_hex(*((rip + i) as *const u8) as usize);
                }
            }
            serial_write_str("\n");
        }
    }
    // Transbordo de stack de kernel (item 7 do roadmap): #PF em Ring 0
    // numa pagina de guarda da arena de stacks (0x18000000, slots de
    // 12 KB). Sem este banner, a falta pareceria um EXC vec=14 qualquer
    // e o culpado nao apareceria. O handler roda na stack IST1, entao o
    // diagnostico sai mesmo com a stack do processo cheia. O halt no fim
    // (falha em Ring 0) continua valendo — a stack do processo nao e
    // mais confiavel.
    if vec == 14 && (cs & 3) == 0 {
        let cr2: usize;
        unsafe {
            core::arch::asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags));
        }
        if crate::process::is_kstack_guard(cr2) {
            let slot_base = cr2
                - (cr2 - crate::process::KERNEL_STACK_ARENA)
                    % crate::process::KERNEL_STACK_ARENA_SIZE;
            let top = slot_base + crate::process::KERNEL_STACK_ARENA_SIZE;
            let owner = crate::process::kstack_owner_pid(top);
            serial_write_str("\n[KSTACK-OVERFLOW] stack de kernel transbordou na pagina de guarda: cr2=0x");
            crate::serial_write_hex(cr2);
            serial_write_str(" slot=0x");
            crate::serial_write_hex(slot_base);
            serial_write_str(" dono pid=");
            serial_write_num(owner);
            serial_write_str(" atual pid=");
            serial_write_num(crate::process::current_pid());
            serial_write_str(" rip=0x");
            crate::serial_write_hex(rip);
            serial_write_str("\n");
        }
    }
    // Endereco do Frame (rsp do handler = rsp da falha - 128) e o
    // frame da CPU por extenso: sem isso nao da p/ saber se o iretq
    // carregaria lixo (RIP=0/CS=0x8) ou se o `ret` do kernel pulou p/ 0.
    serial_write_str(" frame=0x");
    crate::serial_write_hex(frame as usize);
    serial_write_str(" cpuframe:");
    unsafe {
        for i in 16..21 {
            serial_write_str(" 0x");
            crate::serial_write_hex(*base.add(i));
        }
    }
    serial_write_str("\n");
    unsafe {
        let pcb = crate::process::current_pcb_pub();
        if !pcb.is_null() {
            serial_write_str("PCB regs.rip=0x");
            crate::serial_write_hex((*pcb).regs.rip);
            serial_write_str(" regs.rsp=0x");
            crate::serial_write_hex((*pcb).regs.rsp);
            serial_write_str(" kstack_top=0x");
            crate::serial_write_hex((*pcb).kernel_stack_top);
            serial_write_str(" entered=");
            crate::serial_write_num((*pcb).entered as usize);
            serial_write_str("\n");
        }
    }
    // Quem faultou (pid + nome): sem isso nao da p/ saber se o EXC e
    // do X, do filho do popen (que ainda roda a imagem do pai antes
    // do execve) ou do shell.
    serial_write_str(" pid=");
    serial_write_num(crate::process::current_pid());
    unsafe {
        let pcb = crate::process::current_pcb_pub();
        if !pcb.is_null() {
            serial_write_str(" name=");
            let n = (*pcb).name;
            let mut i = 0;
            while i < 64 && n[i] != 0 {
                crate::serial_write_byte(n[i]);
                i += 1;
            }
        }
    }
    serial_write_str("\n");
    // Registradores do userland no momento da falha (p/ identificar o
    // ponteiro invalido passado ao free/malloc, etc.).
    let (rdi, rsi, rax, rbx, rdx, rcx) = unsafe {
        (
            (*frame).rdi,
            (*frame).rsi,
            (*frame).rax,
            (*frame).rbx,
            (*frame).rdx,
            (*frame).rcx,
        )
    };
    serial_write_str("REGS rdi=0x");
    crate::serial_write_hex(rdi);
    serial_write_str(" rsi=0x");
    crate::serial_write_hex(rsi);
    serial_write_str(" rax=0x");
    crate::serial_write_hex(rax);
    serial_write_str(" rbx=0x");
    crate::serial_write_hex(rbx);
    serial_write_str(" rdx=0x");
    crate::serial_write_hex(rdx);
    serial_write_str(" rcx=0x");
    crate::serial_write_hex(rcx);
    serial_write_str("\n");
    // Mini stack-trace do userland (p/ localizar quem chamou o malloc
    // que abortou): RSP/RBP do frame + 8 qwords do topo da pilha +
    // cadeia de RBP (ate 6 frames: [rbp]=rbp anterior, [rbp+8]=ret).
    // Tudo com user_range_ok p/ nao faultar o kernel lendo lixo.
    unsafe {
        // RSP real do frame: com error code o layout a partir de base+16
        // e [ERR,RIP,CS,RFLAGS,RSP,SS] — o RSP esta em base+20 (o codigo
        // antigo lia base+19, que e o RFLAGS=0x202, e o dump saia vazio).
        let ursp = *base.add(20);
        let rbp = (*frame).rbp;
        serial_write_str("STACK rsp=0x");
        crate::serial_write_hex(ursp);
        serial_write_str(" rbp=0x");
        crate::serial_write_hex(rbp);
        serial_write_str("\n");
        if user_range_ok(ursp, 256) {
            serial_write_str("STACK top:");
            for i in 0..32 {
                serial_write_str(" 0x");
                crate::serial_write_hex(*(ursp as *const usize).add(i));
            }
            serial_write_str("\n");
        }
        let mut fp = rbp;
        let mut depth = 0;
        while depth < 6 && user_range_ok(fp, 16) && fp != 0 {
            let prev = *(fp as *const usize);
            let ret = *(fp as *const usize).add(1);
            serial_write_str("FRAME ");
            serial_write_num(depth);
            serial_write_str(" rbp=0x");
            crate::serial_write_hex(fp);
            serial_write_str(" ret=0x");
            crate::serial_write_hex(ret);
            serial_write_str("\n");
            if prev == 0 || prev <= fp {
                break;
            }
            fp = prev;
            depth += 1;
        }
    }
    // Ultimas trocas do scheduler antes do crash (anel de 64).
    crate::process::sched_trace_dump();
    // Falha em Ring 3 (CS&3 == 3): o processo de usuario errou (NULL-
    // deref, stack overflow, acesso a pagina do kernel, instrucao
    // invalida). Se for #PF e houver handler de SIGSEGV instalado, o
    // sinal e entregue (o iretq pula p/ o handler) e o processo
    // decide — o retorno e pelo rt_sigreturn. Sem handler, mata SO
    // ele (exit 139 = 128+SIGSEGV, como no Linux) e o sistema
    // continua — o desktop, o shell e os outros processos sobrevivem.
    // Falha em Ring 0: bug do kernel — para tudo (comportamento
    // antigo). O diagnostico acima ja foi impresso.
    if (cs & 3) == 3 {
        if vec == 14 {
            let cr2: usize;
            unsafe {
                core::arch::asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags));
            }
            if unsafe { try_deliver_sigsegv(frame, err, cr2) } {
                serial_write_str("SIGSEGV entregue ao handler pid=");
                serial_write_num(crate::process::current_pid());
                serial_write_str(" rip=0x");
                crate::serial_write_hex(rip);
                serial_write_str(" addr=0x");
                crate::serial_write_hex(cr2);
                serial_write_str("\n");
                return;
            }
        }
        // Linha unica de resumo (o dump acima tem o detalhe).
        serial_write_str("SEGFAULT pid=");
        serial_write_num(crate::process::current_pid());
        serial_write_str(" name=");
        unsafe {
            let pcb = crate::process::current_pcb_pub();
            if !pcb.is_null() {
                let n = (*pcb).name;
                let mut i = 0;
                while i < 64 && n[i] != 0 {
                    crate::serial_write_byte(n[i]);
                    i += 1;
                }
            }
        }
        serial_write_str(" rip=0x");
        crate::serial_write_hex(rip);
        if vec == 14 {
            let cr2: usize;
            unsafe {
                core::arch::asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags));
            }
            serial_write_str(" addr=0x");
            crate::serial_write_hex(cr2);
            // Tipo da falta (bits do error code): P=presente,
            // W=escrita, U=usuario.
            serial_write_str(if err & 1 == 0 { " (nao-presente," } else { " (protecao," });
            serial_write_str(if err & 2 != 0 { " escrita," } else { " leitura," });
            serial_write_str(if err & 4 != 0 { " usuario)" } else { " supervisor)" });
        }
        serial_write_str(" -> morto (139), sistema continua\n");
        // Diagnostico item 22 (T7, GPF no exit do glibc estatico):
        // o __run_exit_handlers desmangla o ponteiro do handler com
        // %fs:0x30 (pointer_guard). Se o FS_BASE estiver errado ou
        // o guard corrompido, o demangle devolve lixo (o argv) e o
        // `call *%rax` pula p/ a pilha. Imprime FS_BASE e %fs:0x30.
        let fsb = crate::compat::linux::star::fs_base();
        serial_write_str("[TLS] fs_base=0x");
        crate::serial_write_hex(fsb);
        if fsb != 0 {
            let guard = unsafe { *((fsb + 0x30) as *const usize) };
            serial_write_str(" guard=0x");
            crate::serial_write_hex(guard);
            let canary = unsafe { *((fsb + 0x28) as *const usize) };
            serial_write_str(" canary=0x");
            crate::serial_write_hex(canary);
        }
        serial_write_str("\n");
        // Ultimas 32 syscalls antes da morte (item 22, T7): diz o que
        // o processo fez antes de falhar (ex.: arch_prctl SET_FS,
        // brk, mmap — o ultimo antes do GPF e o suspeito).
        crate::compat::linux::syscalls::dump_syscall_ring();
        do_exit(139);
    }
    loop {
        unsafe {
            core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
        }
    }
}
