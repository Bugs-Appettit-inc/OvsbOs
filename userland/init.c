// /bin/init — PID 1 em userspace (Fase 6 item 28).
//
// O init de verdade do ORRA: sobe os servicos, reinicia o que morre
// (com trava de loop de crash), reapa os orfaos (subreaper) e
// desliga/reinicia limpo.
//
// Servicos (tabela fixa — sem arquivo de config ainda; o /etc/init.conf
// e trabalho futuro, nao deste item):
//   syslogd /bin/syslogd -n -O /var/log/messages  log do sistema (/dev/log)
//   klogd   /bin/klogd -n                    anel do kernel -> syslogd
//   getty   /bin/getty                      login no console
//   desktop /bin/xstart                     X + fvwm + st (supervisor do desktop)
//
// O splash (/bin/splash, Fase 9 item 37) nao e servico: sobe uma vez
// antes dos servicos, mostra os modulos carregando e sai sozinho
// quando o desktop sobe (ver spawn_splash + /tmp/splash.progress).
//
// O shell do console (item 28) saiu daqui: o console agora pede
// login (getty -> /bin/login -> /bin/sh) — Fase 8 item 30. O shell
// ovsb (/bin/shell) continua existindo como binario, mas nao e
// mais servico do init.
//
// Desligamento: o shell (ou qualquer um) manda SIGTERM (poweroff),
// SIGUSR1 (reboot) ou SIGUSR2 (halt) p/ o PID 1. O init mata os
// servicos com SIGTERM, espera ate 5 s, mata o resto com SIGKILL,
// da sync() e chama reboot(2).
//
// ELF estatico, -nostdlib, syscalls Linux via `syscall` (padrao do
// usbtest.c) + restorer p/ rt_sigaction (padrao do segvtest.c).
// Saida no serial (fd 1) — o harness le os marcadores "INIT: ...".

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

static long sys5(long num, long a1, long a2, long a3, long a4, long a5) {
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(r10), "r"(r8)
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
#define SYS_OPENAT 257
#define AT_FDCWD (-100)
#define O_WRONLY 01
#define O_CREAT 0100
#define O_TRUNC 01000
#define O_APPEND 02000
#define SYS_MKDIR 83
#define SYS_CHOWN 92
#define SYS_RT_SIGACTION 13
#define SYS_RT_SIGRETURN 15
#define SYS_NANOSLEEP 35
#define SYS_GETPID 39
#define SYS_FORK 57
#define SYS_EXECVE 59
#define SYS_EXIT 60
#define SYS_WAIT4 61
#define SYS_KILL 62
#define SYS_PRCTL 157
#define SYS_SYNC 162
#define SYS_MOUNT 165
#define SYS_REBOOT 169
#define SYS_CLOCK_GETTIME 228
#define SYS_EXIT_GROUP 231

#define SIGUSR1 10
#define SIGUSR2 12
#define SIGTERM 15
#define SIGKILL 9

#define PR_SET_CHILD_SUBREAPER 36

#define CLOCK_MONOTONIC 1
#define WNOHANG 1

#define RB_AUTOBOOT 0x1234567
#define RB_HALT_SYSTEM 0xcdef0123
#define RB_POWER_OFF 0x4321fedc
#define LINUX_REBOOT_MAGIC1 0xfee1dead
#define LINUX_REBOOT_MAGIC2 0x67227496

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

// Linha de log em UMA write() so (Fase 9 item 37): o /bin/splash
// escreve no serial ao mesmo tempo (spawn dos servicos) e os
// marcadores em varias putstr/putnum se intercalam no meio
// ("INIT: servico klogdSPLASH: no ar 640 pid=6" — visto na run8 do
// dbg-splash, quebrou o parse do WxH e do pid no harness). O
// marcador sai inteiro ou nao sai.
static char g_line[128];
static int g_line_len = 0;

static void line_reset(void) {
    g_line_len = 0;
}

static void line_str(const char *s) {
    while (*s && g_line_len < 120) g_line[g_line_len++] = *s++;
}

static void line_num(long v) {
    char tmp[24];
    int t = 0;
    if (v == 0) {
        tmp[t++] = '0';
    } else {
        if (v < 0) { tmp[t++] = '-'; v = -v; }
        char rev[24];
        int r = 0;
        while (v > 0) { rev[r++] = '0' + (v % 10); v /= 10; }
        while (r > 0) tmp[t++] = rev[--r];
    }
    for (int i = 0; i < t && g_line_len < 120; i++)
        g_line[g_line_len++] = tmp[i];
}

static void line_write(void) {
    if (g_line_len < 127) g_line[g_line_len++] = '\n';
    sys3(SYS_WRITE, 1, (long)g_line, (long)g_line_len);
    g_line_len = 0;
}

static void putlog(const char *s) {
    putstr("INIT: ");
    putstr(s);
    putstr("\n");
}

// --- tela de boot (Fase 9 item 37): progresso p/ o /bin/splash ---
//
// O splash le /tmp/splash.progress (uma linha "nome estado" por
// evento, a ultima de cada nome vence) e desenha os passos. O init
// escreve "kernel ok" antes de subir o splash, "nome ok" depois de
// subir cada servico e "desktop loading" depois de subir o xstart
// (o splash marca o desktop como OK sozinho quando o
// /tmp/.desktop-up aparece). Best-effort: se a escrita falhar o
// boot segue — o splash desenha com o que tiver.
static void splash_write(const char *line, int trunc) {
    long flags = O_WRONLY | O_CREAT | (trunc ? O_TRUNC : O_APPEND);
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/tmp/splash.progress",
                   flags, 0644);
    if (fd < 0) return;
    unsigned long n = 0;
    while (line[n]) n++;
    sys3(SYS_WRITE, fd, (long)line, (long)n);
    sys1(SYS_CLOSE, fd);
}

struct timespec {
    long tv_sec;
    long tv_nsec;
};

static long now_ms(void) {
    struct timespec ts;
    if (sys2(SYS_CLOCK_GETTIME, CLOCK_MONOTONIC, (long)&ts) != 0) return 0;
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void sleep_ms(long ms) {
    struct timespec req;
    req.tv_sec = ms / 1000;
    req.tv_nsec = (ms % 1000) * 1000000;
    sys2(SYS_NANOSLEEP, (long)&req, 0);
}

static void sys_yield(void) {
    // yield() nao existe no Linux; um nanosleep(0) cede a CPU do
    // mesmo jeito (o escalonador preemptivo ja faz o resto).
    struct timespec req;
    req.tv_sec = 0;
    req.tv_nsec = 0;
    sys2(SYS_NANOSLEEP, (long)&req, 0);
}

// --- sinais: o handler so marca o pedido; o loop principal executa.
// Mapeamento = o do BusyBox (init/halt.c: signals[] = { SIGUSR1,
// SIGUSR2, SIGTERM } p/ halt/poweroff/reboot): e o que os applets
// `reboot`/`poweroff`/`halt` do st mandam p/ o PID 1 quando rodam sem
// -f (eles NAO chamam reboot(2) direto — delegam p/ o init).
static volatile int g_shutdown = 0; // 0=nada, 1=poweroff, 2=reboot, 3=halt

static void on_signal(int sig) {
    if (sig == SIGTERM) g_shutdown = 2;       // `reboot` -> reinicia
    else if (sig == SIGUSR1) g_shutdown = 3;  // `halt` -> para
    else if (sig == SIGUSR2) g_shutdown = 1;  // `poweroff` -> desliga
}

// Restorer p/ rt_sigaction (padrao do segvtest.c): chama rt_sigreturn.
__asm__(".text\n"
        ".globl __restore_rt\n"
        "__restore_rt:\n"
        "  mov $15, %rax\n"
        "  syscall\n");

extern void __restore_rt(void);

// struct sigaction do kernel (32 bytes): handler, flags, restorer, mask.
struct ksigaction {
    void *handler;
    unsigned long flags;
    void *restorer;
    unsigned long mask;
};

static void install_handlers(void) {
    struct ksigaction sa;
    sa.handler = (void *)on_signal;
    sa.flags = 0;
    sa.restorer = (void *)__restore_rt;
    sa.mask = 0;
    sys4(SYS_RT_SIGACTION, SIGTERM, (long)&sa, 0, 8);
    sys4(SYS_RT_SIGACTION, SIGUSR1, (long)&sa, 0, 8);
    sys4(SYS_RT_SIGACTION, SIGUSR2, (long)&sa, 0, 8);
}

// --- servicos ---

static char *svc_envp[] = {
    "PATH=/bin:/usr/bin:/home/bin",
    "HOME=/tmp",
    "TERM=linux",
    "DISPLAY=:0",
    0
};

static char *syslogd_argv[] = { "/bin/syslogd", "-n", "-O", "/var/log/messages", 0 };
static char *klogd_argv[] = { "/bin/klogd", "-n", 0 };
static char *getty_argv[] = { "/bin/getty", 0 };
static char *desktop_argv[] = { "/bin/xstart", 0 };

struct service {
    const char *name;
    const char *path;
    char **argv;
    long pid;          // 0 = parado
    int enabled;       // 1 = pode reiniciar
    int fast_deaths;   // mortes rapidas seguidas (< 2 s de vida)
    long start_ms;     // quando (re)comecou
    int restarts;      // total de reinicios
};

static struct service g_services[4] = {
    { "syslogd", "/bin/syslogd", syslogd_argv, 0, 1, 0, 0, 0 },
    { "klogd", "/bin/klogd", klogd_argv, 0, 1, 0, 0, 0 },
    { "getty", "/bin/getty", getty_argv, 0, 1, 0, 0, 0 },
    { "desktop", "/bin/xstart", desktop_argv, 0, 1, 0, 0, 0 },
};

static void spawn_service(struct service *svc) {
    long pid = sys0(SYS_FORK);
    if (pid == 0) {
        // Filho: vira o servico. Se o execve falhar, sai 127 (o pai
        // ve a morte rapida e a trava de crash segura o loop).
        long r = sys3(SYS_EXECVE, (long)svc->path, (long)svc->argv, (long)svc_envp);
        (void)r;
        sys1(SYS_EXIT_GROUP, 127);
        for (;;) {}
    }
    if (pid < 0) {
        line_reset();
        line_str("INIT: fork do servico ");
        line_str(svc->name);
        line_str(" falhou got=");
        line_num(pid);
        line_write();
        svc->pid = 0;
        return;
    }
    svc->pid = pid;
    svc->start_ms = now_ms();
    line_reset();
    line_str("INIT: servico ");
    line_str(svc->name);
    line_str(" pid=");
    line_num(pid);
    line_write();
}

static struct service *find_service(long pid) {
    for (int i = 0; i < 4; i++) {
        if (g_services[i].pid == pid) return &g_services[i];
    }
    return 0;
}

// Sobe o splash (one-shot, fora da tabela de servicos: ele sai
// sozinho quando o desktop sobe e o init NAO o respawna — quando
// morre, o wait do loop principal so o reapa como orfao).
static void spawn_splash(void) {
    splash_write("kernel ok\n", 1);
    long pid = sys0(SYS_FORK);
    if (pid == 0) {
        char *argv[] = { "/bin/splash", 0 };
        sys3(SYS_EXECVE, (long)"/bin/splash", (long)argv, (long)svc_envp);
        sys1(SYS_EXIT_GROUP, 127);
        for (;;) {}
    }
    if (pid < 0) {
        putlog("splash: fork falhou (boot segue sem tela de boot)");
        return;
    }
    line_reset();
    line_str("INIT: splash pid=");
    line_num(pid);
    line_write();
}

// --- desligamento ---

static void do_shutdown(int mode) {
    // mode: 1=poweroff, 2=reboot, 3=halt.
    const char *what = mode == 2 ? "reiniciando" : (mode == 3 ? "parando" : "desligando");
    putstr("INIT: ");
    putstr(what);
    putstr("...\n");
    // SIGTERM em todos os processos menos o init (o kill(-1) do
    // kernel ja exclui o chamador e o PID 1).
    sys2(SYS_KILL, -1, SIGTERM);
    // Espera ate 5 s os filhos sairem (WNOHANG + nanosleep).
    long deadline = now_ms() + 5000;
    for (;;) {
        int status = 0;
        long r = sys4(SYS_WAIT4, -1, (long)&status, WNOHANG, 0);
        if (r == -10) break; // -ECHILD: sem filhos
        if (now_ms() >= deadline) break;
        if (r <= 0) sleep_ms(100);
    }
    // SIGKILL no que sobrou (nao cooperou com o SIGTERM).
    sys2(SYS_KILL, -1, SIGKILL);
    sleep_ms(200);
    // Reapa o que morreu no SIGKILL (best-effort, sem bloquear).
    for (;;) {
        int st = 0;
        long r = sys4(SYS_WAIT4, -1, (long)&st, WNOHANG, 0);
        if (r <= 0) break;
    }
    sys0(SYS_SYNC);
    putlog("sync OK, bye");
    unsigned cmd = mode == 2 ? RB_AUTOBOOT : (mode == 3 ? RB_HALT_SYSTEM : RB_POWER_OFF);
    sys4(SYS_REBOOT, LINUX_REBOOT_MAGIC1, LINUX_REBOOT_MAGIC2, (long)cmd, 0);
    // O reboot nao devia voltar; se voltar, para aqui.
    for (;;) sys_yield();
}

static void init_main(void) {
    long mypid = sys0(SYS_GETPID);
    putstr("INIT: pid ");
    putnum(mypid);
    putstr(" (init de verdade, Fase 6 item 28)\n");
    if (mypid != 1) {
        putlog("AVISO: nao sou o PID 1, servicos nao vao subir direito");
    }
    // Subreaper: os orfaos (X/fvwm/st, filhos do xstart) sao
    // re-parentados p/ ca e o waitpid abaixo os reapa — fecha o
    // debito dos "zumbis orfaos nao reapados" do xstart do shell.
    long r = sys2(SYS_PRCTL, PR_SET_CHILD_SUBREAPER, 1);
    if (r == 0) putlog("subreaper OK");
    else {
        putstr("INIT: prctl SUBREAPER falhou got=");
        putnum(r);
        putstr("\n");
    }
    install_handlers();
    // /var no tmpfs (Fase 8 item 23): o /var vive no tmpfs como
    // "var/..." — criar os diretorios ANTES do syslogd (que abre
    // /var/log/messages) e do login/greeter (que escrevem o utmp
    // em /var/run). Best-effort (EEXIST no segundo boot do mesmo
    // tmpfs nao existe — o tmpfs some no reboot — mas o mkdir
    // repetido e inofensivo).
    sys3(SYS_MKDIR, (long)"/tmp/var", 0755, 0);
    sys3(SYS_MKDIR, (long)"/tmp/var/run", 0755, 0);
    sys3(SYS_MKDIR, (long)"/tmp/var/log", 0755, 0);
    // Diretorios do XDM/X (ninguem criava: authDir dependia do
    // xdm criar no tmpfs; se falhasse, greeter sem cookie).
    sys3(SYS_MKDIR, (long)"/tmp/xdm-auth", 0700, 0);
    sys3(SYS_MKDIR, (long)"/tmp/xdm-auth/authfiles", 0700, 0);
    sys3(SYS_MKDIR, (long)"/tmp/.X11-unix", 01777, 0);
    putlog("/var no ar (/tmp/var)");
    // Tela de boot (Fase 9 item 37): sobe o splash ANTES do mount
    // do /home (que pode retentar por 2 s) p/ cobrir o padrao da
    // Fase 4 o quanto antes. O splash e one-shot (nao e servico).
    spawn_splash();
    // /home no boot (Fase 8 item 23; Fase 11: pendrive via /dev/usbblk):
    // o disco ext2 e montado aqui, ANTES dos servicos — o greeter/getty
    // precisam do overlay /home/etc/shadow p/ verificar a senha (sem o
    // mount, so vale a senha padrao do initramfs) e o wtmp
    // (/home/var/log/wtmp) so existe se o /home ja estiver montado no
    // login. Best-effort (sem disco o mount falha e o sistema segue — o
    // mount manual no st continua funcionando). Ordem: /dev/vda primeiro
    // (QEMU, compat) e depois /dev/usbblk (pendrive, Fase 11 — o kernel
    // faz o parse do MBR e acha a particao OVSB-DATA por dentro do
    // mount; ver docs/pendrive-boot-plano.md §5.3). Retenta: o virtio-blk
    // pode nao estar pronto no primeiro instante, e o pendrive USB 2.0
    // enumera devagar (risco P4) — por isso o probe do usbblk espera o
    // dispositivo aparecer (open) antes de tentar o mount.
    splash_write("home loading\n", 0);
    {
        long mr = -1;
        const char *mounted_from = 0;
        for (int i = 0; i < 10 && mr != 0; i++) {
            mr = sys5(SYS_MOUNT, (long)"/dev/vda", (long)"/home", (long)"ext2", 0, 0);
            if (mr != 0) sleep_ms(200);
        }
        if (mr == 0) mounted_from = "/dev/vda";
        if (mr != 0) {
            long ufd = -1;
            for (int i = 0; i < 10 && ufd < 0; i++) {
                ufd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/dev/usbblk", 0, 0);
                if (ufd < 0) sleep_ms(400);
            }
            if (ufd >= 0) {
                sys1(SYS_CLOSE, ufd);
                for (int i = 0; i < 10 && mr != 0; i++) {
                    mr = sys5(SYS_MOUNT, (long)"/dev/usbblk", (long)"/home", (long)"ext2", 0, 0);
                    if (mr != 0) sleep_ms(400);
                }
                if (mr == 0) mounted_from = "/dev/usbblk";
            }
        }
        if (mr == 0) {
            splash_write("home ok\n", 0);
            line_reset();
            line_str("INIT: /home montado (ext2) de ");
            line_str(mounted_from);
            line_write();
        } else {
            // Falha VISIVEL (Fase 11, risco P3): sem /home o sistema
            // segue live e nada do que for salvo sobrevive ao reboot
            // — o usuario precisa saber, na tela (passo "home" do
            // splash, que mostra [!!]) e no log, nao so na serial.
            splash_write("home fail\n", 0);
            line_reset();
            line_str("INIT: /home NAO montado (sem disco persistente; sistema live, nada sera salvo) got=");
            line_num(mr);
            line_write();
        }
        // Homes dos usuarios (Fase 8 item 23): o disco nasce vazio
        // — sem isso o chdir da sessao XDM caia em "/" ("cannot
        // chdir to home /home/mateus (err 2)"), o settingsd nao
        // persistia em $HOME/.orra-settings (caia no fallback
        // /home/etc/orra-settings), o `touch ~/ok` falhava e o
        // multitest nao tinha onde escrever /home/mateus/probe.txt.
        // O login.c do console ja fazia isso p/ o usuario logado;
        // aqui o init garante a estrutura p/ todos os usuarios do
        // passwd no boot (mesmo padrao do login.c: mkdir EEXIST e
        // inofensivo, o chown fixa o dono mesmo se o diretorio ja
        // existia com dono errado). /home/etc e /home/var/log sao
        // os overlays do sistema (shadow, settings legado, wtmp).
        if (mr == 0) {
            sys3(SYS_MKDIR, (long)"/home/mateus", 0755, 0);
            sys3(SYS_CHOWN, (long)"/home/mateus", 1000, 1000);
            sys3(SYS_MKDIR, (long)"/home/convidado", 0755, 0);
            sys3(SYS_CHOWN, (long)"/home/convidado", 1001, 1001);
            sys3(SYS_MKDIR, (long)"/home/etc", 0755, 0);
            sys3(SYS_MKDIR, (long)"/home/var", 0755, 0);
            sys3(SYS_MKDIR, (long)"/home/var/log", 0755, 0);
            putlog("/home: homes criadas (mateus, convidado)");
        }
    }
    // Sobe os servicos: o log primeiro (syslogd/klogd, p/ o resto
    // ja poder logar), o console depois, o desktop por ultimo. Cada
    // spawn alimenta o progresso da tela de boot (item 37).
    spawn_service(&g_services[0]);
    splash_write("syslogd ok\n", 0);
    spawn_service(&g_services[1]);
    splash_write("klogd ok\n", 0);
    spawn_service(&g_services[2]);
    splash_write("getty ok\n", 0);
    spawn_service(&g_services[3]);
    splash_write("desktop loading\n", 0);
    for (;;) {
        if (g_shutdown) do_shutdown(g_shutdown);
        int status = 0;
        long pid = sys4(SYS_WAIT4, -1, (long)&status, 0, 0);
        if (pid > 0) {
            struct service *svc = find_service(pid);
            if (svc) {
                // Morte de servico: formato "(pid N)" p/ nao casar
                // com o padrao de nascimento "servico <nome> pid=N"
                // que o harness usa p/ contar respawns.
                line_reset();
                line_str("INIT: servico ");
                line_str(svc->name);
                line_str(" (pid ");
                line_num(pid);
                line_str(") saiu status=");
                line_num(status);
                line_write();
                svc->pid = 0;
                if (svc->enabled) {
                    // Trava de loop de crash: 5 mortes com menos de
                    // 2 s de vida seguidas -> para de reiniciar.
                    long now = now_ms();
                    if (now - svc->start_ms < 2000) svc->fast_deaths++;
                    else svc->fast_deaths = 0;
                    if (svc->fast_deaths >= 5) {
                        svc->enabled = 0;
                        putstr("INIT: servico ");
                        putstr(svc->name);
                        putstr(" morrendo rapido demais, parado\n");
                    } else {
                        svc->restarts++;
                        line_reset();
                        line_str("INIT: servico ");
                        line_str(svc->name);
                        line_str(" reiniciando (tentativa ");
                        line_num(svc->restarts);
                        line_str(")");
                        line_write();
                        spawn_service(svc);
                    }
                }
            } else {
                // Orfao re-parentado (ex.: xwallpaper/xfocus, que
                // saem sozinhos logo depois de rodar): so reapa e
                // registra — era o debito do xstart do shell.
                line_reset();
                line_str("INIT: reaped orfao pid=");
                line_num(pid);
                line_str(" status=");
                line_num(status);
                line_write();
            }
        } else if (pid == -10) { // -ECHILD: sem filhos (todos parados?)
            sleep_ms(100);
        } else if (pid == -4) { // -EINTR: sinal — o loop checa g_shutdown
            continue;
        } else {
            sleep_ms(100);
        }
    }
}

__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    init_main();
    // Nunca devia chegar aqui; se chegar, sai.
    sys1(SYS_EXIT_GROUP, 1);
    for (;;) {}
}

// Entry point (_start): padrao do ext2test.c — o link.ld espera
// `_start`; o _start naked le o RSP de entrada sem prologo.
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
