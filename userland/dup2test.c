// /bin/dup2test — valida o dup2 (Fase 1 do roadmap, item 6).
// A premissa do item 6 estava desatualizada (os fds 0-2 JA sao FD_STD
// desde 2026-12-04), entao o dup2(1,9) provavelmente ja funcionava;
// o bug real era outro: o fd_dup2 nao fechava o alvo quando newfd <= 2
// (vazamento de refcount p/ socket/pty nesse caminho — corrigido no
// item 4, junto com o reaper). Este teste cobre os dois casos:
//   dup2(1,9) + write(9)           -> "DUP2-9-OK" (fd alto)
//   dup2(1,2) + write(2)           -> "DUP2-2-OK" (alvo <= 2)
//   dup2(1,0) + write(0)           -> "DUP2-0-OK" (alvo <= 2, stdin)
//   dup2(99,9)                     -> deve falhar (EBADF)
// No fim: "DUP2TEST-DONE" (exit 0) ou "DUP2TEST-FAIL ..." (exit 1).
// ELF estatico, -nostdlib, syscalls Linux (write=1, dup2=33,
// exit_group=231).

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

static void fail(const char *msg, long v) {
    putstr("DUP2TEST-FAIL ");
    putstr(msg);
    putstr(" r=");
    // putnum inline (sem libc)
    char buf[24];
    int i = 0;
    long x = v;
    if (x < 0) { putstr("-"); x = -x; }
    if (x == 0) { putstr("0"); }
    else {
        char tmp[24];
        int t = 0;
        while (x > 0) { tmp[t++] = '0' + (x % 10); x /= 10; }
        while (t > 0) buf[i++] = tmp[--t];
        buf[i] = 0;
        putstr(buf);
    }
    putstr("\n");
    sys3(231, 1, 0, 0);
    __builtin_unreachable();
}

__attribute__((used)) void _start(void) {
    long r;
    // dup2(1,9): fd alto.
    r = sys3(33, 1, 9, 0);
    if (r != 9) fail("dup2(1,9)", r);
    if (sys3(1, 9, (long)"DUP2-9-OK\n", 10) != 10) fail("write(9)", -1);
    // dup2(1,2): alvo <= 2 (stderr).
    r = sys3(33, 1, 2, 0);
    if (r != 2) fail("dup2(1,2)", r);
    if (sys3(1, 2, (long)"DUP2-2-OK\n", 10) != 10) fail("write(2)", -1);
    // dup2(1,0): alvo <= 2 (stdin vira stdout).
    r = sys3(33, 1, 0, 0);
    if (r != 0) fail("dup2(1,0)", r);
    if (sys3(1, 0, (long)"DUP2-0-OK\n", 10) != 10) fail("write(0)", -1);
    // dup2 de fd invalido: deve falhar (EBADF, -9).
    r = sys3(33, 99, 9, 0);
    if (r >= 0) fail("dup2(99,9) devia falhar", r);
    putstr("DUP2TEST-DONE\n");
    sys3(231, 0, 0, 0);
    __builtin_unreachable();
}
