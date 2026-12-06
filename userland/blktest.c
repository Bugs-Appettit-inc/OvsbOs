// /bin/blktest — teste do disco virtio-blk / camada de bloco (Fase 3 item 11).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, openat=257, close=3, fstat=5, lseek=8,
//   pread64=17, pwrite64=18, exit_group=231.
//
// O que testa (no /dev/vda, disco de teste de 16 MiB):
//   1. open(O_RDWR) + lseek(SEEK_END) = capacidade (espera 16777216 B);
//   2. escrita de padrao deterministico por setor em 4 regioes
//      (setores 0-7, setor 100, setores 1000-1007, ultimos 8 setores)
//      e leitura de volta com comparacao byte a byte;
//   3. transferencia multi-setor (8 setores = 4096 B numa so chamada);
//   4. pread64/pwrite64 num setor isolado (setor 500);
//   5. casos de erro: leitura alem da capacidade = 0 (EOF), escrita
//      de 100 B (nao multiplo de 512) = -EINVAL, escrita alem da
//      capacidade = -ENOSPC.
//
// Saida: stdout (no st, vai p/ a janela). Termina com "BLKTEST PASS"
// (exit 0) ou "BLKTEST FAIL ..." (exit 1).
// O padrao por setor e uma sequencia pseudo-aleatoria com seed = o
// numero do setor — o mesmo padrao pode ser conferido no host, lendo
// o arquivo da imagem do disco depois do QEMU sair.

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

static void putnumln(long v) { putnum(v); putstr("\n"); }

static unsigned char buf[4096];
static unsigned char buf2[4096];

// Padrao do setor s: LCG com seed = s (deterministico, depende do setor).
static void fill_sector(unsigned char *b, unsigned long s) {
    unsigned long x = (s + 1) * 2654435761UL;
    for (int i = 0; i < 512; i++) {
        x = x * 1103515245UL + 12345;
        b[i] = (unsigned char)((x >> 16) & 0xFF);
    }
}

static void fill_region(unsigned long first_sector, int nsec) {
    for (int i = 0; i < nsec; i++)
        fill_sector(buf + i * 512, first_sector + i);
}

static int cmp_region(unsigned long first_sector, int nsec) {
    for (int i = 0; i < nsec; i++) {
        fill_sector(buf2 + i * 512, first_sector + i);
        for (int j = 0; j < 512; j++) {
            if (buf[i * 512 + j] != buf2[i * 512 + j])
                return -1;
        }
    }
    return 0;
}

static int fails = 0;

static void check(const char *name, int ok) {
    putstr("[blktest] ");
    putstr(name);
    putstr(": ");
    if (ok) {
        putstr("OK\n");
    } else {
        putstr("FAIL\n");
        fails++;
    }
}

// Escreve nsec setores de `buf` no offset de setor `first` (lseek+write).
// Devolve 0 ou o errno (negativo) do kernel.
static long wr(int fd, unsigned long first, int nsec) {
    long r = sys3(8, fd, (long)(first * 512), 0); // lseek SEEK_SET
    if (r < 0) return r;
    return sys3(1, fd, (long)buf, (long)(nsec * 512));
}

// Le nsec setores do offset de setor `first` p/ `buf` (lseek+read).
static long rd(int fd, unsigned long first, int nsec) {
    long r = sys3(8, fd, (long)(first * 512), 0); // lseek SEEK_SET
    if (r < 0) return r;
    return sys3(0, fd, (long)buf, (long)(nsec * 512));
}

__attribute__((used)) void _start(void) {
    putstr("blktest: inicio (/dev/vda)\n");
    long fd = sys6(257, -100, (long)"/dev/vda", 2, 0, 0, 0); // openat O_RDWR
    if (fd < 0) {
        putstr("BLKTEST FAIL: open /dev/vda = ");
        putnumln(fd);
        sys3(231, 1, 0, 0);
    }
    // Capacidade via lseek(SEEK_END).
    long cap = sys3(8, fd, 0, 2);
    putstr("capacidade bytes = ");
    putnumln(cap);
    check("capacidade 16 MiB", cap == 16777216);
    unsigned long nsec_total = (unsigned long)cap / 512;

    // 1) Setores 0-7 (8 setores numa so escrita/leitura).
    fill_region(0, 8);
    check("write setores 0-7", wr(fd, 0, 8) == 4096);
    for (int i = 0; i < 4096; i++) buf[i] = 0;
    check("read setores 0-7", rd(fd, 0, 8) == 4096);
    check("cmp setores 0-7", cmp_region(0, 8) == 0);

    // 2) Setor 100 isolado.
    fill_region(100, 1);
    check("write setor 100", wr(fd, 100, 1) == 512);
    for (int i = 0; i < 512; i++) buf[i] = 0;
    check("read setor 100", rd(fd, 100, 1) == 512);
    check("cmp setor 100", cmp_region(100, 1) == 0);

    // 3) Setores 1000-1007 (offset alto).
    fill_region(1000, 8);
    check("write setores 1000-1007", wr(fd, 1000, 8) == 4096);
    for (int i = 0; i < 4096; i++) buf[i] = 0;
    check("read setores 1000-1007", rd(fd, 1000, 8) == 4096);
    check("cmp setores 1000-1007", cmp_region(1000, 8) == 0);

    // 4) Ultimos 8 setores do disco.
    unsigned long last = nsec_total - 8;
    fill_region(last, 8);
    check("write ultimos 8 setores", wr(fd, last, 8) == 4096);
    for (int i = 0; i < 4096; i++) buf[i] = 0;
    check("read ultimos 8 setores", rd(fd, last, 8) == 4096);
    check("cmp ultimos 8 setores", cmp_region(last, 8) == 0);

    // 5) pread64/pwrite64 no setor 500.
    fill_region(500, 1);
    long w = sys6(18, fd, (long)buf, 512, (long)(500 * 512), 0, 0);
    check("pwrite64 setor 500", w == 512);
    for (int i = 0; i < 512; i++) buf[i] = 0;
    long r = sys6(17, fd, (long)buf, 512, (long)(500 * 512), 0, 0);
    check("pread64 setor 500", r == 512);
    check("cmp setor 500", cmp_region(500, 1) == 0);

    // 6) Casos de erro.
    r = sys3(8, fd, cap, 0); // lseek p/ o fim
    check("lseek fim OK", r == cap);
    r = sys3(0, fd, (long)buf, 512); // leitura alem da capacidade
    check("read alem do fim = 0 (EOF)", r == 0);
    r = sys3(8, fd, 0, 0);
    check("lseek 0 OK", r == 0);
    r = sys3(1, fd, (long)buf, 100); // 100 B nao e multiplo de 512
    check("write 100 B = -EINVAL", r == -22);
    r = sys3(8, fd, cap, 0);
    r = sys3(1, fd, (long)buf, 512); // escrita alem da capacidade
    check("write alem do fim = -ENOSPC", r == -28);

    sys3(3, fd, 0, 0); // close
    if (fails == 0) {
        putstr("BLKTEST PASS\n");
        sys3(231, 0, 0, 0);
    } else {
        putstr("BLKTEST FAIL (falhas = ");
        putnum(fails);
        putstr(")\n");
        sys3(231, 1, 0, 0);
    }
}
