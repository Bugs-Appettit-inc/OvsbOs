// /bin/sndtest — teste do som AC97 (Fase 4 item 16).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   write=1, close=3, ioctl=16, exit_group=231, openat=257.
//
// Toca 2 s de seno a 440 Hz + 1 s a 880 Hz (48 kHz S16 stereo) no
// /dev/dsp, com um SYNC (dreno) entre os tons — o segundo tom
// exercita o restart do canal apos a parada. O tom e gerado por
// tabela de seno (1024 entradas, Taylor em double — sem libm) com
// acumulador de fase.
//
// Saida: stdout (no st, vai p/ a janela). Termina com
// "SNDTEST PASS bytes=<n>" (exit 0) ou "SNDTEST FAIL <passo>
// got=<n>" (exit 1). A prova de audio de verdade esta no host: o
// harness (tests/dbg-snd.py) grava o PCM do guest com o audiodev
// wav do QEMU e confere energia + frequencia (440 Hz e 880 Hz).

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
    putstr("SNDTEST FAIL ");
    putstr(step);
    putstr(" got=");
    putnum(got);
    putstr("\n");
    sys3(231, 1, 0, 0);
    for (;;) {}
}

// --- seno por tabela (1024 entradas, int16) ---

static short sintab[1024];

// sin(x) por serie de Taylor (5 termos, x em [0, pi/2]).
// Erro ~x^11/11! < 1e-7 — bem abaixo de 1 LSB (1/32768).
static double taylor_sin(double x) {
    double x2 = x * x;
    return x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0 * (1.0 - x2 / 110.0)))));
}

static void build_sintab(void) {
    // 1024 entradas, 0..2pi, com reducao p/ [0, pi/2] + espelho.
    for (int i = 0; i < 1024; i++) {
        double a = 6.28318530717958647692 * i / 1024.0;
        double x;
        int sign = 1;
        if (a < 1.57079632679489661923) {
            x = a;
        } else if (a < 3.14159265358979323846) {
            x = 3.14159265358979323846 - a;
        } else if (a < 4.71238898038468985769) {
            x = a - 3.14159265358979323846;
            sign = -1;
        } else {
            x = 6.28318530717958647692 - a;
            sign = -1;
        }
        sintab[i] = (short)(sign * taylor_sin(x) * 32767.0);
    }
}

#define RATE 48000
#define CHUNK_FRAMES 1024 // 4096 bytes por write (S16 stereo)
static unsigned char chunk[CHUNK_FRAMES * 4];

// Gera `frames` amostras do tom `freq` (fase continua em *phase)
// e escreve no fd em chunks de 4096 B. Devolve bytes escritos.
static long play_tone(long fd, unsigned freq, unsigned frames, unsigned long long *phase) {
    // passo de fase em unidades de tabela Q16: f * 1024 * 65536 / 48000
    unsigned long long step = ((unsigned long long)freq * 1024 * 65536) / RATE;
    unsigned long long ph = *phase;
    unsigned left = frames;
    long total = 0;
    while (left > 0) {
        unsigned n = left > CHUNK_FRAMES ? CHUNK_FRAMES : left;
        for (unsigned i = 0; i < n; i++) {
            short s = sintab[(ph >> 16) & 1023];
            // Amplitude 12000 (sem clip) nos dois canais.
            short v = (short)((s * 12000) / 32767);
            chunk[i * 4] = (unsigned char)(v & 0xFF);
            chunk[i * 4 + 1] = (unsigned char)((v >> 8) & 0xFF);
            chunk[i * 4 + 2] = (unsigned char)(v & 0xFF);
            chunk[i * 4 + 3] = (unsigned char)((v >> 8) & 0xFF);
            ph += step;
        }
        long w = sys3(1, fd, (long)chunk, (long)(n * 4));
        if (w != (long)(n * 4)) fail("write", w);
        total += w;
        left -= n;
    }
    *phase = ph;
    return total;
}

int run(void) {
    build_sintab();
    putstr("SNDTEST 440Hz 2s + 880Hz 1s 48kHz S16 stereo\n");
    // openat(AT_FDCWD, "/dev/dsp", O_WRONLY=1, 0)
    long fd = sys6(257, -100, (long)"/dev/dsp", 1, 0, 0, 0);
    if (fd < 0) fail("open", fd);
    // ioctl(fd, SNDCTL_DSP_SETFMT, &fmt) — AFMT_S16_LE = 0x10
    int fmt = 0x10;
    long r = sys3(16, fd, 0xC0045005, (long)&fmt);
    if (r != 0) fail("setfmt", r);
    int speed = 48000;
    r = sys3(16, fd, 0xC0045002, (long)&speed);
    if (r != 0) fail("speed", r);
    int ch = 2;
    r = sys3(16, fd, 0xC0045006, (long)&ch);
    if (r != 0) fail("channels", r);
    unsigned long long phase = 0;
    long total = 0;
    total += play_tone(fd, 440, 2 * RATE, &phase);
    // SYNC: drena o primeiro tom e para o canal (o segundo tom
    // restarta o canal — exercita o caminho de restart).
    r = sys3(16, fd, 0x5001, 0);
    if (r != 0) fail("sync1", r);
    total += play_tone(fd, 880, 1 * RATE, &phase);
    r = sys3(16, fd, 0x5001, 0);
    if (r != 0) fail("sync2", r);
    sys3(3, fd, 0, 0);
    putstr("SNDTEST PASS bytes=");
    putnum(total);
    putstr("\n");
    return 0;
}

// _start naked (padrao do nettest.c/ext2test.c): o compilador NAO
// pode emitir prologo aqui (o _start em C lia o RSP errado e o
// argv saia lixo — bug do item 12).
__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov %%rsp, %%rdi\n"
        "call run\n"
        "mov %%rax, %%rdi\n"
        "mov $231, %%rax\n"   // exit_group
        "syscall\n"
        "1: jmp 1b\n"
        ::: "memory"
    );
}
