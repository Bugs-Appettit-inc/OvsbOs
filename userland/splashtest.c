// /bin/splashtest — teste da tela de boot (Fase 9 item 37).
//
// Roda DEPOIS do boot, com o desktop no ar (o harness digita no
// st apos o login): confere o que o /bin/splash deixou para tras —
// nao desenha nada (o fb ja e do X; mapear o fb0 aqui daria EBUSY).
//   1) /bin/splash existe;
//   2) /tmp/splash.progress tem os 6 passos (kernel, home, syslogd,
//      klogd, getty, desktop) com o ultimo estado "ok";
//   3) /tmp/splash.done existe com "ok" (o splash saiu limpo quando
//      o X subiu — nao por timeout);
//   4) /tmp/xserver.pid existe (o X subiu — o handoff que o splash
//      espera; o /tmp/.desktop-up depende do greeter (item 23) e so
//      vai p/ o resultado como informacao, nao como check).
//
// O teste espera o /tmp/splash.done aparecer (ate 180 s) antes de
// conferir: o harness roda o splashtest pelo console logo no boot,
// antes do X subir, e o teste so pode julgar o estado final depois
// que o splash sai.
//
// Saida: "SPLASHTEST: PASS n/4" (exit 0) ou "SPLASHTEST: FAIL ..."
// (exit 1), no serial e em /home/splashtest-result.txt (o harness le
// o arquivo no host via debugfs — a saida do st nao vai p/ o serial).
//
// ELF estatico, -nostdlib, syscalls Linux via `syscall` (padrao do
// usbtest.c / init.c).

static long sys1(long num, long a1) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1)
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

#define SYS_READ 0
#define SYS_WRITE 1
#define SYS_CLOSE 3
#define SYS_NANOSLEEP 35
#define SYS_SYNC 162
#define SYS_EXIT_GROUP 231
#define SYS_OPENAT 257

#define AT_FDCWD (-100)
#define O_RDONLY 0
#define O_WRONLY 01
#define O_CREAT 0100
#define O_TRUNC 01000

static void putstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(SYS_WRITE, 1, (long)s, (long)n);
}

__attribute__((unused)) static void putnum(long v) {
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

static long sys2(long num, long a1, long a2) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2)
                      : "rcx", "r11", "memory");
    return r;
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

static long file_exists(const char *path) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)path, O_RDONLY, 0);
    if (fd < 0) return 0;
    sys1(SYS_CLOSE, fd);
    return 1;
}

static long file_read(const char *path, char *buf, long max) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)path, O_RDONLY, 0);
    if (fd < 0) return -1;
    long n = sys3(SYS_READ, fd, (long)buf, max);
    sys1(SYS_CLOSE, fd);
    return n;
}

static const char *g_names[6] = {
    "kernel", "home", "syslogd", "klogd", "getty", "desktop"
};

// Ultimo estado de cada passo no /tmp/splash.progress:
// 0 = ausente, 1 = ok, 2 = outro estado (loading/lixo).
static int progress_states(char *buf, long n) {
    int st[6];
    for (int i = 0; i < 6; i++) st[i] = 0;
    long i = 0;
    while (i < n) {
        long ls = i;
        while (i < n && buf[i] != '\n') i++;
        long le = i;
        if (i < n) i++;
        long sp = ls;
        while (sp < le && buf[sp] != ' ') sp++;
        if (sp >= le) continue;
        for (int k = 0; k < 6; k++) {
            int j = 0;
            while (j < sp - ls && g_names[k][j]
                   && g_names[k][j] == buf[ls + j]) j++;
            if (j == sp - ls && g_names[k][j] == 0) {
                long ss = sp + 1;
                if (le - ss >= 2 && buf[ss] == 'o' && buf[ss + 1] == 'k')
                    st[k] = 1;
                else
                    st[k] = 2;
            }
        }
    }
    int ok = 0;
    for (int k = 0; k < 6; k++) if (st[k] == 1) ok++;
    return ok;
}

static int g_pass = 0, g_total = 0;
static char g_result[512];
static int g_result_len = 0;

static void emit(const char *s) {
    putstr(s);
    int i = 0;
    while (s[i] && g_result_len < 500) g_result[g_result_len++] = s[i++];
}

static void emit_num(long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { emit("0"); return; }
    if (v < 0) { emit("-"); v = -v; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    emit(buf);
}

static void check(int ok, const char *label) {
    g_total++;
    if (ok) g_pass++;
    emit(ok ? "SPLASHTEST: ok " : "SPLASHTEST: FAIL ");
    emit(label);
    emit("\n");
}

static void test_main(void) {
    g_result_len = 0;
    // Espera o splash terminar (o harness roda o teste pelo console
    // antes do X subir): ate 180 s pelo /tmp/splash.done. Sem ele,
    // os checks abaixo julgariam um estado intermediario.
    for (int i = 0; i < 360 && !file_exists("/tmp/splash.done"); i++)
        sleep_ms(500);
    // 1) o binario do splash existe no initramfs.
    check(file_exists("/bin/splash"), "splash existe\n");
    // 2) o progresso do boot: os 6 passos terminaram ok.
    char buf[1024];
    long n = file_read("/tmp/splash.progress", buf, sizeof(buf) - 1);
    int steps_ok = 0;
    if (n > 0) {
        buf[n] = 0;
        steps_ok = progress_states(buf, n);
    }
    check(n > 0 && steps_ok == 6, "progresso 6/6 ok\n");
    if (n > 0 && steps_ok != 6) {
        emit("SPLASHTEST: detalhe passos ok=");
        emit_num(steps_ok);
        emit("/6\n");
    }
    // 3) o splash saiu limpo (ok, nao timeout).
    char done[32];
    long dn = file_read("/tmp/splash.done", done, sizeof(done) - 1);
    check(dn > 0 && done[0] == 'o' && done[1] == 'k',
          "splash.done ok\n");
    // 4) o X subiu (handoff do splash). O /tmp/.desktop-up depende
    // do greeter (item 23) e vai so como informacao no resultado.
    check(file_exists("/tmp/xserver.pid"), "X no ar\n");
    emit("SPLASHTEST: info desktop-up=");
    emit(file_exists("/tmp/.desktop-up") ? "sim\n" : "nao\n");
    emit("SPLASHTEST: ");
    if (g_pass == g_total) emit("PASS ");
    else emit("FAIL ");
    emit_num(g_pass);
    emit("/");
    emit_num(g_total);
    emit("\n");
    g_result[g_result_len] = 0;
    // Resultado p/ o harness (debugfs no host): /home e o ext2.
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/home/splashtest-result.txt",
                   O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd >= 0) {
        sys3(SYS_WRITE, fd, (long)g_result, (long)g_result_len);
        sys1(SYS_CLOSE, fd);
        // sync p/ o arquivo chegar no disco ext2 antes do harness
        // ler no host via debugfs (o QMP quit nao desmonta limpo).
        sys1(SYS_SYNC, 0);
    }
    sys1(SYS_EXIT_GROUP, g_pass == g_total ? 0 : 1);
    for (;;) {}
}

__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    test_main();
    sys1(SYS_EXIT_GROUP, 1);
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
