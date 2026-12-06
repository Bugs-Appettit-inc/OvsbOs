// /bin/stattest — diagnostico do "not found" do ash (Fase 1 do roadmap).
// O ash diz "egl-test: not found" sem chamar o execve (59) nem o
// execveat (322). Este teste isola as syscalls que o ash usa na busca
// por PATH (stat/newfstatat/access/faccessat/openat/getdents64) e
// imprime o retorno de cada uma, com controles (/bin/sh e /bin/st,
// que funcionam). ELF estatico, -nostdlib, syscalls Linux.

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

static int streq(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static void test_one(const char *path) {
    static unsigned char st[144];
    static unsigned char dents[4096];
    putstr("stattest: ");
    putstr(path);
    putstr("\n");
    long r;
    r = sys3(4, (long)path, (long)st, 0); // stat
    putstr("  stat(4)=");
    putnum(r);
    putstr(" mode=");
    if (r == 0) {
        unsigned int mode = *(unsigned int *)(st + 24);
        putnum((long)mode);
    } else putstr("?");
    putstr("\n");
    r = sys6(262, -100, (long)path, (long)st, 0, 0, 0); // newfstatat
    putstr("  newfstatat(262)=");
    putnum(r);
    putstr(" mode=");
    if (r == 0) {
        unsigned int mode = *(unsigned int *)(st + 24);
        putnum((long)mode);
    } else putstr("?");
    putstr("\n");
    r = sys3(21, (long)path, 0, 0); // access F_OK
    putstr("  access(F_OK)=");
    putnum(r);
    putstr("\n");
    r = sys3(21, (long)path, 1, 0); // access X_OK
    putstr("  access(X_OK)=");
    putnum(r);
    putstr("\n");
    r = sys6(269, -100, (long)path, 1, 0, 0, 0); // faccessat X_OK
    putstr("  faccessat(X_OK)=");
    putnum(r);
    putstr("\n");
    r = sys6(257, -100, (long)path, 0, 0, 0, 0); // openat O_RDONLY
    putstr("  openat(O_RDONLY)=");
    putnum(r);
    putstr("\n");
    if (r >= 0) sys3(3, r, 0, 0); // close
    (void)dents;
}

static void test_dir(void) {
    static unsigned char dents[4096];
    long fd = sys6(257, -100, (long)"/bin", 0, 0, 0, 0); // openat
    putstr("stattest: getdents64 /bin: open=");
    putnum(fd);
    putstr("\n");
    if (fd < 0) return;
    long n = sys3(217, fd, (long)dents, 4096); // getdents64
    putstr("  getdents64=");
    putnum(n);
    putstr("\n");
    long off = 0;
    int count = 0;
    int found_egl = 0, found_drm = 0;
    while (off + 19 <= n) {
        unsigned short reclen = *(unsigned short *)(dents + off + 16);
        if (reclen < 19) break;
        const char *name = (const char *)(dents + off + 19);
        if (streq(name, "egl-test")) found_egl = 1;
        if (streq(name, "drm-test")) found_drm = 1;
        count++;
        off += reclen;
    }
    putstr("  entradas=");
    putnum(count);
    putstr(" egl-test=");
    putnum(found_egl);
    putstr(" drm-test=");
    putnum(found_drm);
    putstr("\n");
    sys3(3, fd, 0, 0);
}

__attribute__((used)) void _start(void) {
    putstr("stattest: inicio\n");
    test_one("/bin/sh");
    test_one("/bin/st");
    test_one("/bin/egl-test");
    test_one("/bin/drm-test");
    test_dir();
    putstr("stattest: fim\n");
    sys3(231, 0, 0, 0);
    __builtin_unreachable();
}
