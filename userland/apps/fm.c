// OvsbOS ORRA - Gerenciador de arquivos (Fase 7 item 20).
//
// Cliente X (musl estatico + libX11, como o gbx): lista o diretorio
// numa janela, navega com teclado/mouse e abre arquivos no app certo
// (.png -> imgview, .wav -> wavplay, .gb -> gbx, .ovv -> vidplay,
// executavel -> roda direto). Texto com a fonte bitmap propria
// (apps/font16.h, via apps/xapp.h).
//
// Uso no st: fm [dir]   (padrao: /)
// Teclas: Up/Down (ou k/j) move, PgUp/PgDn pula, Enter abre,
// Backspace volta um nivel, Esc/q sai. Mouse: clique seleciona,
// duplo clique abre. Log no stdout p/ o harness conferir
// ("fm: dir <path> (<n> itens)", "fm: abrir <path>").
//
// Base 0x32200000 (livre: xinfo 0x31000000, xwallpaper 0x31A00000,
// gbx 0x32800000). Compilado como o gbx (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <dirent.h>
#include <time.h>
#include <unistd.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

#include "xapp.h"

#define WIN_W 620
#define WIN_H 360
#define ROW_H 20
#define TOP_H 24
#define BOT_H 22
#define MAX_ENT 512
#define MAX_PATH 512

static const uint32_t C_BG = 0xFFFFFFFFu;
static const uint32_t C_TITLE = 0xFF203040u;
static const uint32_t C_TITLE_FG = 0xFFFFFFFFu;
static const uint32_t C_SEL = 0xFF3060A0u;
static const uint32_t C_SEL_FG = 0xFFFFFFFFu;
static const uint32_t C_FG = 0xFF101010u;
static const uint32_t C_DIR = 0xFF0040A0u;
static const uint32_t C_LINE = 0xFFC0C0C0u;
static const uint32_t C_STATUS = 0xFFE8E8E8u;

struct entry {
    char name[256];
    int is_dir;
    long size;
};

static struct entry g_ents[MAX_ENT];
static int g_nents = 0;
static int g_sel = 0;
static int g_off = 0; // primeira linha visivel
static char g_dir[MAX_PATH];

static int cmp_ent(const void *a, const void *b) {
    const struct entry *ea = (const struct entry *)a, *eb = (const struct entry *)b;
    if (ea->is_dir != eb->is_dir) return eb->is_dir - ea->is_dir;
    return strcmp(ea->name, eb->name);
}

// Le o diretorio p/ g_ents (dirs primeiro, alfabetico). Devolve 1
// ou 0 se nao abriu.
static int load_dir(const char *path) {
    DIR *d = opendir(path);
    if (!d) {
        printf("fm: nao abriu %s\n", path);
        fflush(stdout);
        return 0;
    }
    g_nents = 0;
    struct dirent *de;
    while ((de = readdir(d)) != NULL && g_nents < MAX_ENT) {
        if (strcmp(de->d_name, ".") == 0) continue;
        struct entry *e = &g_ents[g_nents];
        snprintf(e->name, sizeof(e->name), "%s", de->d_name);
        char full[MAX_PATH];
        snprintf(full, sizeof(full), "%s/%s", path, de->d_name);
        struct stat st;
        e->is_dir = 0;
        e->size = 0;
        if (stat(full, &st) == 0) {
            e->is_dir = S_ISDIR(st.st_mode);
            e->size = (long)st.st_size;
        } else if (de->d_type == DT_DIR) {
            e->is_dir = 1;
        }
        g_nents++;
    }
    closedir(d);
    qsort(g_ents, g_nents, sizeof(struct entry), cmp_ent);
    g_sel = 0;
    g_off = 0;
    printf("fm: dir %s (%d itens)\n", path, g_nents);
    fflush(stdout);
    return 1;
}

static int visible_rows(void) {
    return (WIN_H - TOP_H - BOT_H) / ROW_H;
}

static void draw(uint32_t *px) {
    xapp_fill(px, WIN_W, 0, 0, WIN_W, WIN_H, C_BG);
    // Barra de titulo.
    xapp_fill(px, WIN_W, 0, 0, WIN_W, TOP_H, C_TITLE);
    char title[MAX_PATH + 16];
    snprintf(title, sizeof(title), "fm - %s", g_dir);
    xapp_draw_text(px, WIN_W, 6, 4, title, C_TITLE_FG, 0xFFFFFFFFu);
    // Linhas.
    int rows = visible_rows();
    for (int i = 0; i < rows; i++) {
        int idx = g_off + i;
        if (idx >= g_nents) break;
        int y = TOP_H + i * ROW_H;
        struct entry *e = &g_ents[idx];
        if (idx == g_sel) {
            xapp_fill(px, WIN_W, 0, y, WIN_W, ROW_H, C_SEL);
            xapp_draw_text(px, WIN_W, 6, y + 2,
                           e->is_dir ? "[D]" : "   ",
                           C_SEL_FG, 0xFFFFFFFFu);
            xapp_draw_text(px, WIN_W, 40, y + 2, e->name,
                           C_SEL_FG, 0xFFFFFFFFu);
            if (!e->is_dir) {
                char sz[32];
                snprintf(sz, sizeof(sz), "%ld", e->size);
                int w = xapp_text_width(sz);
                xapp_draw_text(px, WIN_W, WIN_W - 8 - w, y + 2, sz,
                               C_SEL_FG, 0xFFFFFFFFu);
            }
        } else {
            xapp_draw_text(px, WIN_W, 6, y + 2,
                           e->is_dir ? "[D]" : "   ",
                           e->is_dir ? C_DIR : C_FG, 0xFFFFFFFFu);
            xapp_draw_text(px, WIN_W, 40, y + 2, e->name,
                           e->is_dir ? C_DIR : C_FG, 0xFFFFFFFFu);
            if (!e->is_dir) {
                char sz[32];
                snprintf(sz, sizeof(sz), "%ld", e->size);
                int w = xapp_text_width(sz);
                xapp_draw_text(px, WIN_W, WIN_W - 8 - w, y + 2, sz,
                               C_FG, 0xFFFFFFFFu);
            }
        }
        // Linha separadora.
        for (int x = 0; x < WIN_W; x++) px[(y + ROW_H - 1) * WIN_W + x] = C_LINE;
    }
    // Barra de status.
    xapp_fill(px, WIN_W, 0, WIN_H - BOT_H, WIN_W, BOT_H, C_STATUS);
    char st[128];
    snprintf(st, sizeof(st), "%d itens — setas movem, Enter abre, Backspace volta, Esc sai",
             g_nents);
    xapp_draw_text(px, WIN_W, 6, WIN_H - BOT_H + 3, st, C_FG, 0xFFFFFFFFu);
}

static void ensure_visible(void) {
    int rows = visible_rows();
    if (g_sel < g_off) g_off = g_sel;
    if (g_sel >= g_off + rows) g_off = g_sel - rows + 1;
    if (g_off < 0) g_off = 0;
}

static uint64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000ull + (uint64_t)ts.tv_nsec / 1000000ull;
}

static const char *ext_of(const char *name) {
    const char *dot = strrchr(name, '.');
    return dot ? dot : "";
}

// Abre o item selecionado: dir -> navega; arquivo -> fork+execve
// no app certo (e espera — o filho pode abrir a propria janela).
static void open_selected(Display *dpy, Window win, GC gc, XImage *xi,
                          uint32_t *px) {
    (void)dpy; (void)win; (void)gc; (void)xi; (void)px;
    if (g_nents == 0) return;
    struct entry *e = &g_ents[g_sel];
    char full[MAX_PATH];
    if (strcmp(g_dir, "/") == 0) snprintf(full, sizeof(full), "/%s", e->name);
    else snprintf(full, sizeof(full), "%s/%s", g_dir, e->name);
    if (e->is_dir) {
        char old[MAX_PATH];
        snprintf(old, sizeof(old), "%s", g_dir);
        if (load_dir(full)) snprintf(g_dir, sizeof(g_dir), "%s", full);
        else snprintf(g_dir, sizeof(g_dir), "%s", old);
        return;
    }
    const char *ext = ext_of(e->name);
    const char *app = NULL;
    if (strcmp(ext, ".png") == 0) app = "/bin/imgview";
    else if (strcmp(ext, ".wav") == 0) app = "/bin/wavplay";
    else if (strcmp(ext, ".gb") == 0) app = "/bin/gbx";
    else if (strcmp(ext, ".ovv") == 0) app = "/bin/vidplay";
    else if (access(full, X_OK) == 0) app = full;
    if (!app) {
        printf("fm: nao sei abrir %s\n", full);
        fflush(stdout);
        return;
    }
    printf("fm: abrir %s (%s)\n", full, app);
    fflush(stdout);
    pid_t pid = fork();
    if (pid == 0) {
        char *argv[3];
        argv[0] = (char *)app;
        argv[1] = (app == full) ? NULL : full;
        argv[2] = NULL;
        // DISPLAY p/ os apps X filhos: o ambiente do fm ja tem.
        execv(app, argv);
        printf("fm: exec %s falhou\n", app);
        fflush(stdout);
        _exit(1);
    } else if (pid > 0) {
        int status = 0;
        waitpid(pid, &status, 0);
        printf("fm: %s saiu status=%d\n", app, status);
        fflush(stdout);
    }
}

static void go_up(void) {
    if (strcmp(g_dir, "/") == 0) return;
    char *slash = strrchr(g_dir, '/');
    if (!slash) return;
    if (slash == g_dir) g_dir[1] = 0;
    else *slash = 0;
    load_dir(g_dir);
}

int main(int argc, char **argv) {
    const char *start = argc > 1 ? argv[1] : "/";
    snprintf(g_dir, sizeof(g_dir), "%s", start);
    printf("fm: gerenciador de arquivos ORRA — dir inicial %s\n", g_dir);
    fflush(stdout);
    if (!load_dir(g_dir)) {
        snprintf(g_dir, sizeof(g_dir), "/");
        if (!load_dir(g_dir)) return 1;
    }

    Window win;
    Display *dpy = xapp_open_window("fm - gerenciador de arquivos",
                                    WIN_W, WIN_H, &win);
    if (!dpy) return 1;
    int scr = DefaultScreen(dpy);
    Visual *visual = DefaultVisual(dpy, scr);
    int depth = DefaultDepth(dpy, scr);
    XSelectInput(dpy, win, ExposureMask | KeyPressMask | KeyReleaseMask |
                 ButtonPressMask | StructureNotifyMask);
    Atom wm_del = XInternAtom(dpy, "WM_DELETE_WINDOW", False);

    uint32_t *px = (uint32_t *)malloc((size_t)WIN_W * WIN_H * 4);
    if (!px) { printf("fm: sem memoria\n"); XCloseDisplay(dpy); return 1; }
    XImage *xi = XCreateImage(dpy, visual, (unsigned)depth, ZPixmap, 0,
                              (char *)px, WIN_W, WIN_H, 32, 0);
    if (!xi) { printf("fm: XCreateImage falhou\n"); free(px); XCloseDisplay(dpy); return 1; }
    GC gc = XCreateGC(dpy, win, 0, NULL);
    int need_redraw = 1;
    int quit = 0;
    uint64_t last_click_ms = 0;
    int last_click_row = -1;

    while (!quit) {
        if (need_redraw) {
            draw(px);
            XPutImage(dpy, win, gc, xi, 0, 0, 0, 0, WIN_W, WIN_H);
            XFlush(dpy);
            need_redraw = 0;
        }
        XEvent ev;
        XNextEvent(dpy, &ev);
        if (ev.type == Expose) {
            need_redraw = 1;
        } else if (ev.type == KeyPress) {
            KeySym ks = XLookupKeysym(&ev.xkey, 0);
            switch (ks) {
            case XK_Escape: case XK_q:
                quit = 1; break;
            case XK_Up: case XK_k:
                if (g_sel > 0) { g_sel--; ensure_visible(); need_redraw = 1; }
                break;
            case XK_Down: case XK_j:
                if (g_sel < g_nents - 1) { g_sel++; ensure_visible(); need_redraw = 1; }
                break;
            case XK_Page_Up:
                g_sel -= visible_rows();
                if (g_sel < 0) g_sel = 0;
                ensure_visible(); need_redraw = 1;
                break;
            case XK_Page_Down:
                g_sel += visible_rows();
                if (g_sel > g_nents - 1) g_sel = g_nents - 1;
                ensure_visible(); need_redraw = 1;
                break;
            case XK_Return:
                open_selected(dpy, win, gc, xi, px);
                need_redraw = 1;
                break;
            case XK_BackSpace:
                go_up();
                need_redraw = 1;
                break;
            default: break;
            }
        } else if (ev.type == ButtonPress) {
            int row = (ev.xbutton.y - TOP_H) / ROW_H;
            if (row >= 0 && g_off + row < g_nents) {
                uint64_t now = now_ms();
                if (g_off + row == g_sel && g_off + row == last_click_row &&
                    now - last_click_ms < 500) {
                    open_selected(dpy, win, gc, xi, px);
                    need_redraw = 1;
                    last_click_row = -1;
                } else {
                    g_sel = g_off + row;
                    ensure_visible();
                    need_redraw = 1;
                    last_click_ms = now;
                    last_click_row = g_sel;
                }
            }
        } else if (ev.type == ClientMessage) {
            if ((Atom)ev.xclient.data.l[0] == wm_del) quit = 1;
        } else if (ev.type == DestroyNotify) {
            quit = 1;
        }
    }
    printf("fm: sair (dir %s)\n", g_dir);
    fflush(stdout);
    xi->data = NULL;
    XDestroyImage(xi);
    free(px);
    XCloseDisplay(dpy);
    return 0;
}
