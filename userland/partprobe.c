// /bin/partprobe — relê a tabela de partições sem reboot
// (docs/instalador-ovsb.md §2.8; requisito do Mateus, 2026-12-13).
//
// Chama o ioctl BLKRRPART (0x125F, o mesmo do Linux) no disco e
// lista as partições enxergadas: entradas da tabela (MBR) + nós
// /dev/<disco>N que existem, com o tamanho de cada um. É o passo
// que o instalador faz logo depois de escrever o MBR — as
// partições novas passam a existir sem reboot, e o mkfs.ext2
// formata o nó direto (o I/O do nó já vem com o offset).
//
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`
// (mesmo molde do mkfs.ext2.c / install.c):
//   write=1, close=3, lseek=8, ioctl=16, pread64=17, openat=257,
//   exit_group=231.
//
// Uso: partprobe [dispositivo]   (padrao: /dev/usbblk; tambem
// aceita /dev/vda — os dois discos com cache de particoes no
// kernel, §2.8. Qualquer outro caminho e recusado: partprobe nao
// e ferramenta generica de ioctl.)
// Saida: "PARTPROBE ..." por linha; rc 0 = tabela relida e nos
// conferidos; rc 1 = erro (ioctl recusado, sem disco, ...).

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

static void putu64(unsigned long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { putstr("0"); return; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

static void puthex2(unsigned int v) {
    static const char hexd[] = "0123456789abcdef";
    char buf[3];
    buf[0] = hexd[(v >> 4) & 0xF];
    buf[1] = hexd[v & 0xF];
    buf[2] = 0;
    putstr(buf);
}

static int streq(const char *a, const char *b) {
    while (*a && *b) {
        if (*a != *b) return 0;
        a++; b++;
    }
    return *a == *b;
}

static long do_open(const char *path, long flags) {
    return sys6(257, -100, (long)path, flags, 0, 0, 0);
}

#define BLKRRPART 0x125FUL

static unsigned long rd32(const unsigned char *b, unsigned long off) {
    return (unsigned long)b[off]
        | ((unsigned long)b[off + 1] << 8)
        | ((unsigned long)b[off + 2] << 16)
        | ((unsigned long)b[off + 3] << 24);
}

__attribute__((used)) static void run(unsigned long rsp) {
    unsigned long *sp = (unsigned long *)rsp;
    int argc = (int)sp[0];
    const char **argv = (const char **)(sp + 1);
    const char *dev = "/dev/usbblk";
    const char *name = "usbblk";
    for (int i = 1; i < argc; i++) {
        if (streq(argv[i], "--help") || streq(argv[i], "-h")) {
            putstr("uso: partprobe [dispositivo]\n");
            putstr("rele a tabela de particoes (ioctl BLKRRPART) e lista as particoes.\n");
            putstr("dispositivo: /dev/usbblk (padrao) ou /dev/vda.\n");
            sys3(231, 0, 0, 0);
            for (;;) {}
        } else if (streq(argv[i], "/dev/usbblk")) {
            dev = "/dev/usbblk";
            name = "usbblk";
        } else if (streq(argv[i], "/dev/vda")) {
            dev = "/dev/vda";
            name = "vda";
        } else {
            putstr("PARTPROBE FAIL dispositivo recusado: ");
            putstr(argv[i]);
            putstr(" (so /dev/usbblk ou /dev/vda)\n");
            sys3(231, 1, 0, 0);
            for (;;) {}
        }
    }

    long fd = do_open(dev, 2); // O_RDWR
    if (fd < 0) {
        putstr("PARTPROBE FAIL sem disco: ");
        putstr(dev);
        putstr(" nao existe (errno ");
        putnum(fd);
        putstr(")\n");
        sys3(231, 1, 0, 0);
        for (;;) {}
    }
    long cap = sys3(8, fd, 0, 2); // lseek(fd, 0, SEEK_END)
    putstr("PARTPROBE ");
    putstr(dev);
    if (cap > 0) {
        putstr(" (");
        putu64((unsigned long)cap >> 20);
        putstr(" MiB)");
    }
    putstr("\n");

    // O passo partprobe: reler a tabela (ioctl BLKRRPART). O kernel
    // devolve o numero de particoes enxergadas (>= 0) ou -errno.
    long rc = sys3(16, fd, (long)BLKRRPART, 0); // ioctl
    int ioctl_ok = rc >= 0;
    if (ioctl_ok) {
        putstr("PARTPROBE tabela relida (ioctl BLKRRPART rc=");
        putnum(rc);
        putstr(")\n");
    } else {
        putstr("PARTPROBE FAIL ioctl BLKRRPART recusado (errno ");
        putnum(rc);
        putstr(") — o kernel ainda nao tem o partprobe (§2.8)\n");
    }

    // Lista o que a tabela diz (MBR cru) e que nos existem.
    static unsigned char mbr[512];
    long r = sys6(17, fd, (long)mbr, 512, 0, 0, 0); // pread64
    sys3(3, fd, 0, 0);
    if (r != 512 || !(mbr[510] == 0x55 && mbr[511] == 0xAA)) {
        putstr("PARTPROBE sem tabela de particoes (sem assinatura 55aa)\n");
        sys3(231, ioctl_ok ? 0 : 1, 0, 0);
        for (;;) {}
    }
    int any = 0;
    for (int n = 1; n <= 4; n++) {
        unsigned long o = 446 + (unsigned long)(n - 1) * 16;
        unsigned int ptype = mbr[o + 4];
        unsigned long lba = rd32(mbr, o + 8);
        unsigned long sectors = rd32(mbr, o + 12);
        if (ptype == 0 || sectors == 0) continue;
        any = 1;
        // Nome do no: /dev/<name><n>.
        static char node[32];
        int k = 0;
        const char *pre = "/dev/";
        while (pre[k]) { node[k] = pre[k]; k++; }
        for (int j = 0; name[j]; j++) node[k++] = name[j];
        node[k++] = (char)('0' + n);
        node[k] = 0;
        putstr("PARTPROBE ");
        putstr(node);
        putstr(": tipo 0x");
        puthex2(ptype);
        if (mbr[o] == 0x80) putstr(" boot");
        putstr(", LBA ");
        putu64(lba);
        putstr(", ");
        putu64((sectors * 512) >> 20);
        putstr(" MiB");
        // O no existe (o cache enxergou a particao)? Tamanho dele.
        long nfd = do_open(node, 0); // O_RDONLY
        if (nfd >= 0) {
            long ncap = sys3(8, nfd, 0, 2);
            sys3(3, nfd, 0, 0);
            putstr(" [no ok");
            if (ncap > 0) {
                putstr(", ");
                putu64((unsigned long)ncap >> 20);
                putstr(" MiB");
            }
            putstr("]");
        } else {
            putstr(" [no NAO existe]");
        }
        putstr("\n");
    }
    if (!any) putstr("PARTPROBE tabela vazia (nenhuma particao)\n");
    sys3(231, ioctl_ok ? 0 : 1, 0, 0);
    for (;;) {}
}

// Entry point (_start): padrao do ext2test.c — o link.ld espera
// `_start`; o _start naked le o RSP de entrada sem prologo.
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
