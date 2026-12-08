// /bin/xstart — supervisor do desktop (Fase 6 item 28; tela de
// login e sessao como usuario na Fase 8 item 23).
//
// Desde o item 23 (porte do XDM): o display manager e o XDM
// (/bin/xdm -nodaemon, foreground), que gerencia o X, o greeter e
// a sessao sozinho e reinicia o servidor quando ele morre. O
// supervisor so forka o xdm, espera o X aparecer (pidfile escrito
// pelo wrapper /bin/xdm-server) e monitora o xdm: se o xdm morrer,
// limpa o resto da sessao e sai (exit 0) — o init reinicia o
// servico (e o greeter aparece de novo). O supervisor NAO sai
// quando o X morre: o xdm reinicia o X sozinho.
//
// O que o XDM faz no lugar do xstart antigo:
// - X: /bin/xdm-server (wrapper) forka o Xfbdev com os args do
//   Xservers + -auth <arquivo> e reivindica o display (ioctl
//   FB_CLAIM_DISPLAY) enquanto o X viver — por isso o supervisor
//   nao reivindica mais o display.
// - Greeter: o widget Login do XDM (tematizado via Xresources).
//   O greeter antigo (/bin/xlogin) redesenhava a tela cheia
//   (XPutImage de 1280x800x32, 4 MB) A CADA TECLA — era a causa do
//   "travado na digitacao" no login. O widget Login redesenha so
//   o campo de texto; o lag some junto com o xlogin.
// - Login/sessao: Xstartup (root, apos o login OK) sobe o lockd;
//   Xsession (como o usuario) escreve /tmp/.xlogin e executa
//   /bin/xsession; Xreset (root, apos a sessao) mata os apps da
//   sessao e o lockd; o patch ORRA do XDM escreve o utmp/wtmp
//   (o sessreg do Linux nao existe no ORRA).
//
// Coordenacao com o shell (console): /tmp/.desktop-up e criado
// pelo Xsetup_0 (quando o X sobe) e removido pelo Xreset (quando
// a sessao termina) — o shell consulta esse arquivo p/ saber se
// estaciona o console de fb (VT) ou mostra o prompt. O supervisor
// tambem o remove na saida (resto de rodada anterior).
//
// ELF estatico, -nostdlib, syscalls Linux via `syscall` (padrao do
// usbtest.c). Saida no serial (fd 1) — o harness le os marcadores
// "XDM: ..." (greeter no ar, login ok) e "desktop iniciado".

static long sys2(long num, long a1, long a2) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys4(long num, long a1, long a2, long a3, long a4) {
    register long r10 __asm__("r10") = a4;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(r10)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys1(long num, long a1) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys0(long num) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num)
                      : "rcx", "r11", "memory");
    return r;
}

// Numeros Linux x86_64.
#define SYS_READ 0
#define SYS_WRITE 1
#define SYS_CLOSE 3
#define SYS_IOCTL 16
#define SYS_NANOSLEEP 35
#define SYS_FORK 57
#define SYS_EXECVE 59
#define SYS_EXIT 60
#define SYS_WAIT4 61
#define SYS_KILL 62
#define SYS_UNLINK 87
#define SYS_EXIT_GROUP 231
#define SYS_OPENAT 257

#define AT_FDCWD (-100)
#define O_WRONLY 01
#define O_CREAT 0100
#define O_TRUNC 01000
#define WNOHANG 1

static void putstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(SYS_WRITE, 1, (long)s, (long)n);
}

static void putnum(long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { putstr("0"); return; }
    if (v < 0) { putstr("-"); v = -v; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

static void sleep_s(long s) {
    struct timespec {
        long tv_sec;
        long tv_nsec;
    } req;
    req.tv_sec = s;
    req.tv_nsec = 0;
    sys2(SYS_NANOSLEEP, (long)&req, 0);
}

static void sleep_ms(long ms) {
    struct timespec {
        long tv_sec;
        long tv_nsec;
    } req;
    req.tv_sec = ms / 1000;
    req.tv_nsec = (ms % 1000) * 1000000L;
    sys2(SYS_NANOSLEEP, (long)&req, 0);
}

static char *x_envp[] = {
    "PATH=/bin:/usr/bin:/home/bin",
    "HOME=/tmp",
    "TERM=linux",
    "DISPLAY=:0",
    "DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/dbus-session",
    0
};

// Le o pid do /tmp/xserver.pid (escrito pelo wrapper
// /bin/xdm-server quando forka o X). Devolve 0 se nao existir/ler.
static long read_pidfile(void) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/tmp/xserver.pid", 0, 0);
    if (fd < 0) return 0;
    char buf[24];
    long n = sys3(SYS_READ, fd, (long)buf, 23);
    sys1(SYS_CLOSE, fd);
    if (n <= 0) return 0;
    buf[n] = 0;
    long pid = 0;
    for (long i = 0; i < n && buf[i] >= '0' && buf[i] <= '9'; i++)
        pid = pid * 10 + (buf[i] - '0');
    return pid;
}

// Le o pid de um arquivo pequeno (uma linha). Devolve 0 se nao existir.
static long read_pid_file(const char *path) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)path, 0, 0);
    if (fd < 0) return 0;
    char buf[24];
    long n = sys3(SYS_READ, fd, (long)buf, 23);
    sys1(SYS_CLOSE, fd);
    if (n <= 0) return 0;
    buf[n] = 0;
    long pid = 0;
    for (long i = 0; i < n && buf[i] >= '0' && buf[i] <= '9'; i++)
        pid = pid * 10 + (buf[i] - '0');
    return pid;
}

// Fase 8 item 23: mata os apps da sessao quando o xdm morre (o
// Xreset do XDM ja faz isso no fim de cada sessao; isto aqui e
// o cinto de seguranca p/ o caso do proprio xdm morrer). Os
// clientes X morrem sozinhos com o X, mas os que nao sao clientes
// X (dbus-daemon, audiod, settingsd) e o lockd SOBREVIVEM como
// orfaos e seguram o barramento D-Bus, o socket de audio e os
// nomes — sem isso a sessao seguinte nasceria sem settingsd,
// audiod e lockd (res=3 / errno=98). Os pids estao em
// /tmp/.xsession-pids (escrito pela xsession) e o do lockd em
// /tmp/.lockd-pid (escrito pelo Xstartup). SIGTERM, 1 s, SIGKILL
// em quem sobreviver.
static void kill_one(long pid) {
    if (pid <= 0) return;
    sys2(SYS_KILL, pid, 15); // SIGTERM
}

static void kill_session(void) {
    char buf[1024];
    long n = 0;
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/tmp/.xsession-pids", 0, 0);
    if (fd >= 0) {
        n = sys3(SYS_READ, fd, (long)buf, sizeof(buf) - 1);
        sys1(SYS_CLOSE, fd);
    }
    if (n > 0) {
        buf[n] = 0;
        long i = 0;
        while (i < n) {
            while (i < n && (buf[i] < '0' || buf[i] > '9')) i++;
            long pid = 0;
            while (i < n && buf[i] >= '0' && buf[i] <= '9') {
                pid = pid * 10 + (buf[i] - '0');
                i++;
            }
            if (pid > 0) kill_one(pid);
        }
    }
    kill_one(read_pid_file("/tmp/.lockd-pid"));
    sleep_s(1);
    if (n > 0) {
        long i = 0;
        while (i < n) {
            while (i < n && (buf[i] < '0' || buf[i] > '9')) i++;
            long pid = 0;
            while (i < n && buf[i] >= '0' && buf[i] <= '9') {
                pid = pid * 10 + (buf[i] - '0');
                i++;
            }
            if (pid > 0 && sys2(SYS_KILL, pid, 0) == 0) {
                sys2(SYS_KILL, pid, 9); // SIGKILL
            }
        }
    }
    {
        long lpid = read_pid_file("/tmp/.lockd-pid");
        if (lpid > 0 && sys2(SYS_KILL, lpid, 0) == 0) {
            sys2(SYS_KILL, lpid, 9);
        }
    }
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-pids");
    sys1(SYS_UNLINK, (long)"/tmp/.lockd-pid");
}

static long xstart_main(void) {
    // Limpa resto de uma rodada anterior (pidfile/flags velhos).
    sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
    sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
    sys1(SYS_UNLINK, (long)"/tmp/.xlogin");
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-up");
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-pid");
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-pids");
    sys1(SYS_UNLINK, (long)"/tmp/.lockd-pid");
    // Socket e lock do X anterior (morto por SIGKILL): sem limpar,
    // o X novo falha com "Cannot establish any listening sockets"
    // e entra em loop de crash com o init respawnando. O X nao
    // remove o socket velho sozinho quando o anterior morreu
    // de forma abrupta.
    sys1(SYS_UNLINK, (long)"/tmp/.X11-unix/X0");
    sys1(SYS_UNLINK, (long)"/tmp/.X0-lock");
    putstr("XSTART: subindo desktop (XDM)...\n");
    // Sessao-1: executa o xdm em foreground (-nodaemon). O xdm
    // gerencia X + greeter + sessao e reinicia o servidor sozinho;
    // a sessao-1 so morre quando o xdm morre.
    long spid = sys0(SYS_FORK);
    if (spid < 0) {
        putstr("XSTART: fork do xdm falhou\n");
        return 1;
    }
    if (spid == 0) {
        char *argv[] = { "/bin/xdm", "-nodaemon", 0 };
        sys3(SYS_EXECVE, (long)"/bin/xdm", (long)argv, (long)x_envp);
        sys1(SYS_EXIT, 1);
    }
    // Espera o X aparecer (o wrapper /bin/xdm-server escreve o
    // pidfile quando forka o Xfbdev) — ate 60 s.
    long xpid = 0;
    for (int i = 0; i < 600 && xpid <= 0; i++) {
        xpid = read_pidfile();
        if (xpid <= 0) sleep_ms(100);
    }
    if (xpid > 0) {
        putstr("XSTART: X no ar (pid=");
        putnum(xpid);
        putstr(")\n");
    } else {
        putstr("XSTART: aviso: X nao apareceu em 60 s\n");
    }
    // Monitora o xdm (e reapa zumbis proprios). O X pode morrer e
    // renascer por conta do xdm — o supervisor so sai quando o
    // proprio xdm morre.
    for (;;) {
        sleep_s(1);
        int st = 0;
        long w = sys4(SYS_WAIT4, spid, (long)&st, WNOHANG, 0);
        if (w == spid) {
            putstr("XSTART: xdm morreu, limpando e saindo\n");
            kill_session();
            sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
            sys1(SYS_UNLINK, (long)"/tmp/.xsession-up");
            sys1(SYS_UNLINK, (long)"/tmp/.xlogin");
            sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
            return 0;
        }
        // Reapa qualquer outro zumbi proprio.
        sys4(SYS_WAIT4, -1, (long)&st, WNOHANG, 0);
        // X renasceu com outro pid (o xdm reiniciou o servidor)?
        long cur = read_pidfile();
        if (cur > 0 && cur != xpid) {
            if (xpid > 0) {
                putstr("XSTART: X reiniciado (pid novo=");
                putnum(cur);
                putstr(")\n");
            } else {
                putstr("XSTART: X no ar (pid=");
                putnum(cur);
                putstr(")\n");
            }
            xpid = cur;
        }
        // O wrapper escreve o pidfile de novo a cada reinicio do
        // X; se o X morreu e o pidfile sumiu, so registra.
        if (cur <= 0 && xpid > 0) {
            putstr("XSTART: X morreu (o xdm vai reiniciar)\n");
            xpid = 0;
        }
    }
}


__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    long rc = xstart_main();
    sys1(SYS_EXIT_GROUP, rc);
    for (;;) {}
}

// Entry point (_start): padrao do ext2test.c.
__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov %%rsp, %%rdi\n\t"
        "call run\n\t"
        "1: hlt\n\t"
        "jmp 1b\n\t"
        :
        :
        : "memory"
    );
}
