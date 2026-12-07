// /bin/man — paginas de manual do OvsbOS-ORRA (Fase 7 item 32).
//
// Le paginas pre-formatadas em texto simples de /usr/share/man/man1/
// <nome>.1 (geradas no host com groff -man -Tascii + col -b, ou
// escritas a mao p/ o git e as ferramentas do ORRA). O `man` do
// BusyBox nao serve aqui: ele chama tbl/nroff/col, que nao existem
// no sistema.
//
// Uso: man <nome> | man 1 <nome>
// Pager (so quando a saida e um terminal): ESPACO = proxima pagina,
// ENTER = proxima linha, q = sair. Sem terminal, imprime tudo.
//
// ELF estatico, -nostdlib, syscalls Linux via `syscall`:
//   read=0, write=1, open=2, close=3, ioctl=16, exit_group=231.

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
    if (n) sys3(1, 1, (long)s, (long)n);
}

static void putn(const char *s, unsigned long n) {
    if (n) sys3(1, 1, (long)s, (long)n);
}

static int streq(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

// Buffer da pagina: paginas do groff tem 2-10 KB; 64 KB cobre com
// folga (tmux.1 e a maior, ~30 KB).
static char page[65536];

static long read_all(int fd) {
    long total = 0;
    while (total < (long)sizeof(page)) {
        long r = sys3(0, fd, (long)(page + total), (long)(sizeof(page) - total));
        if (r <= 0) break;
        total += r;
    }
    return total;
}

int main(int argc, char **argv) {
    const char *name = 0;
    if (argc == 2) {
        name = argv[1];
    } else if (argc == 3 && streq(argv[1], "1")) {
        name = argv[2];
    } else {
        putstr("uso: man <comando>\n");
        return 1;
    }
    // Sem '/' no nome (o caminho e fixo: /usr/share/man/man1/).
    for (const char *p = name; *p; p++) {
        if (*p == '/' || *p == '.') {
            putstr("man: nome invalido\n");
            return 1;
        }
    }
    char path[128];
    const char *pre = "/usr/share/man/man1/";
    unsigned long i = 0;
    while (pre[i]) { path[i] = pre[i]; i++; }
    unsigned long j = 0;
    while (name[j] && i < sizeof(path) - 3) { path[i++] = name[j++]; }
    path[i++] = '.';
    path[i++] = '1';
    path[i] = 0;

    long fd = sys3(2, (long)path, 0, 0);
    if (fd < 0) {
        putstr("man: sem pagina de manual para ");
        putstr(name);
        putstr("\n");
        return 1;
    }
    long len = read_all((int)fd);
    sys3(3, fd, 0, 0);
    if (len <= 0) {
        putstr("man: pagina vazia\n");
        return 1;
    }

    // E um terminal? TCGETS (0x5401) falha com ENOTTY se nao for.
    // O kernel devolve um termios falso mas plausivel p/ tty (ver
    // do_ioctl_linux); num pipe/arquivo, -25 (ENOTTY).
    char termios[64];
    long is_tty = sys3(16, 1, 0x5401, (long)termios);
    if (is_tty != 0) {
        putn(page, (unsigned long)len);
        return 0;
    }

    // Tamanho da janela (TIOCGWINSZ 0x5413): linhas por pagina.
    // O st poe o tamanho real no pty; fallback: 24 linhas.
    unsigned short ws[4] = {24, 80, 0, 0};
    if (sys3(16, 1, 0x5413, (long)ws) == 0 && ws[0] > 2)
        ; // ws[0] = linhas
    else
        ws[0] = 24;
    long page_lines = (long)ws[0] - 1; // 1 linha p/ o prompt
    if (page_lines < 5) page_lines = 5;

    // Pager: conta linhas; a cada page_lines, espera uma tecla.
    long pos = 0;
    long line = 0;
    while (pos < len) {
        long ls = pos;
        while (pos < len && page[pos] != '\n') pos++;
        if (pos < len) pos++; // inclui o \n
        putn(page + ls, (unsigned long)(pos - ls));
        line++;
        if (line >= page_lines && pos < len) {
            putstr("--Mais-- (espaco=pagina, enter=linha, q=sair) ");
            char key = 0;
            long r;
            // Le 1 byte do stdin (canonico no kernel: vem com \n).
            do {
                r = sys3(0, 0, (long)&key, 1);
            } while (r > 0 && key != 'q' && key != ' ' && key != '\n' && key != '\r');
            // Apaga o prompt (volta p/ o comeco da linha e limpa).
            putstr("\r                                       \r");
            if (r <= 0 || key == 'q')
                return 0;
            if (key == ' ' || key == '\r')
                line = 0;
            else
                line = page_lines - 1; // enter: so 1 linha a mais
        }
    }
    return 0;
}

// Entry: a stack inicial tem argc em (%rsp) e argv em rsp+8
// (layout Linux padrao, montado pelo carregador ELF do kernel).
// Chama main(argc, argv) e sai com o codigo de retorno.
__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov (%%rsp), %%rdi\n\t"
        "lea 8(%%rsp), %%rsi\n\t"
        "call main\n\t"
        "mov %%rax, %%rdi\n\t"
        "mov $231, %%rax\n\t"
        "syscall\n\t"
        "1: hlt\n\t"
        "jmp 1b\n\t"
        :
        :
        : "memory"
    );
}
