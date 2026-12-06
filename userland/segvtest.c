// segvtest.c — testa a entrega de SIGSEGV (Fase 1 item 2 do roadmap).
// ELF estatico, -nostdlib, syscalls Linux cruas (como stattest.c — o
// Makefile do userland usa o gcc do host, sem libc).
//
// Fluxo: instala um handler p/ SIGSEGV (rt_sigaction, com SA_SIGINFO
// e restorer __restore_rt) e da NULL-deref. O kernel entrega o sinal:
// o handler recebe (sig, siginfo, ucontext), desvia o RIP salvo no
// ucontext p/ `recovered` e retorna — o restorer chama rt_sigreturn e
// a execucao continua em recovered(), que imprime e sai com 43. Se o
// handler for chamado 2x (o rt_sigreturn nao desviou o RIP), sai 44.
// Sem handler instalado, o processo morre com 139 (ver addrtest).
//
// Layout do ucontext (x86-64, asm-generic/ucontext.h + sigcontext.h):
//   uc_flags(8) uc_link(8) stack_t(24) sigcontext(256) sigmask(8)...
//   sigcontext: gregset[23] = r8 r9 r10 r11 r12 r13 r14 r15 rdi rsi
//   rbp rbx rdx rax rcx rsp rip eflags cs/gs/fs/ss err trapno
//   oldmask cr2 — REG_RIP = 16. fpstate/reserved vem depois (o kernel
//   escreve o ucontext completo de 848 bytes; o teste so usa gregs).

static long sys3(long num, long a1, long a2, long a3)
{
    long r;
    __asm__ volatile("syscall"
                     : "=a"(r)
                     : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                     : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6)
{
    long r;
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    __asm__ volatile("syscall"
                     : "=a"(r)
                     : "a"(num), "D"(a1), "S"(a2), "d"(a3),
                       "r"(r10), "r"(r8), "r"(r9)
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

// Restorer do rt_sigaction: o handler retorna p/ ca e o kernel
// restaura o contexto salvo no ucontext (rt_sigreturn = 15).
__asm__(".text\n"
        ".globl __restore_rt\n"
        "__restore_rt:\n"
        "  mov $15, %rax\n"
        "  syscall\n");

extern void __restore_rt(void);

// struct sigaction do kernel (rt_sigaction, 32 bytes — uapi
// asm/signal.h, x86_64): handler, sa_flags, sa_restorer, sa_mask
// (sigset_t do kernel, 8 bytes). A versao anterior usava a ordem
// handler/mask/flags/restorer (que e a do struct do userland, nao a
// do kernel) e so funcionava porque o kernel lia na mesma ordem
// errada; com o kernel corrigido (item 9), o segvtest usa o layout
// certo (o musl traduz p/ ele antes da syscall).
struct ksigaction {
    void *handler;
    unsigned long flags;
    void *restorer;
    unsigned long mask;
};

// ucontext minimo p/ o teste: ate o gregset (o kernel escreve o
// ucontext completo; o handler so toca gregs[REG_RIP=16]).
struct uctx {
    unsigned long uc_flags;
    void *uc_link;
    unsigned long ss_sp, ss_flags, ss_size;
    unsigned long gregs[23];
};

static int entered = 0;

static void recovered(void)
{
    putstr("SEGV-RECOVERED\n");
    sys3(60, 43, 0, 0); // exit_group(43)
    for (;;)
        ;
}

static void h(int sig, void *info, void *uc)
{
    (void)info;
    entered++;
    putstr("SEGV-HANDLER sig=");
    putnum(sig);
    putstr(" n=");
    putnum(entered);
    putstr("\n");
    if (entered >= 2) {
        // O rt_sigreturn nao desviou o RIP: o segfault se repetiu.
        putstr("SEGV-LOOP (rt_sigreturn nao desviou o RIP)\n");
        sys3(60, 44, 0, 0);
        for (;;)
            ;
    }
    // Desvia o RIP salvo no ucontext p/ recovered() e retorna: o
    // restorer chama rt_sigreturn e a execucao continua la.
    struct uctx *u = (struct uctx *)uc;
    u->gregs[16] = (unsigned long)recovered; // REG_RIP
}

int main(void)
{
    struct ksigaction sa;
    sa.handler = (void *)h;
    sa.mask = 0;
    // SA_SIGINFO (0x4) + SA_RESTORER (0x04000000).
    sa.flags = 0x04000004UL;
    sa.restorer = (void *)__restore_rt;
    long r = sys6(13, 11, (long)&sa, 0, 8, 0, 0); // rt_sigaction(11)
    if (r != 0) {
        putstr("segvtest: rt_sigaction falhou ret=");
        putnum(r);
        putstr("\n");
        return 1;
    }
    putstr("segvtest: handler instalado, dando NULL-deref...\n");
    volatile int *p = (volatile int *)0;
    *p = 1; // <- segfault: o kernel entrega SIGSEGV ao handler
    putstr("segvtest: voltou do segfault (ERRO: nao devia)\n");
    return 0;
}

// Entry point (_start): o link.ld do userland espera `_start`.
// Sem libc, chama main e sai com o retorno.
__attribute__((used)) void _start(void)
{
    int r = main();
    sys3(60, r, 0, 0);
    for (;;)
        ;
}
