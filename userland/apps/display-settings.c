// userland/apps/display-settings.c — janela de configuracoes do
// display (Fase 9 item 39).
//
// Lista os modos do item 39 (640x480 ate 1920x1080) com o modo atual
// (tamanho da tela do X) pre-selecionado; um clique escolhe o modo,
// "Aplicar e reiniciar" grava via /bin/display-set (D-Bus Set
// display.resolution + copia de sistema + mata o xdm — o desktop
// reinicia no novo modo) e "Cancelar" so fecha a janela. O app nao
// toca no D-Bus nem no /dev/fb0 diretamente: o tamanho atual vem do
// proprio X (DisplayWidth/Height) e a aplicacao e do display-set.
// Troca na hora sem reiniciar esta FORA do item 39: o Xfbdev le o
// tamanho do framebuffer so quando sobe.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <time.h>
#include <unistd.h>

#include <X11/Xlib.h>
#include <X11/Xutil.h>

#include "xapp.h"

#define WIN_W 480
#define WIN_H 430

static const int kModes[][2] = {
    {640, 480}, {800, 600}, {1024, 768}, {1280, 800},
    {1366, 768}, {1600, 900}, {1920, 1080},
};
#define N_MODES 7

// Layout: titulo em y=16; linhas a partir de y=56, altura 36;
// botoes em y=380, altura 32.
#define ROW_Y0 56
#define ROW_H 36
#define BTN_Y 380
#define BTN_H 32

static Display *g_dpy;
static Window g_win;
static GC g_gc;
static XImage *g_xi;
static uint32_t *g_px;
static int g_sel = 3; // 1280x800 (padrao do host)
static int g_applied = 0;

static void draw_all(void) {
    xapp_fill(g_px, WIN_W, 0, 0, WIN_W, WIN_H, 0xFFFFFFFF);
    xapp_draw_text(g_px, WIN_W, 16, 16, "Resolucao do display",
                   0xFF000000, 0xFFFFFFFF);
    xapp_draw_text(g_px, WIN_W, 16, 36,
                   "Escolha o modo e clique em Aplicar.",
                   0xFF606060, 0xFFFFFFFF);
    for (int i = 0; i < N_MODES; i++) {
        int y = ROW_Y0 + i * ROW_H;
        int sel = (i == g_sel);
        // Linha selecionada: fundo azul claro.
        if (sel)
            xapp_fill(g_px, WIN_W, 8, y, WIN_W - 16, ROW_H - 4, 0xFFD0E0FF);
        // Radio: anel cinza, centro azul quando selecionado.
        int cx = 24, cy = y + (ROW_H - 4) / 2;
        for (int dy = -6; dy <= 6; dy++)
            for (int dx = -6; dx <= 6; dx++) {
                int d2 = dx * dx + dy * dy;
                if (d2 >= 25 && d2 <= 36)
                    g_px[(cy + dy) * WIN_W + (cx + dx)] = 0xFF808080;
                else if (sel && d2 <= 16)
                    g_px[(cy + dy) * WIN_W + (cx + dx)] = 0xFF2040C0;
            }
        char label[32];
        snprintf(label, sizeof(label), "%d x %d", kModes[i][0], kModes[i][1]);
        xapp_draw_text(g_px, WIN_W, 44, y + 10, label, 0xFF000000,
                       0xFFFFFFFF);
    }
    // Botoes.
    xapp_fill(g_px, WIN_W, 16, BTN_Y, 200, BTN_H, 0xFF2040C0);
    xapp_draw_text(g_px, WIN_W, 40, BTN_Y + 8, "Aplicar e reiniciar",
                   0xFFFFFFFF, 0xFFFFFFFF);
    xapp_fill(g_px, WIN_W, WIN_W - 116, BTN_Y, 100, BTN_H, 0xFFE0E0E0);
    xapp_draw_text(g_px, WIN_W, WIN_W - 100, BTN_Y + 8, "Cancelar",
                   0xFF000000, 0xFFFFFFFF);
    if (g_applied) {
        xapp_draw_text(g_px, WIN_W, 16, BTN_Y - 22,
                       "Aplicando... o desktop vai reiniciar.",
                       0xFF2040C0, 0xFFFFFFFF);
    }
    XPutImage(g_dpy, g_win, g_gc, g_xi, 0, 0, 0, 0, WIN_W, WIN_H);
    XFlush(g_dpy);
}

int main(void) {
    Window win;
    g_dpy = xapp_open_window("Resolucao do display", WIN_W, WIN_H, &win);
    if (!g_dpy) return 1;
    g_win = win;
    int scr = DefaultScreen(g_dpy);
    // Modo atual = tamanho da tela do X.
    int sw = DisplayWidth(g_dpy, scr);
    int sh = DisplayHeight(g_dpy, scr);
    for (int i = 0; i < N_MODES; i++)
        if (kModes[i][0] == sw && kModes[i][1] == sh) g_sel = i;
    printf("display-settings: tela atual %dx%d (selecionado %dx%d)\n",
           sw, sh, kModes[g_sel][0], kModes[g_sel][1]);
    fflush(stdout);
    XSelectInput(g_dpy, g_win,
                 ExposureMask | ButtonPressMask | StructureNotifyMask);
    g_gc = XCreateGC(g_dpy, g_win, 0, NULL);
    Visual *visual = DefaultVisual(g_dpy, scr);
    int depth = DefaultDepth(g_dpy, scr);
    g_px = (uint32_t *)calloc((size_t)WIN_W * WIN_H, sizeof(uint32_t));
    if (!g_px) return 1;
    g_xi = XCreateImage(g_dpy, visual, (unsigned)depth, ZPixmap, 0,
                        (char *)g_px, WIN_W, WIN_H, 32, WIN_W * 4);
    if (!g_xi) {
        printf("display-settings: XCreateImage falhou\n");
        return 1;
    }
    draw_all();
    for (;;) {
        XEvent ev;
        XNextEvent(g_dpy, &ev);
        if (ev.type == Expose) {
            draw_all();
        } else if (ev.type == ButtonPress) {
            int x = ev.xbutton.x, y = ev.xbutton.y;
            if (y >= ROW_Y0 && y < ROW_Y0 + N_MODES * ROW_H) {
                g_sel = (y - ROW_Y0) / ROW_H;
                draw_all();
            } else if (y >= BTN_Y && y < BTN_Y + BTN_H) {
                if (x >= 16 && x < 216) {
                    // Aplicar: delega ao display-set e sai (a
                    // sessao morre junto com o xdm).
                    char mode[32];
                    snprintf(mode, sizeof(mode), "%dx%d",
                             kModes[g_sel][0], kModes[g_sel][1]);
                    g_applied = 1;
                    draw_all();
                    printf("display-settings: aplicando %s\n", mode);
                    fflush(stdout);
                    pid_t pid = fork();
                    if (pid == 0) {
                        char *args[] = { (char *)"/bin/display-set", mode, NULL };
                        execv("/bin/display-set", args);
                        _exit(1);
                    }
                    // Da tempo do filho gravar e matar o xdm antes
                    // de sair (a janela some com a sessao).
                    sleep(2);
                    return 0;
                } else if (x >= WIN_W - 116 && x < WIN_W - 16) {
                    return 0;
                }
            }
        } else if (ev.type == ClientMessage) {
            return 0; // WM_DELETE_WINDOW
        }
    }
    return 0;
}
