// /bin/exectest — diagnostico do execve do egl-test (Fase 1 do roadmap).
// O ash diz "egl-test: not found" sem chamar o execve (59) nem o
// execveat (322). Este teste isola: execve direto de /bin/egl-test
// e imprime o errno se falhar. ELF estatico, -nostdlib, syscalls
// Linux (write=1, fork=57, execve=59, wait4=61, exit_group=231).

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
    putstr("exectest: fork...\n");
    long pid = sys3(57, 0, 0, 0); // fork
    if (pid < 0) {
        putstr("exectest: fork falhou err=");
        putnum(pid);
        putstr("\n");
        sys3(231, 1, 0, 0);
    }
    if (pid == 0) {
        // Filho: execve /bin/egl-test (sem args, env minimo).
        static char *argv[] = { "egl-test", 0 };
        static char *envp[] = { "PATH=/bin:/usr/bin", 0 };
        long r = sys3(59, (long)"/bin/egl-test", (long)argv, (long)envp);
        // Se chegou aqui, o execve falhou.
        putstr("exectest: filho: execve /bin/egl-test falhou err=");
        putnum(r);
        putstr("\n");
        sys3(231, 127, 0, 0);
    }
    // Pai: espera o filho.
    long status = 0;
    long w = sys6(61, pid, (long)&status, 0, 0, 0, 0); // wait4
    putstr("exectest: wait4=");
    putnum(w);
    putstr(" status=");
    putnum(status);
    putstr(" exitcode=");
    putnum((status >> 8) & 0xff);
    putstr("\n");
    sys3(231, 0, 0, 0);
    __builtin_unreachable();
}
