// /bin/temp — temperatura da CPU (Fase 11, segurança térmica).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, close=3, exit_group=231, openat=257.
//
// Le o /proc/thermal (ver kernel/src/drivers/thermal.rs), imprime
// o conteúdo e uma linha de veredito com o nível térmico:
//
//   TEMP OK 47C (TjMax 105C)          — exit 0
//   TEMP AVISO 87C (TjMax 105C)       — exit 1, ventilar/desligar
//   TEMP CRITICO 96C (TjMax 105C)     — exit 2, desligue o PC
//   TEMP SEM SENSOR                    — exit 3 (QEMU sem DTS: o
//     QEMU/TCG não emula o sensor térmico; no PC real com i3-3220
//     o sensor existe)
//
// Limites (validados contra o TjMax 105 °C do i3-3220, ver
// docs/hardware-real-gaps.md §9): aviso 85 °C, crítico 95 °C.
// O hardware protege o chip sozinho (PROCHOT em 105 °C, THERMTRIP
// ~125–130 °C corta a energia), mas sem aviso — o `temp` é o aviso.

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

// Substring (buf nao precisa ser NUL-terminado; n = tamanho).
static const char *findstr(const char *buf, long n, const char *needle) {
    long nl = 0;
    while (needle[nl]) nl++;
    if (nl == 0) return buf;
    for (long i = 0; i + nl <= n; i++) {
        long j = 0;
        while (j < nl && buf[i + j] == needle[j]) j++;
        if (j == nl) return buf + i;
    }
    return 0;
}

static long parse_num(const char *p, const char *end) {
    long v = 0;
    while (p < end && *p >= '0' && *p <= '9') { v = v * 10 + (*p - '0'); p++; }
    return v;
}

static void exit_with(int rc) __attribute__((noreturn));
static void exit_with(int rc) {
    sys3(231, rc, 0, 0);
    for (;;) {}
}

int _start(int argc, char **argv) {
    (void)argc;
    (void)argv;
    static char buf[2048];
    int fd = (int)sys4(257, -100, (long)"/proc/thermal", 0, 0);
    if (fd < 0) {
        putstr("TEMP ERRO: /proc/thermal nao existe (kernel sem suporte termico)\n");
        exit_with(3);
    }
    long total = 0;
    while (total < 2047) {
        long n = sys3(0, fd, (long)(buf + total), 2047 - total);
        if (n <= 0) break;
        total += n;
    }
    sys3(3, fd, 0, 0);
    buf[total] = 0;

    // Imprime o conteúdo cru do /proc/thermal (tjmax, prochot...).
    sys3(1, 1, (long)buf, total);

    const char *end = buf + total;
    if (findstr(buf, total, "available: no")) {
        putstr("TEMP SEM SENSOR (CPU sem DTS ou QEMU — no PC real com i3-3220 o sensor existe)\n");
        exit_with(3);
    }
    const char *pt = findstr(buf, total, "temperature_c: ");
    const char *pj = findstr(buf, total, "tjmax_c: ");
    if (!pt || !pj) {
        putstr("TEMP ERRO: /proc/thermal sem leitura valida\n");
        exit_with(3);
    }
    long temp = parse_num(pt + 15, end);
    long tjmax = parse_num(pj + 9, end);
    const char *pl = findstr(buf, total, "level: ");
    int crit = pl && findstr(pl, end - pl, "critico");
    int warn = pl && findstr(pl, end - pl, "aviso");

    if (crit) {
        putstr("TEMP CRITICO ");
        putnum(temp);
        putstr("C (TjMax ");
        putnum(tjmax);
        putstr("C) — DESLIGUE O PC ou ventile agora\n");
        exit_with(2);
    }
    if (warn) {
        putstr("TEMP AVISO ");
        putnum(temp);
        putstr("C (TjMax ");
        putnum(tjmax);
        putstr("C) — temperatura alta, ventile o PC\n");
        exit_with(1);
    }
    putstr("TEMP OK ");
    putnum(temp);
    putstr("C (TjMax ");
    putnum(tjmax);
    putstr("C)\n");
    exit_with(0);
}
