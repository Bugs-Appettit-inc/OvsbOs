// /bin/printargv — imprime argc e cada argv[i] (diagnostico do execve).
// ELF estatico, -nostdlib, syscalls Linux via `syscall` (write=1,
// exit_group=231). Le argc/argv da stack montada pelo kernel
// (argc, argv[0..], NULL, envp, NULL, auxv).
//
// _start e naked: o compilador NAO pode emitir prologo (push/sub) antes
// de ler o RSP — o RSP de entrada e o da pilha montada pelo kernel.
// (Bug do diagnostico 2026-12-06: o _start em C fazia push %rbx +
// sub $0x30 antes do `mov %rsp`, entao lia [RSP-0x38] = 0 e reportava
// argc=0 mesmo com o kernel certo.)

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static void putstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(1, 1, (long)s, (long)n);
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

static void puthex(unsigned long p) {
    const char *dig = "0123456789abcdef";
    char hb[17];
    for (int k = 0; k < 16; k++)
        hb[k] = dig[(p >> (60 - 4 * k)) & 0xf];
    hb[16] = 0;
    putstr(hb);
}

// Recebe o RSP de entrada (pilha montada pelo kernel). `used`: so e
// chamado do asm do _start naked — sem isso o GCC o elimina.
__attribute__((used)) static void run(unsigned long rsp) {
    long argc = *(long *)rsp;
    char **argv = (char **)(rsp + 8);
    putstr("printargv: rsp=0x");
    puthex(rsp);
    putstr(" argc=");
    putnum(argc);
    putstr("\n");
    for (long i = 0; i < argc && i < 16; i++) {
        putstr("printargv: argv[");
        putnum(i);
        putstr("] ptr=0x");
        puthex((unsigned long)argv[i]);
        putstr(" len=");
        long len = 0;
        if (argv[i]) { while (argv[i][len]) len++; }
        putnum(len);
        putstr(" val=\"");
        if (argv[i]) putstr(argv[i]);
        putstr("\"\n");
    }
    putstr("printargv: fim\n");
    sys3(231, 0, 0, 0);
    __builtin_unreachable();
}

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
