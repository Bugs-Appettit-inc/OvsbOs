// hog.c — CPU hog p/ validar o escalonador preemptivo (Fase 1 item 3
// do roadmap). ELF estatico, -nostdlib, syscalls Linux cruas (como
// segvtest.c — o Makefile do userland usa o gcc do host, sem libc).
//
// Uso: hog [sys]
//   sem arg: loop apertado em Ring 3, ZERO syscalls depois do start
//     (so o write() de cada linha "HOG <n>"). E o caso que o
//     escalonador cooperativo NAO consegue preemptar: sem preempcao
//     por timer, este processo monopoliza a CPU e o desktop congela
//     (o X, o fvwm e o st nunca rodam; o mouse nao move e a digitacao
//     nao chega).
//   "sys": loop de getpid() (testa o reescalonamento no retorno da
//     syscall — o tick_hook na entrada da proxima syscall).
//
// Imprime "HOG-START pid=<pid> modo=<modo>" e depois "HOG <n>" a
// cada 2^28 iteracoes (modo puro) / 2^22 (modo sys), p/ provar que
// continua recebendo CPU. O intervalo e longo de proposito: cada
// print e um write() no pty (que cede a CPU cooperativamente), entao
// prints frequentes mascarariam a falta de preempcao — com 2^28
// iteracoes entre prints, o hog passa segundos em loop puro, e so a
// preempcao por timer mantem o desktop responsivo nesse meio-tempo.
//
// Roda para sempre; o teste mata o QEMU (ou `kill` no ash).

static long sys1(long num, long a1)
{
    long r;
    __asm__ volatile("syscall"
                     : "=a"(r)
                     : "a"(num), "D"(a1)
                     : "rcx", "r11", "memory");
    return r;
}

static long sys3(long num, long a1, long a2, long a3)
{
    long r;
    __asm__ volatile("syscall"
                     : "=a"(r)
                     : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                     : "rcx", "r11", "memory");
    return r;
}

static void putstr(const char *s)
{
    unsigned long n = 0;
    while (s[n])
        n++;
    sys3(1, 1, (long)s, (long)n);
}

static void putnum(long v)
{
    char buf[24];
    int i = 0;
    if (v == 0) {
        putstr("0");
        return;
    }
    if (v < 0) {
        putstr("-");
        v = -v;
    }
    char tmp[24];
    int t = 0;
    while (v > 0) {
        tmp[t++] = '0' + (v % 10);
        v /= 10;
    }
    while (t > 0)
        buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

static int streq(const char *a, const char *b)
{
    while (*a && *a == *b) {
        a++;
        b++;
    }
    return *a == *b;
}

int main(int argc, char **argv)
{
    int sysmode = (argc > 1 && streq(argv[1], "sys"));
    long pid = sys1(39, 0); // getpid
    putstr("HOG-START pid=");
    putnum(pid);
    putstr(" modo=");
    putstr(sysmode ? "sys\n" : "puro\n");
    volatile unsigned long i = 0;
    unsigned long n = 0;
    // Intervalo entre prints: 2^28 (puro) / 2^22 (sys). Sob TCG, o
    // loop puro gira a dezenas de milhoes de iteracoes/s — cada print
    // sai a cada poucos segundos; no modo sys cada iteracao e uma
    // syscall (bem mais lenta), por isso o intervalo menor.
    const unsigned long mask = sysmode ? 0x3FFFFFUL : 0xFFFFFFFUL;
    for (;;) {
        if (sysmode)
            sys1(39, 0); // getpid
        i++;
        if ((i & mask) == 0) {
            n++;
            putstr("HOG ");
            putnum((long)n);
            putstr("\n");
        }
    }
    return 0; // nunca chega
}

// Entry point (_start): o link.ld do userland espera `_start`.
// Sem libc, chama main e sai com o retorno.
// _start naked (padrao do printargv.c): o _start em C emitia prologo
// antes de ler o RSP e argc/argv vinham errados. O RSP de entrada vem
// em rdi.
__attribute__((used)) static void run(unsigned long rsp)
{
    // argc/argv: o carregador ELF empilha argc/argv/auxv no topo da
    // stack (ver elf.rs) — o _start dos testes -nostdlib os le de la.
    unsigned long *sp = (unsigned long *)rsp;
    int argc = (int)sp[0];
    char **argv = (char **)(sp + 1);
    int r = main(argc, argv);
    sys3(60, r, 0, 0);
    for (;;)
        ;
}

__attribute__((naked, used)) void _start(void)
{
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
