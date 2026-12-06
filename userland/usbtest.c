// /bin/usbtest — teste do USB xHCI (Fase 5 item 17).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, close=3, poll=7, lseek=8, ioctl=16,
//   pread64=17, pwrite64=18, exit_group=231, openat=257.
//
// Lista os dispositivos USB por ioctl (GET_DEVICES), testa o
// pendrive (/dev/usbblk: escreve o padrao LCG nos setores 100..107
// e rele comparando) e espera uma tecla no teclado HID (interrupt
// IN via /dev/usbhid). A tecla vem do harness (QMP send-key) — o
// QEMU entrega o evento p/ o teclado USB e p/ o PS/2 ao mesmo
// tempo; o PS/2 so ecoa no shell depois.
//
// Saida: stdout (no st, vai p/ a janela). Termina com
// "USBTEST PASS devs=<n> key=<c>" (exit 0) ou "USBTEST FAIL
// <passo> got=<n>" (exit 1). Modo `usbtest verify` (Boot B): so
// rele o padrao do pendrive ("USBTEST STOR VERIFY PASS").

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys4(long num, long a1, long a2, long a3, long a4) {
    register long r10 __asm__("r10") = a4;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(r10)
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

static void puthex(unsigned long v) {
    char buf[20];
    int i = 0;
    if (v == 0) { putstr("0"); return; }
    char tmp[20];
    int t = 0;
    while (v > 0) {
        int d = v & 0xF;
        tmp[t++] = d < 10 ? '0' + d : 'a' + d - 10;
        v >>= 4;
    }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

static void fail(const char *step, long got) {
    putstr("USBTEST FAIL ");
    putstr(step);
    putstr(" got=");
    putnum(got);
    putstr("\n");
    sys3(231, 1, 0, 0);
    for (;;) {}
}

// --- lista de dispositivos (ioctl 0x5502) ---
// UsbDevList: count u32 + 8 x 13 u32 (slot, port, speed, vid,
// pid, class, subclass, protocol, mps0, hid, int_ep_addr,
// int_ep_mps, int_ep_interval).

struct devinfo {
    unsigned int slot, port, speed, vid, pid, cls, sub, proto, mps0;
    unsigned int hid, ep_addr, ep_mps, ep_int;
};

static unsigned int devlist[1 + 8 * 13];

static int streq(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

// --- teste do pendrive (/dev/usbblk, BOT+SCSI) ---
// Mesmo padrao do blktest.c (LCG por setor, seed = s+1): setores
// 100..107 (8 setores = 4096 B). O Boot B (`usbtest verify`)
// rele o padrao e prova a persistencia do pendrive entre reboots.

static unsigned char sbuf[4096];
static unsigned char sbuf2[4096];

static void fill_sector(unsigned char *b, unsigned long s) {
    unsigned long x = (s + 1) * 2654435761UL;
    for (int i = 0; i < 512; i++) {
        x = x * 1103515245UL + 12345;
        b[i] = (unsigned char)((x >> 16) & 0xFF);
    }
}

static void fill_region(unsigned long first_sector, int nsec) {
    for (int i = 0; i < nsec; i++)
        fill_sector(sbuf + i * 512, first_sector + i);
}

static int cmp_region(unsigned long first_sector, int nsec) {
    for (int i = 0; i < nsec; i++) {
        fill_sector(sbuf2 + i * 512, first_sector + i);
        for (int j = 0; j < 512; j++) {
            if (sbuf[i * 512 + j] != sbuf2[i * 512 + j])
                return -1;
        }
    }
    return 0;
}

// Abre o /dev/usbblk (modo `mode`) e devolve o fd, ou falha.
static long open_usbblk(int mode) {
    long fd = sys4(257, -100, (long)"/dev/usbblk", mode, 0);
    if (fd < 0) fail("stor-open", fd);
    return fd;
}

// Escreve o padrao nos setores 100..107 e rele comparando.
// Devolve 0 ou falha (nao retorna).
static void stor_test(void) {
    long fd = open_usbblk(2); // O_RDWR
    long cap = sys3(8, fd, 0, 2); // lseek SEEK_END
    if (cap < 0) fail("stor-cap", cap);
    putstr("USB stor cap bytes=");
    putnum(cap);
    putstr(" setores=");
    putnum(cap / 512);
    putstr("\n");
    if (cap != 16 * 1024 * 1024) fail("stor-cap16m", cap);
    fill_region(100, 8);
    long w = sys4(18, fd, (long)sbuf, 4096, 100 * 512); // pwrite64
    if (w != 4096) fail("stor-write", w);
    for (int i = 0; i < 4096; i++) sbuf[i] = 0;
    long r = sys4(17, fd, (long)sbuf, 4096, 100 * 512); // pread64
    if (r != 4096) fail("stor-read", r);
    if (cmp_region(100, 8) != 0) fail("stor-cmp", 0);
    putstr("USBTEST STOR PASS cap=32768\n");
    sys3(3, fd, 0, 0);
}

// Modo verify (Boot B): rele o padrao sem reescrever.
static int verify_test(void) {
    long fd = open_usbblk(0); // O_RDONLY
    long r = sys4(17, fd, (long)sbuf, 4096, 100 * 512); // pread64
    if (r != 4096) fail("stor-verify-read", r);
    if (cmp_region(100, 8) != 0) fail("stor-verify-cmp", 0);
    putstr("USBTEST STOR VERIFY PASS\n");
    sys3(3, fd, 0, 0);
    return 0;
}

// --- decodificacao HID (boot protocol, usage IDs) ---

static char usage_char(unsigned int u) {
    if (u >= 0x04 && u <= 0x1D) return 'a' + (u - 0x04);
    if (u >= 0x1E && u <= 0x27) return "1234567890"[u - 0x1E];
    if (u == 0x28) return '\n';
    if (u == 0x2C) return ' ';
    if (u == 0x2D) return '-';
    if (u == 0x2E) return '=';
    return '?';
}

static const char *speed_name(unsigned int s) {
    if (s == 1) return "FS";
    if (s == 2) return "LS";
    if (s == 3) return "HS";
    if (s == 4) return "SS";
    return "?";
}

// Lista os dispositivos e devolve a contagem (falha se 0 ou sem HID).
static unsigned int list_devices(long fd) {
    long r = sys3(16, fd, 0x5502, (long)devlist); // USBHID_GET_DEVICES
    if (r < 0) fail("getdevs", r);
    unsigned int count = devlist[0];
    int nhid = 0;
    for (unsigned int i = 0; i < count && i < 8; i++) {
        struct devinfo *d = (struct devinfo *)&devlist[1 + i * 13];
        putstr("USB dev slot=");
        putnum(d->slot);
        putstr(" port=");
        putnum(d->port);
        putstr(" ");
        putstr(speed_name(d->speed));
        putstr(" vid=0x");
        puthex(d->vid);
        putstr(" pid=0x");
        puthex(d->pid);
        putstr(" class=");
        putnum(d->cls);
        if (d->hid) {
            nhid++;
            if (d->proto == 2) {
                putstr(" HID mouse ep=0x");
            } else {
                putstr(" HID teclado ep=0x");
            }
            puthex(d->ep_addr);
            putstr(" mps=");
            putnum(d->ep_mps);
            putstr(" int=");
            putnum(d->ep_int);
        }
        putstr("\n");
    }
    if (nhid == 0) fail("no-hid", 0);
    return count;
}

static int full_test(void) {
    long fd = sys4(257, -100, (long)"/dev/usbhid", 0, 0);
    if (fd < 0) fail("open", fd);
    long n = sys3(16, fd, 0x5501, 0); // USBHID_GET_COUNT
    if (n < 0) fail("getcount", n);
    putstr("USB: ");
    putnum(n);
    putstr(" dispositivo(s)\n");
    if (n == 0) fail("no-dev", 0);
    unsigned int count = list_devices(fd);
    // Pendrive: escreve o padrao e rele (antes da tecla, p/ falhar
    // rapido se o BOT/SCSI estiver quebrado).
    stor_test();
    // Espera uma tecla (poll 15 s no /dev/usbhid).
    struct { int fd; short events; short revents; } pfd;
    pfd.fd = (int)fd;
    pfd.events = 1; // POLLIN
    pfd.revents = 0;
    long pr = sys3(7, (long)&pfd, 1, 15000);
    if (pr < 0) fail("poll", pr);
    if (pr == 0) fail("no-key", 0);
    unsigned char rep[8];
    long nr = sys3(0, fd, (long)rep, 8);
    if (nr < 0) fail("read", nr);
    if (nr != 8) fail("short-read", nr);
    putstr("USBTEST KEY mod=0x");
    puthex(rep[0]);
    putstr(" keys=");
    for (int i = 2; i < 8; i++) {
        putstr(" ");
        puthex(rep[i]);
    }
    putstr("\n");
    char ch = '?';
    for (int i = 2; i < 8; i++) {
        if (rep[i] != 0) { ch = usage_char(rep[i]); break; }
    }
    if (ch == '?') fail("no-usage", 0);
    putstr("USBTEST PASS devs=");
    putnum(count);
    putstr(" key=");
    if (ch == '\n') {
        putstr("enter");
    } else {
        char c[2] = { ch, 0 };
        putstr(c);
    }
    putstr("\n");
    sys3(3, fd, 0, 0);
    return 0;
}

// Entry point (_start): o link.ld do userland espera `_start`.
// argc/argv: o carregador ELF empilha argc/argv/auxv no topo da
// stack (ver elf.rs) — o _start dos testes -nostdlib os le de la
// (padrao do ext2test.c). _start naked: o compilador NAO pode
// emitir prologo antes de ler o RSP de entrada.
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
