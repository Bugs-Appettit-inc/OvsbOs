// /bin/forktest — diagnostico do fork+execve (Fase 1 do roadmap).
// O Xfbdev usa popen() p/ rodar o xkbcomp: fork + execve(/bin/sh).
// O filho do popen sai 127 (execve do sh falhou). Este teste isola:
//   fork -> filho execve /bin/sh -c "echo FORKTEST-CHILD; exit 42"
//   pai wait4 -> imprime o codigo de saida do filho.
// ELF estatico, -nostdlib, syscalls Linux (write=1, fork=57,
// execve=59, wait4=61, exit_group=231).

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    long r;
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3),
                        "r"(r10), "r"(r8), "r"(r9)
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

__attribute__((used)) void _start(void) {
    putstr("forktest: fork...\n");
    long pid = sys3(57, 0, 0, 0); // fork
    if (pid < 0) {
        putstr("forktest: fork falhou err=");
        putnum(pid);
        putstr("\n");
        sys3(231, 1, 0, 0);
    }
    if (pid == 0) {
        // Filho: execve /bin/sh -c "echo FORKTEST-CHILD; exit 42".
        static char *argv[] = { "sh", "-c", "echo FORKTEST-CHILD; exit 42", 0 };
        static char *envp[] = { "PATH=/bin:/usr/bin", 0 };
        long r = sys3(59, (long)"/bin/sh", (long)argv, (long)envp);
        // Se chegou aqui, o execve falhou.
        putstr("forktest: filho: execve falhou err=");
        putnum(r);
        putstr("\n");
        sys3(231, 127, 0, 0);
    }
    // Pai: espera o filho.
    long status = 0;
    long w = sys6(61, pid, (long)&status, 0, 0, 0, 0); // wait4
    putstr("forktest: wait4=");
    putnum(w);
    putstr(" status=");
    putnum(status);
    putstr(" exitcode=");
    putnum((status >> 8) & 0xff);
    putstr("\n");
    if (((status >> 8) & 0xff) == 42)
        putstr("forktest: PASS (filho rodou sh e saiu 42)\n");
    else
        putstr("forktest: FAIL (filho nao saiu 42)\n");
    sys3(231, 0, 0, 0);
    __builtin_unreachable();
}
