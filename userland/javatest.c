// javatest.c — teste dos bloqueadores do Minecraft 1.7.10 no OvsbK.
// Roda como PID 1 (substitui o init.elf no scratch) e imprime no serial
// (fd 1). ELF estatico, -nostdlib, syscalls Linux via `syscall`
// (padrao do linux-hello.c). Sem libc, sem heap: so buffers estaticos.
//
// Testes (docs/minecraft-1.7.10-investigacao.md):
//   T1 FPU/SSE por processo (bloqueador 4): pai e filho com padroes XMM
//      diferentes; 200 sched_yield + syscalls no meio (T1a) e busy-loop
//      de ~2 s sem syscall, so preempcao por timer (T1b). Se os XMM
//      sobreviverem, o save/restore do escalonador basta.
//   T2 munmap parcial do meio (bloqueador 5): mmap 4 paginas, munmap
//      das 2 do meio, verifica cabeca e cauda intactas.
//   T3 munmap parcial da cauda: mmap 4 paginas, munmap da ultima,
//      verifica as 3 primeiras.
//   T4 mmap grande (bloqueador 2): mmap 256 MB — esperado ENOMEM hoje
//      (arena 48 MB); documenta o bloqueador.
//   T5 regressao: munmap do bloco inteiro continua funcionando.
//
// No kernel SEM os fixes, o esperado e: T1 FAIL (XMM corrompido na
// troca), T2 mata o filho com SIGSEGV (o munmap parcial liberava o
// bloco inteiro), T4 ENOMEM. Com os fixes: tudo PASS, menos T4.

static long sys0(long n) {
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n) : "rcx", "r11", "memory");
    return r;
}
static long sys1(long n, long a1) {
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a1) : "rcx", "r11", "memory");
    return r;
}
static long sys2(long n, long a1, long a2) {
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a1), "S"(a2) : "rcx", "r11", "memory");
    return r;
}
static long sys3(long n, long a1, long a2, long a3) {
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a1), "S"(a2), "d"(a3) : "rcx", "r11", "memory");
    return r;
}
static long sys4(long n, long a1, long a2, long a3, long a4) {
    register long r10 __asm__("r10") = a4;
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a1), "S"(a2), "d"(a3), "r"(r10) : "rcx", "r11", "memory");
    return r;
}
static long sys6(long n, long a1, long a2, long a3, long a4, long a5, long a6) {
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a1), "S"(a2), "d"(a3), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
    return r;
}

// write=1, mmap=9, munmap=11, sched_yield=24, getpid=39, fork=57,
// wait4=61, exit_group=231.
static void put(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(1, 1, (long)s, (long)n);
}
static void putnum(long v) {
    char b[24];
    int i = 0, neg = 0;
    unsigned long u;
    if (v < 0) { neg = 1; u = (unsigned long)(-v); } else u = (unsigned long)v;
    if (u == 0) b[i++] = '0';
    else { while (u) { b[i++] = (char)('0' + u % 10); u /= 10; } }
    if (neg) put("-");
    while (i > 0) { i--; char c = b[i]; sys3(1, 1, (long)&c, 1); }
}
static void puthex(unsigned long v) {
    static const char *h = "0123456789abcdef";
    char b[16];
    int i;
    put("0x");
    for (i = 15; i >= 0; i--) b[15 - i] = h[(v >> (i * 4)) & 0xf];
    sys3(1, 1, (long)b, 16);
}

// ---- FPU ----
static unsigned char patA[256];
static unsigned char patB[256];
static unsigned char xbuf[256];

static void fill_pats(void) {
    int i;
    for (i = 0; i < 256; i++) {
        patA[i] = (unsigned char)((i * 7 + 0xA5) & 0xff);
        patB[i] = (unsigned char)((i * 11 + 0x3C) & 0xff);
    }
}

// Carrega xmm0-15 com 16 blocos de 16 bytes de p.
static void xmm_set(const unsigned char *p) {
    __asm__ volatile(
        "movups 0(%0), %%xmm0\n\t"   "movups 16(%0), %%xmm1\n\t"
        "movups 32(%0), %%xmm2\n\t"  "movups 48(%0), %%xmm3\n\t"
        "movups 64(%0), %%xmm4\n\t"  "movups 80(%0), %%xmm5\n\t"
        "movups 96(%0), %%xmm6\n\t"  "movups 112(%0), %%xmm7\n\t"
        "movups 128(%0), %%xmm8\n\t" "movups 144(%0), %%xmm9\n\t"
        "movups 160(%0), %%xmm10\n\t" "movups 176(%0), %%xmm11\n\t"
        "movups 192(%0), %%xmm12\n\t" "movups 208(%0), %%xmm13\n\t"
        "movups 224(%0), %%xmm14\n\t" "movups 240(%0), %%xmm15\n\t"
        : : "r"(p) : "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5",
            "xmm6", "xmm7", "xmm8", "xmm9", "xmm10", "xmm11", "xmm12",
            "xmm13", "xmm14", "xmm15", "memory");
}

// Descarrega xmm0-15 em xbuf e compara com p. 0 = iguais.
static int xmm_check(const unsigned char *p) {
    int i;
    __asm__ volatile(
        "movups %%xmm0, 0(%0)\n\t"   "movups %%xmm1, 16(%0)\n\t"
        "movups %%xmm2, 32(%0)\n\t"  "movups %%xmm3, 48(%0)\n\t"
        "movups %%xmm4, 64(%0)\n\t"  "movups %%xmm5, 80(%0)\n\t"
        "movups %%xmm6, 96(%0)\n\t"  "movups %%xmm7, 112(%0)\n\t"
        "movups %%xmm8, 128(%0)\n\t" "movups %%xmm9, 144(%0)\n\t"
        "movups %%xmm10, 160(%0)\n\t" "movups %%xmm11, 176(%0)\n\t"
        "movups %%xmm12, 192(%0)\n\t" "movups %%xmm13, 208(%0)\n\t"
        "movups %%xmm14, 224(%0)\n\t" "movups %%xmm15, 240(%0)\n\t"
        : : "r"(xbuf) : "memory");
    for (i = 0; i < 256; i++) if (xbuf[i] != p[i]) return i + 1;
    return 0;
}

static unsigned mxcsr(void) {
    unsigned v = 0;
    __asm__ volatile("stmxcsr %0" : "=m"(v));
    return v;
}

// 200 sched_yield (cada um e syscall + troca de contexto).
static void yield_loop(void) {
    __asm__ volatile(
        "mov $200, %%rbx\n\t"
        "1:\n\t"
        "mov $24, %%rax\n\t"
        "syscall\n\t"
        "dec %%rbx\n\t"
        "jnz 1b\n\t"
        : : : "rax", "rbx", "rcx", "r11", "memory");
}

// Busy-loop sem syscall (~2 s sob TCG): so preempcao por timer.
static void busy_loop(void) {
    __asm__ volatile(
        "mov $200000000, %%rbx\n\t"
        "1:\n\t"
        "dec %%rbx\n\t"
        "jnz 1b\n\t"
        : : : "rbx", "memory");
}

// ---- mmap/munmap ----
static long do_mmap(unsigned long len) {
    return sys6(9, 0, (long)len, 3, 0x22, -1, 0); // PROT_RW, MAP_PRIVATE|MAP_ANON
}
static long do_munmap(unsigned long addr, unsigned long len) {
    return sys2(11, (long)addr, (long)len);
}
static void fill_page(unsigned char *p, unsigned char v) {
    unsigned long i;
    for (i = 0; i < 4096; i++) p[i] = v;
}
static int check_page(unsigned char *p, unsigned char v) {
    unsigned long i;
    for (i = 0; i < 4096; i++) if (p[i] != v) return (int)i + 1;
    return 0;
}

// T2: munmap do meio. Roda no filho (morre com SIGSEGV no kernel velho).
static int test_munmap_middle(void) {
    unsigned char *b = (unsigned char *)do_mmap(16384);
    long r;
    if ((long)b < 0) { put("T2 mmap FAIL "); putnum((long)b); put("\n"); return 1; }
    fill_page(b, 0x11); fill_page(b + 4096, 0x22);
    fill_page(b + 8192, 0x33); fill_page(b + 12288, 0x44);
    r = do_munmap((unsigned long)b + 4096, 8192);
    if (r != 0) { put("T2 munmap ret="); putnum(r); put(" FAIL\n"); return 1; }
    if (check_page(b, 0x11)) { put("T2 cabeca corrompida FAIL\n"); return 1; }
    if (check_page(b + 12288, 0x44)) { put("T2 cauda corrompida FAIL\n"); return 1; }
    // Libera o resto e confirma que o VA volta a ser reusavel.
    if (do_munmap((unsigned long)b, 4096) != 0) { put("T2 munmap cabeca FAIL\n"); return 1; }
    if (do_munmap((unsigned long)b + 12288, 4096) != 0) { put("T2 munmap cauda FAIL\n"); return 1; }
    if ((long)do_mmap(16384) < 0) { put("T2 remap FAIL\n"); return 1; }
    put("T2 munmap-meio PASS\n");
    return 0;
}

// T2b: munmap parcial DA CABECA (o caso que discrimina o bug velho:
// no kernel sem o fix, munmap(base, 4096) liberava o BLOCO INTEIRO e
// a leitura da pagina 1 faultava com SIGSEGV — o filho morria).
static int test_munmap_head(void) {
    unsigned char *b = (unsigned char *)do_mmap(16384);
    if ((long)b < 0) { put("T2b mmap FAIL\n"); return 1; }
    fill_page(b, 0x21); fill_page(b + 4096, 0x22);
    fill_page(b + 8192, 0x23); fill_page(b + 12288, 0x24);
    if (do_munmap((unsigned long)b, 4096) != 0) { put("T2b munmap FAIL\n"); return 1; }
    if (check_page(b + 4096, 0x22) || check_page(b + 8192, 0x23) || check_page(b + 12288, 0x24)) {
        put("T2b paginas restantes corrompidas FAIL\n");
        return 1;
    }
    if (do_munmap((unsigned long)b + 4096, 12288) != 0) { put("T2b munmap resto FAIL\n"); return 1; }
    put("T2b munmap-cabeca PASS\n");
    return 0;
}

// T3b: munmap parcial da cabeca (3 paginas), sobra a ultima.
static int test_munmap_head3(void) {
    unsigned char *b = (unsigned char *)do_mmap(16384);
    if ((long)b < 0) { put("T3b mmap FAIL\n"); return 1; }
    fill_page(b, 0x31); fill_page(b + 4096, 0x32);
    fill_page(b + 8192, 0x33); fill_page(b + 12288, 0x34);
    if (do_munmap((unsigned long)b, 12288) != 0) { put("T3b munmap FAIL\n"); return 1; }
    if (check_page(b + 12288, 0x34)) { put("T3b ultima pagina corrompida FAIL\n"); return 1; }
    if (do_munmap((unsigned long)b + 12288, 4096) != 0) { put("T3b munmap resto FAIL\n"); return 1; }
    put("T3b munmap-cabeca-3 PASS\n");
    return 0;
}

// T3: munmap da cauda.
static int test_munmap_tail(void) {
    unsigned char *b = (unsigned char *)do_mmap(16384);
    if ((long)b < 0) { put("T3 mmap FAIL\n"); return 1; }
    fill_page(b, 0x51); fill_page(b + 4096, 0x52);
    fill_page(b + 8192, 0x53); fill_page(b + 12288, 0x54);
    if (do_munmap((unsigned long)b + 12288, 4096) != 0) { put("T3 munmap FAIL\n"); return 1; }
    if (check_page(b, 0x51) || check_page(b + 4096, 0x52) || check_page(b + 8192, 0x53)) {
        put("T3 paginas restantes corrompidas FAIL\n");
        return 1;
    }
    if (do_munmap((unsigned long)b, 12288) != 0) { put("T3 munmap resto FAIL\n"); return 1; }
    put("T3 munmap-cauda PASS\n");
    return 0;
}

// T5: munmap do bloco inteiro (regressao).
static int test_munmap_whole(void) {
    unsigned char *b = (unsigned char *)do_mmap(8192);
    if ((long)b < 0) { put("T5 mmap FAIL\n"); return 1; }
    fill_page(b, 0x71); fill_page(b + 4096, 0x72);
    if (do_munmap((unsigned long)b, 8192) != 0) { put("T5 munmap FAIL\n"); return 1; }
    if ((long)do_mmap(8192) < 0) { put("T5 remap FAIL\n"); return 1; }
    put("T5 munmap-inteiro PASS\n");
    return 0;
}

// T4: sonda da arena (esperado ENOMEM ate o fix da arena).
static void test_big_mmap(void) {
    long r = do_mmap(256UL * 1024 * 1024);
    if (r == -12) { put("T4 mmap-256M ENOMEM (arena 48MB — bloqueador 2)\n"); return; }
    if (r < 0) { put("T4 mmap-256M err="); putnum(r); put("\n"); return; }
    // Deu?! Toca a primeira e a ultima pagina.
    { unsigned char *b = (unsigned char *)r;
      b[0] = 0xAA; b[256UL * 1024 * 1024 - 1] = 0xBB;
      if (b[0] == 0xAA && b[256UL * 1024 * 1024 - 1] == 0xBB)
          put("T4 mmap-256M PASS (arena grande OK!)\n");
      else put("T4 mmap-256M FAIL (leitura nao bate)\n"); }
}

__attribute__((used)) void _start(void) {
    long pid, f, status = 0;
    int bad;
    fill_pats();
    put("JAVATEST inicio pid=");
    pid = sys0(39);
    putnum(pid);
    put(" mxcsr=");
    puthex(mxcsr());
    put(" (esperado 0x1f80)\n");

    // T2+T3+T5+T4 no filho: se o munmap parcial matar o filho, o pai
    // sobrevive e relata o status.
    f = sys0(57); // fork
    if (f == 0) {
        int rc = 0;
        rc |= test_munmap_middle();
        rc |= test_munmap_head();
        rc |= test_munmap_head3();
        rc |= test_munmap_tail();
        rc |= test_munmap_whole();
        test_big_mmap();
        put("JAVATEST filho-munmap fim rc=");
        putnum(rc);
        put("\n");
        sys1(231, rc);
        __builtin_unreachable();
    }
    sys4(61, f, (long)&status, 0, 0); // wait4
    put("JAVATEST filho-munmap status=");
    putnum(status);
    put("\n");

    // T1a: pai com patA, filho com patB, 200 yields cada.
    f = sys0(57);
    if (f == 0) {
        xmm_set(patB);
        yield_loop();
        bad = xmm_check(patB);
        if (bad) { put("T1a filho FPU FAIL off="); putnum(bad); put("\n"); sys1(231, 1); }
        put("T1a filho FPU PASS (200 yields, patB intacto)\n");
        sys1(231, 0);
        __builtin_unreachable();
    }
    xmm_set(patA);
    yield_loop();
    bad = xmm_check(patA);
    if (bad) { put("T1a pai FPU FAIL off="); putnum(bad); put("\n"); }
    else put("T1a pai FPU PASS (200 yields, patA intacto)\n");
    sys4(61, f, (long)&status, 0, 0);
    put("JAVATEST filho-fpu status=");
    putnum(status);
    put("\n");

    // T1b: preempcao pura (sem syscall entre set e check).
    xmm_set(patA);
    busy_loop();
    bad = xmm_check(patA);
    if (bad) { put("T1b FPU FAIL off="); putnum(bad); put("\n"); }
    else put("T1b FPU PASS (preempcao por timer, patA intacto)\n");

    put("JAVATEST DONE\n");
    for (;;) sys0(24); // cede a CPU ate o QEMU morrer por timeout
    __builtin_unreachable();
}
