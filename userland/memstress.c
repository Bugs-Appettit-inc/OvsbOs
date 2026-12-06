// /bin/memstress — teste de estresse de memoria (Fase 1 do roadmap,
// item 4: vazamento de brk + reaper do espaco de endereco).
// Roda N filhos (padrao 100, ou argv[1]): cada filho cresce o brk em
// passos de 64 KB ate +2 MB (tocando uma pagina por passo — e o caminho
// que vazava frames no do_brk antigo, que remapeava com map_anon por
// cima de paginas ja mapeadas), faz um mmap anonimo de 1 MB (toca as
// paginas), desfaz tudo e sai 0. O pai espera cada filho (wait4) e
// imprime o progresso. No fim: "MEMSTRESS-DONE n=N fails=F".
// Sem o reaper, cada filho vazava o espaco inteiro (stack 8 MB + brk
// 4 MB + segmentos + arena); sem o fix do do_brk, cada crescimento
// vazava os frames das paginas tocadas. O teste do harness compara os
// frames livres do kernel antes e depois (linhas [REAPER] no serial):
// com os fixes, a contagem volta a linha de base.
// ELF estatico, -nostdlib, syscalls Linux (write=1, brk=12, mmap=9,
// munmap=11, fork=57, wait4=61, exit_group=231).

static long sys1(long num, long a1) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    long r;
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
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

static long atoi_simple(const char *s) {
    long v = 0;
    while (*s >= '0' && *s <= '9') { v = v * 10 + (*s - '0'); s++; }
    return v;
}

// Toca um byte por pagina da faixa [base, base+len).
static void touch_pages(char *base, long len) {
    long off = 0;
    while (off < len) {
        base[off] = (char)(off >> 12);
        off += 4096;
    }
}

// Trabalho do filho: cresce o brk, mmap, desfaz, sai. Retorna 0 ou 1.
static int child_work(void) {
    long base = sys1(12, 0); // brk(0) = fim atual do heap
    if (base <= 0)
        return 1;
    // Cresce o heap em passos de 64 KB ate +2 MB, tocando as paginas.
    long target = base;
    int step = 0;
    while (step < 32) {
        target += 65536;
        long r = sys1(12, target);
        if (r != target)
            return 2;
        touch_pages((char *)(target - 65536), 65536);
        step++;
    }
    // Encolhe de volta (o heap fica so com 1 pagina).
    if (sys1(12, base + 4096) != base + 4096)
        return 3;
    // mmap anonimo de 1 MB, toca, munmap.
    long va = sys6(9, 0, 1024 * 1024, 3, 0x22, -1, 0); // mmap
    if (va <= 0)
        return 4;
    touch_pages((char *)va, 1024 * 1024);
    if (sys3(11, va, 1024 * 1024, 0) != 0) // munmap
        return 5;
    return 0;
}

// _start naked (padrao do printargv.c): o _start em C emitia prologo
// antes de ler o RSP e argc vinha 0 — o argv[1] (n) nunca era lido e
// o memstress sempre rodava com n=100. O RSP de entrada vem em rdi.
__attribute__((used)) static void run(long rsp) {
    // argv na stack: [rsp]=argc, [rsp+8]=argv[0], [rsp+16]=argv[1]...
    long argc = *(long *)rsp;
    char **argv = (char **)(rsp + 8);
    long n = 100;
    if (argc >= 2 && argv[1] != 0)
        n = atoi_simple(argv[1]);
    if (n <= 0 || n > 10000)
        n = 100;
    putstr("MEMSTRESS-START n=");
    putnum(n);
    putstr("\n");
    long fails = 0;
    long i = 0;
    while (i < n) {
        long pid = sys3(57, 0, 0, 0); // fork
        if (pid < 0) {
            putstr("MEMSTRESS-FAIL fork err=");
            putnum(pid);
            putstr("\n");
            fails++;
            i++;
            continue;
        }
        if (pid == 0) {
            int rc = child_work();
            sys3(231, rc, 0, 0); // exit_group(rc)
            __builtin_unreachable();
        }
        long status = 0;
        long w = sys6(61, pid, (long)&status, 0, 0, 0, 0); // wait4
        if (w != pid || ((status >> 8) & 0xff) != 0) {
            putstr("MEMSTRESS-FAIL filho i=");
            putnum(i);
            putstr(" wait4=");
            putnum(w);
            putstr(" status=");
            putnum(status);
            putstr("\n");
            fails++;
        }
        i++;
        if (i % 25 == 0) {
            putstr("MEMSTRESS ");
            putnum(i);
            putstr("/");
            putnum(n);
            putstr("\n");
        }
    }
    putstr("MEMSTRESS-DONE n=");
    putnum(n);
    putstr(" fails=");
    putnum(fails);
    putstr("\n");
    sys3(231, fails == 0 ? 0 : 1, 0, 0);
    __builtin_unreachable();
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
