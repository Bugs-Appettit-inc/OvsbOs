// /bin/killtest — diagnostico da entrega de sinal ao PID 1 (item 28).
//
// Chama kill(1, SIGTERM) direto (syscall Linux 62) e imprime o
// retorno no serial. Se retornar 0, o sinal foi enfileirado no PID 1
// (o init deve logar "INIT: reiniciando" e reiniciar). Se retornar
// erro, o kill falhou. Se retornar 0 mas nada acontecer, o sinal foi
// enfileirado mas nao entregue (pending_action/is_user/waitpid).
//
// Uso (no st): killtest
// ELF estatico, -nostdlib, syscalls Linux via `syscall`.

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

static long sys1(long num, long a1) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1)
                      : "rcx", "r11", "memory");
    return r;
}

#define SYS_WRITE 1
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

__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    putstr("KILLTEST: kill(1, 15)...\n");
    long r = sys2(SYS_KILL, 1, 15);
    putstr("KILLTEST: kill retornou ");
    putnum(r);
    putstr("\n");
    sys1(SYS_EXIT_GROUP, 0);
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
