// /bin/addrtest — teste de isolamento de espacos de endereco (Fase 1 do roadmap).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   write=1, mmap=9, munmap=11, fork=57, wait4=61, exit_group=231.
//
// Teste 1 (isolamento): mmap anonimo de 1 pagina — o VA e o MESMO nos
// dois processos apos o fork (a arena e por processo, mas o VA alocado
// e o mesmo). O pai escreve 0xAAAA no VA, o filho escreve 0xBBBB no
// MESMO VA; cada um le de volta e imprime. Se os espacos fossem
// compartilhados (como antes), o pai leria 0xBBBB (FAIL).
//
// Teste 2 (falta de usuario): o filho faz NULL-deref (leitura de
// *(char*)0). O kernel deve mata-lo com 139 (128+SIGSEGV) SEM travar
// o sistema: o pai sobrevive, o wait4 devolve status 139<<8 e o pai
// imprime PASS. Antes da Fase 1, um NULL-deref travava o sistema
// inteiro (isr_default: cli; hlt).
//
// Saida: stdout (no st, vai p/ a janela; no shell serial, vai p/ o log).
// O kernel tambem loga "SEGFAULT: processo morto (139)" no serial.

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    // Args 4-6 do Linux x86-64 vao em r10/r8/r9 (o `syscall` destroi
    // rcx/r11; rdi/rsi/rdx sao os args 1-3). Sem as variaveis de
    // registrador, o compilador poria a4-a6 em registradores quaisquer
    // e o kernel leria lixo.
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

static void puthex(unsigned long v) {
    char buf[20];
    const char *dig = "0123456789abcdef";
    buf[0] = '0'; buf[1] = 'x';
    for (int i = 0; i < 16; i++)
        buf[2 + i] = dig[(v >> (60 - 4 * i)) & 0xf];
    buf[18] = '\n'; buf[19] = 0;
    putstr(buf);
}

static void putnum(long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { putstr("0\n"); return; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i++] = '\n'; buf[i] = 0;
    putstr(buf);
}

__attribute__((used)) void _start(void) {
    putstr("addrtest: inicio (isolamento de espacos de endereco)\n");

    // mmap anonimo: addr=0, len=4096, prot=RW(3), flags=PRIVATE|ANON(0x22),
    // fd=-1, off=0.
    long page = sys6(9, 0, 4096, 3, 0x22, -1, 0);
    if (page <= 0) {
        putstr("addrtest: FAIL mmap retornou ");
        puthex((unsigned long)page);
        sys3(231, 1, 0, 0);
    }
    putstr("addrtest: pagina mapeada em ");
    puthex((unsigned long)page);

    // --- Teste 1: isolamento ---
    volatile unsigned int *slot = (volatile unsigned int *)page;
    *slot = 0xAAAA;
    long pid = sys3(57, 0, 0, 0); // fork
    if (pid == 0) {
        // Filho: escreve OUTRO valor no MESMO VA e le de volta.
        *slot = 0xBBBB;
        unsigned int seen = *slot;
        putstr("addrtest: filho ve ");
        puthex(seen);
        if (seen == 0xBBBB)
            putstr("addrtest: filho OK (viu o proprio valor)\n");
        else
            putstr("addrtest: filho FAIL (nao viu o proprio valor)\n");
        sys3(231, 0, 0, 0); // exit_group(0)
    }
    // Pai: espera o filho e le o slot DEPOIS do filho escrever.
    int status = 0;
    sys6(61, pid, (long)&status, 0, 0, 0, 0); // wait4
    unsigned int seen = *slot;
    putstr("addrtest: pai ve ");
    puthex(seen);
    if (seen == 0xAAAA)
        putstr("addrtest: TESTE1 PASS (pai nao viu a escrita do filho)\n");
    else
        putstr("addrtest: TESTE1 FAIL (pai viu a escrita do filho!)\n");

    // --- Teste 2: NULL-deref mata so o filho ---
    long pid2 = sys3(57, 0, 0, 0); // fork
    if (pid2 == 0) {
        putstr("addrtest: filho2 vai dar NULL-deref...\n");
        volatile char c = *(volatile char *)0; // page fault em Ring 3
        (void)c;
        putstr("addrtest: filho2 SOBREVIVEU ao NULL-deref (FAIL)\n");
        sys3(231, 1, 0, 0);
    }
    int status2 = 0;
    sys6(61, pid2, (long)&status2, 0, 0, 0, 0); // wait4
    putstr("addrtest: status do filho2 = ");
    putnum(status2);
    if (status2 == (139 << 8))
        putstr("addrtest: TESTE2 PASS (filho morto com 139, pai vivo)\n");
    else
        putstr("addrtest: TESTE2 FAIL (status inesperado)\n");

    putstr("addrtest: fim\n");
    sys3(231, 0, 0, 0);
    __builtin_unreachable();
}
