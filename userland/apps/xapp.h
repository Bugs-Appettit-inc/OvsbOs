// userland/apps/xapp.h — helpers compartilhados dos apps X do item 20
// (Fase 7): fm, imgview, web, vidplay.
//
// Texto com a fonte bitmap propria (font16.h, DejaVu Sans 16 px
// gerada por tools/genfont.py) desenhada num buffer XImage — nenhum
// cliente X do ORRA usa XDrawString ate hoje e a fonte core "fixed"
// do servidor pode nao resolver; desenhar os glifos no cliente nao
// depende do servidor. Janela: mesmo padrao do gbx (MapNotify antes
// do foco, handler que ignora so o BadMatch do SetInputFocus, op 42).
//
// Uso: incluir DEPOIS de <X11/Xlib.h> etc. O buffer de pixels e do
// chamador (uint32_t *px, stride = largura da janela).

#ifndef ORRA_XAPP_H
#define ORRA_XAPP_H

#include "font16.h"

static int xapp_text_width(const char *s) {
    int w = 0;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        if (*p < 0x20 || *p > 0x7E) { w += 8; continue; }
        w += font16_widths[*p - 0x20] + 1;
    }
    return w;
}

// Desenha o texto em px (stride px por linha), origem (x, y),
// fg = cor do texto, bg = cor de fundo (0xFFFFFFFF = transparente:
// nao pinta o fundo). Devolve a largura desenhada.
static int xapp_draw_text(uint32_t *px, int stride, int x, int y,
                          const char *s, uint32_t fg, uint32_t bg) {
    int cx = x;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        unsigned char c = *p;
        if (c < 0x20 || c > 0x7E) { cx += 8; continue; }
        int gi = c - 0x20;
        int w = font16_widths[gi];
        for (int row = 0; row < FONT16_H; row++) {
            unsigned short bits = font16_bits[gi][row];
            for (int col = 0; col < w; col++) {
                int on = (bits >> (15 - col)) & 1;
                if (on) px[(y + row) * stride + cx + col] = fg;
                else if (bg != 0xFFFFFFFFu) px[(y + row) * stride + cx + col] = bg;
            }
        }
        cx += w + 1;
    }
    return cx - x;
}

static void xapp_fill(uint32_t *px, int stride, int x, int y, int w, int h,
                      uint32_t c) {
    for (int yy = y; yy < y + h; yy++)
        for (int xx = x; xx < x + w; xx++)
            px[yy * stride + xx] = c;
}

static void xapp_rect(uint32_t *px, int stride, int x, int y, int w, int h,
                      uint32_t c) {
    for (int xx = x; xx < x + w; xx++) {
        px[y * stride + xx] = c;
        px[(y + h - 1) * stride + xx] = c;
    }
    for (int yy = y; yy < y + h; yy++) {
        px[yy * stride + x] = c;
        px[yy * stride + x + w - 1] = c;
    }
}

// Handler de erro X: igual ao do gbx — ignora so o BadMatch do
// SetInputFocus (op 42, corrida com o reparent do fvwm); qualquer
// outro erro e fatal.
static int xapp_xerr_ignored = 0;
static int xapp_err_handler(Display *dpy, XErrorEvent *ev) {
    char msg[128];
    if (ev->error_code == BadMatch && ev->request_code == 42) {
        xapp_xerr_ignored++;
        return 0;
    }
    XGetErrorText(dpy, ev->error_code, msg, sizeof(msg));
    printf("xapp: X Error: %s (op %d, serial #%lu)\n",
           msg, ev->request_code, ev->serial);
    fflush(stdout);
    exit(1);
    return 0;
}

// Abre o display, cria a janela (titulo, tamanho), mapeia e espera
// o MapNotify (prazo 5 s) antes de dar o foco — sem isso o
// SetInputFocus cai no meio do reparent do fvwm e da BadMatch (bug
// do item 35). Devolve o Display (ou NULL) e preenche *win_out.
// O chamador escolhe a mascara de eventos depois, via XSelectInput
// (aqui so Exposure + StructureNotify, p/ o wait_mapped ver o
// MapNotify).
static Display *xapp_open_window(const char *title, int w, int h,
                                 Window *win_out) {
    Display *dpy = XOpenDisplay(NULL);
    if (!dpy) {
        printf("xapp: sem DISPLAY (X nao esta rodando?)\n");
        return NULL;
    }
    int scr = DefaultScreen(dpy);
    Window root = RootWindow(dpy, scr);
    int sw = DisplayWidth(dpy, scr);
    int sh = DisplayHeight(dpy, scr);
    XSetErrorHandler(xapp_err_handler);
    int wx = (sw - w) / 2;
    // Janela no topo (wy=5), nao centralizada: o harness so despeja
    // as 400 linhas de cima da tela X (640x480) — uma janela de 360
    // px centralizada verticalmente teria a barra de status cortada
    // no dump (ver prints/win/-A-gbx-fb.png: a janela do gbx, 432 px,
    // ja sai cortada embaixo).
    int wy = 5;
    if (wx < 0) wx = 0;
    if (wy < 0) wy = 0;
    Window win = XCreateSimpleWindow(dpy, root, wx, wy, w, h, 1,
                                     BlackPixel(dpy, scr),
                                     WhitePixel(dpy, scr));
    XStoreName(dpy, win, title);
    XSelectInput(dpy, win, ExposureMask | StructureNotifyMask);
    Atom wm_del = XInternAtom(dpy, "WM_DELETE_WINDOW", False);
    XSetWMProtocols(dpy, win, &wm_del, 1);
    XMapWindow(dpy, win);
    XFlush(dpy);
    // Espera o MapNotify (prazo 5 s, com relogio real).
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    uint64_t deadline = (uint64_t)ts.tv_sec * 1000000000ull +
                        (uint64_t)ts.tv_nsec + 5000000000ull;
    int mapped = 0;
    while (!mapped) {
        while (XPending(dpy)) {
            XEvent ev;
            XNextEvent(dpy, &ev);
            if (ev.type == MapNotify && ev.xmap.window == win) mapped = 1;
        }
        clock_gettime(CLOCK_MONOTONIC, &ts);
        uint64_t now = (uint64_t)ts.tv_sec * 1000000000ull +
                       (uint64_t)ts.tv_nsec;
        if (now >= deadline) break;
        struct timespec rq = { 0, 50000000 }; // 50 ms
        nanosleep(&rq, NULL);
    }
    XWarpPointer(dpy, None, win, 0, 0, 0, 0, w / 2, h / 2);
    XSetInputFocus(dpy, win, RevertToParent, CurrentTime);
    XFlush(dpy);
    printf("xapp: janela \"%s\" %dx%d em %d,%d (mapeada=%d)\n",
           title, w, h, wx, wy, mapped);
    fflush(stdout);
    *win_out = win;
    return dpy;
}

#endif
