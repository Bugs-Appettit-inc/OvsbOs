// /bin/usbtest — teste do USB xHCI (Fase 5 item 17).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, close=3, poll=7, ioctl=16, exit_group=231,
//   openat=257.
//
// Lista os dispositivos USB por ioctl (GET_DEVICES) e espera uma
// tecla no teclado HID (interrupt IN via /dev/usbhid). A tecla vem
// do harness (QMP send-key) — o QEMU entrega o evento p/ o teclado
// USB e p/ o PS/2 ao mesmo tempo; o PS/2 so ecoa no shell depois.
//
// Saida: stdout (no st, vai p/ a janela). Termina com
// "USBTEST PASS devs=<n> key=<c>" (exit 0) ou "USBTEST FAIL
// <passo> got=<n>" (exit 1).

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

int main(void) {
    long fd = sys4(257, -100, (long)"/dev/usbhid", 0, 0);
    if (fd < 0) fail("open", fd);
    long n = sys3(16, fd, 0x5501, 0); // USBHID_GET_COUNT
    if (n < 0) fail("getcount", n);
    putstr("USB: ");
    putnum(n);
    putstr(" dispositivo(s)\n");
    if (n == 0) fail("no-dev", 0);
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
            putstr(" HID teclado ep=0x");
            puthex(d->ep_addr);
            putstr(" mps=");
            putnum(d->ep_mps);
            putstr(" int=");
            putnum(d->ep_int);
        }
        putstr("\n");
    }
    if (nhid == 0) fail("no-hid", 0);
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
    sys3(231, 0, 0, 0);
    for (;;) {}
    return 0;
}
