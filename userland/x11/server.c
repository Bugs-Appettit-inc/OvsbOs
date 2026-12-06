// server.c — Servidor X11 mínimo nativo (Fase 6).
//
// Subconjunto do protocolo X11 (little-endian) sobre socket Unix
// (/tmp/.X11-unix/X0). Gerencia janelas (árvore, z-order), desenho
// (backing pixmap por janela + compositing no /dev/fb0), entrada
// (teclado PS/2 via /dev/input/event0, mouse via /dev/input/mice),
// foco (click-to-focus), frames (borda + barra de título + botão
// fechar, estilo Openbox) e eventos.
// Lança o WM (/bin/wm) e o terminal (/bin/term) via fork+execve.
// Syscalls NATIVAS (int 0x80).
#include "libx11.h"
#include "font8x8.h"

// --- syscalls nativas ---
#define SYS_EXIT 1
#define SYS_WRITE 2
#define SYS_READ 3
#define SYS_OPEN 4
#define SYS_MMAP 5
#define SYS_IOCTL 6
#define SYS_CLOSE 7
#define SYS_SOCKET 8
#define SYS_BIND 9
#define SYS_LISTEN 10
#define SYS_ACCEPT 11
#define SYS_CONNECT 12
#define SYS_POLL 13
#define SYS_MEMFD_CREATE 14
#define SYS_MUNMAP 16
#define SYS_YIELD 17
#define SYS_BRK 19
#define SYS_WAITPID 20
#define SYS_FORK 21
#define SYS_EXECVE 22
#define SYS_GETPID 23

#define FB_INFO 0x4600
#define FB_FLUSH 0x4601

typedef unsigned long size_t;

static long syscall3(long n, long a1, long a2, long a3) {
    long r;
    __asm__ volatile("int $0x80"
                     : "=a"(r)
                     : "a"(n), "D"(a1), "S"(a2), "d"(a3)
                     : "rcx", "r11", "memory");
    return r;
}
static long syscall6(long n, long a1, long a2, long a3, long a4, long a5,
                     long a6) {
    long r;
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    __asm__ volatile("int $0x80"
                     : "=a"(r)
                     : "a"(n), "D"(a1), "S"(a2), "d"(a3), "r"(r10), "r"(r8),
                       "r"(r9)
                     : "rcx", "r11", "memory");
    return r;
}
static long sys_write(int fd, const void *b, size_t n) {
    return syscall3(SYS_WRITE, fd, (long)b, (long)n);
}
static long sys_read(int fd, void *b, size_t n) {
    return syscall3(SYS_READ, fd, (long)b, (long)n);
}
static long sys_open(const char *p) { return syscall3(SYS_OPEN, (long)p, 0, 0); }
static long sys_close(int fd) { return syscall3(SYS_CLOSE, fd, 0, 0); }
static long sys_socket(void) { return syscall3(SYS_SOCKET, 0, 0, 0); }
static long sys_bind(int fd, const void *path, size_t len) {
    return syscall3(SYS_BIND, fd, (long)path, (long)len);
}
static long sys_listen(int fd) { return syscall3(SYS_LISTEN, fd, 0, 0); }
static long sys_accept(int fd) { return syscall3(SYS_ACCEPT, fd, 0, 0); }
static long sys_ioctl(int fd, long cmd, void *arg) {
    return syscall3(SYS_IOCTL, fd, cmd, (long)arg);
}
static long sys_mmap(void *a, size_t n, int pr, int fl, int fd, long off) {
    return syscall6(SYS_MMAP, (long)a, (long)n, pr, fl, fd, off);
}
static long sys_poll(void *fds, unsigned long nfds, long timeout) {
    return syscall3(SYS_POLL, (long)fds, (long)nfds, timeout);
}
static long sys_fork(void) { return syscall3(SYS_FORK, 0, 0, 0); }
static long sys_execve(const char *p, char *const *argv) {
    return syscall3(SYS_EXECVE, (long)p, (long)argv, 0);
}
static __attribute__((unused)) long sys_waitpid(long pid, int *st) {
    return syscall3(SYS_WAITPID, pid, (long)st, 0);
}
static void sys_exit(int c) {
    syscall3(SYS_EXIT, c, 0, 0);
    __builtin_unreachable();
}
static void sys_yield(void) { syscall3(SYS_YIELD, 0, 0, 0); }

// --- utilidades ---
static size_t strlen_(const char *s) {
    size_t n = 0;
    while (s[n])
        n++;
    return n;
}
static void memcpy_(void *d, const void *s, size_t n) {
    unsigned char *dd = d;
    const unsigned char *ss = s;
    for (size_t i = 0; i < n; i++)
        dd[i] = ss[i];
}
static void memset_(void *d, int v, size_t n) {
    unsigned char *dd = d;
    for (size_t i = 0; i < n; i++)
        dd[i] = (unsigned char)v;
}
static __attribute__((unused)) int streq_(const char *a, const char *b) {
    size_t i = 0;
    while (a[i] && b[i]) {
        if (a[i] != b[i])
            return 0;
        i++;
    }
    return a[i] == b[i];
}
static void print(const char *s) { sys_write(1, s, strlen_(s)); }

// LE helpers.
static unsigned short get16(const unsigned char *p) {
    return (unsigned short)(p[0] | (p[1] << 8));
}
static unsigned int get32(const unsigned char *p) {
    return (unsigned int)p[0] | ((unsigned int)p[1] << 8) |
           ((unsigned int)p[2] << 16) | ((unsigned int)p[3] << 24);
}
static void put16(unsigned char *p, unsigned short v) {
    p[0] = (unsigned char)(v & 0xFF);
    p[1] = (unsigned char)((v >> 8) & 0xFF);
}
static void put32(unsigned char *p, unsigned int v) {
    p[0] = (unsigned char)(v & 0xFF);
    p[1] = (unsigned char)((v >> 8) & 0xFF);
    p[2] = (unsigned char)((v >> 16) & 0xFF);
    p[3] = (unsigned char)((v >> 24) & 0xFF);
}

// --- framebuffer ---
typedef struct {
    unsigned int width, height, pitch, bpp;
    unsigned int *pixels; // mapeado (B8G8R8A8, como o vesa)
} FbInfo;
static FbInfo g_fb;

static unsigned int g_screen_w = 1280, g_screen_h = 800;

// --- janelas ---
#define MAX_WINDOWS 64
#define MAX_CLIENTS 16
#define MAX_GCS 64
#define TITLEBAR_H 20
#define BORDER_W 2

typedef struct Win Win;
struct Win {
    unsigned int id;
    Win *parent;
    Win *first_child; // filhos (z-order: primeiro = mais abaixo)
    Win *next_sib, *prev_sib;
    int x, y; // relativo ao pai
    unsigned int w, h;
    unsigned int border;
    int mapped;
    unsigned long bg_pixel;
    unsigned long event_mask;
    int override_redirect;
    char title[64];
    unsigned int *pix; // backing pixmap (w*h), NULL p/ root (usa o fb)
    int owner; // índice do cliente dono (-1 = servidor/root)
    int dirty; // precisa recompor
};

typedef struct {
    unsigned int id;
    unsigned long fg, bg;
    int owner;
} GC;

typedef struct {
    int fd;
    int used;
    unsigned char buf[4096];
    int buf_len;
    int setup_done;
} Client;

static Win g_windows[MAX_WINDOWS];
static int g_nwindows = 0;
static GC g_gcs[MAX_GCS];
static int g_ngcs = 0;
static Client g_clients[MAX_CLIENTS];
static Win *g_root = 0;
static Win *g_focus = 0; // janela com foco de entrada
static int g_fb_fd = -1; // fd de /dev/fb0 (aberto no main)
static int g_ptr_x = 640, g_ptr_y = 400; // posição do ponteiro
static int g_btn_state = 0; // botões do mouse (bitmask)
static Win *g_drag_win = 0; // janela sendo arrastada (move)
static int g_drag_off_x = 0, g_drag_off_y = 0;
static int g_shift = 0, g_ctrl = 0, g_alt = 0;

// --- alocação de backing pixmap (mmap anônimo) ---
static unsigned int *alloc_pix(unsigned int w, unsigned int h) {
    if (w == 0 || h == 0 || w > 2048 || h > 2048)
        return 0;
    size_t n = (size_t)w * h * 4;
    // mmap anônimo: addr=0, len=n, prot=3 (RW), flags=0x22 (PRIVATE|ANON),
    // fd=-1, off=0.
    long p = sys_mmap(0, n, 3, 0x22, -1, 0);
    if (p <= 0)
        return 0;
    return (unsigned int *)p;
}

static Win *win_new(void) {
    if (g_nwindows >= MAX_WINDOWS)
        return 0;
    Win *w = &g_windows[g_nwindows++];
    memset_(w, 0, sizeof(*w));
    w->owner = -1;
    return w;
}
static Win *win_find(unsigned int id) {
    for (int i = 0; i < g_nwindows; i++)
        if (g_windows[i].id == id)
            return &g_windows[i];
    return 0;
}
// Remove a janela da lista de filhos do pai (mantém o slot).
static void win_unlink(Win *w) {
    if (!w->parent)
        return;
    if (w->prev_sib)
        w->prev_sib->next_sib = w->next_sib;
    else
        w->parent->first_child = w->next_sib;
    if (w->next_sib)
        w->next_sib->prev_sib = w->prev_sib;
    w->parent = 0;
    w->next_sib = w->prev_sib = 0;
}
// Anexa como ÚLTIMO filho (topo do z-order).
static void win_link_top(Win *w, Win *parent) {
    w->parent = parent;
    w->prev_sib = 0;
    w->next_sib = 0;
    if (!parent->first_child) {
        parent->first_child = w;
        return;
    }
    Win *c = parent->first_child;
    while (c->next_sib)
        c = c->next_sib;
    c->next_sib = w;
    w->prev_sib = c;
}
// Sobe a janela para o topo do z-order entre os irmãos.
static void win_raise(Win *w) {
    Win *parent = w->parent; // salvar ANTES do unlink (que zera w->parent)
    if (!parent)
        return;
    win_unlink(w);
    win_link_top(w, parent);
}
// Posição absoluta na tela.
static void win_abs(Win *w, int *ax, int *ay) {
    int x = w->x, y = w->y;
    Win *p = w->parent;
    while (p) {
        x += p->x;
        y += p->y;
        p = p->parent;
    }
    *ax = x;
    *ay = y;
}

// --- desenho no backing pixmap ---
static void pix_fill(Win *w, int x, int y, unsigned int ww, unsigned int hh,
                     unsigned int color) {
    if (!w->pix)
        return;
    if (x < 0) {
        if ((int)ww <= -x)
            return;
        ww -= (unsigned int)(-x);
        x = 0;
    }
    if (y < 0) {
        if ((int)hh <= -y)
            return;
        hh -= (unsigned int)(-y);
        y = 0;
    }
    if ((unsigned int)x >= w->w || (unsigned int)y >= w->h)
        return;
    if ((unsigned int)x + ww > w->w)
        ww = w->w - (unsigned int)x;
    if ((unsigned int)y + hh > w->h)
        hh = w->h - (unsigned int)y;
    for (unsigned int j = 0; j < hh; j++) {
        unsigned int *row = w->pix + (size_t)(y + (int)j) * w->w + x;
        for (unsigned int i = 0; i < ww; i++)
            row[i] = color;
    }
}
static void pix_pixel(Win *w, int x, int y, unsigned int color) {
    if (!w->pix)
        return;
    if (x < 0 || y < 0 || (unsigned int)x >= w->w || (unsigned int)y >= w->h)
        return;
    w->pix[(size_t)y * w->w + x] = color;
}
static void pix_line(Win *w, int x0, int y0, int x1, int y1,
                     unsigned int color) {
    int dx = x1 - x0, dy = y1 - y0;
    int steps = dx < 0 ? -dx : dx;
    int sy = dy < 0 ? -dy : dy;
    if (sy > steps)
        steps = sy;
    if (steps == 0) {
        pix_pixel(w, x0, y0, color);
        return;
    }
    for (int i = 0; i <= steps; i++) {
        int x = x0 + dx * i / steps;
        int y = y0 + dy * i / steps;
        pix_pixel(w, x, y, color);
    }
}
// Desenha um caractere 8x8 no backing (fg; bg=-1 = transparente).
static void pix_char(Win *w, int x, int y, char c, unsigned int fg,
                     unsigned int bg) {
    if ((unsigned char)c < 32 || (unsigned char)c > 126)
        return;
    const unsigned char *g = app_font8x8[(unsigned char)c - 32];
    for (int row = 0; row < 8; row++) {
        unsigned char bits = g[row];
        for (int col = 0; col < 8; col++) {
            // Fonte LSB-first: bit 0 = coluna da esquerda.
            if (bits & (1u << col))
                pix_pixel(w, x + col, y + row, fg);
            else if (bg != 0xFFFFFFFFu)
                pix_pixel(w, x + col, y + row, bg);
        }
    }
}
static __attribute__((unused)) void pix_text(Win *w, int x, int y, const char *s, unsigned int fg,
                     unsigned int bg) {
    int cx = x;
    while (*s) {
        pix_char(w, cx, y, *s, fg, bg);
        cx += 8;
        s++;
    }
}

// --- compositing no fb ---
// Desenha a janela (e os filhos) no fb, em z-order.
static void composite_win(Win *w) {
    if (!w->mapped)
        return;
    int ax, ay;
    win_abs(w, &ax, &ay);
    // Conteúdo.
    if (w->pix) {
        for (unsigned int j = 0; j < w->h; j++) {
            int sy = ay + (int)j;
            if (sy < 0 || sy >= (int)g_screen_h)
                continue;
            for (unsigned int i = 0; i < w->w; i++) {
                int sx = ax + (int)i;
                if (sx < 0 || sx >= (int)g_screen_w)
                    continue;
                g_fb.pixels[(size_t)sy * g_fb.width + sx] =
                    w->pix[(size_t)j * w->w + i];
            }
        }
    }
    // Filhos (acima).
    for (Win *c = w->first_child; c; c = c->next_sib)
        composite_win(c);
}
// Desenha o frame (borda + barra de título + botão fechar) de uma
// janela top-level. Chamado ANTES do conteúdo (o frame fica atrás do
// conteúdo, mas a barra de título fica acima dele).
static void draw_frame(Win *w) {
    if (!w->parent || w->parent != g_root || w->override_redirect)
        return;
    int ax, ay;
    win_abs(w, &ax, &ay);
    int focused = (w == g_focus);
    unsigned int title_bg = focused ? 0x2A5A9Au : 0x555555u;
    unsigned int border_c = focused ? 0x2A5A9Au : 0x777777u;
    unsigned int title_fg = 0xFFFFFFu;
    // Barra de título: (ax-2, ay-TITLEBAR_H) .. (ax+w+2, ay).
    int tx = ax - (int)BORDER_W, ty = ay - TITLEBAR_H;
    int tw = (int)w->w + 2 * (int)BORDER_W, th = TITLEBAR_H;
    for (int j = 0; j < th; j++) {
        int sy = ty + j;
        if (sy < 0 || sy >= (int)g_screen_h)
            continue;
        for (int i = 0; i < tw; i++) {
            int sx = tx + i;
            if (sx < 0 || sx >= (int)g_screen_w)
                continue;
            g_fb.pixels[(size_t)sy * g_fb.width + sx] = title_bg;
        }
    }
    // Título (texto).
    {
        int cx = tx + 6, cy = ty + 6;
        const char *s = w->title;
        if (!s[0])
            s = "janela";
        for (int k = 0; s[k] && k < 40; k++) {
            if ((unsigned char)s[k] < 32 || (unsigned char)s[k] > 126)
                continue;
            const unsigned char *g = app_font8x8[(unsigned char)s[k] - 32];
            for (int row = 0; row < 8; row++) {
                unsigned char bits = g[row];
                for (int col = 0; col < 8; col++) {
                    // Fonte LSB-first: bit 0 = coluna da esquerda.
                    if (bits & (1u << col)) {
                        int px = cx + col, py = cy + row;
                        if (px >= 0 && px < (int)g_screen_w && py >= 0 &&
                            py < (int)g_screen_h)
                            g_fb.pixels[(size_t)py * g_fb.width + px] =
                                title_fg;
                    }
                }
            }
            cx += 8;
        }
    }
    // Botão fechar (X): quadrado 14x14 no canto direito da barra.
    {
        int bx = tx + tw - 18, by = ty + 3;
        for (int j = 0; j < 14; j++)
            for (int i = 0; i < 14; i++) {
                int px = bx + i, py = by + j;
                if (px < 0 || px >= (int)g_screen_w || py < 0 ||
                    py >= (int)g_screen_h)
                    continue;
                unsigned int c = 0xC04040u;
                // X branco no meio.
                if ((i >= 3 && i <= 10 && j == i - 3 + 3) ||
                    (i >= 3 && i <= 10 && j == 10 - (i - 3)))
                    c = 0xFFFFFFu;
                if (i == 0 || j == 0 || i == 13 || j == 13)
                    c = 0x802020u;
                g_fb.pixels[(size_t)py * g_fb.width + px] = c;
            }
    }
    // Bordas laterais e inferior.
    for (unsigned int j = 0; j < w->h + TITLEBAR_H; j++) {
        int sy = ay - TITLEBAR_H + (int)j;
        if (sy < 0 || sy >= (int)g_screen_h)
            continue;
        for (unsigned int k = 0; k < BORDER_W; k++) {
            int lx = ax - (int)BORDER_W + (int)k;
            int rx = ax + (int)w->w + (int)k;
            if (lx >= 0 && lx < (int)g_screen_w)
                g_fb.pixels[(size_t)sy * g_fb.width + lx] = border_c;
            if (rx >= 0 && rx < (int)g_screen_w)
                g_fb.pixels[(size_t)sy * g_fb.width + rx] = border_c;
        }
    }
    for (unsigned int i = 0; i < w->w + 2 * BORDER_W; i++) {
        int sx = ax - (int)BORDER_W + (int)i;
        int sy = ay + (int)w->h;
        if (sx >= 0 && sx < (int)g_screen_w && sy >= 0 &&
            sy < (int)g_screen_h)
            g_fb.pixels[(size_t)sy * g_fb.width + sx] = border_c;
        int sy2 = ay + (int)w->h + 1;
        if (sx >= 0 && sx < (int)g_screen_w && sy2 >= 0 &&
            sy2 < (int)g_screen_h)
            g_fb.pixels[(size_t)sy2 * g_fb.width + sx] = border_c;
    }
}

// Recompõe a tela toda: fundo + frames + janelas (z-order).
static void composite_all(void) {
    // Fundo (root): preenche com a cor do root.
    unsigned int bg = g_root->bg_pixel;
    for (unsigned int j = 0; j < g_screen_h; j++)
        for (unsigned int i = 0; i < g_screen_w; i++)
            g_fb.pixels[(size_t)j * g_fb.width + i] = bg;
    // Frames dos top-level (antes do conteúdo).
    for (Win *c = g_root->first_child; c; c = c->next_sib) {
        if (c->mapped)
            draw_frame(c);
    }
    // Conteúdo (z-order).
    for (Win *c = g_root->first_child; c; c = c->next_sib)
        composite_win(c);
    // Cursor do mouse (seta 12x12, branco com contorno preto).
    {
        static const unsigned char arrow[12] = {
            0x80, 0xC0, 0xE0, 0xF0, 0xF8, 0xFC, 0xFE, 0xFF,
            0xFE, 0xFC, 0xF8, 0xF0,
        };
        for (int j = 0; j < 12; j++) {
            for (int i = 0; i < 8; i++) {
                if (arrow[j] & (0x80 >> i)) {
                    int px = g_ptr_x + i, py = g_ptr_y + j;
                    if (px >= 0 && px < (int)g_screen_w && py >= 0 &&
                        py < (int)g_screen_h)
                        g_fb.pixels[(size_t)py * g_fb.width + px] =
                            0xFFFFFFu;
                }
            }
        }
    }
    sys_ioctl(g_fb_fd, FB_FLUSH, 0);
}

// --- eventos / replies ---
static int g_wm_client = -1; // cliente inscrito no root (SubstructureNotify)

static void send_to_client(int ci, const unsigned char *b, size_t n) {
    if (ci < 0 || ci >= MAX_CLIENTS || !g_clients[ci].used)
        return;
    size_t sent = 0;
    while (sent < n) {
        long r = sys_write(g_clients[ci].fd, b + sent, n - sent);
        if (r <= 0)
            return;
        sent += (size_t)r;
    }
}
static void send_event_to_owner(Win *w, const unsigned char *ev32) {
    if (w->owner < 0)
        return;
    send_to_client(w->owner, ev32, 32);
}
static void make_event(unsigned char *ev, unsigned char type,
                       unsigned char detail, unsigned int win,
                       int root_x, int root_y, int ev_x, int ev_y,
                       unsigned int state) {
    memset_(ev, 0, 32);
    ev[0] = type;
    ev[1] = detail;
    put32(ev + 12, win);
    put32(ev + 8, g_root->id);
    put16(ev + 20, (unsigned short)root_x);
    put16(ev + 22, (unsigned short)root_y);
    put16(ev + 24, (unsigned short)ev_x);
    put16(ev + 26, (unsigned short)ev_y);
    put16(ev + 28, (unsigned short)state);
    ev[30] = 1;
}
static void send_expose(Win *w) {
    if ((w->event_mask & ExposureMask) == 0)
        return;
    unsigned char ev[32];
    memset_(ev, 0, sizeof(ev));
    ev[0] = Expose;
    put32(ev + 4, w->id);
    put16(ev + 8, 0);
    put16(ev + 10, 0);
    put16(ev + 12, (unsigned short)w->w);
    put16(ev + 14, (unsigned short)w->h);
    put16(ev + 16, 0);
    send_event_to_owner(w, ev);
}
static void send_configure(Win *w) {
    if ((w->event_mask & StructureNotifyMask) == 0)
        return;
    unsigned char ev[32];
    memset_(ev, 0, sizeof(ev));
    ev[0] = ConfigureNotify;
    put32(ev + 4, w->id);
    put32(ev + 8, w->id);
    put32(ev + 12, w->parent ? w->parent->id : 0);
    put16(ev + 16, (unsigned short)w->x);
    put16(ev + 18, (unsigned short)w->y);
    put16(ev + 20, (unsigned short)w->w);
    put16(ev + 22, (unsigned short)w->h);
    put16(ev + 24, (unsigned short)w->border);
    ev[26] = 1;
    send_event_to_owner(w, ev);
}
// Envia um evento de estrutura para o WM (SubstructureNotify no root).
static void send_root_notify(const unsigned char *ev) {
    if ((g_root->event_mask & SubstructureNotifyMask) == 0)
        return;
    if (g_wm_client >= 0)
        send_to_client(g_wm_client, ev, 32);
}
static void send_map_notify(Win *w) {
    if ((w->event_mask & StructureNotifyMask) != 0) {
        unsigned char ev[32];
        memset_(ev, 0, sizeof(ev));
        ev[0] = MapNotify;
        put32(ev + 4, w->id);
        put32(ev + 8, w->id);
        ev[12] = 1;
        send_event_to_owner(w, ev);
    }
    {
        unsigned char ev[32];
        memset_(ev, 0, sizeof(ev));
        ev[0] = MapNotify;
        put32(ev + 4, w->id);
        put32(ev + 8, w->id);
        ev[12] = 1;
        send_root_notify(ev);
    }
}
static void send_unmap_notify(Win *w) {
    unsigned char ev[32];
    memset_(ev, 0, sizeof(ev));
    ev[0] = UnmapNotify;
    put32(ev + 4, w->id);
    put32(ev + 8, w->id);
    ev[12] = 1;
    send_event_to_owner(w, ev);
    send_root_notify(ev);
}
static void send_destroy_notify(Win *w) {
    unsigned char ev[32];
    memset_(ev, 0, sizeof(ev));
    ev[0] = DestroyNotify;
    put32(ev + 4, w->id);
    put32(ev + 8, w->id);
    send_event_to_owner(w, ev);
    send_root_notify(ev);
}

// Foco: muda o foco de entrada (envia FocusOut/FocusIn).
static void set_focus(Win *w) {
    if (w == g_focus)
        return;
    Win *old = g_focus;
    g_focus = w;
    if (old && (old->event_mask & FocusChangeMask)) {
        unsigned char ev[32];
        memset_(ev, 0, sizeof(ev));
        ev[0] = FocusOut;
        put32(ev + 12, old->id);
        send_event_to_owner(old, ev);
    }
    if (w && (w->event_mask & FocusChangeMask)) {
        unsigned char ev[32];
        memset_(ev, 0, sizeof(ev));
        ev[0] = FocusIn;
        put32(ev + 12, w->id);
        send_event_to_owner(w, ev);
    }
    composite_all();
}

// Encontra a janela top-level no ponto (x,y) (a mais acima).
static Win *win_at(int x, int y) {
    Win *found = 0;
    for (Win *c = g_root->first_child; c; c = c->next_sib) {
        if (!c->mapped)
            continue;
        int ax, ay;
        win_abs(c, &ax, &ay);
        int x0 = ax - (int)BORDER_W, y0 = ay - TITLEBAR_H;
        int x1 = ax + (int)c->w + (int)BORDER_W;
        int y1 = ay + (int)c->h + (int)BORDER_W;
        if (c->override_redirect) {
            x0 = ax;
            y0 = ay;
            x1 = ax + (int)c->w;
            y1 = ay + (int)c->h;
        }
        if (x >= x0 && x < x1 && y >= y0 && y < y1)
            found = c;
    }
    return found;
}
static int in_close_button(Win *w, int x, int y) {
    if (w->override_redirect)
        return 0;
    int ax, ay;
    win_abs(w, &ax, &ay);
    int bx = ax + (int)w->w - 16;
    int by = ay - TITLEBAR_H + 3;
    return x >= bx && x < bx + 14 && y >= by && y < by + 14;
}
static int in_titlebar(Win *w, int x, int y) {
    if (w->override_redirect)
        return 0;
    int ax, ay;
    win_abs(w, &ax, &ay);
    return x >= ax - (int)BORDER_W && x < ax + (int)w->w + (int)BORDER_W &&
           y >= ay - TITLEBAR_H && y < ay;
}

// --- GC ---
static GC *gc_find(unsigned int id, int owner) {
    for (int i = 0; i < g_ngcs; i++)
        if (g_gcs[i].id == id && g_gcs[i].owner == owner)
            return &g_gcs[i];
    return 0;
}
static GC *gc_new(unsigned int id, int owner) {
    if (g_ngcs >= MAX_GCS)
        return 0;
    GC *g = &g_gcs[g_ngcs++];
    g->id = id;
    g->owner = owner;
    g->fg = 0xFFFFFFu;
    g->bg = 0x000000u;
    return g;
}

// Destroi uma janela (e os filhos), avisa e recompõe.
static void destroy_window(Win *w) {
    // Filhos primeiro.
    Win *c = w->first_child;
    while (c) {
        Win *n = c->next_sib;
        destroy_window(c);
        c = n;
    }
    send_destroy_notify(w);
    if (g_focus == w)
        set_focus(g_root);
    if (g_drag_win == w)
        g_drag_win = 0;
    win_unlink(w);
    w->id = 0;
    w->mapped = 0;
    composite_all();
}

// --- dispatch de requests ---
// Lê exatamente n bytes do socket do cliente (com buffer interno).
static int client_read_exact(int ci, void *buf, size_t n) {
    unsigned char *p = buf;
    size_t got = 0;
    Client *cl = &g_clients[ci];
    while (got < n) {
        // Primeiro o buffer interno.
        if (cl->buf_len > 0) {
            size_t take = (size_t)cl->buf_len;
            if (take > n - got)
                take = n - got;
            memcpy_(p + got, cl->buf, take);
            // Compacta.
            for (int i = 0; i < cl->buf_len - (int)take; i++)
                cl->buf[i] = cl->buf[take + i];
            cl->buf_len -= (int)take;
            got += take;
            continue;
        }
        long r = sys_read(cl->fd, p + got, n - got);
        if (r <= 0)
            return -1;
        got += (size_t)r;
    }
    return 0;
}
// Lê o próximo request (cabeçalho de 4 bytes + resto). Retorna o
// opcode, ou -1 se o cliente fechou, -2 se não há dado (poll).
static int client_next_req(int ci, unsigned char *hdr, unsigned char *body,
                           size_t body_cap, size_t *body_len) {
    Client *cl = &g_clients[ci];
    // Tenta ler o cabeçalho (4 bytes) sem bloquear: se o buffer
    // interno tem <4, faz poll.
    if (cl->buf_len < 4) {
        struct {
            int fd;
            short events;
            short revents;
        } pfd;
        pfd.fd = cl->fd;
        pfd.events = 1;
        pfd.revents = 0;
        if (sys_poll(&pfd, 1, 0) <= 0 || pfd.revents == 0)
            return -2;
        long r = sys_read(cl->fd, cl->buf + cl->buf_len,
                          sizeof(cl->buf) - (size_t)cl->buf_len);
        if (r <= 0)
            return -1;
        cl->buf_len += (int)r;
        if (cl->buf_len < 4)
            return -2;
    }
    memcpy_(hdr, cl->buf, 4);
    for (int i = 0; i < cl->buf_len - 4; i++)
        cl->buf[i] = cl->buf[4 + i];
    cl->buf_len -= 4;
    unsigned int len_words = get16(hdr + 2);
    if (len_words < 1 || len_words > 1024)
        return -1;
    size_t total = (size_t)len_words * 4;
    size_t rest = total - 4;
    if (rest > body_cap)
        return -1;
    if (client_read_exact(ci, body, rest) < 0)
        return -1;
    *body_len = rest;
    return hdr[0];
}

static void handle_request(int ci, unsigned char op,
                           const unsigned char *hdr,
                           const unsigned char *body, size_t body_len) {
    Win *w;
    GC *gc;
    switch (op) {
    case X_CreateWindow: {
        // body: wid@0, parent@4, x@8, y@10, w@12, h@14, border@16,
        // class@18, visual@20, mask@24, values@28...
        if (body_len < 28)
            return;
        unsigned int wid = get32(body + 0);
        unsigned int parent_id = get32(body + 4);
        int x = (short)get16(body + 8);
        int y = (short)get16(body + 10);
        unsigned int ww = get16(body + 12);
        unsigned int hh = get16(body + 14);
        unsigned int border = get16(body + 16);
        unsigned int mask = get32(body + 24);
        Win *parent = win_find(parent_id);
        if (!parent)
            parent = g_root;
        Win *nw = win_new();
        if (!nw)
            return;
        nw->id = wid;
        nw->x = x;
        nw->y = y;
        nw->w = ww ? ww : 1;
        nw->h = hh ? hh : 1;
        nw->border = border;
        nw->bg_pixel = 0x000000u;
        nw->event_mask = 0;
        nw->owner = ci;
        nw->mapped = 0;
        // value-list (na ordem das máscaras, a partir de body+28).
        size_t voff = 28;
        if (mask & CWBackPixmap) {
            voff += 4;
        }
        if (mask & CWBackPixel) {
            nw->bg_pixel = get32(body + voff);
            voff += 4;
        }
        if (mask & CWBorderPixmap) {
            voff += 4;
        }
        if (mask & CWBorderPixel) {
            voff += 4;
        }
        if (mask & CWBitGravity) {
            voff += 4;
        }
        if (mask & CWWinGravity) {
            voff += 4;
        }
        if (mask & CWBackingStore) {
            voff += 4;
        }
        if (mask & CWBackingPlanes) {
            voff += 4;
        }
        if (mask & CWBackingPixel) {
            voff += 4;
        }
        if (mask & CWOverrideRedirect) {
            nw->override_redirect = get32(body + voff) ? 1 : 0;
            voff += 4;
        }
        if (mask & CWSaveUnder) {
            voff += 4;
        }
        if (mask & CWEventMask) {
            nw->event_mask = get32(body + voff);
            voff += 4;
        }
        if (mask & CWDontPropagate) {
            voff += 4;
        }
        if (mask & CWColormap) {
            voff += 4;
        }
        if (mask & CWCursor) {
            voff += 4;
        }
        (void)voff;
        nw->pix = alloc_pix(nw->w, nw->h);
        if (nw->pix) {
            for (unsigned int j = 0; j < nw->h; j++)
                for (unsigned int i = 0; i < nw->w; i++)
                    nw->pix[(size_t)j * nw->w + i] = (unsigned int)nw->bg_pixel;
        }
        win_link_top(nw, parent);
        break;
    }
    case X_DestroyWindow: {
        if (body_len < 4)
            return;
        w = win_find(get32(body + 0));
        if (w && w != g_root)
            destroy_window(w);
        break;
    }
    case X_MapWindow: {
        if (body_len < 4)
            return;
        w = win_find(get32(body + 0));
        if (!w || w == g_root)
            return;
        if (!w->mapped) {
            w->mapped = 1;
            win_raise(w);
            send_map_notify(w);
            send_expose(w);
            // Foco só p/ janela normal: override-redirect (taskbar,
            // menus) nunca recebe foco de teclado. Sem isso, a taskbar
            // (que não tem KeyPressMask) roubava o foco do terminal e
            // o teclado não chegava a nenhuma janela. Bug real,
            // encontrado 2026-12-04 00:05 ao depurar o teclado do X11.
            if (!w->override_redirect)
                set_focus(w);
            composite_all();
        }
        break;
    }
    case X_UnmapWindow: {
        if (body_len < 4)
            return;
        w = win_find(get32(body + 0));
        if (!w || w == g_root)
            return;
        if (w->mapped) {
            w->mapped = 0;
            send_unmap_notify(w);
            composite_all();
        }
        break;
    }
    case X_ConfigureWindow: {
        if (body_len < 8)
            return;
        w = win_find(get32(body + 0));
        if (!w || w == g_root)
            return;
        unsigned int mask = get16(body + 4);
        size_t off = 8;
        int changed = 0;
        if (mask & CWX) {
            w->x = (short)get16(body + off);
            off += 2;
            changed = 1;
        }
        if (mask & CWY) {
            w->y = (short)get16(body + off);
            off += 2;
            changed = 1;
        }
        if (mask & CWWidth) {
            w->w = get16(body + off);
            off += 2;
            changed = 1;
        }
        if (mask & CWHeight) {
            w->h = get16(body + off);
            off += 2;
            changed = 1;
        }
        if (mask & CWBorderWidth) {
            w->border = get16(body + off);
            off += 2;
        }
        if (mask & CWSibling) {
            off += 4;
        }
        if (mask & CWStackMode) {
            unsigned int mode = get32(body + off);
            off += 4;
            if (mode == 0) // Above
                win_raise(w);
            changed = 1;
        }
        if (changed) {
            send_configure(w);
            composite_all();
        }
        break;
    }
    case X_ChangeWindowAttributes: {
        if (body_len < 8)
            return;
        w = win_find(get32(body + 0));
        if (!w)
            return;
        unsigned int mask = get32(body + 4);
        size_t off = 8;
        if (mask & CWBackPixmap) {
            off += 4;
        }
        if (mask & CWBackPixel) {
            w->bg_pixel = get32(body + off);
            off += 4;
            if (w->pix) {
                for (unsigned int j = 0; j < w->h; j++)
                    for (unsigned int i = 0; i < w->w; i++)
                        w->pix[(size_t)j * w->w + i] =
                            (unsigned int)w->bg_pixel;
            }
            if (w == g_root)
                composite_all();
        }
        if (mask & CWBorderPixmap) {
            off += 4;
        }
        if (mask & CWBorderPixel) {
            off += 4;
        }
        if (mask & CWBitGravity) {
            off += 4;
        }
        if (mask & CWWinGravity) {
            off += 4;
        }
        if (mask & CWBackingStore) {
            off += 4;
        }
        if (mask & CWBackingPlanes) {
            off += 4;
        }
        if (mask & CWBackingPixel) {
            off += 4;
        }
        if (mask & CWOverrideRedirect) {
            w->override_redirect = get32(body + off) ? 1 : 0;
            off += 4;
        }
        if (mask & CWSaveUnder) {
            off += 4;
        }
        if (mask & CWEventMask) {
            w->event_mask = get32(body + off);
            off += 4;
            // O WM se inscreve no root com SubstructureNotify.
            if (w == g_root &&
                (w->event_mask & SubstructureNotifyMask)) {
                g_wm_client = ci;
                // Reenvia MapNotify das janelas já mapeadas: se o
                // terminal mapeou antes do WM se inscrever, o WM
                // perderia o MapNotify e nunca rastrearia a janela
                // (a taskbar ficava sem o botão). Bug real, encontrado
                // 2026-12-04 00:15 ao depurar o botão da taskbar.
                for (Win *c = g_root->first_child; c; c = c->next_sib) {
                    if (c->mapped && c != g_root)
                        send_map_notify(c);
                }
            }
        }
        if (mask & CWDontPropagate) {
            off += 4;
        }
        if (mask & CWColormap) {
            off += 4;
        }
        if (mask & CWCursor) {
            off += 4;
        }
        (void)off;
        break;
    }
    case X_ChangeProperty: {
        // body: window@0, property@4, type@8, format@12(1B),
        // mode@13(1B), pad, length@16(4B), value@20...
        if (body_len < 20)
            return;
        w = win_find(get32(body + 0));
        if (!w)
            return;
        unsigned int prop = get32(body + 4);
        unsigned char format = body[12];
        unsigned int len = get32(body + 16);
        if (prop == XA_WM_NAME && format == 8 && len < 64) {
            size_t n = len;
            if (n > body_len - 20)
                n = body_len - 20;
            for (size_t i = 0; i < n; i++)
                w->title[i] = (char)body[20 + i];
            w->title[n] = 0;
            composite_all();
        }
        break;
    }
    case X_SetInputFocus: {
        if (body_len < 8)
            return;
        unsigned int fid = get32(body + 0);
        if (fid == (unsigned int)XPointerRoot || fid == 0)
            set_focus(g_root);
        else {
            w = win_find(fid);
            if (w)
                set_focus(w);
        }
        break;
    }
    case X_GetInputFocus: {
        // Reply de 32 bytes: reply=1, revert-to, focus, ...
        unsigned char rep[32];
        memset_(rep, 0, sizeof(rep));
        rep[0] = 1;
        rep[1] = XRevertToParent;
        put32(rep + 8, g_focus ? g_focus->id : 0);
        send_to_client(ci, rep, 32);
        break;
    }
    case X_QueryPointer: {
        // body: window@0. Reply: root, child, root-x/y, win-x/y, mask.
        if (body_len < 4)
            return;
        unsigned int qid = get32(body + 0);
        w = win_find(qid);
        if (!w)
            w = g_root;
        int ax, ay;
        win_abs(w, &ax, &ay);
        Win *child = 0;
        // Filho sob o ponteiro (se for o root, procura top-level).
        if (w == g_root)
            child = win_at(g_ptr_x, g_ptr_y);
        unsigned char rep[32];
        memset_(rep, 0, sizeof(rep));
        rep[0] = 1;
        rep[1] = 1; // same-screen
        put32(rep + 8, g_root->id);
        put32(rep + 12, child ? child->id : 0);
        put16(rep + 16, (unsigned short)g_ptr_x);
        put16(rep + 18, (unsigned short)g_ptr_y);
        put16(rep + 20, (unsigned short)(g_ptr_x - ax));
        put16(rep + 22, (unsigned short)(g_ptr_y - ay));
        put16(rep + 24, (unsigned short)g_btn_state);
        send_to_client(ci, rep, 32);
        break;
    }
    case X_CreateGC: {
        if (body_len < 12)
            return;
        unsigned int gid = get32(body + 0);
        unsigned int mask = get32(body + 8);
        GC *g = gc_new(gid, ci);
        if (!g)
            return;
        size_t off = 12;
        // value-list na ordem das máscaras (só fg/bg importam).
        // Máscaras: function(1<<0), plane-mask(1<<1), fg(1<<2),
        // bg(1<<3), line-width(1<<4), line-style(1<<5), cap(1<<6),
        // join(1<<7), fill-style(1<<8), fill-rule(1<<9), tile(1<<10),
        // stipple(1<<11), ts-x(1<<12), ts-y(1<<13), font(1<<14), ...
        unsigned int bits[32];
        int nb = 0;
        for (int b = 0; b < 23 && off + 4 <= body_len; b++) {
            if (mask & (1u << b)) {
                bits[nb++] = get32(body + off);
                off += 4;
            }
        }
        // fg é o 3º bit setado (1<<2), bg o 4º (1<<3) — mapear por bit.
        {
            int idx = 0;
            for (int b = 0; b < 23; b++) {
                if (!(mask & (1u << b)))
                    continue;
                if (b == 2 && idx < nb)
                    g->fg = bits[idx];
                if (b == 3 && idx < nb)
                    g->bg = bits[idx];
                idx++;
            }
        }
        break;
    }
    case X_ChangeGC: {
        if (body_len < 8)
            return;
        gc = gc_find(get32(body + 0), ci);
        if (!gc)
            return;
        unsigned int mask = get32(body + 4);
        size_t off = 8;
        int idx = 0;
        for (int b = 0; b < 23 && off + 4 <= body_len; b++) {
            if (!(mask & (1u << b)))
                continue;
            unsigned int v = get32(body + off);
            off += 4;
            if (b == 2)
                gc->fg = v;
            if (b == 3)
                gc->bg = v;
            idx++;
        }
        (void)idx;
        break;
    }
    case X_FreeGC: {
        if (body_len < 4)
            return;
        unsigned int gid = get32(body + 0);
        for (int i = 0; i < g_ngcs; i++) {
            if (g_gcs[i].id == gid && g_gcs[i].owner == ci) {
                for (int j = i; j + 1 < g_ngcs; j++)
                    g_gcs[j] = g_gcs[j + 1];
                g_ngcs--;
                break;
            }
        }
        break;
    }
    case X_PolyFillRectangle: {
        if (body_len < 8)
            return;
        w = win_find(get32(body + 0));
        gc = gc_find(get32(body + 4), ci);
        if (!w || !gc || !w->pix)
            return;
        // Retângulos: 8 bytes cada (x,y,w,h), a partir de body+8.
        for (size_t off = 8; off + 8 <= body_len; off += 8) {
            int x = (short)get16(body + off);
            int y = (short)get16(body + off + 2);
            unsigned int rw = get16(body + off + 4);
            unsigned int rh = get16(body + off + 6);
            pix_fill(w, x, y, rw, rh, (unsigned int)gc->fg);
        }
        w->dirty = 1;
        composite_all();
        break;
    }
    case X_PolySegment: {
        if (body_len < 8)
            return;
        w = win_find(get32(body + 0));
        gc = gc_find(get32(body + 4), ci);
        if (!w || !gc || !w->pix)
            return;
        for (size_t off = 8; off + 8 <= body_len; off += 8) {
            int x1 = (short)get16(body + off);
            int y1 = (short)get16(body + off + 2);
            int x2 = (short)get16(body + off + 4);
            int y2 = (short)get16(body + off + 6);
            pix_line(w, x1, y1, x2, y2, (unsigned int)gc->fg);
        }
        w->dirty = 1;
        composite_all();
        break;
    }
    case X_PolyLine: {
        if (body_len < 8)
            return;
        w = win_find(get32(body + 0));
        gc = gc_find(get32(body + 4), ci);
        if (!w || !gc || !w->pix)
            return;
        // Pontos: 4 bytes cada (x,y), a partir de body+8.
        int px = 0, py = 0, first = 1;
        for (size_t off = 8; off + 4 <= body_len; off += 4) {
            int x = (short)get16(body + off);
            int y = (short)get16(body + off + 2);
            if (!first)
                pix_line(w, px, py, x, y, (unsigned int)gc->fg);
            px = x;
            py = y;
            first = 0;
        }
        w->dirty = 1;
        composite_all();
        break;
    }
    case X_PolyText8:
    case X_ImageText8: {
        if (body_len < 12)
            return;
        w = win_find(get32(body + 0));
        gc = gc_find(get32(body + 4), ci);
        if (!w || !gc || !w->pix)
            return;
        int x = (short)get16(body + 8);
        int y = (short)get16(body + 10);
        unsigned int bg = (op == X_ImageText8) ? (unsigned int)gc->bg
                                               : 0xFFFFFFFFu;
        int cx = x;
        for (size_t off = 12; off < body_len; off++) {
            char c = (char)body[off];
            if (c == 0)
                break;
            pix_char(w, cx, y - 7, c, (unsigned int)gc->fg, bg);
            cx += 8;
        }
        w->dirty = 1;
        composite_all();
        break;
    }
    case X_ClearArea: {
        if (body_len < 16)
            return;
        w = win_find(get32(body + 0));
        if (!w || !w->pix)
            return;
        int x = (short)get16(body + 4);
        int y = (short)get16(body + 6);
        unsigned int cw = get16(body + 8);
        unsigned int ch = get16(body + 10);
        int exposures = body[1];
        if (cw == 0)
            cw = w->w - (unsigned int)x;
        if (ch == 0)
            ch = w->h - (unsigned int)y;
        pix_fill(w, x, y, cw, ch, (unsigned int)w->bg_pixel);
        w->dirty = 1;
        composite_all();
        if (exposures)
            send_expose(w);
        break;
    }
    case X_CopyArea: {
        if (body_len < 24)
            return;
        Win *src = win_find(get32(body + 0));
        Win *dst = win_find(get32(body + 4));
        gc = gc_find(get32(body + 8), ci);
        if (!src || !dst || !gc || !src->pix || !dst->pix)
            return;
        int sx = (short)get16(body + 12);
        int sy = (short)get16(body + 14);
        unsigned int cw = get16(body + 16);
        unsigned int ch = get16(body + 18);
        int dx = (short)get16(body + 20);
        int dy = (short)get16(body + 22);
        for (unsigned int j = 0; j < ch; j++) {
            int syy = sy + (int)j, dyy = dy + (int)j;
            if (syy < 0 || dyy < 0 || (unsigned int)syy >= src->h ||
                (unsigned int)dyy >= dst->h)
                continue;
            for (unsigned int i = 0; i < cw; i++) {
                int sxx = sx + (int)i, dxx = dx + (int)i;
                if (sxx < 0 || dxx < 0 || (unsigned int)sxx >= src->w ||
                    (unsigned int)dxx >= dst->w)
                    continue;
                dst->pix[(size_t)dyy * dst->w + dxx] =
                    src->pix[(size_t)syy * src->w + sxx];
            }
        }
        dst->dirty = 1;
        composite_all();
        break;
    }
    case X_InternAtom: {
        // Reply: atom (u32). Só WM_PROTOCOLS/WM_DELETE_WINDOW importam;
        // devolver um id estável por nome (hash simples).
        if (body_len < 8)
            return;
        unsigned int nlen = get16(body + 0);
        unsigned int hash = 0;
        for (unsigned int i = 0; i < nlen && 4 + i < body_len; i++)
            hash = hash * 31 + body[4 + i];
        unsigned char rep[32];
        memset_(rep, 0, sizeof(rep));
        rep[0] = 1;
        put32(rep + 8, 1000 + (hash % 9000));
        send_to_client(ci, rep, 32);
        break;
    }
    case X_GetProperty: {
        // body: window@0, property@4, type@8, long-offset@12,
        // long-length@16. Devolve o WM_NAME (título) se pedido.
        if (body_len < 20)
            return;
        w = win_find(get32(body + 0));
        unsigned int prop = get32(body + 4);
        const char *val = 0;
        unsigned int vlen = 0;
        if (w && prop == XA_WM_NAME) {
            val = w->title;
            vlen = (unsigned int)strlen_(w->title);
        }
        unsigned int words = (vlen + 3) / 4;
        unsigned char rep[32];
        memset_(rep, 0, sizeof(rep));
        rep[0] = 1;
        rep[1] = 8; // format
        put32(rep + 4, words); // length (em palavras)
        put32(rep + 8, val ? 31u : 0u); // type STRING ou None
        put32(rep + 12, 0); // bytes-after
        put32(rep + 16, vlen); // value length (bytes)
        send_to_client(ci, rep, 32);
        if (val && vlen > 0) {
            // Valor (padded a 4).
            unsigned char vbuf[64];
            memset_(vbuf, 0, sizeof(vbuf));
            memcpy_(vbuf, val, vlen);
            send_to_client(ci, vbuf, words * 4);
        }
        break;
    }
    case X_SendEvent: {
        // body: propagate(1B), dest@4, mask@8, event(32B)@12.
        if (body_len < 44)
            return;
        unsigned int dest = get32(body + 4);
        Win *dw = win_find(dest);
        if (dw) {
            unsigned char ev[32];
            memcpy_(ev, body + 12, 32);
            send_event_to_owner(dw, ev);
        }
        break;
    }
    case X_KillClient: {
        if (body_len < 4)
            return;
        unsigned int res = get32(body + 0);
        if (res == 0) {
            // Mata todos os clientes (não usado).
            return;
        }
        w = win_find(res);
        if (w && w != g_root)
            destroy_window(w);
        break;
    }
    case X_GetGeometry: {
        if (body_len < 4)
            return;
        w = win_find(get32(body + 0));
        if (!w)
            return;
        unsigned char rep[32];
        memset_(rep, 0, sizeof(rep));
        rep[0] = 1;
        rep[1] = 24; // depth
        put32(rep + 8, w->parent ? w->parent->id : 0);
        put16(rep + 12, (unsigned short)w->x);
        put16(rep + 14, (unsigned short)w->y);
        put16(rep + 16, (unsigned short)w->w);
        put16(rep + 18, (unsigned short)w->h);
        put16(rep + 20, (unsigned short)w->border);
        send_to_client(ci, rep, 32);
        break;
    }
    case X_QueryTree: {
        // Reply mínimo: root, parent, 0 filhos.
        if (body_len < 4)
            return;
        w = win_find(get32(body + 0));
        if (!w)
            return;
        unsigned char rep[32];
        memset_(rep, 0, sizeof(rep));
        rep[0] = 1;
        put32(rep + 8, g_root->id);
        put32(rep + 12, w->parent ? w->parent->id : 0);
        put16(rep + 16, 0); // nchildren
        send_to_client(ci, rep, 32);
        break;
    }
    case X_NoOperation:
    default:
        // Opcode não implementado: ignorar (o cliente não depende).
        break;
    }
    (void)hdr;
}

// --- setup handshake ---
static int do_setup(int ci) {
    Client *cl = &g_clients[ci];
    unsigned char req[12];
    // Lê o setup request (12 bytes).
    size_t got = 0;
    while (got < 12) {
        long r = sys_read(cl->fd, req + got, 12 - got);
        if (r <= 0)
            return -1;
        got += (size_t)r;
    }
    if (req[0] != 'l' && req[0] != 'B')
        return -1; // só little-endian ('l') — 'B' não suportado
    // Monta o setup reply (success).
    // vendor "ORRA", 1 formato (depth 24, bpp 32), 1 screen.
    unsigned char rep[256];
    memset_(rep, 0, sizeof(rep));
    // length (em palavras de 4 bytes, após os 8 primeiros bytes):
    // fixo 24 + vendor 4 ("ORRA") + formatos 8 + screen 40 + depths 8
    // + visuals 24 = 108 bytes -> 27 palavras.
    rep[0] = 1; // success
    put16(rep + 2, 11); // major
    put16(rep + 4, 0); // minor
    put16(rep + 6, 27); // length
    put32(rep + 8, 1); // release
    // resource-id-base ÚNICO por cliente: (ci+1)<<24. O rid_mask
    // 0x00FFFFFF deixa os 24 bits baixos p/ o cliente contar. Sem isso,
    // todos os clientes alocavam a partir de 0x1000000 e as janelas
    // colidiam (terminal e taskbar com o mesmo id 16777217) — o win_find
    // sempre retornava a primeira e a taskbar nunca era mapeada.
    // Bug real, encontrado 2026-12-03 23:58 ao depurar a taskbar.
    put32(rep + 12, (unsigned int)((ci + 1) << 24)); // resource-id-base
    put32(rep + 16, 0x00FFFFFF); // resource-id-mask
    put32(rep + 20, 256); // motion-buffer-size
    put16(rep + 24, 4); // vendor len
    put16(rep + 26, 65535); // max-request-length
    rep[28] = 1; // num screens
    rep[29] = 1; // num pixmap formats
    rep[30] = 0; // image-byte-order LSBFirst
    rep[31] = 0; // bitmap-format-bit-order
    rep[32] = 32; // scanline-unit
    rep[33] = 32; // scanline-pad
    rep[34] = 8; // min-keycode
    rep[35] = 255; // max-keycode
    // vendor "ORRA" @40
    rep[40] = 'O';
    rep[41] = 'R';
    rep[42] = 'R';
    rep[43] = 'A';
    // pixmap format @44: depth 24, bpp 32, scanline-pad 32
    rep[44] = 24;
    rep[45] = 32;
    rep[46] = 32;
    // screen @52 (40 bytes):
    unsigned char *sc = rep + 52;
    put32(sc + 0, g_root->id); // root
    put32(sc + 4, 0x20); // default colormap
    put32(sc + 8, 0xFFFFFFu); // white-pixel
    put32(sc + 12, 0x000000u); // black-pixel
    put32(sc + 16, 0); // current-input-masks
    put16(sc + 20, (unsigned short)g_screen_w);
    put16(sc + 22, (unsigned short)g_screen_h);
    put16(sc + 24, 340); // width mm
    put16(sc + 26, 212); // height mm
    put16(sc + 28, 1); // min-installed-maps
    put16(sc + 30, 1); // max-installed-maps
    put32(sc + 32, 0x21); // root-visual
    sc[36] = 0; // backing-stores
    sc[37] = 0; // save-unders
    sc[38] = 24; // root-depth
    sc[39] = 1; // num depths
    // depth @92: depth 24, num visuals 1
    unsigned char *dp = rep + 92;
    dp[0] = 24;
    put16(dp + 2, 1);
    // visual @100 (24 bytes): TrueColor, 8 bits/rgb, masks R/G/B.
    unsigned char *vi = rep + 100;
    put32(vi + 0, 0x21); // visual-id
    vi[4] = 4; // class TrueColor
    vi[5] = 8; // bits-per-rgb
    put16(vi + 6, 256); // colormap-entries
    put32(vi + 8, 0xFF0000u); // red-mask
    put32(vi + 12, 0x00FF00u); // green-mask
    put32(vi + 16, 0x0000FFu); // blue-mask
    // Total: 8 + 108 = 116 bytes.
    size_t total = 116;
    size_t sent = 0;
    while (sent < total) {
        long r = sys_write(cl->fd, rep + sent, total - sent);
        if (r <= 0)
            return -1;
        sent += (size_t)r;
    }
    cl->setup_done = 1;
    return 0;
}

// --- entrada: teclado ---
// Scancode PS/2 (set 1) -> keycode X11 = scancode + 8.
// Modificadores rastreados aqui (shift/ctrl/alt).
static void handle_key_scancode(unsigned char sc) {
    static int ext = 0;
    if (sc == 0xE0) {
        ext = 1;
        return;
    }
    int released = (sc & 0x80) != 0;
    unsigned int code = sc & 0x7F;
    if (ext) {
        ext = 0;
        // Setas (0x48/0x50/0x4B/0x4D) e Delete (0x53) com E0.
        unsigned int kc = 0;
        if (code == 0x48)
            kc = 0x48 + 8;
        else if (code == 0x50)
            kc = 0x50 + 8;
        else if (code == 0x4B)
            kc = 0x4B + 8;
        else if (code == 0x4D)
            kc = 0x4D + 8;
        else if (code == 0x53)
            kc = 0x53 + 8;
        else if (code == 0x47)
            kc = 0x47 + 8;
        else if (code == 0x4F)
            kc = 0x4F + 8;
        else if (code == 0x1D)
            g_ctrl = !released;
        else
            return;
        if (kc && g_focus && g_focus != g_root) {
            unsigned char ev[32];
            make_event(ev, released ? KeyRelease : KeyPress,
                       (unsigned char)kc, g_focus->id, g_ptr_x, g_ptr_y,
                       g_ptr_x, g_ptr_y, (unsigned int)(g_shift ? 1 : 0) |
                                             (g_ctrl ? 4 : 0));
            if (released) {
                if (g_focus->event_mask & KeyReleaseMask)
                    send_event_to_owner(g_focus, ev);
            } else {
                if (g_focus->event_mask & KeyPressMask)
                    send_event_to_owner(g_focus, ev);
            }
        }
        return;
    }
    // Modificadores (sem E0).
    if (code == 0x2A || code == 0x36) {
        g_shift = !released;
        return;
    }
    if (code == 0x1D) {
        g_ctrl = !released;
        return;
    }
    if (code == 0x38) {
        g_alt = !released;
        return;
    }
    unsigned int kc = code + 8;
    if (g_focus && g_focus != g_root) {
        unsigned char ev[32];
        make_event(ev, released ? KeyRelease : KeyPress, (unsigned char)kc,
                   g_focus->id, g_ptr_x, g_ptr_y, g_ptr_x, g_ptr_y,
                   (unsigned int)(g_shift ? 1 : 0) | (g_ctrl ? 4 : 0) |
                       (g_alt ? 8 : 0));
        if (released) {
            if (g_focus->event_mask & KeyReleaseMask)
                send_event_to_owner(g_focus, ev);
        } else {
            if (g_focus->event_mask & KeyPressMask)
                send_event_to_owner(g_focus, ev);
        }
    }
}

// --- entrada: mouse ---
// Pacote PS/2 de 3 bytes: [status, dx, dy]. status bit0=btn esq,
// bit1=btn dir, bit2=btn meio, bit4=dx negativo, bit5=dy negativo.
static void handle_mouse_packet(unsigned char b0, unsigned char dx,
                                unsigned char dy) {
    int nx = g_ptr_x + (signed char)dx;
    int ny = g_ptr_y - (signed char)dy; // dy PS/2 é invertido (y p/ cima)
    if (nx < 0)
        nx = 0;
    if (ny < 0)
        ny = 0;
    if (nx >= (int)g_screen_w)
        nx = (int)g_screen_w - 1;
    if (ny >= (int)g_screen_h)
        ny = (int)g_screen_h - 1;
    int moved = (nx != g_ptr_x || ny != g_ptr_y);
    g_ptr_x = nx;
    g_ptr_y = ny;
    int new_btn = 0;
    if (b0 & 1)
        new_btn |= 1; // Button1
    if (b0 & 2)
        new_btn |= 4; // Button3 (direito)
    if (b0 & 4)
        new_btn |= 2; // Button2 (meio)
    int pressed = new_btn & ~g_btn_state;
    int released = g_btn_state & ~new_btn;
    // Arrastar (move) com o botão 1 segurado.
    if (g_drag_win && (new_btn & 1)) {
        int ax, ay;
        win_abs(g_drag_win, &ax, &ay);
        (void)ax;
        (void)ay;
        g_drag_win->x = g_ptr_x - g_drag_off_x;
        g_drag_win->y = g_ptr_y - g_drag_off_y + TITLEBAR_H;
        // (y é o topo do conteúdo; o arrasto usa o offset do clique)
        composite_all();
    }
    if (g_drag_win && !(new_btn & 1))
        g_drag_win = 0;
    Win *w = win_at(g_ptr_x, g_ptr_y);
    // Botão pressionado.
    if (pressed & 1) {
        if (w && w != g_root) {
            // Foco + raise.
            set_focus(w);
            win_raise(w);
            if (in_close_button(w, g_ptr_x, g_ptr_y)) {
                destroy_window(w);
                composite_all();
                g_btn_state = new_btn;
                return;
            }
            if (in_titlebar(w, g_ptr_x, g_ptr_y)) {
                // Inicia o arrasto (move).
                int ax, ay;
                win_abs(w, &ax, &ay);
                g_drag_win = w;
                g_drag_off_x = g_ptr_x - ax;
                g_drag_off_y = g_ptr_y - (ay - TITLEBAR_H);
            }
            // Evento ButtonPress p/ a janela (conteúdo).
            if (!in_titlebar(w, g_ptr_x, g_ptr_y) &&
                (w->event_mask & ButtonPressMask)) {
                unsigned char ev[32];
                int ax, ay;
                win_abs(w, &ax, &ay);
                make_event(ev, ButtonPress, 1, w->id, g_ptr_x, g_ptr_y,
                           g_ptr_x - ax, g_ptr_y - ay, 0);
                send_event_to_owner(w, ev);
            }
            composite_all();
        }
    }
    if (released & 1) {
        if (w && w != g_root && !in_titlebar(w, g_ptr_x, g_ptr_y) &&
            (w->event_mask & ButtonReleaseMask)) {
            unsigned char ev[32];
            int ax, ay;
            win_abs(w, &ax, &ay);
            make_event(ev, ButtonRelease, 1, w->id, g_ptr_x, g_ptr_y,
                       g_ptr_x - ax, g_ptr_y - ay, 0);
            send_event_to_owner(w, ev);
        }
    }
    // MotionNotify p/ a janela sob o ponteiro (ou a focada).
    if (moved) {
        if (w && w != g_root && (w->event_mask & PointerMotionMask)) {
            unsigned char ev[32];
            int ax, ay;
            win_abs(w, &ax, &ay);
            make_event(ev, MotionNotify, 0, w->id, g_ptr_x, g_ptr_y,
                       g_ptr_x - ax, g_ptr_y - ay,
                       (unsigned int)g_btn_state);
            send_event_to_owner(w, ev);
        }
        composite_all();
    }
    g_btn_state = new_btn;
}

// --- main ---
int main(void) {
    // Abre /dev/fb0.
    g_fb_fd = (int)sys_open("/dev/fb0");
    if (g_fb_fd < 0) {
        print("X: sem /dev/fb0\n");
        sys_exit(1);
    }
    // FB_INFO: FbInfo (repr(C), 24 bytes): addr u64 @0, width u32 @8,
    // height u32 @12, pitch u32 @16, size u32 @20 (ver vesa.rs).
    typedef struct {
        unsigned long long addr;
        unsigned int width, height, pitch, size;
    } FbInfoK;
    FbInfoK info;
    if (sys_ioctl(g_fb_fd, FB_INFO, &info) < 0) {
        print("X: FB_INFO falhou\n");
        sys_exit(1);
    }
    g_screen_w = info.width;
    g_screen_h = info.height;
    g_fb.width = info.width;
    g_fb.height = info.height;
    g_fb.pitch = info.pitch;
    g_fb.bpp = 32;
    // mmap do fb: addr=0, len=size (do kernel), prot=3, flags=1 (SHARED),
    // fd, off=0.
    size_t fbsz = info.size;
    long fb = sys_mmap(0, fbsz, 3, 1, g_fb_fd, 0);
    if (fb <= 0) {
        print("X: mmap fb falhou\n");
        sys_exit(1);
    }
    /* Item 7 do roadmap: o mmap devolve a base da pagina (como o
       Linux); o fb real comeca em (info.addr % 4096) bytes depois.
       (O driver fbdev faria a mesma soma com smem_start % pagesize
       — aqui o X usa o fb direto, entao soma ele mesmo.) */
    fb += (long)(info.addr & 0xFFF);
    g_fb.pixels = (unsigned int *)fb;
    // Janela raiz.
    g_root = win_new();
    g_root->id = 1;
    g_root->x = 0;
    g_root->y = 0;
    g_root->w = g_screen_w;
    g_root->h = g_screen_h;
    g_root->bg_pixel = 0x1A2A3Au; // azul escuro (fundo do desktop)
    g_root->mapped = 1;
    g_root->owner = -1;
    g_root->pix = 0; // root usa o fb direto (composite_all preenche)
    g_focus = g_root;
    // Socket do servidor.
    int srv = (int)sys_socket();
    if (srv < 0) {
        print("X: socket falhou\n");
        sys_exit(1);
    }
    if (sys_bind(srv, "/tmp/.X11-unix/X0", 16) < 0) {
        print("X: bind falhou\n");
        sys_exit(1);
    }
    if (sys_listen(srv) < 0) {
        print("X: listen falhou\n");
        sys_exit(1);
    }
    // Entrada: teclado e mouse.
    int kbd = (int)sys_open("/dev/input/event0");
    int mse = (int)sys_open("/dev/input/mice");
    // Lança o WM e o terminal.
    print("X: servidor no ar, lancando wm+term\n");
    {
        long pid = sys_fork();
        if (pid == 0) {
            char *argv[] = {"/bin/wm", 0};
            sys_execve("/bin/wm", argv);
            sys_exit(1);
        }
    }
    {
        long pid = sys_fork();
        if (pid == 0) {
            char *argv[] = {"/bin/term", 0};
            sys_execve("/bin/term", argv);
            sys_exit(1);
        }
    }
    composite_all();
    // Loop principal: poll(listen, clientes, kbd, mse).
    unsigned char req_hdr[4];
    unsigned char req_body[4096];
    for (;;) {
        // Monta o poll: [srv, kbd, mse, clientes...].
        struct {
            int fd;
            short events;
            short revents;
        } pfds[1 + 2 + MAX_CLIENTS];
        int nfds = 0;
        pfds[nfds].fd = srv;
        pfds[nfds].events = 1;
        pfds[nfds].revents = 0;
        nfds++;
        int kbd_idx = -1, mse_idx = -1;
        if (kbd >= 0) {
            kbd_idx = nfds;
            pfds[nfds].fd = kbd;
            pfds[nfds].events = 1;
            pfds[nfds].revents = 0;
            nfds++;
        }
        if (mse >= 0) {
            mse_idx = nfds;
            pfds[nfds].fd = mse;
            pfds[nfds].events = 1;
            pfds[nfds].revents = 0;
            nfds++;
        }
        int client_idx[MAX_CLIENTS];
        for (int i = 0; i < MAX_CLIENTS; i++) {
            client_idx[i] = -1;
            if (!g_clients[i].used)
                continue;
            client_idx[i] = nfds;
            pfds[nfds].fd = g_clients[i].fd;
            pfds[nfds].events = 1;
            pfds[nfds].revents = 0;
            nfds++;
        }
        long pr = sys_poll(pfds, (unsigned long)nfds, 50);
        if (pr < 0)
            continue;
        // Novo cliente?
        if (pfds[0].revents != 0) {
            int cfd = (int)sys_accept(srv);
            if (cfd >= 0) {
                int slot = -1;
                for (int i = 0; i < MAX_CLIENTS; i++) {
                    if (!g_clients[i].used) {
                        slot = i;
                        break;
                    }
                }
                if (slot < 0) {
                    sys_close(cfd);
                } else {
                    g_clients[slot].used = 1;
                    g_clients[slot].fd = cfd;
                    g_clients[slot].buf_len = 0;
                    g_clients[slot].setup_done = 0;
                    if (do_setup(slot) < 0) {
                        sys_close(cfd);
                        g_clients[slot].used = 0;
                    }
                }
            }
        }
        // Teclado (scancodes crus).
        if (kbd_idx >= 0 && pfds[kbd_idx].revents != 0) {
            unsigned char sc[32];
            long n = sys_read(kbd, sc, sizeof(sc));
            for (long i = 0; i < n; i++)
                handle_key_scancode(sc[i]);
        }
        // Mouse (pacotes de 3 bytes).
        if (mse_idx >= 0 && pfds[mse_idx].revents != 0) {
            unsigned char pkt[3];
            // Lê pacotes completos (o do_read de mice retorna o que há).
            long n = sys_read(mse, pkt, 3);
            if (n == 3)
                handle_mouse_packet(pkt[0], pkt[1], pkt[2]);
        }
        // Requests dos clientes.
        for (int i = 0; i < MAX_CLIENTS; i++) {
            if (!g_clients[i].used || client_idx[i] < 0)
                continue;
            if (pfds[client_idx[i]].revents == 0 &&
                g_clients[i].buf_len < 4)
                continue;
            // Processa todos os requests disponíveis.
            for (;;) {
                size_t blen = 0;
                int op = client_next_req(i, req_hdr, req_body,
                                         sizeof(req_body), &blen);
                if (op == -2)
                    break; // sem dado
                if (op < 0) {
                    // Cliente fechou: destrói as janelas dele.
                    for (int w = 0; w < g_nwindows; w++) {
                        if (g_windows[w].id != 0 &&
                            g_windows[w].owner == i &&
                            &g_windows[w] != g_root) {
                            Win *dw = &g_windows[w];
                            destroy_window(dw);
                            w = -1; // recomeça (a lista mudou)
                        }
                    }
                    sys_close(g_clients[i].fd);
                    g_clients[i].used = 0;
                    if (g_wm_client == i)
                        g_wm_client = -1;
                    break;
                }
                handle_request(i, (unsigned char)op, req_hdr, req_body,
                               blen);
            }
        }
        // Reap de filhos (wm/term) — WNOHANG (não bloquear o loop).
        {
            int st = 0;
            syscall3(SYS_WAITPID, -1, (long)&st, 1);
        }
        sys_yield();
    }
    return 0;
}

__attribute__((used)) void _start(void) {
    int r = main();
    sys_exit(r);
}
