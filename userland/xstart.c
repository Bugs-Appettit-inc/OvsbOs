// /bin/xstart — supervisor do desktop (Fase 6 item 28).
//
// Extraido do `xstart` do shell (userland/shell/main.c): sobe o
// desktop X11 completo (Xfbdev + fvwm + xwallpaper + st + xfocus) e
// fica vivo enquanto o X viver. Quando o X morre, sai (exit 0) e o
// init reinicia o servico.
//
// Por que um supervisor em vez da sessao esperar: a sessao (que forka
// o X) PRECISA morrer logo depois de forkar tudo — um pai user que
// sobrevive enquanto o X forka o xkbcomp crashava (EXC vec=6 rip=0x0,
// bug do scheduler/context-switch, em investigacao; ver o comentario
// do xstart no shell). O supervisor NAO e pai do X (a sessao morta
// e) — ele so monitora o X pelo pidfile (/tmp/xserver.pid) com
// kill(pid, 0). Os orfaos (X/fvwm/st/...) sao re-parentados p/ o init
// (subreaper), que os reapa.
//
// Coordenacao com o shell (console): o supervisor cria o arquivo
// /tmp/.desktop-up quando o X esta no ar e o remove quando o X morre.
// O shell consulta esse arquivo p/ saber se estaciona o console de fb
// (VT) ou mostra o prompt. Sem o arquivo, o shell desenharia o prompt
// por cima do desktop.
//
// O passo TEMP-DBG do xevtest (listen 45 s) do xstart do shell NAO
// veio p/ ca — era debug temporario ("Remover depois").
//
// ELF estatico, -nostdlib, syscalls Linux via `syscall` (padrao do
// usbtest.c). Saida no serial (fd 1) — o harness le "desktop iniciado".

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

// Fase 6 item 35: ioctls ORRA-privados do /dev/fb0 (ver vesa.rs) —
// o display reivindicado so deixa o dono (o X) mapear o fb0.
#define FB_CLAIM_DISPLAY 0x4607
#define FB_RELEASE_DISPLAY 0x4609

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

static void write_file(const char *path, const char *data) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    unsigned long n = 0;
    while (data[n]) n++;
    sys3(SYS_WRITE, fd, (long)data, (long)n);
    sys1(SYS_CLOSE, fd);
}

static void write_pidfile(long pid) {
    char buf[24];
    int i = 0;
    long v = pid;
    char tmp[24];
    int t = 0;
    if (v == 0) { buf[i++] = '0'; }
    else {
        while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
        while (t > 0) buf[i++] = tmp[--t];
    }
    buf[i++] = '\n';
    buf[i] = 0;
    write_file("/tmp/xserver.pid", buf);
}

// Le o pid do /tmp/xserver.pid. Devolve 0 se nao existir/ler.
static long read_pidfile(void) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/tmp/xserver.pid", 0, 0);
    if (fd < 0) return 0;
    char buf[24];
    long n = sys3(0 /* read */, fd, (long)buf, 23);
    sys1(SYS_CLOSE, fd);
    if (n <= 0) return 0;
    buf[n] = 0;
    long pid = 0;
    for (long i = 0; i < n && buf[i] >= '0' && buf[i] <= '9'; i++)
        pid = pid * 10 + (buf[i] - '0');
    return pid;
}

static long xstart_main(void) {
    // Limpa resto de uma rodada anterior (pidfile/flag velhos).
    sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
    sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
    // Socket e lock do X anterior (morto por SIGKILL): sem limpar,
    // o X novo falha com "Cannot establish any listening sockets"
    // e entra em loop de crash com o init respawnando. O X nao
    // remove o socket velho sozinho quando o anterior morreu
    // de forma abrupta.
    sys1(SYS_UNLINK, (long)"/tmp/.X11-unix/X0");
    sys1(SYS_UNLINK, (long)"/tmp/.X0-lock");
    putstr("XSTART: subindo desktop (X + fvwm + st)...\n");
    long spid = sys0(SYS_FORK);
    if (spid < 0) {
        putstr("XSTART: fork da sessao falhou\n");
        return 1;
    }
    if (spid == 0) {
        // Sessao: forka X/fvwm/xwallpaper/st/xfocus e SAI — mesmo
        // padrao do xstart do shell (os tempos sao os mesmos, agora
        // em segundos reais via nanosleep em vez de yields).
        long pid = sys0(SYS_FORK);
        if (pid == 0) {
            // -nolisten tcp: o X so escuta no socket Unix local
            // (/tmp/.X11-unix/X0) — sem isso o X tenta a porta TCP
            // 6000 e, no respawn, a porta ainda presa (refcount do
            // socket do X morto) derruba o X novo com "Cannot
            // establish any listening sockets". Clientes locais
            // (fvwm/st) usam o socket Unix, nao precisam de TCP.
            char *argv[] = { "/bin/Xfbdev", "-retro", "-nolisten", "tcp", "-xkbdir", "/usr/share/X11/xkb", "-fp", "/usr/share/fonts/X11/misc", "-mouse", "evdev,,device=/dev/input/event1", "-keybd", "evdev,,device=/dev/input/event0", 0 };
            sys3(SYS_EXECVE, (long)"/bin/Xfbdev", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        // O pid do X vai p/ o pidfile p/ o supervisor monitorar.
        // (O fork acima devolve o pid no pai, que e a sessao.)
        write_pidfile(pid);
        sleep_s(5);
        // Fase 8 item 31: o barramento D-Bus de sessao sobe antes
        // do fvwm — os servicos do desktop (notifyd/settingsd/lockd)
        // pedem o nome no boot e precisam do daemon no ar.
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/dbus-daemon", 0 };
            sys3(SYS_EXECVE, (long)"/bin/dbus-daemon", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(1);
        // Fase 8 item 33: o daemon de audio sobe junto com o
        // barramento (qualquer app pode tocar assim que o desktop
        // estiver no ar); sem AC97 ele sai sozinho com erro.
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/audiod", 0 };
            sys3(SYS_EXECVE, (long)"/bin/audiod", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(1);
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/fvwm", 0 };
            sys3(SYS_EXECVE, (long)"/bin/fvwm", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(2);
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/xwallpaper", "/wallpaper.png", "fill", 0 };
            sys3(SYS_EXECVE, (long)"/bin/xwallpaper", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(1);
        // Fase 8 item 31: os servicos do desktop sobem depois do
        // wallpaper (precisam do X no ar — notifyd e lockd sao
        // clientes X; o settingsd nao precisa, mas sobe junto).
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/settingsd", 0 };
            sys3(SYS_EXECVE, (long)"/bin/settingsd", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(1);
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/notifyd", 0 };
            sys3(SYS_EXECVE, (long)"/bin/notifyd", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(1);
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/lockd", 0 };
            sys3(SYS_EXECVE, (long)"/bin/lockd", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(1);
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/st", 0 };
            sys3(SYS_EXECVE, (long)"/bin/st", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sleep_s(2);
        pid = sys0(SYS_FORK);
        if (pid == 0) {
            char *argv[] = { "/bin/xfocus", 0 };
            sys3(SYS_EXECVE, (long)"/bin/xfocus", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        sys1(SYS_EXIT, 0); // sessao sai; X/fvwm/st ficam orfaos (p/ o init)
    }
    // Fase 6 item 35: reivindica o display p/ o X assim que o pid
    // dele aparece no pidfile (a sessao o escreve logo apos forkar o
    // X) — ANTES do st subir, p/ nenhum programa conseguir mapear o
    // fb0 enquanto o X e o dono da tela. O fd fica aberto a vida
    // toda do supervisor: e por ele que o release e feito quando o X
    // morre (e o kernel tambem libera sozinho se o supervisor morrer
    // — ver fb_clear_on_exit no do_exit).
    long xpid_claim = 0;
    for (int i = 0; i < 150 && xpid_claim <= 0; i++) {
        xpid_claim = read_pidfile();
        if (xpid_claim <= 0) sleep_ms(100);
    }
    int fb_fd = -1;
    if (xpid_claim > 0) {
        fb_fd = (int)sys4(SYS_OPENAT, AT_FDCWD, (long)"/dev/fb0", 0, 0);
        if (fb_fd >= 0) {
            long r = sys3(SYS_IOCTL, fb_fd, FB_CLAIM_DISPLAY, xpid_claim);
            if (r == 0) {
                putstr("XSTART: display reivindicado p/ X pid=");
                putnum(xpid_claim);
                putstr("\n");
            } else {
                putstr("XSTART: aviso: FB_CLAIM_DISPLAY falhou\n");
                sys1(SYS_CLOSE, fb_fd);
                fb_fd = -1;
            }
        }
    }
    // Supervisor: espera a sessao terminar de forkar tudo (~10 s).
    int status = 0;
    sys4(SYS_WAIT4, spid, (long)&status, 0, 0);
    long xpid = read_pidfile();
    if (xpid <= 0) {
        putstr("XSTART: sem pid do X, desistindo\n");
        return 1;
    }
    // O X morreu antes da sessao terminar? Desiste (o init tenta de novo).
    if (sys2(SYS_KILL, xpid, 0) != 0) {
        putstr("XSTART: X morreu na subida\n");
        return 1;
    }
    // Desktop no ar: marca p/ o shell estacionar o console e avisa.
    write_file("/tmp/.desktop-up", "up\n");
    putstr("desktop iniciado (X + fvwm + st)\n");
    putstr("XSTART: desktop up (X pid=");
    putnum(xpid);
    putstr(")\n");
    // Monitora o X: quando ele morre, limpa e sai (o init reinicia).
    for (;;) {
        sleep_s(1);
        // Reapa zumbis proprios (nao devia haver nenhum — a sessao
        // ja foi reapada — mas sem isso um filho perdido vaza PCB).
        int st = 0;
        sys4(SYS_WAIT4, -1, (long)&st, WNOHANG, 0);
        if (sys2(SYS_KILL, xpid, 0) != 0) {
            // Fase 6 item 35: libera o display antes de sair (o
            // kernel tambem libera quando este processo morre).
            if (fb_fd >= 0) {
                sys3(SYS_IOCTL, fb_fd, FB_RELEASE_DISPLAY, 0);
                sys1(SYS_CLOSE, fb_fd);
            }
            sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
            sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
            putstr("XSTART: X morreu, saindo\n");
            return 0;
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
