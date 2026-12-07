// /bin/inittest — teste do init (Fase 6 item 28).
//
// Exercita de dentro do sistema o que o init promete:
//   1) o PID 1 existe (kill(1, 0) == 0);
//   2) orfao re-parentado: o filho forka um neto e sai; o neto dorme
//      1 s e sai com 42. O neto e orfao do init (subreaper) — o init
//      tem que reapa-lo e registrar "INIT: reaped orfao pid=N" no
//      serial. O harness confere essa linha (o inittest so imprime
//      o pid do neto p/ o harness casar).
//
// Saida: "INITTEST PASS" (exit 0) ou "INITTEST FAIL <passo>" (exit 1).
// ELF estatico, -nostdlib, syscalls Linux via `syscall` (padrao do
// usbtest.c).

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

#define SYS_WRITE 1
#define SYS_NANOSLEEP 35
#define SYS_FORK 57
#define SYS_EXIT 60
#define SYS_WAIT4 61
#define SYS_KILL 62
#define SYS_EXIT_GROUP 231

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

static void fail(const char *step, long got) {
    putstr("INITTEST FAIL ");
    putstr(step);
    putstr(" got=");
    putnum(got);
    putstr("\n");
    sys1(SYS_EXIT_GROUP, 1);
    for (;;) {}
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

static long inittest_main(void) {
    // 1) O PID 1 existe (kill(1, 0) so testa a existencia).
    long r = sys2(SYS_KILL, 1, 0);
    if (r != 0) fail("pid1", r);
    putstr("INITTEST: pid 1 existe\n");
    // 2) Reap basico: filho sai na hora, o pai reapa.
    long kid = sys0(SYS_FORK);
    if (kid < 0) fail("fork", kid);
    if (kid == 0) sys1(SYS_EXIT, 7);
    int status = 0;
    long w = sys4(SYS_WAIT4, kid, (long)&status, 0, 0);
    if (w != kid) fail("waitpid", w);
    if (status != (7 << 8)) fail("status", status);
    putstr("INITTEST: waitpid basico OK\n");
    // 3) Orfao: o filho forka o neto e sai; o neto dorme 1 s e sai
    //    com 42. O neto fica orfao do init — o init tem que reapa-lo
    //    (o harness confere "INIT: reaped orfao pid=N" no serial).
    long pid = sys0(SYS_FORK);
    if (pid < 0) fail("fork2", pid);
    if (pid == 0) {
        long g = sys0(SYS_FORK);
        if (g == 0) {
            sleep_s(1);
            sys1(SYS_EXIT, 42);
        }
        // O filho imprime o pid do neto antes de sair (o neto ja
        // existe; o pai le o pid do serial do filho... na verdade
        // o neto e irmao do filho? Nao: o neto e filho do filho.
        // O filho escreve o pid do neto no serial e sai.
        putstr("INITTEST: orfao pid=");
        putnum(g);
        putstr("\n");
        sys1(SYS_EXIT, 0);
    }
    // O pai espera o filho (que ja saiu) e da tempo do neto sair e
    // do init reapa-lo (o init reapa no proximo ciclo do waitpid).
    w = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
    if (w != pid) fail("waitpid2", w);
    sleep_s(3);
    putstr("INITTEST PASS\n");
    return 0;
}

__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    long rc = inittest_main();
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
