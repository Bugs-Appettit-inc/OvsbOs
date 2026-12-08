// /bin/ext2test — teste do ext2 gravavel + mount (Fase 3 item 12).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, openat=257, close=3, stat=4, fstat=5, lseek=8,
//   pread64=17, pwrite64=18, mkdir=83, rmdir=84, unlink=87, link=86,
//   rename=82, truncate=76, fsync=74, sync=162, mount=165,
//   umount2=166, mkdirat=258, unlinkat=263, getdents64=217,
//   chdir=80, access=21, exit_group=231.
//
// Sem argumentos: teste completo — monta /home, cria/escreve/le
// arquivos e diretorios, rename/link/truncate, getdents, chdir e
// dirfd relativo, fsync/sync, desmonta, remonta e confere que tudo
// continua la (persistencia dentro do boot).
// Com argumento "verify": so monta e confere o que o teste completo
// deixou no disco (p/ provar persistencia ENTRE reboots: rode o
// teste completo num boot e o verify no boot seguinte, mesmo disco).
//
// Saida: stdout (no st, vai p/ a janela). Termina com
// "EXT2TEST PASS" (exit 0) ou "EXT2TEST FAIL <passo>" (exit 1).

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    long r;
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

static void fail(const char *step, long got) {
    putstr("EXT2TEST FAIL ");
    putstr(step);
    putstr(" got=");
    putnum(got);
    putstr("\n");
    sys3(231, 1, 0, 0);
    for (;;) {}
}

static void check(const char *step, long got, long want) {
    if (got != want) fail(step, got);
}

static int streq(const char *a, const char *b) {
    while (*a && *b) {
        if (*a != *b) return 0;
        a++; b++;
    }
    return *a == *b;
}

// struct stat (144 bytes, x86-64): st_mode@24, st_nlink@16,
// st_size@48, st_ino@8.
static unsigned char stbuf[144];
static long st_mode(void) {
    return *(unsigned int *)(stbuf + 24);
}
static long st_nlink(void) {
    return *(long *)(stbuf + 16);
}
static long st_size(void) {
    return *(long *)(stbuf + 48);
}

static long do_stat(const char *path) {
    return sys3(4, (long)path, (long)stbuf, 0);
}
static long do_fstat(long fd) {
    return sys3(5, fd, (long)stbuf, 0);
}
static long do_open(const char *path, long flags, long mode) {
    return sys6(257, -100, (long)path, flags, mode, 0, 0);
}
static long do_openat(long dirfd, const char *path, long flags, long mode) {
    return sys6(257, dirfd, (long)path, flags, mode, 0, 0);
}
static void do_close(long fd) {
    sys3(3, fd, 0, 0);
}

static unsigned char buf[4096];

// Padrao deterministico: byte na posicao absoluta p.
static unsigned char pat_byte(unsigned long p) {
    unsigned long x = p * 1103515245UL + 12345;
    return (unsigned char)((x >> 16) & 0xFF);
}

static void write_all(long fd, const unsigned char *b, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        long w = sys3(1, fd, (long)(b + done), (long)chunk);
        if (w <= 0) fail("write_all", w);
        done += (unsigned long)w;
    }
}

static void read_all(long fd, unsigned char *b, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        long r = sys3(0, fd, (long)(b + done), (long)chunk);
        if (r <= 0) fail("read_all", r);
        done += (unsigned long)r;
    }
}

static void write_pattern(long fd, unsigned long off, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        for (unsigned long i = 0; i < chunk; i++)
            buf[i] = pat_byte(off + done + i);
        write_all(fd, buf, chunk);
        done += chunk;
    }
}

static void read_check_pattern(long fd, unsigned long off, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        read_all(fd, buf, chunk);
        for (unsigned long i = 0; i < chunk; i++) {
            if (buf[i] != pat_byte(off + done + i))
                fail("pattern", (long)(off + done + i));
        }
        done += chunk;
    }
}

// getdents64: coleta os nomes do diretorio em `names` (ate 32).
static char dent_names[32][256];
static int dent_count;
static void do_getdents(long fd) {
    // Rewind: lseek(fd, 0, SEEK_SET).
    sys3(8, fd, 0, 0);
    dent_count = 0;
    unsigned long done = 0;
    for (;;) {
        long n = sys3(217, fd, (long)buf, 4096);
        if (n < 0) fail("getdents", n);
        if (n == 0) break;
        unsigned long off = 0;
        while (off + 19 <= (unsigned long)n) {
            unsigned short reclen = *(unsigned short *)(buf + off + 16);
            if (reclen == 0) break;
            if (dent_count < 32) {
                unsigned long nl = 0;
                while (off + 19 + nl < (unsigned long)n && buf[off + 19 + nl] != 0 && nl < 255) {
                    dent_names[dent_count][nl] = (char)buf[off + 19 + nl];
                    nl++;
                }
                dent_names[dent_count][nl] = 0;
                dent_count++;
            }
            off += reclen;
        }
        done += (unsigned long)n;
        if (done > 65536) break; // seguranca: nao gira para sempre
    }
}

static int dent_has(const char *name) {
    for (int i = 0; i < dent_count; i++) {
        if (streq(dent_names[i], name)) return 1;
    }
    return 0;
}

static void mount_home(void) {
    long r = sys6(165, (long)"/dev/vda", (long)"/home", (long)"ext2", 0, 0, 0);
    if (r != 0) fail("mount", r);
}

static int full_test(void) {
    long r, fd;

    // 0) O init monta o /home no boot (Fase 8 item 23): desmonta
    // primeiro p/ os checks de mount partirem do estado limpo
    // (best-effort — se nao estava montado, o umount falha e segue).
    (void)sys3(166, (long)"/home", 0, 0);

    // 1) mount: fstype errado -> ENODEV; certo -> 0; de novo -> EBUSY.
    r = sys6(165, (long)"/dev/vda", (long)"/home", (long)"ext4", 0, 0, 0);
    check("mount-fstype", r, -19);
    mount_home();
    r = sys6(165, (long)"/dev/vda", (long)"/home", (long)"ext2", 0, 0, 0);
    check("mount-again", r, -16);

    // 2) stat /home: diretorio 0755.
    r = do_stat("/home");
    check("stat-home", r, 0);
    if ((st_mode() & 0170000) != 0040000) fail("stat-home-dir", st_mode());
    if ((st_mode() & 0777) != 0755) fail("stat-home-mode", st_mode());

    // 3) mkdir + EEXIST.
    r = sys3(83, (long)"/home/testdir", 0755, 0);
    check("mkdir", r, 0);
    r = sys3(83, (long)"/home/testdir", 0755, 0);
    check("mkdir-exist", r, -17);

    // 4) hello.txt: escreve e le de volta.
    fd = do_open("/home/testdir/hello.txt", 0101, 0644); // O_CREAT|O_WRONLY
    if (fd < 0) fail("open-hello", fd);
    write_all(fd, (const unsigned char *)"hello ext2\n", 11);
    do_close(fd);
    r = do_stat("/home/testdir/hello.txt");
    check("stat-hello", r, 0);
    check("stat-hello-size", st_size(), 11);
    fd = do_open("/home/testdir/hello.txt", 0, 0);
    if (fd < 0) fail("open-hello-ro", fd);
    read_all(fd, buf, 11);
    do_close(fd);
    if (buf[0] != 'h' || buf[10] != '\n') fail("hello-content", buf[0]);

    // 5) big.bin: 64 KiB de padrao (12 blocos diretos + indireto).
    fd = do_open("/home/testdir/big.bin", 0101, 0644);
    if (fd < 0) fail("open-big", fd);
    write_pattern(fd, 0, 65536);
    r = do_fstat(fd);
    check("fstat-big", r, 0);
    check("fstat-big-size", st_size(), 65536);
    do_close(fd);

    // 6) Leitura de volta do big.bin (padrao conferido).
    fd = do_open("/home/testdir/big.bin", 0, 0);
    if (fd < 0) fail("open-big-ro", fd);
    read_check_pattern(fd, 0, 65536);
    do_close(fd);

    // 7) pwrite64/pread64 no meio do arquivo.
    fd = do_open("/home/testdir/big.bin", 02, 0); // O_RDWR
    if (fd < 0) fail("open-big-rw", fd);
    r = sys6(18, fd, (long)"PATCH", 5, 8192, 0, 0); // pwrite64
    check("pwrite", r, 5);
    r = sys6(17, fd, (long)buf, 5, 8192, 0, 0); // pread64
    check("pread", r, 5);
    do_close(fd);
    if (buf[0] != 'P' || buf[4] != 'H') fail("patch-content", buf[0]);

    // 8) rename hello.txt -> mundo.txt.
    r = sys3(82, (long)"/home/testdir/hello.txt", (long)"/home/testdir/mundo.txt", 0);
    check("rename", r, 0);
    r = do_stat("/home/testdir/hello.txt");
    check("rename-old-gone", r, -2);
    r = do_stat("/home/testdir/mundo.txt");
    check("rename-new", r, 0);
    check("rename-new-size", st_size(), 11);

    // 9) hard link: nlink 2 nos dois nomes.
    r = sys3(86, (long)"/home/testdir/mundo.txt", (long)"/home/testdir/hardlink.txt", 0);
    check("link", r, 0);
    r = do_stat("/home/testdir/mundo.txt");
    check("link-nlink", st_nlink(), 2);
    r = do_stat("/home/testdir/hardlink.txt");
    check("link-nlink2", st_nlink(), 2);

    // 10) truncate p/ 5.
    r = sys3(76, (long)"/home/testdir/mundo.txt", 5, 0);
    check("truncate", r, 0);
    r = do_stat("/home/testdir/mundo.txt");
    check("truncate-size", st_size(), 5);
    fd = do_open("/home/testdir/mundo.txt", 0, 0);
    if (fd < 0) fail("open-mundo-ro", fd);
    read_all(fd, buf, 5);
    do_close(fd);
    if (buf[0] != 'h' || buf[4] != 'o') fail("trunc-content", buf[0]);

    // 11) subdiretorio + getdents64.
    r = sys3(83, (long)"/home/testdir/sub", 0755, 0);
    check("mkdir-sub", r, 0);
    fd = do_open("/home/testdir/sub/inner.txt", 0101, 0644);
    if (fd < 0) fail("open-inner", fd);
    write_all(fd, (const unsigned char *)"inner\n", 6);
    do_close(fd);
    fd = do_open("/home/testdir", 0, 0);
    if (fd < 0) fail("open-testdir", fd);
    do_getdents(fd);
    do_close(fd);
    if (!dent_has("mundo.txt")) fail("dents-mundo", dent_count);
    if (!dent_has("big.bin")) fail("dents-big", dent_count);
    if (!dent_has("hardlink.txt")) fail("dents-hard", dent_count);
    if (!dent_has("sub")) fail("dents-sub", dent_count);

    // 12) unlink + rmdir (cheio -> ENOTEMPTY; vazio -> 0).
    r = sys3(87, (long)"/home/testdir/hardlink.txt", 0, 0);
    check("unlink-hard", r, 0);
    r = do_stat("/home/testdir/hardlink.txt");
    check("unlink-hard-gone", r, -2);
    r = sys3(84, (long)"/home/testdir/sub", 0, 0);
    check("rmdir-nonempty", r, -39);
    r = sys3(87, (long)"/home/testdir/sub/inner.txt", 0, 0);
    check("unlink-inner", r, 0);
    r = sys3(84, (long)"/home/testdir/sub", 0, 0);
    check("rmdir-sub", r, 0);

    // 13) chdir + create relativo ao cwd.
    r = sys3(80, (long)"/home/testdir", 0, 0);
    check("chdir", r, 0);
    fd = do_openat(-100, "rel.txt", 0101, 0644);
    if (fd < 0) fail("open-rel", fd);
    write_all(fd, (const unsigned char *)"relativo\n", 9);
    do_close(fd);

    // 14) dirfd ext2: openat/mkdirat relativos ao fd.
    long dirfd = do_open("/home/testdir", 0, 0);
    if (dirfd < 0) fail("open-dirfd", dirfd);
    fd = do_openat(dirfd, "rel2.txt", 0101, 0644);
    if (fd < 0) fail("open-rel2", fd);
    write_all(fd, (const unsigned char *)"dirfd\n", 6);
    do_close(fd);
    r = sys6(258, dirfd, (long)"sub2", 0755, 0, 0, 0); // mkdirat
    check("mkdirat", r, 0);
    do_close(dirfd);
    r = sys3(80, (long)"/", 0, 0); // volta o cwd p/ a raiz
    check("chdir-root", r, 0);

    // 15) fsync + sync.
    fd = do_open("/home/testdir/rel.txt", 02, 0);
    if (fd < 0) fail("open-rel-rw", fd);
    r = sys3(74, fd, 0, 0);
    check("fsync", r, 0);
    do_close(fd);
    r = sys3(162, 0, 0, 0);
    check("sync", r, 0);

    // 16) umount, stat falha, remount, tudo la.
    r = sys3(166, (long)"/home", 0, 0);
    check("umount", r, 0);
    r = do_stat("/home/testdir/mundo.txt");
    check("stat-after-umount", r, -2);
    mount_home();
    r = do_stat("/home/testdir/mundo.txt");
    check("stat-after-remount", r, 0);
    check("remount-size", st_size(), 5);
    fd = do_open("/home/testdir/mundo.txt", 0, 0);
    if (fd < 0) fail("open-remount", fd);
    read_all(fd, buf, 5);
    do_close(fd);
    if (buf[0] != 'h' || buf[4] != 'o') fail("remount-content", buf[0]);
    fd = do_open("/home/testdir/big.bin", 0, 0);
    if (fd < 0) fail("open-big-remount", fd);
    r = sys6(17, fd, (long)buf, 5, 8192, 0, 0); // pread64 do PATCH
    check("remount-pread", r, 5);
    do_close(fd);
    if (buf[0] != 'P' || buf[4] != 'H') fail("remount-patch", buf[0]);

    putstr("EXT2TEST PASS\n");
    return 0;
}

static int verify_test(void) {
    long r, fd;
    mount_home();

    // mundo.txt: 5 bytes "hello" (apos o truncate).
    r = do_stat("/home/testdir/mundo.txt");
    check("v-stat-mundo", r, 0);
    check("v-size-mundo", st_size(), 5);
    fd = do_open("/home/testdir/mundo.txt", 0, 0);
    if (fd < 0) fail("v-open-mundo", fd);
    read_all(fd, buf, 5);
    do_close(fd);
    if (buf[0] != 'h' || buf[4] != 'o') fail("v-content-mundo", buf[0]);

    // big.bin: 64 KiB, PATCH em 8192, padrao no resto.
    r = do_stat("/home/testdir/big.bin");
    check("v-stat-big", r, 0);
    check("v-size-big", st_size(), 65536);
    fd = do_open("/home/testdir/big.bin", 0, 0);
    if (fd < 0) fail("v-open-big", fd);
    read_check_pattern(fd, 0, 8192);
    r = sys6(17, fd, (long)buf, 5, 8192, 0, 0);
    check("v-pread-patch", r, 5);
    if (buf[0] != 'P' || buf[4] != 'H') fail("v-patch", buf[0]);
    // Apos o PATCH, o padrao continua de 8197 em diante. O pread NAO
    // move o offset do fd (ele ficou em 8192 apos o read_check de
    // 0..8192) — reposiciona p/ 8197 antes da leitura sequencial, senao
    // o primeiro byte lido e o 'P' do PATCH e o padrao diverge em 8197.
    r = sys3(8, fd, 8197, 0); // lseek(fd, 8197, SEEK_SET)
    check("v-seek-8197", r, 8197);
    read_check_pattern(fd, 8197, 65536 - 8197);
    do_close(fd);

    // rel.txt, rel2.txt, sub2.
    r = do_stat("/home/testdir/rel.txt");
    check("v-stat-rel", r, 0);
    check("v-size-rel", st_size(), 9);
    r = do_stat("/home/testdir/rel2.txt");
    check("v-stat-rel2", r, 0);
    check("v-size-rel2", st_size(), 6);
    r = do_stat("/home/testdir/sub2");
    check("v-stat-sub2", r, 0);
    if ((st_mode() & 0170000) != 0040000) fail("v-sub2-dir", st_mode());

    // getdents: tudo la.
    fd = do_open("/home/testdir", 0, 0);
    if (fd < 0) fail("v-open-testdir", fd);
    do_getdents(fd);
    do_close(fd);
    if (!dent_has("mundo.txt")) fail("v-dents-mundo", dent_count);
    if (!dent_has("big.bin")) fail("v-dents-big", dent_count);
    if (!dent_has("rel.txt")) fail("v-dents-rel", dent_count);
    if (!dent_has("rel2.txt")) fail("v-dents-rel2", dent_count);
    if (!dent_has("sub2")) fail("v-dents-sub2", dent_count);

    putstr("EXT2TEST VERIFY PASS\n");
    return 0;
}

// Entry point (_start): o link.ld do userland espera `_start`.
// argc/argv: o carregador ELF empilha argc/argv/auxv no topo da
// stack (ver elf.rs) — o _start dos testes -nostdlib os le de la
// (padrao do hog.c).
// _start naked (padrao do printargv.c): o compilador NAO pode emitir
// prologo antes de ler o RSP de entrada. O _start em C fazia push %rbx
// + sub $0x30 antes do `mov %rsp`, entao lia [RSP-0x38] e argc vinha
// 0 — o "verify" nunca era reconhecido, o full_test rodava no boot B
// e o mkdir falhava com EEXIST no disco do boot A.
__attribute__((used)) static void run(unsigned long rsp) {
    unsigned long *sp = (unsigned long *)rsp;
    int argc = (int)sp[0];
    const char **argv = (const char **)(sp + 1);
    int rc;
    if (argc >= 2 && streq(argv[1], "verify")) {
        rc = verify_test();
    } else {
        rc = full_test();
    }
    sys3(231, rc, 0, 0);
    for (;;) {}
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
