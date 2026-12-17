// /bin/splash — tela de boot (Fase 9 item 37).
//
// Cobre o padrao de teste da Fase 4 com uma tela de boot grafica
// assim que o userspace sobe: logo "OvsbOS / ORRA", a lista dos
// modulos carregando (kernel + servicos do init) com estado, barra
// de progresso e a versao do /etc/issue. Quando o desktop sobe
// (/tmp/.desktop-up, criado pelo Xsetup_0), marca o ultimo passo
// como OK, registra a saida e sai — o X assume a tela direto, sem
// tela intermediaria. Na pratica o gatilho e "o X esta no ar": o
// /tmp/xserver.pid (escrito pelo /bin/xdm-server ao forkar o Xfbdev)
// OU o /tmp/.desktop-up (Xsetup_0, depois do greeter). O primeiro
// que aparecer vale — o splash TEM que parar de desenhar assim que
// o X reivindica o display (o flush passa a dar EBUSY e as escritas
// cairiam no scanout do X). O xserver.pid e o sinal robusto: o
// desktop-up depende do greeter (item 23), que pode falhar — e o
// splash nao pode ficar preso esperando por ele.
//
// Protocolo de progresso (arquivo /tmp/splash.progress, escrito
// pelo /bin/init — ver init.c): uma linha por evento, "nome estado",
// estado = "ok", "loading" ou "fail". O splash rele o arquivo a cada
// poll (100 ms) e a ultima linha de cada nome vence. Passos, em ordem:
//   kernel home syslogd klogd getty desktop
// O "kernel" ja nasce OK (o splash so roda depois do kernel); o
// "home" e o mount do /home (Fase 11): fica "loading" enquanto o init
// retenta o mount e vira "ok" (montado) ou "fail" (sem disco
// persistente — o sistema segue live; o passo mostra [!!] em
// vermelho). O "desktop" fica "loading" desde o spawn do xstart e so
// quando o X esta no ar (/tmp/xserver.pid) ou o desktop esta pronto
// (/tmp/.desktop-up) — e o splash que escreve o "desktop ok" final
// no arquivo antes de sair, junto com o /tmp/splash.done ("ok"),
// p/ o /bin/splashtest conferir depois.
//
// Saida no serial (fd 1) — o harness le os marcadores "SPLASH: ...".
// Sem fb (/dev/fb0 nao abre ou sem FB_INFO) sai 0 em silencio: o
// boot segue com o padrao da Fase 4. Timeout de 180 s sem desktop:
// registra "timeout" no splash.done e sai 1 (o init NAO respawna o
// splash — ele e one-shot; o desktop continua tentando subir).
//
// Desenho direto no /dev/fb0 (mmap + ioctl FB_FLUSH, caminho nativo
// int 0x80 — igual ao console do shell); arquivos em /tmp pelo ABI
// Linux (openat — o open nativo nao resolve o tmpfs). Fonte 8x8
// (shell/font8x8.h) com escala 4x no titulo, 2x nos passos.
//
// ELF estatico, -nostdlib, syscalls via `syscall` (Linux, arquivos)
// e int 0x80 (nativo, fb) — padrao do init.c + shell/main.c.

#include "shell/font8x8.h"

// --- syscalls Linux (`syscall`) — arquivos, tempo, saida ---

static long lsys1(long num, long a1) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1)
                      : "rcx", "r11", "memory");
    return r;
}

static long lsys2(long num, long a1, long a2) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2)
                      : "rcx", "r11", "memory");
    return r;
}

static long lsys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long lsys4(long num, long a1, long a2, long a3, long a4) {
    register long r10 __asm__("r10") = a4;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(r10)
                      : "rcx", "r11", "memory");
    return r;
}

// --- syscalls nativas (int 0x80) — framebuffer ---

static long nsys3(long number, long arg1, long arg2, long arg3) {
    long result;
    __asm__ volatile (
        "int $0x80"
        : "=a"(result)
        : "a"(number), "D"(arg1), "S"(arg2), "d"(arg3)
        : "rcx", "r11", "memory"
    );
    return result;
}

static long nsys6(long number, long arg1, long arg2, long arg3,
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

// Numeros Linux x86_64.
#define L_SYS_READ 0
#define L_SYS_WRITE 1
#define L_SYS_CLOSE 3
#define L_SYS_NANOSLEEP 35
#define L_SYS_OPENAT 257
#define L_SYS_EXIT_GROUP 231
#define L_SYS_CLOCK_GETTIME 228

// Numeros nativos ORRA (int 0x80).
#define N_SYS_OPEN 4
#define N_SYS_MMAP 5
#define N_SYS_IOCTL 6

#define AT_FDCWD (-100)
#define O_RDONLY 0
#define O_WRONLY 01
#define O_CREAT 0100
#define O_TRUNC 01000
#define O_APPEND 02000
#define PROT_READ 1
#define PROT_WRITE 2
#define MAP_SHARED 1
#define FB_INFO 0x4600
#define FB_FLUSH 0x4601
#define CLOCK_MONOTONIC 1

static void putstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    lsys3(L_SYS_WRITE, 1, (long)s, (long)n);
}

__attribute__((unused)) static void putnum(long v) {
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

// Linha de log em UMA write() so: o init escreve no serial ao mesmo
// tempo (spawn dos servicos) e marcadores em varias putstr/putnum
// se intercalam no meio ("INIT: servico klogdSPLASH: no ar 640
// pid=6" — visto na run8, quebrou o parse do WxH no harness). O
// marcador sai inteiro ou nao sai.
static char g_line[128];
static int g_line_len = 0;

static void line_reset(void) {
    g_line_len = 0;
}

static void line_str(const char *s) {
    while (*s && g_line_len < 120) g_line[g_line_len++] = *s++;
}

static void line_num(long v) {
    char tmp[24];
    int t = 0;
    if (v == 0) {
        tmp[t++] = '0';
    } else {
        if (v < 0) { tmp[t++] = '-'; v = -v; }
        char rev[24];
        int r = 0;
        while (v > 0) { rev[r++] = '0' + (v % 10); v /= 10; }
        while (r > 0) tmp[t++] = rev[--r];
    }
    for (int i = 0; i < t && g_line_len < 120; i++)
        g_line[g_line_len++] = tmp[i];
}

static void line_write(void) {
    if (g_line_len < 127) g_line[g_line_len++] = '\n';
    lsys3(L_SYS_WRITE, 1, (long)g_line, (long)g_line_len);
    g_line_len = 0;
}

struct timespec {
    long tv_sec;
    long tv_nsec;
};

static long now_ms(void) {
    struct timespec ts;
    if (lsys2(L_SYS_CLOCK_GETTIME, CLOCK_MONOTONIC, (long)&ts) != 0) return 0;
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void sleep_ms(long ms) {
    struct timespec req;
    req.tv_sec = ms / 1000;
    req.tv_nsec = (ms % 1000) * 1000000;
    lsys2(L_SYS_NANOSLEEP, (long)&req, 0);
}

static long file_exists(const char *path) {
    long fd = lsys4(L_SYS_OPENAT, AT_FDCWD, (long)path, O_RDONLY, 0);
    if (fd < 0) return 0;
    lsys1(L_SYS_CLOSE, fd);
    return 1;
}

// Le um arquivo pequeno inteiro p/ o buffer (sem NUL garantido no
// fim — o chamador usa o tamanho). Devolve bytes lidos ou < 0.
static long file_read(const char *path, char *buf, long max) {
    long fd = lsys4(L_SYS_OPENAT, AT_FDCWD, (long)path, O_RDONLY, 0);
    if (fd < 0) return -1;
    long n = lsys3(L_SYS_READ, fd, (long)buf, max);
    lsys1(L_SYS_CLOSE, fd);
    return n;
}

// Anexa uma linha a um arquivo (cria se nao existir). Best-effort.
static void file_append(const char *path, const char *line) {
    long fd = lsys4(L_SYS_OPENAT, AT_FDCWD, (long)path,
                    O_WRONLY | O_CREAT | O_APPEND, 0644);
    if (fd < 0) return;
    unsigned long n = 0;
    while (line[n]) n++;
    lsys3(L_SYS_WRITE, fd, (long)line, (long)n);
    lsys1(L_SYS_CLOSE, fd);
}

// Escreve (truncando) um arquivo pequeno. Best-effort.
static void file_write(const char *path, const char *content) {
    long fd = lsys4(L_SYS_OPENAT, AT_FDCWD, (long)path,
                    O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    unsigned long n = 0;
    while (content[n]) n++;
    lsys3(L_SYS_WRITE, fd, (long)content, (long)n);
    lsys1(L_SYS_CLOSE, fd);
}

// --- framebuffer ---

// FbInfo do kernel (drivers/vesa.rs): addr u64, width/height/pitch/
// size u32 — 24 bytes exatos.
struct fb_info {
    unsigned long long addr;
    unsigned int width;
    unsigned int height;
    unsigned int pitch;
    unsigned int size;
};

static struct fb_info g_fb;
static unsigned int *g_px = 0; // pixels (u32 0xAARRGGBB)
static long g_fb_fd = -1;

static long fb_open(void) {
    long fd = nsys3(N_SYS_OPEN, (long)"/dev/fb0", 2, 0); // O_RDWR
    if (fd < 0) return -1;
    if (nsys3(N_SYS_IOCTL, fd, FB_INFO, (long)&g_fb) != 0 || g_fb.addr == 0
        || g_fb.width == 0 || g_fb.height == 0 || g_fb.size == 0) {
        return -1;
    }
    // Item 7 do roadmap: o mmap devolve a base da pagina; o fb real
    // comeca em (addr & 0xFFF) bytes depois (mesmo padrao do shell).
    unsigned long long fb_true = g_fb.addr;
    long m = nsys6(N_SYS_MMAP, 0, (long)g_fb.size, PROT_READ | PROT_WRITE,
                   MAP_SHARED, fd, 0);
    if (m <= 0) return -1; // -errno (ex.: -EBUSY com o X dono do display)
    g_px = (unsigned int *)(m + (long)(fb_true & 0xFFF));
    g_fb_fd = fd;
    return 0;
}

static void fb_flush(void) {
    if (g_fb_fd >= 0) nsys3(N_SYS_IOCTL, g_fb_fd, FB_FLUSH, 0);
}

// --- desenho ---

#define COL_BG       0xFF0E1420u // azul-marinho escuro
#define COL_TITLE    0xFFFFFFFFu // branco
#define COL_ACCENT   0xFF4FC3F7u // azul claro (ORRA, barra)
#define COL_TEXT     0xFFD7DEE8u // cinza claro (nomes)
#define COL_OK       0xFF66BB6Au // verde
#define COL_FAIL     0xFFEF5350u // vermelho (passo falhou — ex.: /home)
#define COL_PENDING  0xFF6B7686u // cinza (pendente)
#define COL_BAR_BG   0xFF232C3Du
#define COL_BAR_BD   0xFF3A4556u

static unsigned int g_w = 0, g_h = 0;
static int g_title_scale = 4, g_sub_scale = 2, g_step_scale = 2;

static void fill_rect(int x, int y, int w, int h, unsigned int c) {
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if ((unsigned)x >= g_w || (unsigned)y >= g_h) return;
    if (x + w > (int)g_w) w = (int)g_w - x;
    if (y + h > (int)g_h) h = (int)g_h - y;
    if (w <= 0 || h <= 0) return;
    unsigned int pitch = g_fb.pitch / 4;
    for (int r = 0; r < h; r++) {
        unsigned int *row = g_px + (unsigned long)(y + r) * pitch + (unsigned long)x;
        for (int i = 0; i < w; i++) row[i] = c;
    }
}

static void draw_char_scaled(int x, int y, char ch, unsigned int fg,
                             unsigned int bg, int scale) {
    unsigned char u = (unsigned char)ch;
    if (u < 32 || u > 126) u = '?';
    const unsigned char *g = app_font8x8[u - 32];
    for (int r = 0; r < 8; r++) {
        for (int bit = 0; bit < 8; bit++) {
            // Fonte LSB-first (ver shell/main.c): bit 0 = coluna da
            // esquerda; com (0x80 >> bit) os glifos saem espelhados.
            unsigned int c = (g[r] & (1u << bit)) ? fg : bg;
            fill_rect(x + bit * scale, y + r * scale, scale, scale, c);
        }
    }
}

static int text_width(const char *s, int scale) {
    int n = 0;
    while (s[n]) n++;
    return n * 8 * scale;
}

static void draw_text(int x, int y, const char *s, unsigned int fg,
                      unsigned int bg, int scale) {
    while (*s) {
        draw_char_scaled(x, y, *s, fg, bg, scale);
        x += 8 * scale;
        s++;
    }
}

static void draw_text_centered(int y, const char *s, unsigned int fg,
                               unsigned int bg, int scale) {
    int x = ((int)g_w - text_width(s, scale)) / 2;
    draw_text(x, y, s, fg, bg, scale);
}

// --- passos ---

#define N_STEPS 6
#define ST_PENDING 0
#define ST_LOADING 1
#define ST_OK 2
#define ST_FAIL 3

static const char *g_names[N_STEPS] = {
    "kernel", "home", "syslogd", "klogd", "getty", "desktop"
};
static int g_state[N_STEPS];
static const char g_spin[4] = { '|', '/', '-', '\\' };

static int step_index(const char *name, int len) {
    for (int i = 0; i < N_STEPS; i++) {
        int j = 0;
        while (j < len && g_names[i][j] && g_names[i][j] == name[j]) j++;
        if (j == len && g_names[i][j] == 0) return i;
    }
    return -1;
}

// Rele /tmp/splash.progress; devolve 1 se algum estado mudou.
static int progress_poll(void) {
    char buf[1024];
    long n = file_read("/tmp/splash.progress", buf, sizeof(buf) - 1);
    if (n <= 0) return 0;
    buf[n] = 0;
    int changed = 0;
    long i = 0;
    while (i < n) {
        // Uma linha: "nome estado\n".
        long ls = i;
        while (i < n && buf[i] != '\n') i++;
        long le = i;
        if (i < n) i++; // pula o \n
        long sp = ls;
        while (sp < le && buf[sp] != ' ') sp++;
        if (sp >= le) continue;
        int idx = step_index(buf + ls, (int)(sp - ls));
        if (idx < 0) continue;
        long ss = sp + 1;
        int ns = ST_PENDING;
        if (le - ss >= 2 && buf[ss] == 'o' && buf[ss + 1] == 'k') ns = ST_OK;
        else if (le - ss >= 7 && buf[ss] == 'l') ns = ST_LOADING; // loading
        else if (le - ss >= 4 && buf[ss] == 'f') ns = ST_FAIL; // fail
        if (ns != g_state[idx]) {
            g_state[idx] = ns;
            changed = 1;
            if (ns == ST_OK) {
                line_reset();
                line_str("SPLASH: passo ");
                line_str(g_names[idx]);
                line_str(" ok");
                line_write();
            } else if (ns == ST_FAIL) {
                line_reset();
                line_str("SPLASH: passo ");
                line_str(g_names[idx]);
                line_str(" fail");
                line_write();
            }
        }
    }
    return changed;
}

// --- layout (funcoes de W/H — o fb do boot e 640x400 no virtio-gpu) ---

static int title_y(void) {
    int y = (int)g_h / 2 - 120;
    return y < 8 ? 8 : y;
}

static int steps_y(void) {
    return title_y() + 8 * g_title_scale + 10
         + 8 * g_sub_scale + 24;
}

static int bar_y(void) {
    return steps_y() + N_STEPS * (8 * g_step_scale + 6) + 16;
}

static int bar_w(void) {
    int w = (int)g_w - 80;
    return w > 400 ? 400 : w;
}

static void draw_all(int spin_frame) {
    fill_rect(0, 0, (int)g_w, (int)g_h, COL_BG);
    int ty = title_y();
    draw_text_centered(ty, "OvsbOS", COL_TITLE, COL_BG, g_title_scale);
    draw_text_centered(ty + 8 * g_title_scale + 10, "ORRA",
                       COL_ACCENT, COL_BG, g_sub_scale);
    // Filete de acento sob o subtitulo.
    int rule_w = text_width("OvsbOS", g_title_scale);
    fill_rect(((int)g_w - rule_w) / 2,
              ty + 8 * g_title_scale + 10 + 8 * g_sub_scale + 8,
              rule_w, 2, COL_ACCENT);
    // Passos: campo de estado fixo ("[OK] " / "[|]  " / "[  ]  ",
    // 5 glifos) + nome. Bloco centrado pela linha mais larga.
    int row_w = (5 + 7) * 8 * g_step_scale; // maior nome: 7 letras
    int x0 = ((int)g_w - row_w) / 2;
    int y = steps_y();
    int done = 0;
    for (int i = 0; i < N_STEPS; i++) {
        int st = g_state[i];
        if (st == ST_OK) done++;
        char status[6];
        unsigned int sc;
        if (st == ST_OK) {
            status[0] = '['; status[1] = 'O'; status[2] = 'K';
            status[3] = ']'; status[4] = ' '; status[5] = 0;
            sc = COL_OK;
        } else if (st == ST_FAIL) {
            status[0] = '['; status[1] = '!'; status[2] = '!';
            status[3] = ']'; status[4] = ' '; status[5] = 0;
            sc = COL_FAIL;
        } else if (st == ST_LOADING) {
            status[0] = '['; status[1] = g_spin[spin_frame & 3];
            status[2] = ']'; status[3] = ' '; status[4] = ' ';
            status[5] = 0;
            sc = COL_ACCENT;
        } else {
            status[0] = '['; status[1] = ' '; status[2] = ' ';
            status[3] = ']'; status[4] = ' '; status[5] = 0;
            sc = COL_PENDING;
        }
        draw_text(x0, y, status, sc, COL_BG, g_step_scale);
        draw_text(x0 + 5 * 8 * g_step_scale, y, g_names[i],
                  COL_TEXT, COL_BG, g_step_scale);
        y += 8 * g_step_scale + 6;
    }
    // Barra de progresso.
    int bw = bar_w(), bx = ((int)g_w - bw) / 2, by = bar_y();
    fill_rect(bx - 1, by - 1, bw + 2, 14, COL_BAR_BD);
    fill_rect(bx, by, bw, 12, COL_BAR_BG);
    int fill = (bw * done) / N_STEPS;
    if (fill > 0) fill_rect(bx, by, fill, 12, COL_ACCENT);
    // Rodape: versao do /etc/issue (primeira linha) ou fallback.
    static char version[64];
    static int version_read = 0;
    if (!version_read) {
        version_read = 1;
        version[0] = 0;
        char tmp[128];
        long n = file_read("/etc/issue", tmp, sizeof(tmp) - 1);
        if (n > 0) {
            tmp[n] = 0;
            int j = 0;
            while (j < n && tmp[j] != '\n' && j < 60) {
                version[j] = tmp[j];
                j++;
            }
            version[j] = 0;
        }
        if (version[0] == 0) {
            const char *fb = "OvsbOS ORRA";
            int k = 0;
            while (fb[k]) { version[k] = fb[k]; k++; }
            version[k] = 0;
        }
    }
    draw_text_centered((int)g_h - 24, version, COL_PENDING, COL_BG, 1);
}

static void splash_main(void) {
    // Estado inicial: kernel OK (o splash so existe depois dele),
    // resto pendente — o init atualiza via /tmp/splash.progress.
    for (int i = 0; i < N_STEPS; i++) g_state[i] = ST_PENDING;
    g_state[0] = ST_OK;
    if (fb_open() != 0) {
        putstr("SPLASH: sem fb, saindo\n");
        lsys1(L_SYS_EXIT_GROUP, 0);
        for (;;) {}
    }
    g_w = g_fb.width;
    g_h = g_fb.height;
    if (g_w >= 640) {
        g_title_scale = 4; g_sub_scale = 2; g_step_scale = 2;
    } else {
        g_title_scale = 2; g_sub_scale = 1; g_step_scale = 1;
    }
    // Primeiro quadro COMPLETO antes do marcador: o harness captura
    // ao ver "no ar" e o draw_all escreve direto no fb mapeado (sem
    // back buffer) — sem isso a captura pegava o quadro no meio do
    // desenho (fundo pronto, barra ainda vazia — run11: fill 0,00).
    draw_all(0);
    fb_flush();
    line_reset();
    line_str("SPLASH: no ar ");
    line_num((long)g_w);
    line_str("x");
    line_num((long)g_h);
    line_write();
    long t0 = now_ms();
    long deadline = t0 + 180000; // 180 s sem desktop: desiste
    int spin = 0;
    int need_draw = 0;
    for (;;) {
        int changed = progress_poll();
        // X no ar? (xserver.pid do xdm-server, ou desktop-up do
        // Xsetup_0 — o que aparecer primeiro; ver o cabecalho.)
        // O desktop e o ULTIMO passo (indice N_STEPS-1).
        if (g_state[N_STEPS - 1] != ST_OK
            && (file_exists("/tmp/.desktop-up")
                || file_exists("/tmp/xserver.pid"))) {
            g_state[N_STEPS - 1] = ST_OK;
            changed = 1;
            putstr("SPLASH: passo desktop ok\n");
        }
        // Algum passo carregando? Anima o spinner.
        int loading = 0;
        for (int i = 0; i < N_STEPS; i++)
            if (g_state[i] == ST_LOADING) loading = 1;
        if (changed || need_draw) {
            draw_all(spin);
            fb_flush();
            need_draw = 0;
        } else if (loading) {
            spin++;
            draw_all(spin);
            fb_flush();
        }
        if (g_state[N_STEPS - 1] == ST_OK) {
            // Desktop no ar: registra o estado final e sai — o X
            // assume a tela direto (o splash nao limpa o fb; o
            // greeter repinta tudo).
            file_append("/tmp/splash.progress", "desktop ok\n");
            file_write("/tmp/splash.done", "ok\n");
            // NAO repintar: o X ja e dono do fb; draw_all aqui
            // apagava o greeter no PC real.
            putstr("SPLASH: desktop no ar, saindo\n");
            lsys1(L_SYS_EXIT_GROUP, 0);
            for (;;) {}
        }
        if (now_ms() >= deadline) {
            file_write("/tmp/splash.done", "timeout\n");
            putstr("SPLASH: timeout sem desktop, saindo\n");
            lsys1(L_SYS_EXIT_GROUP, 1);
            for (;;) {}
        }
        sleep_ms(100);
    }
}

__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    splash_main();
    lsys1(L_SYS_EXIT_GROUP, 1);
    for (;;) {}
}

// Entry point (_start): padrao do ext2test.c — o link.ld espera
// `_start`; o _start naked le o RSP de entrada sem prologo.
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
