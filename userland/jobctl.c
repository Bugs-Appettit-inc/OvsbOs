// jobctl.c — diagnostico do controle de job do terminal (Fase 2 item 10).
// Reproduz a sequencia que o ash (busybox) faz no setjobctl(1):
//   open("/dev/tty") -> isatty -> tcgetpgrp -> setpgid(0, rootpid)
//   -> tcsetpgrp(fd, rootpid)
// e imprime cada retorno, p/ identificar o que falha no console serial
// (fd 0/1/2 = console). O ash sai 2 com "can't set tty process group"
// quando o tcsetpgrp devolve ENOTTY.
//
// Syscalls Linux cruas (como linux-hello.c): write=1, open=2,
// ioctl=16, getpid=39, setpgid=109, getpgrp=111, getpgid=121,
// exit_group=231. Ioctls: TCGETS=0x5401, TIOCGPGRP=0x540F,
// TIOCSPGRP=0x5410, TIOCSCTTY=0x540E.

static long sys3(long num, long a1, long a2, long a3)
{
    long r;
    __asm__ volatile("syscall"
                     : "=a"(r)
                     : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                     : "rcx", "r11", "memory");
    return r;
}

static void put(const char *s)
{
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(1, 1, (long)s, (long)n);
}

static void putnum(long v)
{
    char buf[24];
    int i = 0;
    int neg = 0;
    if (v < 0) { neg = 1; v = -v; }
    if (v == 0) { put("0"); return; }
    while (v > 0) {
        buf[i++] = (char)('0' + (v % 10));
        v /= 10;
    }
    if (neg) put("-");
    while (i > 0) {
        i--;
        char c = buf[i];
        sys3(1, 1, (long)&c, 1);
    }
}

static void putlab(const char *lab, long v)
{
    put(lab);
    putnum(v);
    put("\n");
}

__attribute__((used)) void _start(void)
{
    long pid = sys3(39, 0, 0, 0);
    long pgrp = sys3(111, 0, 0, 0);
    long pgid0 = sys3(121, 0, 0, 0);
    putlab("jobctl: pid=", pid);
    putlab("jobctl: getpgrp=", pgrp);
    putlab("jobctl: getpgid(0)=", pgid0);

    // DSR (Fase 2 item 10): manda ESC[6n p/ stdout; o kernel injeta
    // a resposta ESC[{linha};{coluna}R no buffer de entrada (tty.rs).
    // Valida o caminho DSR de ponta a ponta no console serial.
    {
        const char q[4] = { 0x1b, '[', '6', 'n' };
        sys3(1, 1, (long)q, 4);
        // poll(fd=0, POLLIN, 1000ms): struct pollfd { fd, events, revents }.
        struct { int fd; short events; short revents; } pfd = { 0, 1, 0 };
        long pr = sys3(7, (long)&pfd, 1, 1000);
        putlab("dsr: poll=", pr);
        if (pr > 0) {
            char buf[16];
            long n = sys3(0, 0, (long)buf, 15);
            putlab("dsr: read=", n);
            put("dsr: bytes=");
            for (long i = 0; i < n; i++) {
                putnum((unsigned char)buf[i]);
                put(" ");
            }
            put("\n");
        }
    }

    // Imita o setjobctl(1) do ash ANTES de qualquer setpgid (o ash
    // faz o loop com o pgid herdado do pai): tcgetpgrp(0) -> compara
    // com getpgrp() -> killpg(0, SIGTTIN). No maximo 3 iteracoes.
    // Se o SIGTTIN parar o processo, o log para aqui (o pai tambem
    // para — o harness mata o QEMU depois).
    long r = 0;
    for (int i = 0; i < 3; i++) {
        int p = -99;
        r = sys3(16, 0, 0x540F, (long)&p);
        putlab("mimic: iter tcgetpgrp ret=", r);
        putlab("mimic: iter tcgetpgrp pgrp=", (long)p);
        long g = sys3(111, 0, 0, 0);
        putlab("mimic: iter getpgrp=", g);
        if (p == (int)g) {
            put("mimic: BREAK (tcgetpgrp == getpgrp)\n");
            break;
        }
        long kr = sys3(62, 0, 21, 0); // kill(0, SIGTTIN)
        putlab("mimic: kill(0,SIGTTIN) ret=", kr);
        put("mimic: apos kill (nao parou)\n");
    }

    // isatty(0): TCGETS no fd 0.
    char termios[60];
    r = sys3(16, 0, 0x5401, (long)termios);
    putlab("jobctl: ioctl(0,TCGETS)=", r);

    // open("/dev/tty", O_RDWR).
    long ttyfd = sys3(2, (long)"/dev/tty", 2, 0);
    putlab("jobctl: open(/dev/tty)=", ttyfd);

    // tcgetpgrp(0): TIOCGPGRP.
    int p = -99;
    r = sys3(16, 0, 0x540F, (long)&p);
    putlab("jobctl: tcgetpgrp(0) ret=", r);
    putlab("jobctl: tcgetpgrp(0) pgrp=", (long)p);

    // tcsetpgrp(0, getpgrp()): TIOCSPGRP.
    int pg = (int)pgrp;
    r = sys3(16, 0, 0x5410, (long)&pg);
    putlab("jobctl: tcsetpgrp(0,getpgrp) ret=", r);

    // setpgid(0,0) + getpgrp de novo (o que o ash faz antes do
    // xtcsetpgrp: setpgid(0, rootpid)).
    r = sys3(109, 0, 0, 0);
    putlab("jobctl: setpgid(0,0) ret=", r);
    pgrp = sys3(111, 0, 0, 0);
    putlab("jobctl: getpgrp apos setpgid=", pgrp);

    // tcgetpgrp + tcsetpgrp de novo, agora no proprio grupo.
    p = -99;
    r = sys3(16, 0, 0x540F, (long)&p);
    putlab("jobctl: tcgetpgrp(0) apos ret=", r);
    putlab("jobctl: tcgetpgrp(0) apos pgrp=", (long)p);
    pg = (int)pgrp;
    r = sys3(16, 0, 0x5410, (long)&pg);
    putlab("jobctl: tcsetpgrp(0,getpgrp) apos ret=", r);

    // TIOCSCTTY (0x540E) p/ comparar.
    r = sys3(16, 0, 0x540E, 0);
    putlab("jobctl: ioctl(0,TIOCSCTTY)=", r);

    put("jobctl: OK\n");
    sys3(231, 0, 0, 0);
    __builtin_unreachable();
}
