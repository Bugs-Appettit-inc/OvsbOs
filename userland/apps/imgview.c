// OvsbOS ORRA - Visualizador/editor de imagens (Fase 7 item 20).
//
// Cliente X (musl estatico + libX11 + stb_image, como o xwallpaper):
// abre um PNG, mostra numa janela e edita — inverter, tons de cinza,
// espelhar H/V — e salva o resultado em BMP 24-bit sem compressao
// (o stb_image le BMP de volta, entao o arquivo salvo reabre no
// proprio imgview; escrever PNG exigiria um encoder zlib, que o
// ORRA nao tem — o BMP e header + pixels crus).
//
// Uso no st: imgview <png> [saida.bmp]
//   padrao da saida: /tmp/<base>-edit.bmp
// Teclas: i inverte, g cinza, h espelha H, v espelha V, r restaura,
// + / - zoom (fit, 1x, 2x), s salva, Esc/q sai. Log no stdout p/ o
// harness ("imgview: <path> <w>x<h>", "imgview: salvo <path> <n>").
//
// Base 0x32400000 (livre: fm 0x32200000, gbx 0x32800000). Compilado
// como o gbx (ver userland/Makefile).

#define STB_IMAGE_IMPLEMENTATION
#include "wallpaper/stb_image.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <time.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

#include "xapp.h"

#define WIN_W 620
#define WIN_H 360
#define TOP_H 24
#define BOT_H 22

static const uint32_t C_BG = 0xFF202020u;
static const uint32_t C_TITLE = 0xFF203040u;
static const uint32_t C_TITLE_FG = 0xFFFFFFFFu;
static const uint32_t C_FG = 0xFF101010u;
static const uint32_t C_STATUS = 0xFFE8E8E8u;

static unsigned char *g_orig = NULL; // RGBA original
static unsigned char *g_img = NULL;  // RGBA editado
static int g_w = 0, g_h = 0;
static int g_zoom = 0; // 0=fit, 1=1x, 2=2x
static char g_path[512];
static char g_out[512];
static char g_op[64]; // ultima operacao, p/ a barra de status

static void op_invert(void) {
    for (long i = 0; i < (long)g_w * g_h * 4; i += 4) {
        g_img[i] = 255 - g_img[i];
        g_img[i + 1] = 255 - g_img[i + 1];
        g_img[i + 2] = 255 - g_img[i + 2];
    }
    snprintf(g_op, sizeof(g_op), "invertido");
}

static void op_gray(void) {
    for (long i = 0; i < (long)g_w * g_h * 4; i += 4) {
        int v = (g_img[i] * 30 + g_img[i + 1] * 59 + g_img[i + 2] * 11) / 100;
        g_img[i] = g_img[i + 1] = g_img[i + 2] = (unsigned char)v;
    }
    snprintf(g_op, sizeof(g_op), "tons de cinza");
}

static void op_fliph(void) {
    for (int y = 0; y < g_h; y++) {
        for (int x = 0; x < g_w / 2; x++) {
            unsigned char *a = g_img + ((size_t)y * g_w + x) * 4;
            unsigned char *b = g_img + ((size_t)y * g_w + (g_w - 1 - x)) * 4;
            for (int k = 0; k < 4; k++) {
                unsigned char t = a[k]; a[k] = b[k]; b[k] = t;
            }
        }
    }
    snprintf(g_op, sizeof(g_op), "espelhado H");
}

static void op_flipv(void) {
    for (int y = 0; y < g_h / 2; y++) {
        unsigned char *a = g_img + (size_t)y * g_w * 4;
        unsigned char *b = g_img + (size_t)(g_h - 1 - y) * g_w * 4;
        for (long i = 0; i < (long)g_w * 4; i++) {
            unsigned char t = a[i]; a[i] = b[i]; b[i] = t;
        }
    }
    snprintf(g_op, sizeof(g_op), "espelhado V");
}

// Salva BMP 24-bit sem compressao (linhas de baixo p/ cima, padding
// p/ multiplo de 4 bytes). Devolve bytes escritos ou -1.
static long save_bmp(const char *path) {
    FILE *f = fopen(path, "wb");
    if (!f) return -1;
    int row_bytes = (g_w * 3 + 3) & ~3;
    long data_size = (long)row_bytes * g_h;
    long file_size = 54 + data_size;
    unsigned char hdr[54];
    memset(hdr, 0, sizeof(hdr));
    hdr[0] = 'B'; hdr[1] = 'M';
    hdr[2] = (unsigned char)(file_size & 0xFF);
    hdr[3] = (unsigned char)((file_size >> 8) & 0xFF);
    hdr[4] = (unsigned char)((file_size >> 16) & 0xFF);
    hdr[5] = (unsigned char)((file_size >> 24) & 0xFF);
    hdr[10] = 54; // offset dos pixels
    hdr[14] = 40; // tamanho do DIB
    hdr[18] = (unsigned char)(g_w & 0xFF);
    hdr[19] = (unsigned char)((g_w >> 8) & 0xFF);
    hdr[20] = (unsigned char)((g_w >> 16) & 0xFF);
    hdr[21] = (unsigned char)((g_w >> 24) & 0xFF);
    hdr[22] = (unsigned char)(g_h & 0xFF);
    hdr[23] = (unsigned char)((g_h >> 8) & 0xFF);
    hdr[24] = (unsigned char)((g_h >> 16) & 0xFF);
    hdr[25] = (unsigned char)((g_h >> 24) & 0xFF);
    hdr[26] = 1;  // planos
    hdr[28] = 24; // bits por pixel
    hdr[34] = (unsigned char)(data_size & 0xFF);
    hdr[35] = (unsigned char)((data_size >> 8) & 0xFF);
    hdr[36] = (unsigned char)((data_size >> 16) & 0xFF);
    hdr[37] = (unsigned char)((data_size >> 24) & 0xFF);
    if (fwrite(hdr, 1, 54, f) != 54) { fclose(f); return -1; }
    unsigned char *row = (unsigned char *)malloc(row_bytes);
    if (!row) { fclose(f); return -1; }
    for (int y = g_h - 1; y >= 0; y--) {
        memset(row, 0, row_bytes);
        for (int x = 0; x < g_w; x++) {
            const unsigned char *p = g_img + ((size_t)y * g_w + x) * 4;
            row[x * 3] = p[2];     // B
            row[x * 3 + 1] = p[1]; // G
            row[x * 3 + 2] = p[0]; // R
        }
        if (fwrite(row, 1, row_bytes, f) != (size_t)row_bytes) {
            free(row); fclose(f); return -1;
        }
    }
    free(row);
    fclose(f);
    return file_size;
}

static void draw(uint32_t *px) {
    xapp_fill(px, WIN_W, 0, 0, WIN_W, WIN_H, C_BG);
    xapp_fill(px, WIN_W, 0, 0, WIN_W, TOP_H, C_TITLE);
    const char *base = strrchr(g_path, '/');
    base = base ? base + 1 : g_path;
    char title[600];
    snprintf(title, sizeof(title), "imgview - %s (%dx%d)", base, g_w, g_h);
    xapp_draw_text(px, WIN_W, 6, 4, title, C_TITLE_FG, 0xFFFFFFFFu);
    // Area da imagem: fit / 1x / 2x.
    int aw = WIN_W, ah = WIN_H - TOP_H - BOT_H;
    int dw = g_w, dh = g_h;
    if (g_zoom == 0) {
        double sx = (double)aw / g_w, sy = (double)ah / g_h;
        double s = sx < sy ? sx : sy;
        if (s > 1.0) s = 1.0; // fit nao amplia
        dw = (int)(g_w * s + 0.5);
        dh = (int)(g_h * s + 0.5);
    } else if (g_zoom == 2) {
        dw = g_w * 2; dh = g_h * 2;
    }
    int ox = (aw - dw) / 2;
    int oy = TOP_H + (ah - dh) / 2;
    for (int dy = 0; dy < dh; dy++) {
        int dst_y = oy + dy;
        if (dst_y < TOP_H || dst_y >= WIN_H - BOT_H) continue;
        int src_y = (g_zoom == 0) ? (int)((double)dy * g_h / dh)
                                  : dy / (g_zoom == 2 ? 2 : 1);
        if (src_y >= g_h) src_y = g_h - 1;
        for (int dx = 0; dx < dw; dx++) {
            int dst_x = ox + dx;
            if (dst_x < 0 || dst_x >= WIN_W) continue;
            int src_x = (g_zoom == 0) ? (int)((double)dx * g_w / dw)
                                      : dx / (g_zoom == 2 ? 2 : 1);
            if (src_x >= g_w) src_x = g_w - 1;
            const unsigned char *p = g_img + ((size_t)src_y * g_w + src_x) * 4;
            px[(size_t)dst_y * WIN_W + dst_x] =
                0xFF000000u | ((uint32_t)p[0] << 16) |
                ((uint32_t)p[1] << 8) | p[2];
        }
    }
    xapp_fill(px, WIN_W, 0, WIN_H - BOT_H, WIN_W, BOT_H, C_STATUS);
    const char *zoom = g_zoom == 0 ? "fit" : (g_zoom == 1 ? "1x" : "2x");
    char st[256];
    snprintf(st, sizeof(st), "%s — i inverte, g cinza, h/v espelha, r restaura, s salva, Esc sai",
             g_op[0] ? g_op : zoom);
    xapp_draw_text(px, WIN_W, 6, WIN_H - BOT_H + 3, st, C_FG, 0xFFFFFFFFu);
}

int main(int argc, char **argv) {
    if (argc < 2) {
        printf("uso: imgview <png> [saida.bmp]\n");
        return 1;
    }
    snprintf(g_path, sizeof(g_path), "%s", argv[1]);
    int w = 0, h = 0, comp = 0;
    g_img = stbi_load(g_path, &w, &h, &comp, 4);
    if (!g_img) {
        printf("imgview: nao decodificou %s (%s)\n", g_path, stbi_failure_reason());
        return 1;
    }
    g_w = w; g_h = h;
    g_orig = (unsigned char *)malloc((size_t)w * h * 4);
    if (!g_orig) { printf("imgview: sem memoria\n"); return 1; }
    memcpy(g_orig, g_img, (size_t)w * h * 4);
    printf("imgview: %s %dx%d canais=%d\n", g_path, w, h, comp);
    fflush(stdout);
    if (argc > 2) {
        snprintf(g_out, sizeof(g_out), "%s", argv[2]);
    } else {
        const char *base = strrchr(g_path, '/');
        base = base ? base + 1 : g_path;
        char stem[256];
        snprintf(stem, sizeof(stem), "%s", base);
        char *dot = strrchr(stem, '.');
        if (dot) *dot = 0;
        snprintf(g_out, sizeof(g_out), "/tmp/%s-edit.bmp", stem);
    }

    Window win;
    Display *dpy = xapp_open_window("imgview - editor de imagens",
                                    WIN_W, WIN_H, &win);
    if (!dpy) return 1;
    int scr = DefaultScreen(dpy);
    Visual *visual = DefaultVisual(dpy, scr);
    int depth = DefaultDepth(dpy, scr);
    XSelectInput(dpy, win, ExposureMask | KeyPressMask | StructureNotifyMask);
    Atom wm_del = XInternAtom(dpy, "WM_DELETE_WINDOW", False);

    uint32_t *px = (uint32_t *)malloc((size_t)WIN_W * WIN_H * 4);
    if (!px) { printf("imgview: sem memoria\n"); XCloseDisplay(dpy); return 1; }
    XImage *xi = XCreateImage(dpy, visual, (unsigned)depth, ZPixmap, 0,
                              (char *)px, WIN_W, WIN_H, 32, 0);
    if (!xi) { printf("imgview: XCreateImage falhou\n"); free(px); XCloseDisplay(dpy); return 1; }
    GC gc = XCreateGC(dpy, win, 0, NULL);
    int need_redraw = 1;
    int quit = 0;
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
            case XK_Escape: case XK_q: quit = 1; break;
            case XK_i: op_invert(); need_redraw = 1; break;
            case XK_g: op_gray(); need_redraw = 1; break;
            case XK_h: op_fliph(); need_redraw = 1; break;
            case XK_v: op_flipv(); need_redraw = 1; break;
            case XK_r:
                memcpy(g_img, g_orig, (size_t)g_w * g_h * 4);
                snprintf(g_op, sizeof(g_op), "restaurado");
                need_redraw = 1;
                break;
            case XK_plus: case XK_equal:
                g_zoom = (g_zoom + 1) % 3; need_redraw = 1; break;
            case XK_minus:
                g_zoom = (g_zoom + 2) % 3; need_redraw = 1; break;
            case XK_s: {
                long n = save_bmp(g_out);
                if (n > 0) {
                    printf("imgview: salvo %s %ld bytes\n", g_out, n);
                    snprintf(g_op, sizeof(g_op), "salvo %s", g_out);
                } else {
                    printf("imgview: falha ao salvar %s\n", g_out);
                    snprintf(g_op, sizeof(g_op), "falha ao salvar");
                }
                fflush(stdout);
                need_redraw = 1;
                break;
            }
            default: break;
            }
        } else if (ev.type == ClientMessage) {
            if ((Atom)ev.xclient.data.l[0] == wm_del) quit = 1;
        } else if (ev.type == DestroyNotify) {
            quit = 1;
        }
    }
    printf("imgview: sair (%s)\n", g_path);
    fflush(stdout);
    xi->data = NULL;
    XDestroyImage(xi);
    free(px);
    stbi_image_free(g_img);
    free(g_orig);
    XCloseDisplay(dpy);
    return 0;
}
