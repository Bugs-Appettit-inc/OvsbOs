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

// ioctl ORRA-privado do /dev/fb0 (Fase 9 item 39, ver vesa.rs).
#define FB_SET_RESOLUTION 0x460B

// Modos do item 39 (640x480 ate 1920x1080).
static const long kModes39[][2] = {
    {640, 480}, {800, 600}, {1024, 768}, {1280, 800},
    {1366, 768}, {1600, 900}, {1920, 1080},
};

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

// Monta numero/texto no fim de buf (p/ escrever uma linha inteira
// com UM write: putstr/putnum em varias chamadas deixa outra saida
// do serial intercalar no meio da linha sob TCG e quebra o
// substring que o harness procura — flake conhecido).
static int bufnum(char *buf, int i, long v) {
    char tmp[24];
    int t = 0;
    if (v == 0) { buf[i++] = '0'; return i; }
    if (v < 0) { buf[i++] = '-'; v = -v; }
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    return i;
}

static int bufstr(char *buf, int i, const char *s) {
    while (*s) buf[i++] = *s++;
    return i;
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

static void write_file(const char *path, const char *data) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    unsigned long n = 0;
    while (data[n]) n++;
    sys3(SYS_WRITE, fd, (long)data, (long)n);
    sys1(SYS_CLOSE, fd);
}

static void write_pidfile(const char *path, long pid) {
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
    write_file(path, buf);
}

// Fase 9 item 39 — resolucao do display: le a copia de sistema
// /home/etc/orra-settings (fallback /tmp/orra-settings — a copia do
// usuario so existe depois do login e o supervisor nao sabe qual
// usuario vai logar) e aplica o modo ANTES de subir o xdm, via
// ioctl FB_SET_RESOLUTION. Sem configuracao, o modo fica o do host
// (o driver ja limitou ao teto 1920x1080 no boot). Troca na hora sem
// reiniciar esta FORA do item 39 (o Xfbdev le o tamanho do fb so
// quando sobe).
static void apply_stored_resolution(void) {
    static char buf[4096];
    const char *paths[2] = { "/home/etc/orra-settings", "/tmp/orra-settings" };
    long n = -1;
    for (int p = 0; p < 2 && n < 0; p++) {
        long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)paths[p], 0, 0);
        if (fd < 0) continue;
        n = sys3(SYS_READ, fd, (long)buf, sizeof(buf) - 1);
        sys1(SYS_CLOSE, fd);
        if (n <= 0) n = -1;
    }
    if (n < 0) return; // sem configuracao: modo do host
    buf[n] = 0;
    // Procura "display.resolution=WxH".
    const char *key = "display.resolution=";
    long klen = 0;
    while (key[klen]) klen++;
    const char *found = 0;
    for (long i = 0; i + klen <= n; i++) {
        long j = 0;
        while (j < klen && buf[i + j] == key[j]) j++;
        if (j == klen) { found = buf + i + klen; break; }
    }
    if (!found) return;
    long w = 0, h = 0;
    const char *p = found;
    if (*p < '0' || *p > '9') return;
    while (*p >= '0' && *p <= '9') { w = w * 10 + (*p - '0'); p++; }
    if (*p != 'x' && *p != 'X') return;
    p++;
    if (*p < '0' || *p > '9') return;
    while (*p >= '0' && *p <= '9') { h = h * 10 + (*p - '0'); p++; }
    int ok = 0;
    for (unsigned i = 0; i < sizeof(kModes39) / sizeof(kModes39[0]); i++)
        if (kModes39[i][0] == w && kModes39[i][1] == h) ok = 1;
    if (!ok) {
        char msg[64];
        int m = 0;
        m = bufstr(msg, m, "XSTART: aviso: resolucao configurada invalida (");
        m = bufnum(msg, m, w);
        m = bufstr(msg, m, "x");
        m = bufnum(msg, m, h);
        m = bufstr(msg, m, "), ignorada\n");
        msg[m] = 0;
        putstr(msg);
        return;
    }
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/dev/fb0", 0, 0);
    if (fd < 0) return;
    unsigned int arg[2];
    arg[0] = (unsigned int)w;
    arg[1] = (unsigned int)h;
    long r = sys3(SYS_IOCTL, fd, FB_SET_RESOLUTION, (long)arg);
    sys1(SYS_CLOSE, fd);
    if (r == 0) {
        char msg[64];
        int m = 0;
        m = bufstr(msg, m, "XSTART: resolucao ");
        m = bufnum(msg, m, w);
        m = bufstr(msg, m, "x");
        m = bufnum(msg, m, h);
        m = bufstr(msg, m, " (configurada)\n");
        msg[m] = 0;
        putstr(msg);
    } else {
        char msg[64];
        int m = 0;
        m = bufstr(msg, m, "XSTART: aviso: nao apliquei a resolucao ");
        m = bufnum(msg, m, w);
        m = bufstr(msg, m, "x");
        m = bufnum(msg, m, h);
        m = bufstr(msg, m, " (rc=");
        m = bufnum(msg, m, r);
        m = bufstr(msg, m, ")\n");
        msg[m] = 0;
        putstr(msg);
    }
}

// Fallback PC real (fix4): xdm preso antes do Xsetup (stipple
// cinza eterno, foto 2026-12-17) nao pode segurar o boot. Mata a
// cadeia inteira (xdm + X velho — o watchdog antigo matava so o
// xdm e o X orfao ficava dono do display/socket, entao todo
// respawn nascia morto atras do stipple) e sobe desktop direto:
// Xfbdev sem auth + xsession como mateus. Sem greeter nesse
// caminho; o normal continua sendo o xdm.
#define SYS_SETGID 106
#define SYS_SETUID 105
#define FB_CLAIM_DISPLAY 0x4607

static void kill_chain(long spid, long xpid) {
    if (spid > 0) sys2(SYS_KILL, spid, 9);
    if (xpid > 0) sys2(SYS_KILL, xpid, 9);
    sleep_s(1);
    int st = 0;
    while (sys4(SYS_WAIT4, -1, (long)&st, WNOHANG, 0) > 0) {}
    sys1(SYS_UNLINK, (long)"/tmp/.X11-unix/X0");
    sys1(SYS_UNLINK, (long)"/tmp/.X0-lock");
    sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
    sys1(SYS_UNLINK, (long)"/tmp/xdm.pid");
    sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
}

static long direct_desktop(void) {
    putstr("XSTART: fallback desktop direto (sem greeter)\n");
    long xpid = sys0(SYS_FORK);
    if (xpid == 0) {
        char *argv[] = { "/bin/Xfbdev", "-retro", "-nolisten", "tcp",
                         "-xkbdir", "/usr/share/X11/xkb",
                         "-fp", "/usr/share/fonts/X11/misc",
                         "-mouse", "evdev,,device=/dev/input/event1",
                         "-keybd", "evdev,,device=/dev/input/event0", 0 };
        sys3(SYS_EXECVE, (long)"/bin/Xfbdev", (long)argv, (long)x_envp);
        sys1(SYS_EXIT, 1);
    }
    if (xpid < 0) return 1;
    write_pidfile("/tmp/xserver.pid", xpid);
    long fb = sys4(SYS_OPENAT, AT_FDCWD, (long)"/dev/fb0", 0, 0);
    if (fb >= 0) sys3(SYS_IOCTL, fb, FB_CLAIM_DISPLAY, xpid);
    // Espera o socket do X (ate 15 s).
    int up = 0;
    for (int i = 0; i < 150 && !up; i++) {
        long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/tmp/.X11-unix/X0", 0, 0);
        if (fd >= 0) { sys1(SYS_CLOSE, fd); up = 1; }
        else sleep_ms(100);
    }
    if (!up) putstr("XSTART: fallback: socket X nao apareceu, tentando sessao mesmo assim\n");
    write_file("/tmp/.xlogin", "1000 1000 mateus /home/mateus\n");
    write_file("/tmp/.desktop-up", "up\n");
    long sess = sys0(SYS_FORK);
    if (sess == 0) {
        sys1(SYS_SETGID, 1000);
        sys1(SYS_SETUID, 1000);
        char *argv[] = { "/bin/xsession", 0 };
        sys3(SYS_EXECVE, (long)"/bin/xsession", (long)argv, (long)x_envp);
        sys1(SYS_EXIT, 1);
    }
    putstr("XSTART: fallback sessao mateus subindo\n");
    // Vive enquanto X e sessao viverem; se um morrer, sai e o
    // init respawna (o contador de falha manda direto de novo).
    for (;;) {
        sleep_s(1);
        int st = 0;
        long w = sys4(SYS_WAIT4, -1, (long)&st, WNOHANG, 0);
        if (w == xpid || w == sess) {
            putstr("XSTART: fallback terminou, saindo p/ respawn\n");
            kill_chain(sess, xpid);
            if (fb >= 0) sys1(SYS_CLOSE, fb);
            return 0;
        }
    }
}

static long xstart_main(void) {
    // Limpa resto de uma rodada anterior (pidfile/flags velhos).
    sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
    sys1(SYS_UNLINK, (long)"/tmp/xdm.pid");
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
    // Fase 9 item 39: aplica o modo configurado ANTES de subir o
    // X (o Xfbdev le o tamanho do fb so quando sobe).
    apply_stored_resolution();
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
    // Pidfile do xdm (Fase 9 item 39): o display-set mata o xdm
    // p/ reiniciar o desktop no modo novo.
    write_pidfile("/tmp/xdm.pid", spid);
    // Espera o X aparecer (o wrapper /bin/xdm-server escreve o
    // pidfile quando forka o Xfbdev) — ate 60 s.
    long xpid = 0;
    for (int i = 0; i < 600 && xpid <= 0; i++) {
        long cand = read_pidfile();
        // Pidfile = X_READY (SIGUSR1), mas confirmar vivo:
        // PID sozinho nunca e prova de desktop/greeter.
        if (cand > 0 && sys2(SYS_KILL, cand, 0) == 0) xpid = cand;
        else sleep_ms(100);
    }
    if (xpid > 0) {
        putstr("XSTART: X_READY vivo (pid=");
        putnum(xpid);
        putstr(")\n");
    } else {
        putstr("XSTART: X_READY nao veio em 60 s, fallback direto\n");
        kill_chain(spid, 0);
        return direct_desktop();
    }
    // Monitora o xdm (e reapa zumbis proprios). O X pode morrer e
    // renascer por conta do xdm — o supervisor so sai quando o
    // proprio xdm morre.
    // Watchdog pre-greeter (PC real): X no ar mas Xsetup nunca
    // rodou (.desktop-up ausente) por 45 s = xdm preso antes do
    // greeter (stipple cinza). Mata o xdm e sai; o init respawna
    // a cadeia. Desarma p/ sempre quando o setup roda uma vez.
    long sem_setup_s = 0;
    int setup_visto = 0;
    for (;;) {
        sleep_s(1);
        if (!setup_visto && xpid > 0) {
            long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/tmp/.desktop-up", 0, 0);
            if (fd >= 0) {
                sys1(SYS_CLOSE, fd);
                setup_visto = 1;
                putstr("XSTART: GREETER_READY (Xsetup rodou)\n");
            } else if (++sem_setup_s >= 20) {
                putstr("XSTART: watchdog: X_READY sem GREETER_READY ha 20s, fallback direto\n");
                kill_chain(spid, xpid);
                kill_session();
                return direct_desktop();
            }
        }
        int st = 0;
        long w = sys4(SYS_WAIT4, spid, (long)&st, WNOHANG, 0);
        if (w == spid) {
            putstr("XSTART: xdm morreu, limpando e saindo\n");
            kill_session();
            sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
            sys1(SYS_UNLINK, (long)"/tmp/.xsession-up");
            sys1(SYS_UNLINK, (long)"/tmp/.xlogin");
            sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
            sys1(SYS_UNLINK, (long)"/tmp/xdm.pid");
            return 0;
        }
        // Reapa qualquer outro zumbi proprio.
        sys4(SYS_WAIT4, -1, (long)&st, WNOHANG, 0);
        // X renasceu com outro pid (o xdm reiniciou o servidor)?
        long cur = read_pidfile();
        if (cur > 0 && sys2(SYS_KILL, cur, 0) != 0) cur = 0;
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
