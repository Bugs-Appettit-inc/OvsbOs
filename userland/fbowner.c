// /bin/fbowner — diagnostico do dono do display (correcao gb/gbx,
// 2026-12-08). ELF estatico, -nostdlib, syscalls Linux via
// instrucao `syscall` (molde do usbtest.c):
//   read=0, write=1, close=3, ioctl=16, exit_group=231, openat=257.
//
// Abre /dev/fb0 e pergunta ao kernel quem e o dono do display
// (ioctl FB_OWNER_QUERY, 0x460A, ORRA-privado): o pid do servidor
// X, ou 0 se o display esta livre. E a mesma pergunta que o
// despacho `gb` do shell faz (display_claimed, caminho nativo) —
// esta ferramenta expoe o ioctl pelo caminho Linux p/ o harness
// provar os dois estados sem depender do despacho:
//   com o desktop no ar:  FBOWNER owner=<pid do X> (pid != 0)
//   sem o desktop:        FBOWNER owner=0 livre
//
// Saida: stdout, uma linha "FBOWNER owner=<n>" (+ " livre" se 0);
// em falha imprime "FBOWNER FAIL <passo> got=<n>" e sai com 1.
// (O /dev/fb0 e 0600 root no VFS Linux — rodar como root.)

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
    putstr("FBOWNER FAIL ");
    putstr(step);
    putstr(" got=");
    putnum(got);
    putstr("\n");
    sys3(231, 1, 0, 0);
    for (;;) {}
}

#define FB_OWNER_QUERY 0x460A

__attribute__((used)) void _start(void) {
    long fd = sys3(257, -100, (long)"/dev/fb0", 0); // openat(AT_FDCWD)
    if (fd < 0) fail("open", fd);
    long owner = sys3(16, fd, FB_OWNER_QUERY, 0); // ioctl
    if (owner < 0) fail("ioctl", owner);
    sys3(3, fd, 0, 0); // close
    putstr("FBOWNER owner=");
    putnum(owner);
    if (owner == 0) putstr(" livre");
    putstr("\n");
    sys3(231, 0, 0, 0);
    for (;;) {}
}
