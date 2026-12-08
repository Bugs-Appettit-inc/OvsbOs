// OvsbOS Shell (Fase 5) — userland em Ring 3, binário estático, -nostdlib.
//
// Contrato com o kernel (syscalls nativas via int 0x80):
//   exit=1, write=2, read=3, open=4, mmap=5, ioctl=6, close=7,
//   connect=12, poll=13, memfd_create=14, munmap=16, yield=17,
//   fcntl=18, brk=19, waitpid=20, fork=21, execve=22, getpid=23.
// Framebuffer via open("/dev/fb0") + mmap + ioctl(FB_FLUSH).
// Teclado via read(0) (o kernel bloqueia com yield ate haver tecla).
//
// Comandos: help, version, fbtest, mouse, hello, linux, x11, fork, exit.
// O shell e carregado do initramfs pelo carregador ELF do kernel
// (src/compat/linux/elf.rs) e lancado por `execve` — nao e linkado
// no kernel como na Fase 3 (user_test) nem no Redondo (entry points).

#include <stddef.h>
#include <stdint.h>

#include "font8x8.h"

/* --- syscalls nativas (int 0x80) --- */
#define SYS_EXIT 1
#define SYS_WRITE 2
#define SYS_READ 3
#define SYS_OPEN 4
#define SYS_MMAP 5
#define SYS_IOCTL 6
#define SYS_CLOSE 7
#define SYS_CONNECT 12
#define SYS_POLL 13
#define SYS_MEMFD_CREATE 14
#define SYS_MUNMAP 16
#define SYS_YIELD 17
#define SYS_FCNTL 18
#define SYS_BRK 19
#define SYS_WAITPID 20
#define SYS_FORK 21
#define SYS_EXECVE 22
#define SYS_GETPID 23
#define SYS_KILL 31 // Fase 6 item 28: kill nativo (sinais p/ o PID 1)
#define FB_FLUSH 0x4601
#define FB_INFO 0x4600
#define FB_OWNER_QUERY 0x460A // pid do dono do display (0 = livre)
#define PROT_READ 1
#define PROT_WRITE 2
#define MAP_SHARED 1

#define FB_WIDTH 1280
#define FB_HEIGHT 800

typedef struct {
    uint64_t addr;
    uint32_t width;
    uint32_t height;
    uint32_t pitch;
    uint32_t size;
    uint32_t reserved;
} fb_info_t;

static long syscall3(long number, long arg1, long arg2, long arg3) {
    long result;
    __asm__ volatile (
        "int $0x80"
        : "=a"(result)
        : "a"(number), "D"(arg1), "S"(arg2), "d"(arg3)
        : "rcx", "r11", "memory"
    );
    return result;
}

static long syscall6(long number, long arg1, long arg2, long arg3,
                     long arg4, long arg5, long arg6) {
    long result;
    register long r10 __asm__("r10") = arg4;
    register long r8 __asm__("r8") = arg5;
    register long r9 __asm__("r9") = arg6;
    __asm__ volatile (
        "int $0x80"
        : "=a"(result)
        : "a"(number), "D"(arg1), "S"(arg2), "d"(arg3),
          "r"(r10), "r"(r8), "r"(r9)
        : "rcx", "r11", "memory"
    );
    return result;
}

static long sys_write(int fd, const void *buf, size_t count) {
    return syscall3(SYS_WRITE, fd, (long)buf, (long)count);
}
static long sys_read(int fd, void *buf, size_t count) {
    return syscall3(SYS_READ, fd, (long)buf, (long)count);
}
static long sys_open(const char *path) { return syscall3(SYS_OPEN, (long)path, 0, 0); }
__attribute__((unused)) static long sys_close(int fd) { return syscall3(SYS_CLOSE, fd, 0, 0); }
static long sys_ioctl(int fd, long cmd, void *arg) {
    return syscall3(SYS_IOCTL, fd, cmd, (long)arg);
}
static long sys_mmap(void *addr, size_t len, int prot, int flags, int fd, long off) {
    return syscall6(SYS_MMAP, (long)addr, (long)len, prot, flags, fd, off);
}
static long sys_yield(void) { return syscall3(SYS_YIELD, 0, 0, 0); }
static long sys_fork(void) { return syscall3(SYS_FORK, 0, 0, 0); }
static long sys_waitpid(long pid, int *status) {
    return syscall3(SYS_WAITPID, pid, (long)status, 0);
}
static long sys_waitpid_nb(long pid, int *status) {
    return syscall3(SYS_WAITPID, pid, (long)status, 1); // WNOHANG
}
static long sys_kill(long pid, long sig) {
    return syscall3(SYS_KILL, pid, sig, 0);
}
/* Linux ABI (syscall) p/ openat: o open nativo so conhece os /dev e
   arquivos do initramfs (do_open no kernel) — nao resolve /tmp
   (tmpfs). O flag /tmp/.desktop-up e um arquivo tmpfs, entao o shell
   o consulta pelo openat Linux (257), igual aos programas de teste
   (usbtest.c). O fd aberto pelo Linux fecha pelo close nativo (a
   tabela de fds e por processo, independente da ABI). */
#define LINUX_OPENAT 257
#define LINUX_AT_FDCWD (-100)
static long sys_linux3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}
/* O desktop esta no ar? (o /bin/xstart cria /tmp/.desktop-up quando
   o X sobe e remove quando o X morre.) */
static int desktop_up(void) {
    long fd = sys_linux3(LINUX_OPENAT, LINUX_AT_FDCWD, (long)"/tmp/.desktop-up", 0);
    if (fd < 0) return 0;
    sys_close((int)fd);
    return 1;
}
/* Dono do display segundo o kernel (ioctl FB_OWNER_QUERY em
   /dev/fb0, caminho nativo): pid do X, ou 0 se livre. O open de
   /dev/fb0 nao e barrado pela reivindicacao, entao a pergunta
   funciona com o desktop no ar ou sem ele. Devolve < 0 se o ioctl
   falhar (kernel sem o ioctl). */
static long display_owner(void) {
    long fd = sys_open("/dev/fb0");
    if (fd < 0) return -1;
    long owner = sys_ioctl((int)fd, FB_OWNER_QUERY, NULL);
    sys_close((int)fd);
    return owner;
}
/* O display esta reivindicado pelo X? Pergunta ao kernel (o dono
   de verdade) em vez do flag /tmp/.desktop-up — o flag tem corrida
   no restart do X: o X ja reivindicou e o flag ainda nao existe (o
   `gb` rodava o /bin/gb no fb e o kernel barrava o mmap com EBUSY),
   ou o flag ainda existe e o X ja morreu (o `gb` rodava o gbx sem
   X). Em falha do ioctl (kernel antigo), cai de volta p/ o flag. */
static int display_claimed(void) {
    long owner = display_owner();
    if (owner >= 0) return owner != 0;
    return desktop_up();
}
/* Reapa zumbis sem bloquear (ex.: o supervisor xstart, filho do
   shell, quando o X morre). Fecha o debito dos "zumbis orfaos nao
   reapados" p/ os filhos do proprio shell. */
static void reap_zombies(void) {
    for (;;) {
        int status = 0;
        long r = sys_waitpid_nb(-1, &status);
        if (r <= 0) break;
    }
}
// Ambiente padrao passado no execve (2026-12-04): o shell executava
// com envp=NULL, entao o X nao tinha PATH e o `sh` do Popen nao
// achava o `xkbcomp` (exit 127, "Failed to compile keymap"). Com
// PATH=/bin o Popen acha o xkbcomp em /bin/xkbcomp.
static char *default_envp[] = {
    "PATH=/bin:/usr/bin:/home/bin",
    "HOME=/",
    "TERM=linux",
    NULL
};
// Ambiente p/ clientes X (openbox/st): igual ao default + DISPLAY.
// HOME=/tmp: o openbox usa $HOME/.cache/openbox; com HOME=/ ele
// tentava /.cache/openbox (FS somente-leitura) e falhava.
static char *x_envp[] = {
    "PATH=/bin:/usr/bin:/home/bin",
    "HOME=/tmp",
    "TERM=linux",
    "DISPLAY=:0",
    NULL
};
static long sys_execve(const char *path, char *const *argv) {
    return syscall3(SYS_EXECVE, (long)path, (long)argv, (long)default_envp);
}
static long sys_execve_env(const char *path, char *const *argv, char *const *envp) {
    return syscall3(SYS_EXECVE, (long)path, (long)argv, (long)envp);
}
// Espera aproximada cedendo a CPU (o kernel nao tem relogio real:
// nanosleep retorna 0). Cada yield e uma troca de contexto; ~200k
// yields ~= alguns segundos (o X leva ~5 s p/ subir e compilar o
// keymap). Nao e preciso — so p/ sequenciar o desktop.
static void sleep_yield(long n) {
    for (long i = 0; i < n; i++) sys_yield();
}
static _Noreturn void sys_exit(int code) {
    syscall3(SYS_EXIT, code, 0, 0);
    __builtin_unreachable();
}

static size_t strlen_(const char *s) {
    size_t n = 0;
    while (s[n]) n++;
    return n;
}
static void print(const char *s) { sys_write(1, s, strlen_(s)); }

static int streq(const char *a, const char *b) {
    size_t i = 0;
    while (a[i] && b[i]) { if (a[i] != b[i]) return 0; i++; }
    return a[i] == b[i];
}
static int starts_with_word(const char *line, const char *word) {
    size_t i = 0;
    while (word[i]) { if (line[i] != word[i]) return 0; i++; }
    return line[i] == 0 || line[i] == ' ';
}

/* --- framebuffer --- */
static fb_info_t g_fb;
static int g_fb_ready;
static int g_fb_fd = -1;
static int is_dirty = 0;
static int g_cursor_x = 12;
static int g_cursor_y = 44;
/* VT (2026-12-05): enquanto o X e dono da tela, o console de fb fica
   SUSPENSO — igual ao fbcon suspenso no VT grafico do Linux. O shell
   (ring 3, pid 4) escrevia direto no /dev/fb0 por cima do X: o prompt
   "ovsb#" aparecia sobre o papel de parede e qualquer eco caia sobre
   o desktop. Com o flag ligado, nenhuma funcao de fb desenha nada;
   no ring 0 fica so o importante (kernel, drivers, syscalls). O flag
   e ligado no fim do `xstart` e desligado quando o shell acorda do
   estacionamento (o X morreu e liberou o grab do teclado). */
static int g_fb_suspended = 0;
/* Tecla que acordou o shell do estacionamento (primeiro char da
   proxima linha, p/ nao ser engolida). -1 = nenhuma. */
static int g_wake_c = -1;

/* --- TTY raw (eco ao digitar, 2026-12-05) ---
   O read(0) canonico do kernel nao ecoa o que e digitado: o usuario
   digitava e nada aparecia na tela ate o Enter (o shell so desenhava
   a linha completa depois do read voltar). Para ecoar ao digitar, o
   shell le byte a byte em modo raw (ICANON e ECHO limpos) e desenha
   cada caractere com fb_print_char. TCGETS/TCSETS via ioctl nativo
   (o kernel roteia os ioctls de TTY do fd 0..2 p/ o ioctl_tty). O
   modo e reafirmado a cada prompt: um filho (ex.: `busybox sh`)
   pode restaurar o modo canonico ao sair. */
#define TCGETS 0x5401
#define TCSETS 0x5402
#define LFLAG_ICANON 0x0002
#define LFLAG_ECHO 0x0008
static void tty_set_raw(void) {
    unsigned char t[60];
    if (sys_ioctl(0, TCGETS, t) != 0) return;
    uint32_t *lflag = (uint32_t *)(t + 12);
    *lflag &= ~(LFLAG_ICANON | LFLAG_ECHO);
    sys_ioctl(0, TCSETS, t);
}

static uint32_t *pixels(void) { return (uint32_t *)(uintptr_t)g_fb.addr; }

static void put_pixel(int x, int y, uint32_t c) {
    if (x < 0 || y < 0) return;
    if ((uint32_t)x >= g_fb.width || (uint32_t)y >= g_fb.height) return;
    pixels()[(size_t)y * (g_fb.pitch / 4) + (size_t)x] = c;
    is_dirty = 1;
}

static void fb_flush_if_dirty(void) {
    if (g_fb_suspended) return;
    if (!is_dirty || g_fb_fd < 0) return;
    sys_ioctl(g_fb_fd, FB_FLUSH, NULL);
    is_dirty = 0;
}

static void draw_char(int x, int y, char ch, uint32_t fg, uint32_t bg) {
    unsigned char u = (unsigned char)ch;
    if (u < 32 || u > 126) u = '?';
    const unsigned char *g = app_font8x8[u - 32];
    for (int r = 0; r < 8; r++)
        for (int bit = 0; bit < 8; bit++)
            // Fonte LSB-first (extraida do OvsbMk): bit 0 = coluna da
            // esquerda. Com (0x80 >> bit) os glifos saiam espelhados.
            put_pixel(x + bit, y + r, (g[r] & (1u << bit)) ? fg : bg);
}

static void fb_print(const char *s) {
    if (g_fb_suspended) return;
    if (!g_fb_ready) return;
    while (*s) {
        if (*s == '\n') { g_cursor_x = 12; g_cursor_y += 12; s++; continue; }
        if (*s == '\r') { s++; continue; }
        if (g_cursor_y < (int)g_fb.height - 12) {
            draw_char(g_cursor_x, g_cursor_y, *s, 0xFFFFFFFF, 0xFF202028);
            g_cursor_x += 8;
        }
        s++;
    }
}

/* Desenha um unico caractere na posicao do cursor (eco ao digitar). */
static void fb_print_char(char c) {
    if (g_fb_suspended) return;
    if (!g_fb_ready) return;
    if (g_cursor_y < (int)g_fb.height - 12) {
        draw_char(g_cursor_x, g_cursor_y, c, 0xFFFFFFFF, 0xFF202028);
        g_cursor_x += 8;
    }
}

/* Apaga o ultimo caractere (backspace): volta o cursor e pinta o
   bloco 8x8 com a cor de fundo. Nao apaga o prompt (x=12). */
static void fb_backspace(void) {
    if (g_fb_suspended) return;
    if (!g_fb_ready) return;
    if (g_cursor_x > 12) {
        g_cursor_x -= 8;
        draw_char(g_cursor_x, g_cursor_y, ' ', 0xFFFFFFFF, 0xFF202028);
    }
}

static void fb_clear(void) {
    if (!g_fb_ready) return;
    for (uint32_t y = 0; y < g_fb.height; y++)
        for (uint32_t x = 0; x < g_fb.width; x++)
            pixels()[(size_t)y * (g_fb.pitch / 4) + x] = 0xFF202028;
    is_dirty = 1;
    g_cursor_x = 12;
    g_cursor_y = 44;
}

// Roda /bin/<path> com os args da linha (tokeniza por espacos,
// max 16 args), fork + execve; o pai espera. Usado pelas
// ferramentas de terminal (Fase 7 item 32): bash, nano, git, tmux,
// man, toolstest. O argv[0] e o caminho completo — o coreutils
// multicall e o `man` despacham por ele.
static void run_bin(const char *path, char *line) {
    char *argv[17];
    int argc = 0;
    argv[argc++] = (char *)path;
    char *p = line;
    while (*p && *p != ' ') p++; // pula o comando
    while (*p && argc < 16) {
        while (*p == ' ') p++;
        if (!*p) break;
        argv[argc++] = p;
        while (*p && *p != ' ') p++;
        if (*p) { *p = 0; p++; }
    }
    argv[argc] = NULL;
    long pid = sys_fork();
    if (pid < 0) {
        print("fork falhou\n");
    } else if (pid == 0) {
        long r = sys_execve(path, argv);
        print("execve falhou\n");
        (void)r;
        sys_exit(1);
    } else {
        int status = 0;
        sys_waitpid(pid, &status);
    }
}

static void run_command(char *line) {
    if (streq(line, "help")) {
        print("commands: help, version, fbtest, mouse, hello, linux, x11, xfbdev, gb, drmtest, egltest, fork, busybox, exit\n");
        print("  gb [rom] — emulador Game Boy (janela X com desktop no ar, fb sem ele; padrao: /roms/dmg-acid2.gb)\n");
        print("  fm [dir] — gerenciador de arquivos (janela X; padrao: /)\n");
        print("  imgview <png> — editor de imagens (janela X; padrao: /wallpaper.png)\n");
        print("  web [url] — navegador de texto (janela X; padrao: http://orra.test:18081/)\n");
        print("  vidplay [ovv] [wav] — player de video (janela X)\n");
        print("  wavplay [wav] — player de musica (padrao: /music/test.wav)\n");
        print("  appstest — teste headless dos apps (WAV/PNG/FS/WEB/VID)\n");
        print("  bash [args] — shell GNU bash (Fase 7 item 32)\n");
        print("  nano <arq> — editor de texto (Fase 7 item 32)\n");
        print("  git <cmd> — controle de versao, repositorios locais (Fase 7 item 32)\n");
        print("  tmux [args] — multiplexador de terminal (Fase 7 item 32)\n");
        print("  man <comando> — paginas de manual (Fase 7 item 32)\n");
        print("  toolstest — teste das ferramentas de terminal (Fase 7 item 32)\n");
        print("  busybox [applet args...] — roda o BusyBox (ex.: busybox sh, busybox ls /bin)\n");
        fb_print("commands: help, version, fbtest, mouse, hello, linux, x11, fork, busybox, exit\n");
    } else if (streq(line, "version")) {
        print("ovsb-shell 0.2.0-fase5 (ORRA, ELF do initramfs)\n");
        fb_print("ovsb-shell 0.2.0-fase5 (ORRA, ELF do initramfs)\n");
    } else if (streq(line, "fbtest")) {
        fb_clear();
        fb_print("Ovsb Shell - framebuffer OK\n");
        print("fbtest OK\n");
    } else if (streq(line, "mouse")) {
        print("mouse: use o servidor X (x11) para ver o cursor; o kernel ja o move\n");
        fb_print("mouse: use o servidor X (x11)\n");
    } else if (streq(line, "addrtest")) {
        // Teste de isolamento (Fase 1 do roadmap): fork com escrita no
        // mesmo VA (pai e filho nao se afetam) + NULL-deref do filho
        // (kernel mata so o filho com 139, pai sobrevive).
        char *argv[] = { "/bin/addrtest", NULL };
        long r = sys_execve("/bin/addrtest", argv);
        print("execve /bin/addrtest falhou\n");
        (void)r;
    } else if (streq(line, "forktest")) {
        // Diagnostico do fork+execve (Fase 1 do roadmap): o popen do
        // Xfbdev (xkbcomp) falha com exit 127 — isola fork + execve
        // de /bin/sh no filho.
        char *argv[] = { "/bin/forktest", NULL };
        long r = sys_execve("/bin/forktest", argv);
        print("execve /bin/forktest falhou\n");
        (void)r;
    } else if (streq(line, "printargv")) {
        // Diagnostico do execve (Fase 1 do roadmap): execve do
        // printargv com um argv de varios args (mesmo formato do
        // Xfbdev) e imprime o que chegou. Se algum argv[i] chegar
        // vazio, o fork/execve esta mangling o argv.
        char *argv[] = { "/bin/printargv", "-retro", "-xkbdir", "/usr/share/X11/xkb", "-fp", "/usr/share/fonts/X11/misc", "-mouse", "evdev,,device=/dev/input/event1", "-keybd", "evdev,,device=/dev/input/event0", NULL };
        long r = sys_execve("/bin/printargv", argv);
        print("execve /bin/printargv falhou\n");
        (void)r;
    } else if (streq(line, "exectest")) {
        // Diagnostico do execve do egl-test (Fase 1 do roadmap): o
        // ash diz "not found" sem chamar execve/execveat — isola o
        // execve direto de /bin/egl-test e imprime o errno.
        char *argv[] = { "/bin/exectest", NULL };
        long r = sys_execve("/bin/exectest", argv);
        print("execve /bin/exectest falhou\n");
        (void)r;
    } else if (streq(line, "stattest")) {
        // Diagnostico do "not found" do ash (Fase 1 do roadmap,
        // item 1b): isola stat/newfstatat/access/openat/getdents64
        // em /bin/egl-test e /bin/drm-test.
        char *argv[] = { "/bin/stattest", NULL };
        long r = sys_execve("/bin/stattest", argv);
        print("execve /bin/stattest falhou\n");
        (void)r;
    } else if (streq(line, "segvtest")) {
        // Teste da entrega de SIGSEGV (Fase 1 do roadmap, item 2):
        // handler imprime e sai com 42 apos NULL-deref.
        char *argv[] = { "/bin/segvtest", NULL };
        long r = sys_execve("/bin/segvtest", argv);
        print("execve /bin/segvtest falhou\n");
        (void)r;
    } else if (streq(line, "hello")) {
        char *argv[] = { "/bin/hello", NULL };
        long r = sys_execve("/bin/hello", argv);
        print("execve /bin/hello falhou\n");
        (void)r;
    } else if (streq(line, "linux")) {
        char *argv[] = { "/bin/linux-hello", NULL };
        long r = sys_execve("/bin/linux-hello", argv);
        print("execve /bin/linux-hello falhou\n");
        (void)r;
    } else if (streq(line, "tlstest")) {
        char *argv[] = { "/bin/linux-tls-test", NULL };
        long r = sys_execve("/bin/linux-tls-test", argv);
        print("execve /bin/linux-tls-test falhou\n");
        (void)r;
    } else if (streq(line, "drmtest")) {
        // Fase 7: teste do DRM minimo (/dev/dri/card0, virgl).
        char *argv[] = { "/bin/drm-test", NULL };
        long r = sys_execve("/bin/drm-test", argv);
        print("execve /bin/drm-test falhou\n");
        (void)r;
    } else if (streq(line, "egltest")) {
        // Fase 7: cliente EGL/GLES2 (Mesa virgl estatico).
        char *argv[] = { "/bin/egl-test", NULL };
        long r = sys_execve("/bin/egl-test", argv);
        print("execve /bin/egl-test falhou\n");
        (void)r;
    } else if (streq(line, "phdrtest")) {
        // Fase 7: diagnostico do dladdr/dl_iterate_phdr.
        char *argv[] = { "/bin/phdr-test", NULL };
        long r = sys_execve("/bin/phdr-test", argv);
        print("execve /bin/phdr-test falhou\n");
        (void)r;
    } else if (streq(line, "xinfo")) {
        // Diagnostico X11: arvore de janelas + WM check (precisa do
        // x_envp p/ DISPLAY=:0; o default_envp nao tem DISPLAY).
        char *argv[] = { "/bin/xinfo", NULL };
        long r = sys_execve_env("/bin/xinfo", argv, x_envp);
        print("execve /bin/xinfo falhou\n");
        (void)r;
    } else if (streq(line, "socktest")) {
        // Sonda crua do socket do X (sem libX11).
        char *argv[] = { "/bin/socktest", NULL };
        long r = sys_execve_env("/bin/socktest", argv, x_envp);
        print("execve /bin/socktest falhou\n");
        (void)r;
    } else if (streq(line, "ptytest")) {
        // Diagnostico do openpty() do st.
        char *argv[] = { "/bin/ptytest", NULL };
        long r = sys_execve("/bin/ptytest", argv);
        print("execve /bin/ptytest falhou\n");
        (void)r;
    } else if (streq(line, "ptyio")) {
        // Teste do caminho de dados do pty (master->slave->cat->master).
        char *argv[] = { "/bin/ptyio", NULL };
        long r = sys_execve("/bin/ptyio", argv);
        print("execve /bin/ptyio falhou\n");
        (void)r;
    } else if (streq(line, "jobctl")) {
        // Fase 2 item 10: diagnostico do controle de job do terminal
        // (tcgetpgrp/tcsetpgrp/setpgid + DSR). fork+execve+waitpid.
        print("fork+execve jobctl...\n");
        long pid = sys_fork();
        if (pid == 0) {
            char *argv[] = { "/bin/jobctl", NULL };
            sys_execve("/bin/jobctl", argv);
            sys_exit(1);
        }
        int status = 0;
        sys_waitpid(pid, &status);
        print("jobctl saiu\n");
    } else if (streq(line, "musljob")) {
        // Fase 2 item 10: mesmo diagnostico do jobctl, com a libc musl.
        print("fork+execve musljob...\n");
        long pid = sys_fork();
        if (pid == 0) {
            char *argv[] = { "/bin/musljob", NULL };
            sys_execve("/bin/musljob", argv);
            sys_exit(1);
        }
        int status = 0;
        sys_waitpid(pid, &status);
        print("musljob saiu\n");
    } else if (streq(line, "x11")) {
        char *argv[] = { "/bin/x11", NULL };
        long r = sys_execve("/bin/x11", argv);
        print("execve /bin/x11 falhou\n");
        (void)r;
    } else if (streq(line, "xfbdev")) {
        // Xfbdev REAL (xorg-server 1.19.6, musl estatico). Execve direto
        // (substitui o shell); o Xfbdev vira o servidor X na tela.
        // -retro mostra o padrao xadrez de fundo (prova visual).
        // -xkbdir aponta p/ os dados do xkeyboard-config no initramfs
        // (o default e o prefix de build, que nao existe no ORRA).
        // -fp aponta p/ as fontes misc PCF no initramfs: o font path
        // compilado no X tem ${prefix} literal (nao existe no ORRA) e
        // sem nenhuma fonte o libXfont da free() numa string estatica
        // ("bw") e aborta com a_crash (EXC vec=13 rip=0x6a7ac3).
        // Rebuild do libXfont2 SEM FreeType (--disable-freetype) +
        // relink do Xfbdev estatico -no-pie em 2026-12-04: o crash
        // MUDOU de endereco (rip=0x624c83) mas persiste — agora e no
        // Pclose() (os/utils.c:1633, free(cur)) com cur=0x641248
        // ("XineramaWindow", string estatica). O pidlist (BSS) esta
        // corrompido OU o fork/exec do xkbcomp (Popen) corrompe a
        // memoria compartilhada (sem CR3 por processo). -kb NAO e
        // opcao valida do Xfbdev (Fatal: Unrecognized option).
        // DEBUG: utils.c com fprintf [POPEN]/[PCLOSE] p/ ver o pidlist.
        char *argv[] = { "/bin/Xfbdev", "-retro", "-xkbdir", "/usr/share/X11/xkb", "-fp", "/usr/share/fonts/X11/misc", "-mouse", "evdev,,device=/dev/input/event1", "-keybd", "evdev,,device=/dev/input/event0", NULL };
        long r = sys_execve("/bin/Xfbdev", argv);
        print("execve /bin/Xfbdev falhou\n");
        (void)r;
    } else if (streq(line, "st")) {
        // st 0.9.2 (terminal X). Execve direto (substitui o shell) —
        // precisa do Xfbdev + Openbox ja rodando. BLOQUEADO: igual ao
        // Openbox (CR3 por processo) + falta pty (/dev/ptmx) no kernel.
        char *argv[] = { "/bin/st", NULL };
        long r = sys_execve("/bin/st", argv);
        print("execve /bin/st falhou\n");
        (void)r;
    } else if (streq(line, "xstart")) {
        // Desktop X11 completo via /bin/xstart (Fase 6 item 28): o
        // supervisor sobe X + fvwm + st e fica vivo enquanto o X
        // viver. O codigo antigo (sessao inline aqui no shell, com
        // o passo TEMP-DBG do xevtest) mudou p/ userland/xstart.c —
        // o shell so forka + executa e NAO espera (o supervisor e
        // long-lived; o waitpid aqui travaria o shell ate o X
        // morrer). Quando o X morre, o supervisor sai e vira zumbi
        // filho do shell — o loop principal o reapa (reap_zombies).
        // Se o desktop ja esta no ar (flag /tmp/.desktop-up), nao
        // sobe outro.
        if (desktop_up()) {
            print("desktop ja esta no ar\n");
        } else {
            print("iniciando desktop (X + fvwm + st)...\n");
            fb_print("iniciando desktop (X + fvwm + st)...\n");
            fb_flush_if_dirty();
            long pid = sys_fork();
            if (pid == 0) {
                char *argv[] = { "/bin/xstart", NULL };
                sys_execve_env("/bin/xstart", argv, x_envp);
                sys_exit(1);
            }
            if (pid < 0) {
                print("fork do xstart falhou\n");
            } else {
                print("desktop iniciado (X + fvwm + st)\n");
                // VT: o X passa a ser o dono da tela — suspende o
                // console de fb. O loop principal estaciona o shell
                // (sem prompt, sem eco no fb) ate uma tecla chegar,
                // o que so acontece se o X morrer e liberar o grab.
                g_fb_suspended = 1;
            }
        }
    } else if (streq(line, "xkey")) {
        // Diagnostico: X + xkeypty (cliente X minimo) + xfocus, sem st e
        // sem fvwm. Isola se um cliente X normal consegue transformar
        // KeyPress em escrita no master do pty.
        print("iniciando X + xkeypty...\n");
        long spid = sys_fork();
        if (spid == 0) {
            long pid = sys_fork();
            if (pid == 0) {
                char *argv[] = { "/bin/Xfbdev", "-retro", "-xkbdir", "/usr/share/X11/xkb", "-fp", "/usr/share/fonts/X11/misc", "-mouse", "evdev,,device=/dev/input/event1", "-keybd", "evdev,,device=/dev/input/event0", NULL };
                sys_execve("/bin/Xfbdev", argv);
                sys_exit(1);
            }
            sleep_yield(5000);
            pid = sys_fork();
            if (pid == 0) {
                char *argv[] = { "/bin/xkeypty", "45", NULL };
                sys_execve_env("/bin/xkeypty", argv, x_envp);
                sys_exit(1);
            }
            sleep_yield(1500);
            pid = sys_fork();
            if (pid == 0) {
                char *argv[] = { "/bin/xfocus", NULL };
                sys_execve_env("/bin/xfocus", argv, x_envp);
                sys_exit(1);
            }
            sys_exit(0);
        }
        int status = 0;
        sys_waitpid(spid, &status);
        print("X + xkeypty iniciados (orfaos)\n");
    } else if (streq(line, "xst")) {
        // Isolamento p/ debug do crash do heap do Xfbdev: X + st SEM
        // o openbox (sem a thread do pango/fontconfig). Se o crash
        // sumir, o culpado e o openbox/thread; se continuar, e o X
        // ou o kernel. Mesmo padrao de sessao orfa do xstart.
        print("iniciando X + st (sem openbox)...\n");
        long spid = sys_fork();
        if (spid == 0) {
            long pid = sys_fork();
            if (pid == 0) {
                char *argv[] = { "/bin/Xfbdev", "-retro", "-xkbdir", "/usr/share/X11/xkb", "-fp", "/usr/share/fonts/X11/misc", "-mouse", "evdev,,device=/dev/input/event1", "-keybd", "evdev,,device=/dev/input/event0", NULL };
                sys_execve("/bin/Xfbdev", argv);
                sys_exit(1);
            }
            sleep_yield(5000);
            pid = sys_fork();
            if (pid == 0) {
                char *argv[] = { "/bin/st", NULL };
                sys_execve_env("/bin/st", argv, x_envp);
                sys_exit(1);
            }
            // TEMP-DBG (xst-type): poe o ponteiro no centro da janela
            // do st e da o foco a ela (sem WM o foco e PointerRoot).
            // Remover depois.
            sleep_yield(1500);
            pid = sys_fork();
            if (pid == 0) {
                char *argv[] = { "/bin/xfocus", NULL };
                sys_execve_env("/bin/xfocus", argv, x_envp);
                sys_exit(1);
            }
            sys_exit(0);
        }
        int status = 0;
        sys_waitpid(spid, &status);
        print("X + st iniciados (sem openbox, orfaos)\n");
    } else if (streq(line, "bgbusybox")) {
        // Teste de fork+execve com ELF Linux (BusyBox): filho execve
        // /bin/busybox echo, pai espera e continua. Se o pai crashar
        // aqui tambem, o problema e a interface Linux (syscall) + 
        // scheduler, nao especifico do Xfbdev.
        print("fork+execve busybox...\n");
        long pid = sys_fork();
        if (pid == 0) {
            char *argv[] = { "/bin/busybox", "echo", "busybox-filho-ok", NULL };
            sys_execve("/bin/busybox", argv);
            sys_exit(1);
        }
        int status = 0;
        sys_waitpid(pid, &status);
        print("pai sobreviveu ao fork+execve (busybox)\n");
    } else if (streq(line, "bghello")) {
        // Teste de fork+execve: filho execve /bin/hello, pai continua.
        // Isola se o crash do xstart e especifico do Xfbdev (ELF Linux
        // grande, muitas syscalls) ou geral do fork+execve no shell.
        print("fork+execve hello...\n");
        long pid = sys_fork();
        if (pid == 0) {
            char *argv[] = { "/bin/hello", NULL };
            sys_execve("/bin/hello", argv);
            sys_exit(1);
        }
        int status = 0;
        sys_waitpid(pid, &status);
        print("pai sobreviveu ao fork+execve\n");
    } else if (streq(line, "fork")) {
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            print("filho do fork (pid novo) - saindo\n");
            sys_exit(42);
        } else {
            int status = 0;
            long wpid = sys_waitpid(pid, &status);
            print("pai: filho saiu, waitpid retornou\n");
            (void)wpid;
            (void)status;
        }
    } else if (starts_with_word(line, "dynhello")) {
        // dynhello: binario musl DINAMICO (PIE + ld-musl) — teste do
        // suporte a ET_DYN/linkagem dinamica no loader (Fase 6, Xorg).
        // fork + execve("/bin/dynhello"); o pai espera.
        long pid = sys_fork();
        if (pid == 0) {
            char *argv[2];
            argv[0] = "/bin/dynhello";
            argv[1] = 0;
            long r = sys_execve("/bin/dynhello", argv);
            (void)r;
            print("execve /bin/dynhello falhou\n");
            sys_exit(1);
        } else if (pid > 0) {
            int status = 0;
            sys_waitpid(pid, &status);
            print("dynhello saiu\n");
        } else {
            print("fork falhou\n");
        }
    } else if (starts_with_word(line, "busybox")) {
        // busybox [applet args...]: tokeniza por espacos (max 16 args),
        // fork + execve("/bin/busybox") no filho; o pai espera (o shell
        // sobrevive — diferente de `hello`/`linux`, que o substituem).
        char *argv[17];
        int argc = 0;
        char *p = line;
        while (*p && argc < 16) {
            while (*p == ' ') p++;
            if (!*p) break;
            argv[argc++] = p;
            while (*p && *p != ' ') p++;
            if (*p) { *p = 0; p++; }
        }
        argv[argc] = NULL;
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve("/bin/busybox", argv);
            print("execve /bin/busybox falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
        }
    } else if (starts_with_word(line, "gb")) {
        // gb [rom]: emulador Game Boy (Peanut-GB, musl estatico) — teste
        // da compatibilidade Linux (§8). fork + execve; o pai espera.
        // Sem argumento roda /roms/dmg-acid2.gb (teste de PPU).
        // Setas = direcional, Z = A, X = B, Enter = Start, Shift = Select,
        // Esc = sair. Sem som (o ORRA nao tem audio ainda).
        // Fase 6 item 35: com o desktop no ar, o emulador e o cliente
        // X (/bin/gbx, janela) — o /bin/gb em tela cheia no fb0 seria
        // barrado pelo kernel (display reivindicado) e nao desenharia
        // nada. Sem desktop, o /bin/gb (fb) continua valendo.
        // Correcao gb/gbx (2026-12-08): o despacho pergunta ao
        // kernel quem e o dono do display (display_claimed, ioctl
        // FB_OWNER_QUERY), nao ao flag /tmp/.desktop-up — o flag
        // tem corrida no restart do X.
        // O gbx e cliente X e precisa de DISPLAY=:0 (XOpenDisplay
        // (NULL) le o env; o default_envp nao tem DISPLAY — sem o
        // x_envp aqui o gbx morria com "sem DISPLAY"). O gb (fb)
        // continua com o default_envp.
        char *argv[4];
        int use_x = display_claimed();
        argv[0] = use_x ? "/bin/gbx" : "/bin/gb";
        argv[1] = "/roms/dmg-acid2.gb";
        argv[2] = NULL;
        char *p = line + 2;
        while (*p == ' ') p++;
        if (*p) argv[1] = p;
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = use_x ? sys_execve_env(argv[0], argv, x_envp)
                           : sys_execve(argv[0], argv);
            print("execve gb falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
            print("gb saiu\n");
        }
    } else if (starts_with_word(line, "wallpaper")) {
        // wallpaper [png] [fit|fill|stretch]: decodifica o PNG (stb_image)
        // e desenha no /dev/fb0. Padrao: /wallpaper.png, modo fit.
        // Fase 6 item 35: com o desktop no ar, usa o cliente X
        // (/bin/xwallpaper, fundo da raiz) — o /bin/wallpaper no fb0
        // seria barrado pelo kernel (display reivindicado).
        char *argv[4];
        argv[0] = desktop_up() ? "/bin/xwallpaper" : "/bin/wallpaper";
        argv[1] = "/wallpaper.png";
        argv[2] = "fit";
        argv[3] = NULL;
        char *p = line + 9;
        while (*p == ' ') p++;
        if (*p) {
            argv[1] = p;
            while (*p && *p != ' ') p++;
            if (*p) { *p = 0; p++; while (*p == ' ') p++; if (*p) argv[2] = p; }
        }
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve(argv[0], argv);
            print("execve wallpaper falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
        }
    } else if (starts_with_word(line, "fm")) {
        // fm [dir] (Fase 7 item 20): gerenciador de arquivos em janela
        // X. fork + execve com x_envp (DISPLAY=:0); o pai espera.
        char *argv[3];
        argv[0] = "/bin/fm";
        argv[1] = "/";
        argv[2] = NULL;
        char *p = line + 2;
        while (*p == ' ') p++;
        if (*p) argv[1] = p;
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve_env("/bin/fm", argv, x_envp);
            print("execve fm falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
            print("fm saiu\n");
        }
    } else if (starts_with_word(line, "imgview")) {
        // imgview <png> [saida.bmp] (Fase 7 item 20): editor de imagens
        // em janela X. fork + execve com x_envp; o pai espera.
        char *argv[4];
        argv[0] = "/bin/imgview";
        argv[1] = "/wallpaper.png";
        argv[2] = NULL;
        argv[3] = NULL;
        char *p = line + 7;
        while (*p == ' ') p++;
        if (*p) {
            argv[1] = p;
            while (*p && *p != ' ') p++;
            if (*p) { *p = 0; p++; while (*p == ' ') p++; if (*p) argv[2] = p; }
        }
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve_env("/bin/imgview", argv, x_envp);
            print("execve imgview falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
            print("imgview saiu\n");
        }
    } else if (starts_with_word(line, "web")) {
        // web [url] (Fase 7 item 20): navegador de texto em janela X.
        // fork + execve com x_envp; o pai espera.
        char *argv[3];
        argv[0] = "/bin/web";
        argv[1] = "http://orra.test:18081/";
        argv[2] = NULL;
        char *p = line + 3;
        while (*p == ' ') p++;
        if (*p) argv[1] = p;
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve_env("/bin/web", argv, x_envp);
            print("execve web falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
            print("web saiu\n");
        }
    } else if (starts_with_word(line, "vidplay")) {
        // vidplay <ovv> [wav] (Fase 7 item 20): player de video em
        // janela X. fork + execve com x_envp; o pai espera.
        char *argv[4];
        argv[0] = "/bin/vidplay";
        argv[1] = "/video/test.ovv";
        argv[2] = "/video/test.wav";
        argv[3] = NULL;
        char *p = line + 7;
        while (*p == ' ') p++;
        if (*p) {
            argv[1] = p;
            while (*p && *p != ' ') p++;
            if (*p) { *p = 0; p++; while (*p == ' ') p++; if (*p) argv[2] = p; }
        }
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve_env("/bin/vidplay", argv, x_envp);
            print("execve vidplay falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
            print("vidplay saiu\n");
        }
    } else if (starts_with_word(line, "wavplay")) {
        // wavplay <wav> (Fase 7 item 20): player de musica (sem janela;
        // toca no /dev/dsp). fork + execve; o pai espera.
        char *argv[3];
        argv[0] = "/bin/wavplay";
        argv[1] = "/music/test.wav";
        argv[2] = NULL;
        char *p = line + 7;
        while (*p == ' ') p++;
        if (*p) argv[1] = p;
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve("/bin/wavplay", argv);
            print("execve wavplay falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
            print("wavplay saiu\n");
        }
    } else if (streq(line, "appstest")) {
        // appstest (Fase 7 item 20): teste headless dos apps (WAV/PNG/
        // FS/WEB/VID). fork + execve; o pai espera.
        char *argv[2];
        argv[0] = "/bin/appstest";
        argv[1] = NULL;
        long pid = sys_fork();
        if (pid < 0) {
            print("fork falhou\n");
        } else if (pid == 0) {
            long r = sys_execve("/bin/appstest", argv);
            print("execve appstest falhou\n");
            (void)r;
            sys_exit(1);
        } else {
            int status = 0;
            sys_waitpid(pid, &status);
            print("appstest saiu\n");
        }
    } else if (streq(line, "exit")) {
        print("bye\n");
        fb_print("bye\n");
        fb_flush_if_dirty();
        sys_exit(0);
    } else if (streq(line, "poweroff")) {
        // Fase 6 item 28: pede p/ o PID 1 desligar limpo. Sinais =
        // os que o BusyBox manda (init/halt.c): poweroff -> SIGUSR2,
        // reboot -> SIGTERM, halt -> SIGUSR1.
        print("desligando...\n");
        sys_kill(1, 12); // SIGUSR2
    } else if (streq(line, "reboot")) {
        print("reiniciando...\n");
        sys_kill(1, 15); // SIGTERM
    } else if (streq(line, "halt")) {
        print("parando...\n");
        sys_kill(1, 10); // SIGUSR1
    } else if (starts_with_word(line, "bash")) {
        run_bin("/bin/bash", line);
    } else if (starts_with_word(line, "nano")) {
        run_bin("/bin/nano", line);
    } else if (starts_with_word(line, "git")) {
        run_bin("/bin/git", line);
    } else if (starts_with_word(line, "tmux")) {
        run_bin("/bin/tmux", line);
    } else if (starts_with_word(line, "man")) {
        run_bin("/bin/man", line);
    } else if (starts_with_word(line, "toolstest")) {
        run_bin("/bin/toolstest", line);
    } else if (starts_with_word(line, "tmuxdiag")) {
        run_bin("/bin/tmuxdiag", line);
    } else if (line[0] == 0) {
    } else {
        print("unknown command (try help)\n");
        fb_print("unknown command (try help)\n");
    }
    fb_flush_if_dirty();
}

__attribute__((used)) void _start(void) {
    char line[128];
    long fb_fd = sys_open("/dev/fb0");
    if (fb_fd >= 0) {
        g_fb_fd = (int)fb_fd;
        if (sys_ioctl(g_fb_fd, FB_INFO, &g_fb) == 0 && g_fb.addr != 0) {
            /* Item 7 do roadmap: o mmap de /dev/fb0 devolve a base da
               pagina (como o Linux); o fb real comeca em
               (addr & 0xFFF) bytes depois. */
            uint64_t fb_true = g_fb.addr;
            long m = sys_mmap(NULL, g_fb.size, PROT_READ | PROT_WRITE,
                              MAP_SHARED, g_fb_fd, 0);
            /* O mmap devolve -errno em falha (ex.: -EBUSY com o
               display reivindicado pelo X, Fase 6 item 35 — o shell
               renascido pelo init com o desktop no ar nao mapeia o
               fb; um `m != 0` trataria o -16 como endereco valido e
               o fb_clear() no despertar escreveria no endereco
               errado). So vale m > 0. */
            if (m > 0) {
                g_fb.addr = (uint64_t)m + (fb_true & 0xFFF);
                g_fb_ready = 1;
            }
        }
    }
    if (!g_fb_ready) {
        g_fb.width = FB_WIDTH;
        g_fb.height = FB_HEIGHT;
        g_fb.pitch = FB_WIDTH * 4;
    }
    // Se o desktop ja esta no ar (flag do xstart), suspende o
    // console de fb ANTES do banner — senao o banner do shell (que
    // renasce quando o init o reinicia) desenha por cima do desktop.
    if (desktop_up()) g_fb_suspended = 1;
    print("Ovsb Shell - ORRA Fase 5\n");
    fb_print("Ovsb Shell - ORRA Fase 5\n");
    fb_flush_if_dirty();
    // Boot direto p/ o desktop (pedido do Mateus, 2026-12-05): o
    // init (PID 1, Fase 6 item 28) sobe o xstart como servico; o
    // shell espera o flag /tmp/.desktop-up aparecer e estaciona o
    // console de fb (o X e o dono da tela). Se o desktop nao subir
    // no tempo, o shell segue p/ o prompt — o loop principal
    // estaciona assim que o flag aparecer (ver desktop_up() no loop).
    for (int i = 0; i < 200; i++) {
        if (desktop_up()) { g_fb_suspended = 1; break; }
        sleep_yield(5000);
    }
    while (1) {
        // Reapa zumbis sem bloquear (o supervisor xstart, filho do
        // shell, quando o X morre).
        reap_zombies();
        // Se o desktop esta no ar, o console de fb fica suspenso
        // (VT): o flag e o /tmp/.desktop-up do xstart. So SETA o
        // flag aqui — quem limpa e o bloco de estacionamento, ao
        // acordar (o X morreu e liberou o grab do teclado).
        if (desktop_up()) g_fb_suspended = 1;
        // Estacionamento VT (ver g_fb_suspended): com o desktop no ar
        // o shell nao imprime prompt nem ecoa nada no fb. Bloqueia no
        // read(0) — enquanto o X segura o grab (EVIOCGRAB) o read nao
        // retorna; se o X morrer e liberar o grab, a primeira tecla
        // acorda o shell, que devolve o console de fb (limpa a tela)
        // e volta ao loop de prompt. Em modo raw p/ acordar com
        // qualquer tecla, nao so no Enter (o canonico so volta a
        // linha completa).
        if (g_fb_suspended) {
            tty_set_raw();
            char c = 0;
            for (;;) {
                long r = sys_read(0, &c, 1);
                if (r > 0) {
                    if (c >= 0x20 && c < 0x7F) g_wake_c = (unsigned char)c;
                    break;
                }
                if (r < 0) break; // erro de leitura: volta ao prompt
            }
            g_fb_suspended = 0;
            fb_clear();
            print("console de volta (o X saiu)\n");
            continue; // volta ao topo: re-checa o flag (o desktop
                      // pode ja ter voltado — o init reinicia o xstart)
        }
        tty_set_raw(); // garante modo raw a cada prompt (um filho
                       // pode ter restaurado o modo canonico)
        print("ovsb# ");
        fb_print("ovsb# ");
        fb_flush_if_dirty();
        // Le byte a byte em modo raw, ecoando cada caractere no fb
        // ao digitar (antes o read canonico so devolvia a linha
        // completa no Enter e nada aparecia enquanto se digitava).
        // O Enter sempre desce de linha — ate com a linha vazia
        // (antes o prompt se repetia na mesma linha: "ovsb# ovsb#
        // ovsb# ..." — bug 2026-12-05).
        int n = 0;
        while (1) {
            char c = 0;
            long r;
            // Tecla que acordou o shell do estacionamento vira o
            // primeiro char da linha (nao e engolida).
            if (g_wake_c >= 0) { c = (char)g_wake_c; g_wake_c = -1; r = 1; }
            else r = sys_read(0, &c, 1);
            if (r < 0) {
                print("read error\n");
                fb_flush_if_dirty();
                sys_exit(1);
            }
            if (r == 0) continue;
            if (c == '\n' || c == '\r') {
                fb_print("\n");
                fb_flush_if_dirty();
                break;
            }
            if (c == 0x03) { // Ctrl-C: cancela a linha
                fb_print("^C\n");
                print("^C");
                fb_flush_if_dirty();
                n = 0;
                break;
            }
            if (c == 0x08 || c == 0x7F) { // backspace
                if (n > 0) {
                    n--;
                    fb_backspace();
                    fb_flush_if_dirty();
                }
                continue;
            }
            if (c >= 0x20 && c < 0x7F && n < 127) {
                line[n++] = c;
                fb_print_char(c);
                fb_flush_if_dirty();
            }
            // resto: ignora (setas nao geram char cozido)
        }
        line[n] = 0;
        if (n > 0) print(line);
        print("\n");
        run_command(line);
        sys_yield();
    }
}
