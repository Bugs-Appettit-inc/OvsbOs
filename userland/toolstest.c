// /bin/toolstest — teste das ferramentas de terminal (Fase 7 item 32).
//
// Exercita coreutils (via links /bin/* e via /bin/coreutils), bash,
// nano, git, tmux, man, e as syscalls novas do item 32 (symlink,
// utimensat, statfs). Cada programa roda num filho com stdout+stderr
// redirecionados p/ /tmp/tools-out; o pai le o arquivo e confere
// substrings.
//
// Saida: "toolstest: <nome> PASS|FAIL ..." por teste e ao final
// "toolstest: PASS n/N" (ou FAIL). Exit 0 so se tudo passar.
//
// ELF estatico, -nostdlib, syscalls Linux via `syscall`:
//   read=0, write=1, open=2, close=3, stat=4, fstat=5, chdir=80,
//   mkdir=83, rmdir=84, unlink=87, symlink=88, readlink=89,
//   utime=132, statfs=137, fork=57, execve=59, wait4=61, dup2=33,
//   newfstatat=262, utimensat=280, exit_group=231.

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3),
                        "r"(r10), "r"(r8), "r"(r9)
                      : "rcx", "r11", "memory");
    return r;
}

static unsigned long slen(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    return n;
}

// Log espelhado em /home/toolstest-result.txt (ext2): o harness
// le o arquivo no host via debugfs depois do shutdown — a saida do
// st nao vai p/ o serial, e o fb so mostra o fim do teste.
static long logfd = -1;

static void putstr(const char *s) {
    unsigned long n = slen(s);
    if (n) sys3(1, 1, (long)s, (long)n);
    if (logfd >= 0 && n) sys3(1, logfd, (long)s, (long)n);
}

static void putnum(long v) {
    char buf[24];
    int i = 0;
    int neg = 0;
    if (v < 0) { neg = 1; v = -v; }
    if (v == 0) buf[i++] = '0';
    else {
        char rev[20];
        int j = 0;
        while (v > 0) { rev[j++] = '0' + (v % 10); v /= 10; }
        while (j > 0) buf[i++] = rev[--j];
    }
    if (neg) {
        for (int k = i; k > 0; k--) buf[k] = buf[k - 1];
        buf[0] = '-';
        i++;
    }
    buf[i++] = '\n';
    sys3(1, 1, (long)buf, i);
    if (logfd >= 0) sys3(1, logfd, (long)buf, i);
}

// Escreve bytes na tela E no log (p/ o dump da saida do filho).
static void putboth(const char *b, long n) {
    if (n <= 0) return;
    sys3(1, 1, (long)b, n);
    if (logfd >= 0) sys3(1, logfd, (long)b, n);
}

static int contains(const char *hay, unsigned long hlen, const char *needle) {
    unsigned long nlen = slen(needle);
    if (nlen == 0) return 1;
    if (hlen < nlen) return 0;
    for (unsigned long i = 0; i + nlen <= hlen; i++) {
        unsigned long j = 0;
        while (j < nlen && hay[i + j] == needle[j]) j++;
        if (j == nlen) return 1;
    }
    return 0;
}

static int streq(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static char outbuf[32768];
static int passed = 0;
static int total = 0;

static void check(const char *name, int ok, const char *detail) {
    total++;
    putstr("toolstest: ");
    putstr(name);
    if (ok) {
        passed++;
        putstr(" PASS");
    } else {
        putstr(" FAIL");
    }
    if (detail) {
        putstr(" (");
        putstr(detail);
        putstr(")");
    }
    putstr("\n");
}

// Roda `prog` com argv/envp (cwd opcional, 0 = atual), stdout+stderr
// em /tmp/tools-out; devolve o exit code do filho (-1 = nao rodou)
// e deixa a saida em outbuf (outlen bytes).
static long run(const char *prog, char **argv, char **envp, const char *cwd, long *outlen) {
    long outfd = sys3(2, (long)"/tmp/tools-out", 0x241, 0644); // O_WRONLY|O_CREAT|O_TRUNC
    if (outfd < 0) return -1;
    long pid = sys3(57, 0, 0, 0); // fork
    if (pid < 0) {
        sys3(3, outfd, 0, 0);
        return -1;
    }
    if (pid == 0) {
        if (cwd) sys3(80, (long)cwd, 0, 0); // chdir
        sys3(33, outfd, 1, 0); // dup2 -> stdout
        sys3(33, outfd, 2, 0); // dup2 -> stderr
        sys3(3, outfd, 0, 0);
        long r = sys6(59, (long)prog, (long)argv, (long)envp, 0, 0, 0); // execve
        (void)r;
        putstr("toolstest: filho: execve falhou\n");
        sys3(231, 127, 0, 0); // exit_group
        for (;;) {}
    }
    sys3(3, outfd, 0, 0);
    long status = 0;
    sys6(61, pid, (long)&status, 0, 0, 0, 0); // wait4
    long fd = sys3(2, (long)"/tmp/tools-out", 0, 0); // O_RDONLY
    long n = 0;
    if (fd >= 0) {
        while (n < (long)sizeof(outbuf)) {
            long r = sys3(0, fd, (long)(outbuf + n), (long)(sizeof(outbuf) - n));
            if (r <= 0) break;
            n += r;
        }
        sys3(3, fd, 0, 0);
    }
    if (outlen) *outlen = n;
    if (n < (long)sizeof(outbuf)) outbuf[n] = 0;
    else outbuf[sizeof(outbuf) - 1] = 0;
    // wait4 devolve status<<8 (exit code) ou sinal.
    long rc;
    if ((status & 0x7f) != 0) rc = -((status & 0x7f)); // morto por sinal
    else rc = (status >> 8) & 0xff;
    // Filho falhou: despeja a saida capturada (o erro do programa
    // some no /tmp/tools-out — sem isso o FAIL nao diz nada).
    if (rc != 0) {
        putstr("toolstest: saida do filho (rc=");
        putnum(rc);
        putstr("toolstest: saida do filho: ");
        if (n > 0) putboth(outbuf, n > 2000 ? 2000 : n);
        else putstr("(vazia)");
        putstr("\ntoolstest: fim da saida\n");
    }
    return rc;
}

// Como run(), mas com teto: se o filho nao sair em timeout_ms,
// mata (SIGKILL) e devolve -2 (timeout). O `tmux ls` travava o
// toolstest inteiro (o filho nunca saia e o wait4 sem WNOHANG
// esperava para sempre) — com teto o toolstest termina, despeja
// os logs do tmux e o resto da suite roda.
static long run_timeout(const char *prog, char **argv, char **envp, const char *cwd, long *outlen, long timeout_ms) {
    long outfd = sys3(2, (long)"/tmp/tools-out", 0x241, 0644);
    if (outfd < 0) return -1;
    long pid = sys3(57, 0, 0, 0);
    if (pid < 0) {
        sys3(3, outfd, 0, 0);
        return -1;
    }
    if (pid == 0) {
        if (cwd) sys3(80, (long)cwd, 0, 0);
        sys3(33, outfd, 1, 0);
        sys3(33, outfd, 2, 0);
        sys3(3, outfd, 0, 0);
        sys6(59, (long)prog, (long)argv, (long)envp, 0, 0, 0);
        sys3(231, 127, 0, 0);
        for (;;) {}
    }
    sys3(3, outfd, 0, 0);
    long status = 0;
    long waited = 0;
    for (;;) {
        long w = sys6(61, pid, (long)&status, 1, 0, 0, 0); // wait4 WNOHANG
        if (w == pid) break;
        if (waited >= timeout_ms) {
            sys3(62, pid, 9, 0); // kill SIGKILL
            sys6(61, pid, (long)&status, 0, 0, 0, 0);
            putstr("toolstest: TIMEOUT ");
            putstr(prog);
            putstr(" apos ");
            putnum(timeout_ms);
            putstr("ms (matado)\n");
            if (outlen) *outlen = 0;
            return -2;
        }
        // nanosleep 100ms (syscall 35, timespec na stack).
        struct { long sec; long nsec; } ts = {0, 100000000};
        sys3(35, (long)&ts, 0, 0);
        waited += 100;
    }
    long fd = sys3(2, (long)"/tmp/tools-out", 0, 0);
    long n = 0;
    if (fd >= 0) {
        while (n < (long)sizeof(outbuf)) {
            long r = sys3(0, fd, (long)(outbuf + n), (long)(sizeof(outbuf) - n));
            if (r <= 0) break;
            n += r;
        }
        sys3(3, fd, 0, 0);
    }
    if (outlen) *outlen = n;
    if (n < (long)sizeof(outbuf)) outbuf[n] = 0;
    else outbuf[sizeof(outbuf) - 1] = 0;
    long rc;
    if ((status & 0x7f) != 0) rc = -((status & 0x7f));
    else rc = (status >> 8) & 0xff;
    return rc;
}

static char *envp[] = {
    (char *)"PATH=/bin:/usr/bin",
    (char *)"TERM=screen",
    (char *)"HOME=/tmp",
    (char *)"USER=root",
    (char *)"GIT_CONFIG_NOSYSTEM=1",
    0,
};

static long file_mtime(const char *path) {
    char buf[144];
    long r = sys6(262, -100, (long)path, (long)buf, 0, 0, 0);
    if (r != 0) return -1;
    long mt;
    __builtin_memcpy(&mt, buf + 88, 8);
    return mt;
}

static void write_file(const char *path, const char *content) {
    long fd = sys3(2, (long)path, 0x241, 0644);
    if (fd < 0) return;
    sys3(1, fd, (long)content, (long)slen(content));
    sys3(3, fd, 0, 0);
}

// 1 = a linha do log do servidor tmux interessa ao diag do item 32.
static int tmux_line_hit(const char *line, long len) {
    unsigned long n = (unsigned long)len;
    if (contains(line, n, "message ")) return 1; // imsg: recv + send (203 = MSG_EXIT)
    if (contains(line, n, "DIAG")) return 1; // READ-FATAL / WRITE-FATAL do proc.c
    if (contains(line, n, "exited")) return 1; // pane saiu (%N exited)
    if (contains(line, n, "server_signal")) return 1; // SIGCHLD chegou
    if (contains(line, n, "loop enter")) return 1;
    if (contains(line, n, "loop exit")) return 1;
    if (contains(line, n, "add peer")) return 1;
    if (contains(line, n, "remove peer")) return 1;
    if (contains(line, n, "session ")) return 1; // session criada/destruida
    if (contains(line, n, "fatal")) return 1;
    if (contains(line, n, "FATAL")) return 1;
    if (contains(line, n, "cmdq_next")
        && (contains(line, n, "exit") || contains(line, n, "empty"))) return 1;
    return 0;
}

// Despejo filtrado do MEIO do log do servidor tmux (item 32): o log
// tem ~850 KB (input_key_build no inicio + cleanup no fim) e o dump
// inicio 3000 + fim 2000 esconde o meio — justo onde esta a resposta
// ao MSG_COMMAND (200). "sending message 203" (MSG_EXIT) diz se o
// servidor chegou a responder; "peer ... message 200" diz se ele
// recebeu o comando. So p/ logs de servidor (nome com "server").
static void dump_tmux_filtered(const char *path) {
    long fd = sys3(2, (long)path, 0, 0);
    if (fd < 0) return;
    static char chunk[1024];
    static char line[512];
    long llen = 0, scanned = 0, matched = 0, m203 = 0, m200 = 0;
    for (;;) {
        long r = sys3(0, fd, (long)chunk, 1024);
        if (r <= 0) break;
        for (long i = 0; i < r; i++) {
            char c = chunk[i];
            if (c == '\n' || llen >= 511) {
                scanned++;
                if (tmux_line_hit(line, llen)) {
                    matched++;
                    if (contains(line, (unsigned long)llen, "sending message 203")) m203++;
                    if (contains(line, (unsigned long)llen, "message 200")) m200++;
                    putboth(line, llen);
                    putstr("\n");
                }
                llen = 0;
            } else {
                line[llen++] = c;
            }
        }
    }
    if (llen > 0) {
        scanned++;
        if (tmux_line_hit(line, llen)) {
            matched++;
            if (contains(line, (unsigned long)llen, "sending message 203")) m203++;
            if (contains(line, (unsigned long)llen, "message 200")) m200++;
            putboth(line, llen);
            putstr("\n");
        }
    }
    sys3(3, fd, 0, 0);
    putstr("toolstest: tmux filtro (");
    putstr(path);
    putstr(") linhas=");
    putnum(scanned);
    putstr("toolstest: tmux filtro matched=");
    putnum(matched);
    putstr("toolstest: tmux filtro sending-203=");
    putnum(m203);
    putstr("toolstest: tmux filtro message-200=");
    putnum(m200);
}

int main(int argc, char **argv) {
    (void)argc; (void)argv;
    long n, rc;

    // /home nao fica montado no desktop (o ext2test monta e
    // desmonta): monta aqui p/ os testes de ext2 e p/ o log.
    // EBUSY (-16) = ja montado — segue do mesmo jeito.
    sys6(165, (long)"/dev/vda", (long)"/home", (long)"ext2", 0, 0, 0);
    logfd = sys3(2, (long)"/home/toolstest-result.txt", 0x241, 0644);

    // --- coreutils via link /bin/ls ---
    {
        char *a[] = {(char *)"ls", (char *)"/bin", 0};
        rc = run("/bin/ls", a, envp, 0, &n);
        int ok = rc == 0 && contains(outbuf, (unsigned long)n, "coreutils")
            && contains(outbuf, (unsigned long)n, "bash")
            && contains(outbuf, (unsigned long)n, "git");
        // /bin tem ~196 entradas (68 arquivos + 128 links): a
        // listagem paginada do kernel tem que mostrar todas.
        long lines = 0;
        for (long i = 0; i < n; i++) if (outbuf[i] == '\n') lines++;
        if (lines < 150) ok = 0;
        check("coreutils ls /bin", ok, lines < 150 ? "poucas entradas" : 0);
    }
    {
        char *a[] = {(char *)"echo", (char *)"oi", (char *)"tools", 0};
        rc = run("/bin/echo", a, envp, 0, &n);
        check("coreutils echo", rc == 0 && contains(outbuf, (unsigned long)n, "oi tools"), 0);
    }
    {
        char *a[] = {(char *)"coreutils", (char *)"--version", 0};
        rc = run("/bin/coreutils", a, envp, 0, &n);
        check("coreutils --version", rc == 0 && contains(outbuf, (unsigned long)n, "9.5"), 0);
    }
    {
        char *a[] = {(char *)"whoami", 0};
        rc = run("/bin/whoami", a, envp, 0, &n);
        check("coreutils whoami", rc == 0 && contains(outbuf, (unsigned long)n, "root"), 0);
    }
    {
        char *a[] = {(char *)"id", (char *)"-u", 0};
        rc = run("/bin/id", a, envp, 0, &n);
        check("coreutils id -u", rc == 0 && contains(outbuf, (unsigned long)n, "0"), 0);
    }
    {
        char *a[] = {(char *)"seq", (char *)"1", (char *)"3", 0};
        rc = run("/bin/seq", a, envp, 0, &n);
        check("coreutils seq", rc == 0 && contains(outbuf, (unsigned long)n, "1\n2\n3"), 0);
    }

    // --- bash ---
    {
        char *a[] = {(char *)"bash", (char *)"-c", (char *)"echo bash-ok; echo $((2+3))", 0};
        rc = run("/bin/bash", a, envp, 0, &n);
        check("bash -c", rc == 0 && contains(outbuf, (unsigned long)n, "bash-ok")
            && contains(outbuf, (unsigned long)n, "5"), 0);
    }
    {
        char *a[] = {(char *)"bash", (char *)"--version", 0};
        rc = run("/bin/bash", a, envp, 0, &n);
        check("bash --version", rc == 0 && contains(outbuf, (unsigned long)n, "5.2"), 0);
    }

    // --- nano ---
    {
        char *a[] = {(char *)"nano", (char *)"--version", 0};
        rc = run("/bin/nano", a, envp, 0, &n);
        check("nano --version", rc == 0 && contains(outbuf, (unsigned long)n, "GNU nano"), 0);
    }

    // --- git: --version + fluxo local em /tmp/gittest ---
    {
        char *a[] = {(char *)"git", (char *)"--version", 0};
        rc = run("/bin/git", a, envp, 0, &n);
        check("git --version", rc == 0 && contains(outbuf, (unsigned long)n, "2.48.1"), 0);
    }
    sys3(83, (long)"/tmp/gittest", 0755, 0); // mkdir
    {
        char *a[] = {(char *)"git", (char *)"init", (char *)"-q", 0};
        rc = run("/bin/git", a, envp, "/tmp/gittest", &n);
        check("git init", rc == 0, 0);
    }
    {
        char *a[] = {(char *)"git", (char *)"config", (char *)"user.name", (char *)"Teste", 0};
        rc = run("/bin/git", a, envp, "/tmp/gittest", &n);
        check("git config user.name", rc == 0, 0);
    }
    {
        char *a[] = {(char *)"git", (char *)"config", (char *)"user.email", (char *)"t@t.t", 0};
        rc = run("/bin/git", a, envp, "/tmp/gittest", &n);
        check("git config user.email", rc == 0, 0);
    }
    write_file("/tmp/gittest/ola.txt", "ola tools\n");
    {
        char *a[] = {(char *)"git", (char *)"add", (char *)"ola.txt", 0};
        rc = run("/bin/git", a, envp, "/tmp/gittest", &n);
        check("git add", rc == 0, 0);
    }
    {
        char *a[] = {(char *)"git", (char *)"commit", (char *)"-q", (char *)"-m", (char *)"primeiro", 0};
        rc = run("/bin/git", a, envp, "/tmp/gittest", &n);
        check("git commit", rc == 0, 0);
    }
    {
        char *a[] = {(char *)"git", (char *)"log", (char *)"--oneline", 0};
        rc = run("/bin/git", a, envp, "/tmp/gittest", &n);
        check("git log", rc == 0 && contains(outbuf, (unsigned long)n, "primeiro"), 0);
    }
    {
        char *a[] = {(char *)"git", (char *)"status", (char *)"--porcelain", 0};
        rc = run("/bin/git", a, envp, "/tmp/gittest", &n);
        check("git status limpo", rc == 0 && n == 0, 0);
    }

    // --- spdiag5: epoll do kernel, sem o libevent (item 32): o
    // evtest2 provou que o EV_WRITE do libevent dispara 1x e some
    // (o callback re-registra del/set/add e nada mais volta). Este
    // teste faz a mesma sequencia (ADD + wait + DEL + ADD + wait +
    // MOD + wait) com epoll cru: se o 2o wait nao devolver OUT, o
    // bug esta no epoll_ctl/epoll_wait do kernel; se devolver, o
    // epoll do kernel esta exonerado e o bug esta no uso que o
    // libevent faz dele.
    {
        char *a[] = {(char *)"spdiag5", 0};
        rc = run("/bin/spdiag5", a, envp, 0, &n);
        putstr("toolstest: spdiag5 rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 2000 ? 2000 : n);
        check("spdiag5 epoll do kernel", rc == 0 && contains(outbuf, (unsigned long)n, "SPDIAG5 failures=0 PASS"), 0);
    }

    // --- spdiag6: poll() com peer fechado (item 32): o evtest2
    // (poll + event_init) despacha EV_WRITE/EV_READ certo mas o
    // timer de 5 s nunca dispara e o run_timeout de 120 s o mata.
    // Depois do ultimo EV_READ o peer esta em EOF e o unico fd
    // registrado e o peer com POLLIN. Isola o poll() do kernel
    // nesse caso (volta com HUP na hora, volta no timeout, ou
    // trava).
    {
        char *a[] = {(char *)"spdiag6", 0};
        rc = run("/bin/spdiag6", a, envp, 0, &n);
        putstr("toolstest: spdiag6 rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 2000 ? 2000 : n);
        check("spdiag6 poll c/ peer fechado", rc == 0 && contains(outbuf, (unsigned long)n, "SPDIAG6 failures=0 PASS"), 0);
    }

    // --- spdiag7: tempo do poll() com timeout (item 32): o
    // heartbeat do evtest2 prova que o processo esta vivo e o
    // relogio anda (1 print/s), mas o timer de 5 s nunca dispara
    // e o run_timeout de 120 s o mata. Hipotese: o poll() conta
    // o timeout em iteracoes de scheduler() (do_poll_inner:
    // max_iter = timeout_ms/10+1) e cada yield leva ~1 s de
    // guest sob carga. Mede poll() sem fd pronto, timeouts
    // 100/1000/2000 ms, e o tempo decorrido (guest) ate voltar 0.
    // PASS: volta com n=0 e imprime os dt (o julgamento e pelo
    // valor do dt, nao so pelo rc — um timeout de 1000 ms que
    // leva 100 s de guest confirma a hipotese).
    {
        char *a[] = {(char *)"spdiag7", 0};
        rc = run("/bin/spdiag7", a, envp, 0, &n);
        putstr("toolstest: spdiag7 rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 2000 ? 2000 : n);
        check("spdiag7 tempo do poll c/ timeout", rc == 0 && contains(outbuf, (unsigned long)n, "SPDIAG7 fim"), 0);
    }

    // --- spdiag8: fcntl O_NONBLOCK (item 32): a corrida 21 do
    // evtest2 abortou (rc=-6, SIGABRT) no assert do libevent
    // (event.c:385, event_debug_assert_socket_nonblocking_) —
    // fcntl(F_GETFL) nao devolve O_NONBLOCK num fd que o libevent
    // acabou de por em nao-bloqueante (pipe2/pipe/socketpair +
    // F_SETFL). Se o O_NONBLOCK nao pega no kernel, os fds do
    // tmux (proc.c) ficam bloqueantes e um read/write no callback
    // do libevent trava o loop para sempre — o wedge.
    {
        char *a[] = {(char *)"spdiag8", 0};
        rc = run("/bin/spdiag8", a, envp, 0, &n);
        putstr("toolstest: spdiag8 rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 2000 ? 2000 : n);
        check("spdiag8 fcntl O_NONBLOCK", rc == 0 && contains(outbuf, (unsigned long)n, "SPDIAG8 failures=0 PASS"), 0);
    }

    // --- vintrtest: VINTR->SIGINT no pty (item 32, validacao
    // direta, sem X/st/QMP): openpty + filho `sleep 60` no slave;
    // o pai escreve 0x03 no master e espera o filho morrer por
    // SIGINT. O dbg-vintr.py via QMP foi inconclusivo (os dois
    // PNGs sairam identicos, sem VINTR-OK) — este teste diz se
    // o kernel converte 0x03 em SIGINT p/ o grupo foreground.
    {
        char *a[] = {(char *)"vintrtest", 0};
        rc = run("/bin/vintrtest", a, envp, 0, &n);
        putstr("toolstest: vintrtest rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 2000 ? 2000 : n);
        check("vintrtest VINTR->SIGINT no pty", rc == 0 && contains(outbuf, (unsigned long)n, "VINTRTEST PASS"), 0);
    }

    // --- evtest: event_reinit do libevent (o servidor do tmux
    // morre em silencio antes de abrir o log — o suspeito e o
    // event_reinit depois do fork) ---
    {
        char *a[] = {(char *)"evtest", 0};
        rc = run("/bin/evtest", a, envp, 0, &n);
        check("evtest event_reinit", rc == 0 && contains(outbuf, (unsigned long)n, "EVTEST PASS"), 0);
    }

    // --- evtest2: EV_WRITE do libevent (item 32): o cliente tmux
    // enfileira o MSG_COMMAND e o EV_WRITE nunca dispara — o
    // kernel (poll/anel/sendmsg) ja foi exonerado pelo spdiag4
    // (A/C/D PASS, B PASS apos o fix do loop). Este teste replica
    // a forma do cliente (rajada sincrona + comando so via
    // EV_WRITE, com re-registro del/set/add a cada callback e um
    // evento de sinal) SEM o proc.c do tmux: se falhar, o bug e
    // no backend poll do libevent; se passar, e no proc.c.
    // run_timeout (120 s): nas corridas 12-13 o evtest2 (poll +
    // event_init) travou o toolstest — o run() sem teto espera
    // para sempre. Com teto, um hang vira FAIL com a saida
    // parcial despejada (o timer e de 5 s; se nao sair em 120 s,
    // o loop do libevent nao esta voltando).
    {
        char *a[] = {(char *)"evtest2", 0};
        rc = run_timeout("/bin/evtest2", a, envp, 0, &n, 120000);
        putstr("toolstest: evtest2 rc=");
        putnum(rc);
        if (rc == -2) {
            // Timeout: despeja a saida parcial p/ ver onde travou.
            // Dump de 30000 (outbuf tem 32768): o log de debug do
            // libevent e verboso e o dump de 6000 cortava ~1,4 s
            // (corrida 14) — nao dava p/ ver se o timer dispara.
            long fd2 = sys3(2, (long)"/tmp/tools-out", 0, 0);
            if (fd2 >= 0) {
                long m = 0;
                while (m < 30000) {
                    long r = sys3(0, fd2, (long)(outbuf + m), (long)(30000 - m));
                    if (r <= 0) break;
                    m += r;
                }
                sys3(3, fd2, 0, 0);
                if (m > 0) { outbuf[m] = 0; putboth(outbuf, m); }
                else putstr("(saida parcial vazia)");
                n = m;
            }
            // Heartbeat da thread separada (arquivo proprio).
            long fd3 = sys3(2, (long)"/tmp/evtest2-hb.txt", 0, 0);
            if (fd3 >= 0) {
                char hb[1024];
                long m = 0;
                while (m < 1000) {
                    long r = sys3(0, fd3, (long)(hb + m), (long)(1000 - m));
                    if (r <= 0) break;
                    m += r;
                }
                sys3(3, fd3, 0, 0);
                if (m > 0) { hb[m] = 0; putboth(hb, m); }
            }
        } else if (n > 0) putboth(outbuf, n > 6000 ? 6000 : n);
        check("evtest2 EV_WRITE do libevent", rc == 0 && contains(outbuf, (unsigned long)n, "EVTEST2 PASS"), 0);
    }

    // --- sptest: socketpair + fork + daemon (o servidor do tmux
    // some antes de abrir o log — o suspeito e o refcount do
    // socketpair no fork/daemon) ---
    {
        char *a[] = {(char *)"sptest", 0};
        rc = run("/bin/sptest", a, envp, 0, &n);
        check("sptest socketpair+daemon", rc == 0 && contains(outbuf, (unsigned long)n, "SPTEST PASS"), 0);
    }
    // --- spdiag2: poll + read no socketpair com o daemon neto lento
    // (padrao exato do cliente tmux: o pai faz poll e le ANTES do
    // neto escrever). Se o poll reportar POLLHUP espurio ou o read
    // devolver EOF com o neto vivo, o bug do tmux esta aqui.
    {
        char *a[] = {(char *)"spdiag2", 0};
        rc = run("/bin/spdiag2", a, envp, 0, &n);
        putstr("toolstest: spdiag2 rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 800 ? 800 : n);
        check("spdiag2 poll+read c/ daemon lento", rc == 0 && contains(outbuf, (unsigned long)n, "SPDIAG2 neto status=0 got_hello=1 bad=0 PASS"), 0);
    }
    // --- spdiag3: escrita do cliente tmux (sendmsg em lotes +
    // SCM_RIGHTS + corpo de 9635 bytes) com o daemon neto lento.
    {
        char *a[] = {(char *)"spdiag3", 0};
        rc = run("/bin/spdiag3", a, envp, 0, &n);
        putstr("toolstest: spdiag3 rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 800 ? 800 : n);
        check("spdiag3 sendmsg c/ daemon lento", rc == 0 && contains(outbuf, (unsigned long)n, "SPDIAG3 sent=9699 want=9699 got=1 status=0 PASS"), 0);
    }

    // --- spdiag4: POLLOUT apos fill/drain do anel + flush do
    // "comando" so via poll (padrao do cliente tmux: o identify sai
    // no flush sincrono e o MSG_COMMAND so sai via EV_WRITE). Se a
    // parte A falhar, o anel/poll nao devolve o POLLOUT; se so a B
    // falhar, o bug esta no sendmsg-via-poll.
    {
        char *a[] = {(char *)"spdiag4", 0};
        rc = run("/bin/spdiag4", a, envp, 0, &n);
        putstr("toolstest: spdiag4 rc=");
        putnum(rc);
        // Despeja ate 4000 bytes (a saida do spdiag4 tem ~2-3 KB:
        // parte A (20 rounds) + B + C): com 1200 o corte caia no
        // meio da parte A e nao se via qual fase falhou (run 5d).
        if (n > 0) putboth(outbuf, n > 4000 ? 4000 : n);
        check("spdiag4 pollout apos fill/drain + cmd via poll", rc == 0 && contains(outbuf, (unsigned long)n, "SPDIAG4 failures=0 PASS"), 0);
    }

    // --- spdiag4-bad: regressao do loader (item 32): o mesmo
    // binario linkado em 0x3f600000 tem o .data em 0x3f805f70
    // (janela MMIO do xHCI). O execve tem que FALHAR limpo
    // (rc=127, "execve falhou") — antes do fix o loader o
    // carregava pela metade e o `__init_libc` morria com 139.
    {
        char *a[] = {(char *)"spdiag4-bad", 0};
        rc = run("/bin/spdiag4-bad", a, envp, 0, &n);
        putstr("toolstest: spdiag4-bad rc=");
        putnum(rc);
        if (n > 0) putboth(outbuf, n > 400 ? 400 : n);
        check("spdiag4-bad execve rejeitado (PT_LOAD no MMIO)", rc == 127 && contains(outbuf, (unsigned long)n, "execve falhou"), 0);
    }

    // --- tmuxdiag: replica o server_start passo a passo (daemon,
    // clear_signals, event_reinit, socket, poll, loop) e diz onde o
    // servidor trava — o tmux new-session falha e o evtest/sptest
    // passam, entao o culpado esta num passo que eles nao cobrem.
    {
        char *a[] = {(char *)"tmuxdiag", 0};
        rc = run("/bin/tmuxdiag", a, envp, 0, &n);
        check("tmuxdiag server_start", rc == 0 && contains(outbuf, (unsigned long)n, "TMUXDIAG PASS"), 0);
    }

    // --- tmux ---
    {
        char *a[] = {(char *)"tmux", (char *)"-V", 0};
        rc = run("/bin/tmux", a, envp, 0, &n);
        check("tmux -V", rc == 0 && contains(outbuf, (unsigned long)n, "3.5a"), 0);
    }
    // run_timeout (item 32): o new-session travava a suite inteira
    // (3 corridas da revalidacao do item 23 pararam aqui, 39 linhas,
    // sem 'fim'; o run() espera no wait4 para sempre e o Ctrl-C do
    // harness nao destrava — o pty do st nao gera SIGINT, ver
    // kernel/src/kernel/pty.rs: sem ISIG/VINTR). Com teto de 120 s
    // o check vira FAIL honesto, o -v abaixo despeja os logs do
    // servidor e a suite continua. 120 s: a subida do servidor
    // (input_key_build + key_bindings_init, CPU puro sob TCG) e
    // lenta sob contencao, mas finita — 15 s (o teto do `ls`) era
    // curto demais p/ um servidor novo.
    {
        char *a[] = {(char *)"tmux", (char *)"new-session", (char *)"-d", (char *)"-s", (char *)"t32",
                     (char *)"echo tmux-ok; sleep 30", 0};
        rc = run_timeout("/bin/tmux", a, envp, 0, &n, 120000);
        check("tmux new-session", rc == 0, 0);
    }
    // Diagnostico: com -v, cliente e servidor escrevem
    // tmux-client-<pid>.log e tmux-server-<pid>.log no cwd. Procura
    // os dois em /tmp e no cwd e despeja o que achar (o servidor
    // morre em silencio sem eles).
    {
        char *a[] = {(char *)"tmux", (char *)"-v", (char *)"-L", (char *)"t32v",
                     (char *)"new-session", (char *)"-d", (char *)"-s", (char *)"t32v",
                     (char *)"echo tmux-ok; sleep 5", 0};
        // run_timeout aqui tambem (item 32): se o servidor travar
        // de novo, o -v ainda despeja os logs dele abaixo em vez
        // de travar a suite no segundo new-session.
        rc = run_timeout("/bin/tmux", a, envp, "/tmp", &n, 120000);
        putstr("toolstest: tmux-diag new-session rc=");
        putnum(rc);
        // Lista a sessao IMEDIATAMENTE (a sessao vive 5s: "echo
        // tmux-ok; sleep 5"): o servidor ja esta de pe e responde
        // rapido. O `sleep 10 + ls` antigo travava o toolstest: a
        // sessao ja tinha acabado, o servidor tinha saido e o `ls`
        // forcava um SEGUNDO servidor (parse lento dos key bindings
        // sob TCG) — o toolstest nunca terminava, o resultado ficava
        // truncado e o shell preso (regressao atras falhava junto).
        {
            // -v: sem ele o cliente `ls` nao escreve log nenhum
            // (o log sumido do boot anterior era so falta do -v).
            char *ls[] = {(char *)"tmux", (char *)"-v", (char *)"-L", (char *)"t32v", (char *)"ls", 0};
            rc = run_timeout("/bin/tmux", ls, envp, "/tmp", &n, 15000);
            putstr("toolstest: tmux-diag ls rc=");
            putnum(rc);
            if (n > 0) putboth(outbuf, n > 500 ? 500 : n);
            else putstr("(vazio)");
            putstr("\n");
        }
        // cwd atual (getcwd, 79) p/ procurar o log la tambem.
        char cwd[64];
        long cwdn = sys3(79, (long)cwd, 63, 0);
        if (cwdn > 0) cwd[cwdn] = 0; else cwd[0] = 0;
        putstr("toolstest: tmux-diag cwd=[");
        putstr(cwd);
        putstr("]\n");
        // Lista o /tmp inteiro (nomes): o log do cliente `ls`
        // some do dump — ver se o arquivo existe e com qual pid.
        {
            long dfd = sys3(2, (long)"/tmp", 0, 0);
            if (dfd >= 0) {
                char db[4096];
                putstr("toolstest: tmux-diag /tmp: ");
                for (;;) {
                    long dn = sys3(217, dfd, (long)db, 4096);
                    if (dn <= 0) break;
                    long off = 0;
                    while (off + 19 <= dn) {
                        unsigned short reclen = 0;
                        __builtin_memcpy(&reclen, db + off + 16, 2);
                        if (reclen < 19 || off + reclen > dn) break;
                        const char *nm = db + off + 19;
                        putstr("[");
                        putstr(nm);
                        putstr("]");
                        off += reclen;
                    }
                }
                putstr("\n");
                sys3(3, dfd, 0, 0);
            }
        }
        const char *dirs[2] = {"/tmp", cwd};
        for (int d = 0; d < 2; d++) {
            if (dirs[d][0] == 0) continue;
            long dfd = sys3(2, (long)dirs[d], 0, 0);
            if (dfd < 0) {
                putstr("toolstest: tmux-diag nao abriu ");
                putstr(dirs[d]);
                putstr("\n");
                continue;
            }
            char db[4096];
            int found = 0;
            // getdents em loop ate EOF: um so call de 4096 bytes nao
            // cobre o /tmp inteiro e o log do cliente `ls` (que e o
            // que interessa agora) ficava fora da 1a leva.
            for (;;) {
            long dn = sys3(217, dfd, (long)db, 4096);
            if (dn <= 0) break;
            long off = 0;
            while (dn > 0 && off + 19 <= dn) {
                unsigned short reclen = 0;
                __builtin_memcpy(&reclen, db + off + 16, 2);
                if (reclen < 19 || off + reclen > dn) break;
                const char *nm = db + off + 19;
                if (contains(nm, slen(nm), "tmux-") && contains(nm, slen(nm), ".log")) {
                    found++;
                    char lp[96];
                    unsigned long i = 0;
                    while (dirs[d][i]) { lp[i] = dirs[d][i]; i++; }
                    if (i > 0 && lp[i - 1] != '/') lp[i++] = '/';
                    unsigned long j = 0;
                    while (nm[j] && i < sizeof(lp) - 1) { lp[i++] = nm[j++]; }
                    lp[i] = 0;
                    long lfd = sys3(2, (long)lp, 0, 0);
                    if (lfd >= 0) {
                        // Tamanho real via lseek END (o log do servidor
                        // passa de 24 KB de yylex: o fim de verdade
                        // estava alem do teto de leitura antigo).
                        long size = sys3(8, lfd, 0, 2); // lseek END
                        sys3(8, lfd, 0, 0); // lseek SET 0
                        static char lb[3000];
                        static char tb[2000];
                        long hn = 0;
                        while (hn < 3000) {
                            long r = sys3(0, lfd, (long)(lb + hn), 3000 - hn);
                            if (r <= 0) break;
                            hn += r;
                        }
                        long tn = 0;
                        if (size > 5000) {
                            sys3(8, lfd, size - 2000, 0); // SEEK_SET
                            while (tn < 2000) {
                                long r = sys3(0, lfd, (long)(tb + tn), 2000 - tn);
                                if (r <= 0) break;
                                tn += r;
                            }
                        }
                        sys3(3, lfd, 0, 0);
                        putstr("toolstest: tmux log (");
                        putstr(lp);
                        putstr(", ");
                        putnum(size);
                        putstr(" bytes, inicio 3000 + fim 2000):\n");
                        if (hn > 0) {
                            putboth(lb, hn);
                            if (size > 5000) {
                                putstr("\n[... meio omitido ...]\n");
                                putboth(tb, tn);
                            } else if (size > hn) {
                                // Arquivo menor que o teto: o resto ja
                                // foi lido? Nao — hn parou em 3000 ou
                                // EOF. Se size <= 3000, hn == size.
                            }
                        } else putstr("(vazio)\n");
                        // Filtro do meio (item 32): so o log do servidor
                        // tem o meio omitido; o do cliente cabe quase
                        // todo no inicio+fim.
                        if (contains(nm, slen(nm), "server")) {
                            putstr("toolstest: tmux filtro-meio ");
                            putstr(lp);
                            putstr(":\n");
                            dump_tmux_filtered(lp);
                        }
                    }
                }
                off += reclen;
            }
            } // fim do loop getdents
            if (!found) {
                putstr("toolstest: tmux-diag sem log em ");
                putstr(dirs[d]);
                putstr("\n");
            }
            sys3(3, dfd, 0, 0);
        }
        char *k[] = {(char *)"tmux", (char *)"-L", (char *)"t32v", (char *)"kill-server", 0};
        run_timeout("/bin/tmux", k, envp, 0, &n, 10000);
    }

    // --- man (saida nao e tty: imprime a pagina) ---
    {
        char *a[] = {(char *)"man", (char *)"ls", 0};
        rc = run("/bin/man", a, envp, 0, &n);
        check("man ls", rc == 0 && contains(outbuf, (unsigned long)n, "list directory contents"), 0);
    }
    {
        char *a[] = {(char *)"man", (char *)"git-add", 0};
        rc = run("/bin/man", a, envp, 0, &n);
        check("man git-add", rc == 0 && contains(outbuf, (unsigned long)n, "Add file contents"), 0);
    }
    {
        char *a[] = {(char *)"man", (char *)"fm", 0};
        rc = run("/bin/man", a, envp, 0, &n);
        check("man fm", rc == 0 && contains(outbuf, (unsigned long)n, "file manager"), 0);
    }

    // --- symlink (88) + readlink (89): tmpfs e ext2 ---
    {
        long r = sys3(88, (long)"/bin/bash", (long)"/tmp/ln1", 0); // symlink
        char tb[64];
        long lr = sys3(89, (long)"/tmp/ln1", (long)tb, 63); // readlink
        int ok = r == 0 && lr == 9;
        if (ok) {
            tb[lr] = 0;
            ok = streq(tb, "/bin/bash");
        }
        if (!ok) {
            putstr("toolstest: ln-tmp r=");
            putnum(r);
            putstr("toolstest: ln-tmp lr=");
            putnum(lr);
            if (lr > 0) {
                tb[lr < 63 ? lr : 63] = 0;
                putstr("toolstest: ln-tmp alvo=[");
                putstr(tb);
                putstr("]\n");
            }
        }
        check("ln -s /tmp + readlink", ok, 0);
        // lstat do link: modo S_IFLNK (0120000) via newfstatat NOFOLLOW.
        char sb[144];
        long sr = sys6(262, -100, (long)"/tmp/ln1", (long)sb, 0x100, 0, 0);
        unsigned int mode = 0;
        if (sr == 0) __builtin_memcpy(&mode, sb + 24, 4);
        check("lstat link tmpfs", sr == 0 && (mode & 0170000) == 0120000, 0);
        sys3(87, (long)"/tmp/ln1", 0, 0); // unlink
    }
    {
        write_file("/home/alvo.txt", "alvo\n");
        long r = sys3(88, (long)"alvo.txt", (long)"/home/ln2", 0); // relativo
        char tb[64];
        long lr = sys3(89, (long)"/home/ln2", (long)tb, 63);
        int ok = r == 0 && lr == 8;
        if (ok) {
            tb[lr] = 0;
            ok = streq(tb, "alvo.txt");
        }
        if (!ok) {
            putstr("toolstest: ln-home r=");
            putnum(r);
            putstr("toolstest: ln-home lr=");
            putnum(lr);
            if (lr > 0) {
                tb[lr < 63 ? lr : 63] = 0;
                putstr("toolstest: ln-home alvo=[");
                putstr(tb);
                putstr("]\n");
            }
        }
        check("ln -s /home + readlink", ok, 0);
        // Seguir o link: ler o alvo por ele.
        long fd = sys3(2, (long)"/home/ln2", 0, 0);
        char b[8];
        long rd = fd >= 0 ? sys3(0, fd, (long)b, 5) : -1;
        if (fd >= 0) sys3(3, fd, 0, 0);
        check("readlink segue link ext2", rd == 5 && contains(b, 5, "alvo"), 0);
        sys3(87, (long)"/home/ln2", 0, 0);
        sys3(87, (long)"/home/alvo.txt", 0, 0);
    }

    // --- utimensat (280) + utime (132): mtime exato ---
    {
        write_file("/tmp/tempo.txt", "t\n");
        // timespec[2]: atime=1700000000, mtime=1700000000.
        long ts[4] = {1700000000, 0, 1700000000, 0};
        long r = sys6(280, -100, (long)"/tmp/tempo.txt", (long)ts, 0, 0, 0);
        long mt = file_mtime("/tmp/tempo.txt");
        check("utimensat /tmp", r == 0 && mt == 1700000000, 0);
        // utime(132) com utimbuf: atime=1700000001, mtime=1700000001.
        long ub[2] = {1700000001, 1700000001};
        r = sys3(132, (long)"/tmp/tempo.txt", (long)ub, 0);
        mt = file_mtime("/tmp/tempo.txt");
        check("utime /tmp", r == 0 && mt == 1700000001, 0);
        sys3(87, (long)"/tmp/tempo.txt", 0, 0);
    }
    {
        write_file("/home/tempo.txt", "t\n");
        long ts[4] = {1700000000, 0, 1700000000, 0};
        long r = sys6(280, -100, (long)"/home/tempo.txt", (long)ts, 0, 0, 0);
        long mt = file_mtime("/home/tempo.txt");
        check("utimensat /home", r == 0 && mt == 1700000000, 0);
        sys3(87, (long)"/home/tempo.txt", 0, 0);
    }
    // cp -p usa utimensat: o mtime do destino tem que ser o da origem.
    {
        write_file("/tmp/cp-orig.txt", "x\n");
        long ts[4] = {1700000002, 0, 1700000002, 0};
        sys6(280, -100, (long)"/tmp/cp-orig.txt", (long)ts, 0, 0, 0);
        char *a[] = {(char *)"cp", (char *)"-p", (char *)"/tmp/cp-orig.txt", (char *)"/tmp/cp-dest.txt", 0};
        rc = run("/bin/cp", a, envp, 0, &n);
        long mt = file_mtime("/tmp/cp-dest.txt");
        check("cp -p preserva mtime", rc == 0 && mt == 1700000002, 0);
        sys3(87, (long)"/tmp/cp-orig.txt", 0, 0);
        sys3(87, (long)"/tmp/cp-dest.txt", 0, 0);
    }

    // --- statfs (137): df -T usa ---
    {
        char sf[120];
        long r = sys3(137, (long)"/home", (long)sf, 0);
        long ftype = 0;
        if (r == 0) __builtin_memcpy(&ftype, sf, 8);
        if (!(r == 0 && ftype == 0xEF53)) {
            putstr("toolstest: statfs-home r=");
            putnum(r);
            putstr("toolstest: statfs-home ftype=");
            putnum(ftype);
        }
        check("statfs /home ext2", r == 0 && ftype == 0xEF53, 0);
        r = sys3(137, (long)"/tmp", (long)sf, 0);
        if (r == 0) __builtin_memcpy(&ftype, sf, 8);
        check("statfs /tmp tmpfs", r == 0 && ftype == 0x01021994, 0);
    }
    // Diagnostico do df: le /proc/self/mounts e /proc/mounts e
    // mostra stat(/home) e stat(/dev/vda) (st_dev/st_rdev).
    {
        const char *paths[3] = {"/proc/self/mounts", "/proc/mounts", "/proc/self/mountinfo"};
        for (int i = 0; i < 3; i++) {
            long fd = sys3(2, (long)paths[i], 0, 0);
            putstr("toolstest: df-diag open ");
            putstr(paths[i]);
            putstr(" fd=");
            putnum(fd);
            if (fd >= 0) {
                char mb[1024];
                long mn = 0;
                while (mn < 1024) {
                    long r = sys3(0, fd, (long)(mb + mn), 1024 - mn);
                    if (r <= 0) break;
                    mn += r;
                }
                sys3(3, fd, 0, 0);
                putstr("toolstest: df-diag bytes=");
                putnum(mn);
                putstr("toolstest: df-diag conteudo: ");
                if (mn > 0) putboth(mb, mn > 900 ? 900 : mn);
                else putstr("(vazio)");
                putstr("\n");
            }
        }
        char sb[144];
        long r = sys6(262, -100, (long)"/home", (long)sb, 0, 0, 0);
        long dev = 0, ino = 0;
        if (r == 0) {
            __builtin_memcpy(&dev, sb, 8);
            __builtin_memcpy(&ino, sb + 8, 8);
        }
        putstr("toolstest: df-diag stat /home r=");
        putnum(r);
        putstr("toolstest: df-diag stat /home st_dev=");
        putnum(dev);
        putstr("toolstest: df-diag stat /home st_ino=");
        putnum(ino);
        r = sys6(262, -100, (long)"/dev/vda", (long)sb, 0, 0, 0);
        dev = 0;
        long rdev = 0;
        if (r == 0) {
            __builtin_memcpy(&dev, sb, 8);
            __builtin_memcpy(&rdev, sb + 40, 8);
        }
        putstr("toolstest: df-diag stat /dev/vda r=");
        putnum(r);
        putstr("toolstest: df-diag stat /dev/vda st_dev=");
        putnum(dev);
        putstr("toolstest: df-diag stat /dev/vda st_rdev=");
        putnum(rdev);
    }
    {
        char *a[] = {(char *)"cat", (char *)"/proc/self/mountinfo", 0};
        rc = run("/bin/cat", a, envp, 0, &n);
        putstr("toolstest: cat /proc/self/mountinfo rc=");
        putnum(rc);
        putstr("toolstest: cat /proc/self/mountinfo: ");
        if (n > 0) putboth(outbuf, n > 500 ? 500 : n);
        else putstr("(vazio)");
        putstr("\n");
    }
    // df sem args lista o que ele ve na tabela; df -T /tmp e /.
    {
        char *a[] = {(char *)"df", 0};
        rc = run("/bin/df", a, envp, 0, &n);
        putstr("toolstest: df-out (sem args): ");
        if (n > 0) putboth(outbuf, n > 1500 ? 1500 : n);
        else putstr("(vazia)");
        putstr("\n");
        char *b[] = {(char *)"df", (char *)"-T", (char *)"/tmp", 0};
        rc = run("/bin/df", b, envp, 0, &n);
        putstr("toolstest: df-out (-T /tmp): ");
        if (n > 0) putboth(outbuf, n > 500 ? 500 : n);
        else putstr("(vazia)");
        putstr("\n");
        char *c[] = {(char *)"df", (char *)"-T", (char *)"/", 0};
        rc = run("/bin/df", c, envp, 0, &n);
        putstr("toolstest: df-out (-T /): ");
        if (n > 0) putboth(outbuf, n > 500 ? 500 : n);
        else putstr("(vazia)");
        putstr("\n");
    }
    {
        char *a[] = {(char *)"df", (char *)"-T", (char *)"/home", 0};
        rc = run("/bin/df", a, envp, 0, &n);
        int ok = rc == 0 && contains(outbuf, (unsigned long)n, "ext2");
        if (!ok) {
            putstr("toolstest: df-out: ");
            if (n > 0) putboth(outbuf, n > 1500 ? 1500 : n);
            else putstr("(vazia)");
            putstr("\n");
        }
        check("df -T /home", ok, 0);
    }
    {
        // touch -d usa utimensat: mtime exato depois.
        char *a[] = {(char *)"touch", (char *)"-d", (char *)"@1700000003", (char *)"/tmp/touch.txt", 0};
        rc = run("/bin/touch", a, envp, 0, &n);
        long mt = file_mtime("/tmp/touch.txt");
        check("touch -d", rc == 0 && mt == 1700000003, 0);
        sys3(87, (long)"/tmp/touch.txt", 0, 0);
    }

    // --- resumo ---
    putstr("toolstest: ");
    if (passed == total) {
        putstr("PASS ");
    } else {
        putstr("FAIL ");
    }
    putnum(passed * 1000 + total); // "PASS 27027" = 27/27 (sem printf)
    putstr("toolstest: fim\n");
    // Fecha o log, sync + desmonta /home (o arquivo ja esta no
    // disco p/ o harness ler no host via debugfs).
    if (logfd >= 0) sys3(3, logfd, 0, 0);
    logfd = -1;
    sys3(162, 0, 0, 0); // sync
    sys3(166, (long)"/home", 0, 0); // umount2
    return passed == total ? 0 : 1;
}

// Entry: a stack inicial tem argc em (%rsp) e argv em rsp+8
// (layout Linux padrao, montado pelo carregador ELF do kernel).
// Chama main(argc, argv) e sai com o codigo de retorno.
__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov (%%rsp), %%rdi\n\t"
        "lea 8(%%rsp), %%rsi\n\t"
        "call main\n\t"
        "mov %%rax, %%rdi\n\t"
        "mov $231, %%rax\n\t"
        "syscall\n\t"
        "1: hlt\n\t"
        "jmp 1b\n\t"
        :
        :
        : "memory"
    );
}
