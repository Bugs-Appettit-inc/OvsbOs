// /bin/tmpfstest — teste do tmpfs completo (Fase 3 item 13).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, openat=257, close=3, stat=4, fstat=5, lseek=8,
//   pread64=17, pwrite64=18, mkdir=83, rmdir=84, unlink=87, link=86,
//   rename=82, renameat=264, truncate=76, ftruncate=77, chmod=90,
//   getdents64=217, chdir=80, getcwd=79, access=21, statx=332,
//   mkdirat=258, unlinkat=263, exit_group=231.
//
// Cobre: mkdir aninhado + EEXIST/ENOENT/ENOTDIR, escrita/leitura
// byte-exata (incl. arquivo de 200 KiB, maior que um bloco),
// seek/pread/pwrite, truncate (encolhe/estende com zeros), ftruncate,
// getdents de /tmp e de subdir, rename de arquivo e de diretorio com
// filhos, unlink/rmdir (incl. ENOTEMPTY), link, stat/statx/access/
// chdir, O_EXCL, O_DIRECTORY, dirfd relativo (openat/mkdirat/
// unlinkat/renameat), unlink de arquivo aberto, e o caso que motivou
// o item: /tmp/.fvwm/ com escrita.
//
// Saida: stdout (no st, vai p/ a janela). Termina com
// "TMPFSTEST PASS" (exit 0) ou "TMPFSTEST FAIL <passo>" (exit 1).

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
    putstr("TMPFSTEST FAIL ");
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

// Flags de open (Linux x86-64).
#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2
#define O_CREAT 0x40
#define O_EXCL 0x80
#define O_TRUNC 0x200
#define O_APPEND 0x400
#define O_DIRECTORY 0x10000
#define AT_FDCWD (-100)
#define AT_REMOVEDIR 0x200

// Buffers estaticos (nao na stack): o arquivo grande e escrito e
// relido em blocos de 4 KiB.
static unsigned char chunk[4096];
static unsigned char rbuf[4096];
static unsigned char dentbuf[2048];

// Padrao deterministico p/ o arquivo grande: byte i = (i*7+3)&0xFF.
static void fill_chunk(unsigned long base) {
    unsigned long i;
    for (i = 0; i < 4096; i++) chunk[i] = (unsigned char)((base + i) * 7 + 3);
}

static void verify_chunk(unsigned long base, unsigned long n) {
    unsigned long i;
    for (i = 0; i < n; i++) {
        if (rbuf[i] != (unsigned char)((base + i) * 7 + 3)) {
            fail("big-verify", (long)(base + i));
        }
    }
}

// getdents64: procura `name` no diretorio aberto em `fd`.
// struct linux_dirent64: d_ino@0, d_off@8, d_reclen@16, d_type@18,
// d_name@19.
static int dents_has(long fd, const char *name) {
    long n = sys3(217, fd, (long)dentbuf, (long)sizeof(dentbuf));
    long pos = 0;
    if (n < 0) fail("getdents", n);
    while (pos < n) {
        unsigned short reclen = *(unsigned short *)(dentbuf + pos + 16);
        const char *dn = (const char *)(dentbuf + pos + 19);
        if (reclen == 0) break;
        if (streq(dn, name)) return 1;
        pos += reclen;
    }
    return 0;
}

static int full_test(void) {
    long fd, dfd, n, i, r;

    putstr("TMPFSTEST mkdir...\n");
    check("mkdir-t1", sys3(83, (long)"/tmp/t1", 0755, 0), 0);
    check("mkdir-t1-exist", sys3(83, (long)"/tmp/t1", 0755, 0), -17);
    check("mkdir-sub", sys3(83, (long)"/tmp/t1/sub", 0755, 0), 0);
    check("mkdir-noent", sys3(83, (long)"/tmp/nope/sub", 0755, 0), -2);

    putstr("TMPFSTEST small file...\n");
    fd = do_open("/tmp/t1/hello.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-hello", fd);
    check("write-hello", sys3(1, fd, (long)"hello tmpfs", 11), 11);
    do_close(fd);
    check("stat-hello", do_stat("/tmp/t1/hello.txt"), 0);
    check("stat-hello-size", st_size(), 11);
    fd = do_open("/tmp/t1/hello.txt", O_RDONLY, 0);
    if (fd < 0) fail("open-hello-r", fd);
    n = sys3(0, fd, (long)rbuf, 11);
    check("read-hello", n, 11);
    if (rbuf[0] != 'h' || rbuf[10] != 's') fail("hello-bytes", rbuf[0]);
    do_close(fd);

    // mkdir sob arquivo: ENOTDIR.
    check("mkdir-under-file", sys3(83, (long)"/tmp/t1/hello.txt/sub", 0755, 0), -20);

    putstr("TMPFSTEST big file 200KiB...\n");
    fd = do_open("/tmp/t1/big.bin", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-big", fd);
    for (i = 0; i < 50; i++) {
        fill_chunk((unsigned long)i * 4096);
        r = sys3(1, fd, (long)chunk, 4096);
        if (r != 4096) fail("write-big", r);
    }
    do_close(fd);
    check("stat-big", do_stat("/tmp/t1/big.bin"), 0);
    check("stat-big-size", st_size(), 200 * 1024);
    // Leitura de volta, byte a byte (50 blocos).
    fd = do_open("/tmp/t1/big.bin", O_RDONLY, 0);
    if (fd < 0) fail("open-big-r", fd);
    for (i = 0; i < 50; i++) {
        n = sys3(0, fd, (long)rbuf, 4096);
        if (n != 4096) fail("read-big", n);
        verify_chunk((unsigned long)i * 4096, 4096);
    }
    do_close(fd);
    // pread/pwrite posicionais.
    fd = do_open("/tmp/t1/big.bin", O_RDWR, 0);
    if (fd < 0) fail("open-big-rw", fd);
    n = sys6(17, fd, (long)rbuf, 5, 100000, 0, 0);
    check("pread-big", n, 5);
    for (i = 0; i < 5; i++) {
        if (rbuf[i] != (unsigned char)((100000 + i) * 7 + 3)) fail("pread-bytes", rbuf[i]);
    }
    check("pwrite-big", sys6(18, fd, (long)"PATCH", 5, 8192, 0, 0), 5);
    n = sys6(17, fd, (long)rbuf, 5, 8192, 0, 0);
    check("pread-patch", n, 5);
    if (rbuf[0] != 'P' || rbuf[4] != 'H') fail("patch-bytes", rbuf[0]);
    do_close(fd);

    putstr("TMPFSTEST truncate/seek...\n");
    check("truncate-big", sys3(76, (long)"/tmp/t1/big.bin", 1000, 0), 0);
    check("stat-trunc", do_stat("/tmp/t1/big.bin"), 0);
    check("stat-trunc-size", st_size(), 1000);
    // ftruncate p/ cima: estende com zeros.
    fd = do_open("/tmp/t1/big.bin", O_RDWR, 0);
    if (fd < 0) fail("open-trunc", fd);
    check("ftruncate-up", sys3(77, fd, 5000, 0), 0);
    check("fstat-up", do_fstat(fd), 0);
    check("fstat-up-size", st_size(), 5000);
    // Os bytes 1000..5000 tem que ser zero.
    check("lseek-hole", sys3(8, fd, 1000, 0), 1000);
    n = sys3(0, fd, (long)rbuf, 100);
    check("read-hole", n, 100);
    for (i = 0; i < 100; i++) {
        if (rbuf[i] != 0) fail("hole-nonzero", rbuf[i]);
    }
    // Seek alem do fim + escrita: buraco com zeros.
    check("lseek-past", sys3(8, fd, 8000, 0), 8000);
    check("write-past", sys3(1, fd, (long)"X", 1), 1);
    check("fstat-past", do_fstat(fd), 0);
    check("fstat-past-size", st_size(), 8001);
    check("lseek-end", sys3(8, fd, 0, 2), 8001);
    do_close(fd);
    // truncate p/ 0.
    check("truncate-0", sys3(76, (long)"/tmp/t1/big.bin", 0, 0), 0);
    check("stat-0", do_stat("/tmp/t1/big.bin"), 0);
    check("stat-0-size", st_size(), 0);

    putstr("TMPFSTEST getdents...\n");
    dfd = do_open("/tmp", O_RDONLY | O_DIRECTORY, 0);
    if (dfd < 0) fail("open-tmp-dir", dfd);
    if (!dents_has(dfd, "t1")) fail("dents-t1", 0);
    do_close(dfd);
    // Um getdents consome o offset do fd: cada consulta abre o
    // diretorio do zero (sem rewind — lseek em diretorio nao existe
    // aqui), senao a segunda consulta continuaria de onde a primeira
    // parou e nao veria as entradas ja listadas.
    dfd = do_open("/tmp/t1", O_RDONLY | O_DIRECTORY, 0);
    if (dfd < 0) fail("open-t1-dir", dfd);
    if (!dents_has(dfd, "hello.txt")) fail("dents-hello", 0);
    do_close(dfd);
    dfd = do_open("/tmp/t1", O_RDONLY | O_DIRECTORY, 0);
    if (dfd < 0) fail("open-t1-dir2", dfd);
    if (!dents_has(dfd, "big.bin")) fail("dents-big", 0);
    do_close(dfd);
    dfd = do_open("/tmp/t1", O_RDONLY | O_DIRECTORY, 0);
    if (dfd < 0) fail("open-t1-dir3", dfd);
    if (!dents_has(dfd, "sub")) fail("dents-sub", 0);
    do_close(dfd);
    // read() num diretorio: EISDIR.
    dfd = do_open("/tmp/t1", O_RDONLY | O_DIRECTORY, 0);
    check("read-dir", sys3(0, dfd, (long)rbuf, 10), -21);
    check("fstat-dir", do_fstat(dfd), 0);
    if ((st_mode() & 0170000) != 0040000) fail("fstat-dir-mode", st_mode());
    do_close(dfd);

    putstr("TMPFSTEST rename/link...\n");
    // Arquivo dentro do subdir antes de renomear o diretorio.
    fd = do_open("/tmp/t1/sub/inner.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-inner", fd);
    check("write-inner", sys3(1, fd, (long)"in", 2), 2);
    do_close(fd);
    check("rename-file", sys3(82, (long)"/tmp/t1/hello.txt", (long)"/tmp/t1/mundo.txt", 0), 0);
    check("stat-old-gone", do_stat("/tmp/t1/hello.txt"), -2);
    check("stat-new", do_stat("/tmp/t1/mundo.txt"), 0);
    check("stat-new-size", st_size(), 11);
    check("rename-dir", sys3(82, (long)"/tmp/t1/sub", (long)"/tmp/t1/sub2", 0), 0);
    check("stat-sub2-inner", do_stat("/tmp/t1/sub2/inner.txt"), 0);
    check("stat-sub2-inner-size", st_size(), 2);
    check("rename-missing", sys3(82, (long)"/tmp/t1/nope", (long)"/tmp/t1/x", 0), -2);
    // link (copia do conteudo).
    fd = do_open("/tmp/t1/big.bin", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-big2", fd);
    check("write-big2", sys3(1, fd, (long)"abcdefgh", 8), 8);
    do_close(fd);
    check("link-big", sys3(86, (long)"/tmp/t1/big.bin", (long)"/tmp/t1/biglink.bin", 0), 0);
    check("stat-link", do_stat("/tmp/t1/biglink.bin"), 0);
    check("stat-link-size", st_size(), 8);
    fd = do_open("/tmp/t1/biglink.bin", O_RDONLY, 0);
    n = sys3(0, fd, (long)rbuf, 8);
    check("read-link", n, 8);
    if (rbuf[0] != 'a' || rbuf[7] != 'h') fail("link-bytes", rbuf[0]);
    do_close(fd);
    check("link-exist", sys3(86, (long)"/tmp/t1/big.bin", (long)"/tmp/t1/biglink.bin", 0), -17);

    putstr("TMPFSTEST unlink/rmdir...\n");
    check("unlink-link", sys3(87, (long)"/tmp/t1/biglink.bin", 0, 0), 0);
    check("stat-unlinked", do_stat("/tmp/t1/biglink.bin"), -2);
    // unlink de arquivo aberto: o fd continua lendo.
    fd = do_open("/tmp/t1/open.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-open", fd);
    check("write-open", sys3(1, fd, (long)"x", 1), 1);
    do_close(fd);
    fd = do_open("/tmp/t1/open.txt", O_RDONLY, 0);
    if (fd < 0) fail("open-open-r", fd);
    check("unlink-open", sys3(87, (long)"/tmp/t1/open.txt", 0, 0), 0);
    check("stat-open-gone", do_stat("/tmp/t1/open.txt"), -2);
    check("lseek-open", sys3(8, fd, 0, 0), 0);
    n = sys3(0, fd, (long)rbuf, 1);
    check("read-open-after-unlink", n, 1);
    if (rbuf[0] != 'x') fail("open-bytes", rbuf[0]);
    do_close(fd);
    // rmdir: vazio ok, nao-vazio ENOTEMPTY.
    check("mkdir-empty", sys3(83, (long)"/tmp/t1/empty", 0755, 0), 0);
    check("rmdir-empty", sys3(84, (long)"/tmp/t1/empty", 0, 0), 0);
    check("stat-rmdir", do_stat("/tmp/t1/empty"), -2);
    check("rmdir-nonempty", sys3(84, (long)"/tmp/t1", 0, 0), -39);
    check("rmdir-sub2", sys3(84, (long)"/tmp/t1/sub2", 0, 0), -39);
    check("unlink-dir", sys3(87, (long)"/tmp/t1/sub2", 0, 0), -21);

    putstr("TMPFSTEST stat/access/chdir...\n");
    check("stat-tmp", do_stat("/tmp"), 0);
    if ((st_mode() & 0170000) != 0040000) fail("stat-tmp-mode", st_mode());
    // statx (332): struct statx de 256 bytes; stx_size@40, stx_mode@28.
    {
        static unsigned char sx[256];
        long r = sys6(332, -100, (long)"/tmp/t1/mundo.txt", 0, 0, (long)sx, 0);
        check("statx-mundo", r, 0);
        if (*(long *)(sx + 40) != 11) fail("statx-size", *(long *)(sx + 40));
    }
    check("access-fok", sys3(21, (long)"/tmp/t1/mundo.txt", 0, 0), 0);
    check("access-wok", sys3(21, (long)"/tmp/t1/mundo.txt", 2, 0), 0);
    check("access-xok", sys3(21, (long)"/tmp/t1/mundo.txt", 1, 0), -13);
    check("access-dir-xok", sys3(21, (long)"/tmp/t1", 1, 0), 0);
    check("access-noent", sys3(21, (long)"/tmp/t1/nope", 0, 0), -2);
    // chdir + caminho relativo.
    check("chdir-t1", sys3(80, (long)"/tmp/t1", 0, 0), 0);
    {
        static unsigned char cwd[256];
        long r = sys3(79, (long)cwd, 256, 0);
        if (r <= 0) fail("getcwd", r);
        if (!streq((const char *)cwd, "/tmp/t1")) fail("getcwd-str", 0);
    }
    fd = do_open("rel.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-rel", fd);
    check("write-rel", sys3(1, fd, (long)"rel", 3), 3);
    do_close(fd);
    fd = do_open("mundo.txt", O_RDONLY, 0);
    if (fd < 0) fail("open-rel-mundo", fd);
    n = sys3(0, fd, (long)rbuf, 11);
    check("read-rel-mundo", n, 11);
    do_close(fd);
    check("chdir-root", sys3(80, (long)"/", 0, 0), 0);
    check("chdir-file", sys3(80, (long)"/tmp/t1/mundo.txt", 0, 0), -20);

    putstr("TMPFSTEST O_EXCL/dirfd...\n");
    check("open-excl", do_open("/tmp/t1/mundo.txt", O_WRONLY | O_CREAT | O_EXCL, 0644), -17);
    // dirfd relativo: openat/mkdirat/unlinkat/renameat.
    dfd = do_open("/tmp/t1", O_RDONLY | O_DIRECTORY, 0);
    if (dfd < 0) fail("open-dfd", dfd);
    fd = do_openat(dfd, "rel2.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("openat-rel2", fd);
    check("write-rel2", sys3(1, fd, (long)"r2", 2), 2);
    do_close(fd);
    check("stat-rel2", do_stat("/tmp/t1/rel2.txt"), 0);
    check("mkdirat-d2", sys6(258, dfd, (long)"d2", 0755, 0, 0, 0), 0);
    check("stat-d2", do_stat("/tmp/t1/d2"), 0);
    check("unlinkat-rel2", sys6(263, dfd, (long)"rel2.txt", 0, 0, 0, 0), 0);
    check("stat-rel2-gone", do_stat("/tmp/t1/rel2.txt"), -2);
    check("renameat-mundo", sys6(264, dfd, (long)"mundo.txt", dfd, (long)"mundo2.txt", 0, 0), 0);
    check("stat-mundo2", do_stat("/tmp/t1/mundo2.txt"), 0);
    check("stat-mundo-gone", do_stat("/tmp/t1/mundo.txt"), -2);
    check("unlinkat-rmdir-d2", sys6(263, dfd, (long)"d2", AT_REMOVEDIR, 0, 0, 0), 0);
    check("stat-d2-gone", do_stat("/tmp/t1/d2"), -2);
    do_close(dfd);

    putstr("TMPFSTEST .fvwm + X lock...\n");
    // O fvwm ja cria /tmp/.fvwm sozinho ao subir o desktop (antes
    // do teste rodar): mkdir pode voltar EEXIST (-17). O que importa
    // e que o diretorio exista e tenha escrita — o write/read de
    // /tmp/.fvwm/state logo abaixo prova isso.
    {
        long r = sys3(83, (long)"/tmp/.fvwm", 0755, 0);
        if (r != 0 && r != -17) fail("mkdir-fvwm", r);
    }
    fd = do_open("/tmp/.fvwm/state", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-fvwm-state", fd);
    check("write-fvwm-state", sys3(1, fd, (long)"fvwm-ok", 7), 7);
    do_close(fd);
    fd = do_open("/tmp/.fvwm/state", O_RDONLY, 0);
    n = sys3(0, fd, (long)rbuf, 7);
    check("read-fvwm-state", n, 7);
    if (rbuf[0] != 'f' || rbuf[6] != 'k') fail("fvwm-bytes", rbuf[0]);
    do_close(fd);
    // Padrao do X: lock .tX0-lock + link p/ .X0-lock. Usa o display
    // :9 p/ nao colidir com o lock real do X (:0), que o servidor
    // ja criou ao subir o desktop — link p/ /tmp/.X0-lock voltaria
    // EEXIST.
    fd = do_open("/tmp/.tX9-lock", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) fail("open-xlock", fd);
    check("write-xlock", sys3(1, fd, (long)"1234", 4), 4);
    do_close(fd);
    check("link-xlock", sys3(86, (long)"/tmp/.tX9-lock", (long)"/tmp/.X9-lock", 0), 0);
    fd = do_open("/tmp/.X9-lock", O_RDONLY, 0);
    n = sys3(0, fd, (long)rbuf, 4);
    check("read-xlock", n, 4);
    if (rbuf[0] != '1' || rbuf[3] != '4') fail("xlock-bytes", rbuf[0]);
    do_close(fd);

    // chmod: arquivo 0644 -> 0600 (stat confirma o modo).
    check("chmod-mundo2", sys3(90, (long)"/tmp/t1/mundo2.txt", 0600, 0), 0);
    check("stat-chmod", do_stat("/tmp/t1/mundo2.txt"), 0);
    if ((st_mode() & 0777) != 0600) fail("chmod-mode", st_mode());

    putstr("TMPFSTEST PASS\n");
    return 0;
}

// _start naked (padrao do ext2test.c): o compilador NAO pode emitir
// prologo antes de ler o RSP de entrada.
__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    int rc = full_test();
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
