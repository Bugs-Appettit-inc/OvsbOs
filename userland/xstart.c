// /bin/xstart — supervisor do desktop (Fase 6 item 28; tela de
// login e sessao como usuario na Fase 8 item 23).
//
// Sobe o desktop X11 completo: Xfbdev, greeter (/bin/xlogin),
// sessao do usuario (/bin/xsession, que forka dbus-daemon, audiod,
// fvwm, xwallpaper, settingsd, notifyd, st, xfocus) e lockd. Fica
// vivo enquanto o X viver. Quando o X morre, marca a sessao ":0"
// como DEAD no utmp, limpa e sai (exit 0) — o init reinicia o
// servico (e o greeter aparece de novo).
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
#define SYS_READ 0
#define SYS_WRITE 1
#define SYS_CLOSE 3
#define SYS_LSEEK 8
#define SYS_IOCTL 16
#define SYS_NANOSLEEP 35
#define SYS_FORK 57
#define SYS_EXECVE 59
#define SYS_EXIT 60
#define SYS_WAIT4 61
#define SYS_KILL 62
#define SYS_MKDIR 83
#define SYS_UNLINK 87
#define SYS_CHOWN 92
#define SYS_SETUID 105
#define SYS_SETGID 106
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
    long n = sys3(SYS_READ, fd, (long)buf, 23);
    sys1(SYS_CLOSE, fd);
    if (n <= 0) return 0;
    buf[n] = 0;
    long pid = 0;
    for (long i = 0; i < n && buf[i] >= '0' && buf[i] <= '9'; i++)
        pid = pid * 10 + (buf[i] - '0');
    return pid;
}

// Le um arquivo pequeno p/ `buf` (cap bytes). Devolve o tamanho
// lido ou -1. Usado p/ /tmp/.xlogin e /tmp/.xsession-pid.
static long read_small_file(const char *path, char *buf, long cap) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)path, 0, 0);
    if (fd < 0) return -1;
    long n = sys3(SYS_READ, fd, (long)buf, cap - 1);
    sys1(SYS_CLOSE, fd);
    if (n <= 0) return -1;
    buf[n] = 0;
    return n;
}

// Numero decimal (sem sinal, best-effort) — sem libc aqui.
static long parse_long(const char *s) {
    long v = 0;
    while (*s >= '0' && *s <= '9') {
        v = v * 10 + (*s - '0');
        s++;
    }
    return v;
}

// Parse de /tmp/.xlogin: "uid gid nome home". Devolve 0 ou -1.
static int parse_xlogin(const char *path, long *uid, long *gid,
                        char *name, long name_cap, char *home,
                        long home_cap) {
    char buf[256];
    if (read_small_file(path, buf, sizeof(buf)) < 0) return -1;
    char *tok[4];
    int nt = 0;
    char *p = buf;
    while (*p && nt < 4) {
        while (*p == ' ' || *p == '\n' || *p == '\r' || *p == '\t') p++;
        if (!*p) break;
        tok[nt++] = p;
        while (*p && *p != ' ' && *p != '\n' && *p != '\r' && *p != '\t') p++;
        if (*p) *p++ = 0;
    }
    if (nt < 4) return -1;
    *uid = parse_long(tok[0]);
    *gid = parse_long(tok[1]);
    long i = 0;
    while (tok[2][i] && i < name_cap - 1) {
        name[i] = tok[2][i];
        i++;
    }
    name[i] = 0;
    i = 0;
    while (tok[3][i] && i < home_cap - 1) {
        home[i] = tok[3][i];
        i++;
    }
    home[i] = 0;
    return 0;
}

// --- utmp/wtmp (Fase 8 item 23): versao minima sem stdio p/ o
// supervisor (root). O layout do registro TEM que ser o mesmo do
// userland/apps/utmp.h (struct orra_utmp, 144 bytes).
struct orra_utmp_rec {
    int ut_type;      // 7 = USER_PROCESS, 8 = DEAD_PROCESS
    int ut_pid;
    char ut_user[32];
    char ut_line[32];
    char ut_host[64];
    long ut_time;
};

static int utmp_update_pid(const char *line, long pid) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/var/run/utmp", 2 /* O_RDWR */, 0);
    if (fd < 0) return -1;
    struct orra_utmp_rec rec;
    long pos = 0;
    for (;;) {
        long n = sys3(SYS_READ, fd, (long)&rec, sizeof(rec));
        if (n != (long)sizeof(rec)) break;
        int same = 1;
        for (int i = 0; line[i] || rec.ut_line[i]; i++) {
            if (line[i] != rec.ut_line[i]) { same = 0; break; }
        }
        if (same) {
            rec.ut_pid = (int)pid;
            sys3(SYS_LSEEK, fd, pos, 0 /* SEEK_SET */);
            sys3(SYS_WRITE, fd, (long)&rec, sizeof(rec));
            sys1(SYS_CLOSE, fd);
            return 0;
        }
        pos += sizeof(rec);
    }
    sys1(SYS_CLOSE, fd);
    return -1;
}

static long g_lockd_pid = 0;

// Fase 8 item 23: mata os apps da sessao quando o X morre. Os
// clientes X morrem sozinhos com o X, mas os que nao sao clientes
// X (dbus-daemon, audiod, settingsd) e o lockd SOBREVIVEM como
// orfaos e seguram o barramento D-Bus, o socket de audio e os
// nomes — sem isso a sessao seguinte nasceria sem settingsd,
// audiod e lockd (res=3 / errno=98). Os pids estao em
// /tmp/.xsession-pids (escrito pela xsession) e o do lockd em
// g_lockd_pid. SIGTERM, 1 s, SIGKILL em quem sobreviver.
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
    kill_one(g_lockd_pid);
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
    if (g_lockd_pid > 0 && sys2(SYS_KILL, g_lockd_pid, 0) == 0) {
        sys2(SYS_KILL, g_lockd_pid, 9);
    }
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-pids");
}

static void utmp_mark_dead(const char *line) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/var/run/utmp", 2 /* O_RDWR */, 0);
    if (fd < 0) return;
    struct orra_utmp_rec rec;
    long pos = 0;
    int found = 0;
    for (;;) {
        long n = sys3(SYS_READ, fd, (long)&rec, sizeof(rec));
        if (n != (long)sizeof(rec)) break;
        int same = 1;
        for (int i = 0; line[i] || rec.ut_line[i]; i++) {
            if (line[i] != rec.ut_line[i]) { same = 0; break; }
        }
        if (same && rec.ut_type == 7) {
            found = 1;
            break;
        }
        pos += sizeof(rec);
    }
    if (found) {
        rec.ut_type = 8;
        sys3(SYS_LSEEK, fd, pos, 0 /* SEEK_SET */);
        sys3(SYS_WRITE, fd, (long)&rec, sizeof(rec));
        // Historico: apenda o registro DEAD no wtmp.
        long wfd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/home/var/log/wtmp",
                        01001 /* O_WRONLY|O_CREAT */ | 02000 /* O_APPEND */, 0644);
        if (wfd >= 0) {
            sys3(SYS_WRITE, wfd, (long)&rec, sizeof(rec));
            sys1(SYS_CLOSE, wfd);
        }
    }
    sys1(SYS_CLOSE, fd);
}

static long xstart_main(void) {
    // Limpa resto de uma rodada anterior (pidfile/flag velhos).
    sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
    sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
    sys1(SYS_UNLINK, (long)"/tmp/.xlogin");
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-up");
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-pid");
    sys1(SYS_UNLINK, (long)"/tmp/.xsession-pids");
    // Socket e lock do X anterior (morto por SIGKILL): sem limpar,
    // o X novo falha com "Cannot establish any listening sockets"
    // e entra em loop de crash com o init respawnando. O X nao
    // remove o socket velho sozinho quando o anterior morreu
    // de forma abrupta.
    sys1(SYS_UNLINK, (long)"/tmp/.X11-unix/X0");
    sys1(SYS_UNLINK, (long)"/tmp/.X0-lock");
    putstr("XSTART: subindo desktop (X + greeter + sessao)...\n");
    long spid = sys0(SYS_FORK);
    if (spid < 0) {
        putstr("XSTART: fork da sessao falhou\n");
        return 1;
    }
    if (spid == 0) {
        // Sessao-1 (Fase 8 item 23): forka o X, roda o greeter e
        // forka a xsession como o usuario logado — e SAI, como a
        // sessao antiga (o padrao "pai que sobrevive enquanto o X
        // forka o xkbcomp crashava", ver o comentario do supervisor
        // abaixo). Os orfaos (X/xsession/apps) vao p/ o init.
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
        // Greeter: tela de login (Fase 8 item 23). Se o greeter
        // crashar (sai != 0), tenta de novo ate 10x; depois
        // desiste (a sessao-1 sai 1 e o init respawna o xstart).
        // O greeter em si nao tem limite de tempo: espera o
        // usuario escolher e digitar a senha.
        int greeter_ok = 0;
        for (int attempt = 0; attempt < 10 && !greeter_ok; attempt++) {
            long gpid = sys0(SYS_FORK);
            if (gpid == 0) {
                char *argv[] = { "/bin/xlogin", 0 };
                sys3(SYS_EXECVE, (long)"/bin/xlogin", (long)argv, (long)x_envp);
                sys1(SYS_EXIT, 1);
            }
            int gst = 0;
            sys4(SYS_WAIT4, gpid, (long)&gst, 0, 0);
            if (gst == 0) {
                greeter_ok = 1;
            } else {
                putstr("XSTART: greeter falhou, tentando de novo\n");
                sleep_s(1);
            }
        }
        if (!greeter_ok) {
            putstr("XSTART: greeter desistiu apos 10 tentativas\n");
            sys1(SYS_EXIT, 1);
        }
        // Login OK: /tmp/.xlogin tem "uid gid nome home".
        long uid = -1, gid = -1;
        char uname[64];
        char home[128];
        uname[0] = 0;
        home[0] = 0;
        if (parse_xlogin("/tmp/.xlogin", &uid, &gid, uname, sizeof(uname),
                         home, sizeof(home)) != 0) {
            putstr("XSTART: /tmp/.xlogin invalido\n");
            sys1(SYS_EXIT, 1);
        }
        // Garante a home do usuario (o disco nasce sem
        // /home/mateus) e fixa o dono — como root, antes de
        // baixar os privilegios p/ a sessao.
        sys3(SYS_MKDIR, (long)home, 0755, 0);
        sys3(SYS_CHOWN, (long)home, uid, gid);
        // Forka a sessao como o usuario: o filho baixa os ids e
        // executa /bin/xsession; o pid vai p/ o pidfile da sessao
        // (o supervisor atualiza o utmp com ele).
        long xspid = sys0(SYS_FORK);
        if (xspid == 0) {
            sys1(SYS_SETGID, gid);
            sys1(SYS_SETUID, uid);
            char *argv[] = { "/bin/xsession", 0 };
            sys3(SYS_EXECVE, (long)"/bin/xsession", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
        if (xspid < 0) {
            putstr("XSTART: fork da xsession falhou\n");
            sys1(SYS_EXIT, 1);
        }
        {
            char pbuf[24];
            int i = 0;
            long v = xspid;
            char tmp[24];
            int t = 0;
            if (v == 0) { pbuf[i++] = '0'; }
            else {
                while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
                while (t > 0) pbuf[i++] = tmp[--t];
            }
            pbuf[i++] = '\n';
            pbuf[i] = 0;
            write_file("/tmp/.xsession-pid", pbuf);
        }
        sys1(SYS_EXIT, 0); // sessao-1 sai; X/xsession ficam orfaos (p/ o init)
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
    // Supervisor: espera a sessao-1 terminar (greeter + fork da
    // xsession). O greeter nao tem limite de tempo — o usuario pode
    // demorar p/ digitar a senha.
    int status = 0;
    sys4(SYS_WAIT4, spid, (long)&status, 0, 0);
    if (status != 0) {
        putstr("XSTART: sessao-1 falhou, desistindo\n");
        return 1;
    }
    long xpid = read_pidfile();
    if (xpid <= 0) {
        putstr("XSTART: sem pid do X, desistindo\n");
        return 1;
    }
    // O X morreu antes da sessao terminar? Desiste (o init tenta de novo).
    if (sys2(SYS_KILL, xpid, 0) != 0) {
        putstr("XSTART: X morreu na subida\n");
        kill_session();
        return 1;
    }
    // Utimo: o greeter escreveu o registro ":0" com pid 0 — o
    // supervisor o atualiza com o pid real do xsession (lider da
    // sessao), lido do pidfile da sessao.
    {
        char pbuf[24];
        long xsession_pid = 0;
        if (read_small_file("/tmp/.xsession-pid", pbuf, sizeof(pbuf)) > 0) {
            xsession_pid = parse_long(pbuf);
        }
        if (xsession_pid > 0) {
            utmp_update_pid(":0", xsession_pid);
        }
    }
    // Espera a xsession subir (flag /tmp/.xsession-up, ate 30 s):
    // so entao o desktop esta no ar de verdade.
    int up = 0;
    for (int i = 0; i < 300 && !up; i++) {
        long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/tmp/.xsession-up", 0, 0);
        if (fd >= 0) {
            sys1(SYS_CLOSE, fd);
            up = 1;
            break;
        }
        sleep_ms(100);
    }
    if (!up) {
        putstr("XSTART: xsession nao subiu, desistindo\n");
        kill_session();
        return 1;
    }
    // lockd como root (o bloqueio e da sessao; a senha pedida e a
    // do usuario logado — o lockd le /tmp/.xlogin).
    {
        long lpid = sys0(SYS_FORK);
        g_lockd_pid = lpid;
        if (lpid == 0) {
            char *argv[] = { "/bin/lockd", 0 };
            sys3(SYS_EXECVE, (long)"/bin/lockd", (long)argv, (long)x_envp);
            sys1(SYS_EXIT, 1);
        }
    }
    // Desktop no ar: marca p/ o shell estacionar o console e avisa.
    write_file("/tmp/.desktop-up", "up\n");
    {
        long uid = -1, gid = -1;
        char uname[64];
        char home[128];
        uname[0] = 0;
        home[0] = 0;
        if (parse_xlogin("/tmp/.xlogin", &uid, &gid, uname, sizeof(uname),
                         home, sizeof(home)) == 0 && uname[0]) {
            putstr("desktop iniciado (X + fvwm + st, usuario=");
            putstr(uname);
            putstr(")\n");
        } else {
            putstr("desktop iniciado (X + fvwm + st)\n");
        }
    }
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
            // Fase 8 item 23: a sessao grafica acabou — marca o
            // utmp como DEAD (e apenda no wtmp) e mata os apps da
            // sessao (dbus-daemon/audiod/settingsd/lockd sobrevivem
            // a morte do X e segurariam o barramento da proxima).
            utmp_mark_dead(":0");
            kill_session();
            // Fase 6 item 35: libera o display antes de sair (o
            // kernel tambem libera quando este processo morre).
            if (fb_fd >= 0) {
                sys3(SYS_IOCTL, fb_fd, FB_RELEASE_DISPLAY, 0);
                sys1(SYS_CLOSE, fb_fd);
            }
            sys1(SYS_UNLINK, (long)"/tmp/.desktop-up");
            sys1(SYS_UNLINK, (long)"/tmp/.xsession-up");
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
