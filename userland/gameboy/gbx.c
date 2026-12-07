// OvsbOS ORRA - Emulador Game Boy como cliente X (Fase 6 item 35).
//
// Mesmo core Peanut-GB do /bin/gb (tela cheia no /dev/fb0), mas como
// cliente X: janela 640x576 (LCD 160x144 em escala 4x) no Xfbdev +
// fvwm, desenhada com XPutImage, com teclado/mouse pela janela. Nada
// de userspace desenha por cima do desktop enquanto o X roda — o
// /bin/gb (fb) continua existindo so como fallback/teste sem X (o
// kernel barra o mmap do fb0 enquanto o display esta reivindicado;
// ver vesa.rs).
//
// ELF Linux x86-64 estatico (musl) com libX11, como o xinfo:
//   $MUSL_CC -static -no-pie -O2 -o userland/build/gbx userland/gameboy/gbx.c \
//       libX11.a libxcb.a libXau.a libXdmcp.a   (ver userland/Makefile)
// Roda no ORRA via compatibilidade Linux (§8). Uso no st:
//   ovsb# gbx [/roms/dmg-acid2.gb]
// Teclado (na janela): setas = direcional, Z = A, X = B,
// Enter = Start, Shift = Select, Esc = sair (ou fechar a janela).
// As teclas vao tambem p/ /tmp/gbx-keys (log p/ o harness conferir
// a entrada) e p/ a saida padrao.
//
// Pacing com relogio real (clock_gettime/nanosleep, PIT 8254 — ver
// PROGRESS.md): 59,73 fps do DMG. O blit so acontece quando o frame
// muda (dmg-acid2 e estatico: 1-2 XPutImage e o loop fica so no
// evento + emulacao, sem inundar o X com 1,4 MB/frame).
//
// ROMs de teste (homebrew livre, nunca comercial):
// - dmg-acid2.gb (MIT, Matt Currie): teste de PPU, desenha um rosto.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <time.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

#include "peanut_gb.h"

// --- geometria ---
#define GB_W 160
#define GB_H 144
#define FRAME_NS 16742000ull   // ~59,73 fps do DMG

// Escala escolhida em tempo de execucao: a maior em {5,4,3,2} que
// cabe na tela com margem p/ a barra de titulo do fvwm (a tela do
// X aqui e 640x480, nao 1280x800 — a escala 4x do /bin/gb nao cabe).
static int g_scale = 4;
static int g_win_w = GB_W * 4;
static int g_win_h = GB_H * 4;

// Paleta DMG (verde classico). Mesmo valor numerico do /bin/gb:
// no X (32-bit, byte order LSBFirst) o pixel 0x00RRGGBB fica
// [B, G, R, 0] na memoria — igual ao B8G8R8A8 do fb (ver
// xwallpaper.c). R=0x9B, G=0xBC, B=0x0F no tom mais claro.
static const uint32_t PALETTE[4] = {
    0xFF9BBC0Fu, 0xFF8BAC0Fu, 0xFF306230u, 0xFF0F380Fu,
};

// Frame do LCD (indices de paleta 0..3), 160x144.
static uint8_t g_frame[GB_W * GB_H];
static uint8_t g_prev[GB_W * GB_H];
static struct gb_s g_gb;
static uint8_t *g_rom = NULL;
static uint32_t g_rom_size = 0;
static uint8_t g_cart_ram[128 * 1024]; // 128 KiB (max do MBC)

// --- callbacks do Peanut-GB (iguais aos do gb.c) ---
static uint8_t gb_rom_read(struct gb_s *gb, const uint_fast32_t addr) {
    (void)gb;
    if (addr < g_rom_size) return g_rom[addr];
    return 0xFF;
}
static uint8_t gb_cart_ram_read(struct gb_s *gb, const uint_fast32_t addr) {
    (void)gb;
    return g_cart_ram[addr & (sizeof(g_cart_ram) - 1)];
}
static void gb_cart_ram_write(struct gb_s *gb, const uint_fast32_t addr, const uint8_t val) {
    (void)gb;
    g_cart_ram[addr & (sizeof(g_cart_ram) - 1)] = val;
}
static void gb_error(struct gb_s *gb, const enum gb_error_e err, const uint16_t addr) {
    (void)gb;
    printf("gbx: erro %d em 0x%04x\n", (int)err, addr);
    fflush(stdout);
}

// lcd_draw_line: o core entrega 160 indices de paleta da linha `line`.
static void lcd_draw_line(struct gb_s *gb, const uint8_t *pixels, const uint_fast8_t line) {
    (void)gb;
    if (line >= GB_H) return;
    memcpy(&g_frame[(size_t)line * GB_W], pixels, GB_W);
}

// --- teclado: joypad do Peanut-GB ---
// bit 1 = NAO pressionado, 0 = pressionado (gb_reset poe 0xFF).
static uint8_t g_joy = 0xFF;
static int g_quit = 0;
static FILE *g_keylog = NULL;

static void joy_set(uint8_t bit, int pressed) {
    if (pressed) g_joy &= (uint8_t)~bit;
    else g_joy |= bit;
}

// Registra a tecla no log (/tmp/gbx-keys) e na saida padrao, p/ o
// harness conferir que a entrada chegou pela janela.
static void log_key(const char *name, int pressed) {
    printf("gbx: tecla %s %s\n", name, pressed ? "press" : "release");
    fflush(stdout);
    if (g_keylog) {
        fprintf(g_keylog, "KEY %s %s\n", name, pressed ? "press" : "release");
        fflush(g_keylog);
    }
}

static void handle_key(KeySym ks, int pressed) {
    switch (ks) {
    case XK_Up:    joy_set(JOYPAD_UP, pressed);    log_key("up", pressed); break;
    case XK_Down:  joy_set(JOYPAD_DOWN, pressed);  log_key("down", pressed); break;
    case XK_Left:  joy_set(JOYPAD_LEFT, pressed);  log_key("left", pressed); break;
    case XK_Right: joy_set(JOYPAD_RIGHT, pressed); log_key("right", pressed); break;
    case XK_z: case XK_Z: joy_set(JOYPAD_A, pressed); log_key("z", pressed); break;
    case XK_x: case XK_X: joy_set(JOYPAD_B, pressed); log_key("x", pressed); break;
    case XK_Return: joy_set(JOYPAD_START, pressed); log_key("return", pressed); break;
    case XK_Shift_L: case XK_Shift_R:
        joy_set(JOYPAD_SELECT, pressed); log_key("shift", pressed); break;
    case XK_Escape:
        if (pressed) { log_key("esc", pressed); g_quit = 1; }
        break;
    default: break;
    }
}

static uint64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

// Handler de erro X: o SetInputFocus (op 42) pode dar BadMatch se o
// fvwm ainda estiver reparentando a janela (corrida MapWindow/
// ReparentWindow) — nesse caso so avisa e segue (o foco vem pelo
// ponteiro, SloppyFocus). Qualquer outro erro X e fatal como no
// handler padrao do Xlib (imprime e sai).
static int g_xerr_ignored = 0;
static int xerr_handler(Display *dpy, XErrorEvent *ev) {
    char msg[128];
    if (ev->error_code == BadMatch && ev->request_code == 42) {
        g_xerr_ignored++;
        printf("gbx: aviso: SetInputFocus BadMatch (fvwm reparentando?)\n");
        fflush(stdout);
        return 0;
    }
    XGetErrorText(dpy, ev->error_code, msg, sizeof(msg));
    printf("gbx: X Error: %s (op %d, serial #%lu)\n",
           msg, ev->request_code, ev->serial);
    fflush(stdout);
    exit(1);
    return 0;
}

// Espera a janela ficar mapeada (MapNotify) antes de pedir o foco:
// sem isso o SetInputFocus pode cair no meio do reparent do fvwm e
// dar BadMatch. Devolve 1 se mapeou, 0 se estourou o prazo (5 s) —
// nesse caso o foco fica por conta do ponteiro (SloppyFocus).
static int g_need_repaint = 0;
static int wait_mapped(Display *dpy, Window win) {
    uint64_t deadline = now_ns() + 5000000000ull;
    while (now_ns() < deadline) {
        while (XPending(dpy)) {
            XEvent ev;
            XNextEvent(dpy, &ev);
            if (ev.type == MapNotify && ev.xmap.window == win) return 1;
            if (ev.type == Expose) g_need_repaint = 1;
        }
        struct timespec rq = { 0, 50000000 }; // 50 ms
        nanosleep(&rq, NULL);
    }
    return 0;
}

int main(int argc, char **argv) {
    const char *rom_path = argc > 1 ? argv[1] : "/roms/dmg-acid2.gb";
    printf("gbx: ORRA Game Boy (Peanut-GB) como cliente X - rom %s\n", rom_path);
    fflush(stdout);

    // --- carrega a ROM (igual ao gb.c) ---
    FILE *f = fopen(rom_path, "rb");
    if (!f) { printf("gbx: nao abriu %s\n", rom_path); return 1; }
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (sz <= 0 || sz > 8 * 1024 * 1024) {
        printf("gbx: ROM invalida\n"); fclose(f); return 1;
    }
    g_rom_size = (uint32_t)sz;
    g_rom = (uint8_t *)malloc(g_rom_size);
    if (!g_rom) { printf("gbx: sem memoria p/ ROM\n"); fclose(f); return 1; }
    if (fread(g_rom, 1, g_rom_size, f) != g_rom_size) {
        printf("gbx: ROM incompleta\n"); fclose(f); return 1;
    }
    fclose(f);
    printf("gbx: ROM %u bytes, titulo: %.16s\n", g_rom_size, (const char *)(g_rom + 0x134));
    fflush(stdout);

    // --- display X ---
    Display *dpy = XOpenDisplay(NULL);
    if (!dpy) {
        printf("gbx: sem DISPLAY (X nao esta rodando?)\n");
        return 1;
    }
    int scr = DefaultScreen(dpy);
    Window root = RootWindow(dpy, scr);
    int sw = DisplayWidth(dpy, scr);
    int sh = DisplayHeight(dpy, scr);
    int depth = DefaultDepth(dpy, scr);
    Visual *visual = DefaultVisual(dpy, scr);
    XSetErrorHandler(xerr_handler);
    // Escala: a maior que cabe na tela com margem p/ a decoracao do
    // fvwm (barra de titulo + bordas). 640x480 -> 3x (480x432);
    // 1280x800 -> 5x (800x720, igual ao /bin/gb).
    g_scale = 5;
    while (g_scale > 2 && (GB_W * g_scale > sw - 20 || GB_H * g_scale > sh - 40))
        g_scale--;
    g_win_w = GB_W * g_scale;
    g_win_h = GB_H * g_scale;
    printf("gbx: tela %dx%d depth %d, escala %dx, janela %dx%d\n",
           sw, sh, depth, g_scale, g_win_w, g_win_h);
    fflush(stdout);

    int wx = (sw - g_win_w) / 2;
    int wy = (sh - g_win_h) / 2;
    if (wx < 0) wx = 0;
    if (wy < 0) wy = 0;
    char title[80];
    const char *base = strrchr(rom_path, '/');
    base = base ? base + 1 : rom_path;
    snprintf(title, sizeof(title), "Game Boy - %s", base);
    Window win = XCreateSimpleWindow(dpy, root, wx, wy, g_win_w, g_win_h, 1,
                                     BlackPixel(dpy, scr), BlackPixel(dpy, scr));
    XStoreName(dpy, win, title);
    XSelectInput(dpy, win, ExposureMask | KeyPressMask | KeyReleaseMask |
                 StructureNotifyMask);
    // Fechar a janela pelo WM (botao X do fvwm) sai limpo.
    Atom wm_del = XInternAtom(dpy, "WM_DELETE_WINDOW", False);
    XSetWMProtocols(dpy, win, &wm_del, 1);
    XMapWindow(dpy, win);
    XFlush(dpy);
    printf("gbx: janela 0x%lx (%dx%d em %d,%d)\n", win, g_win_w, g_win_h, wx, wy);
    fflush(stdout);
    // Foco na janela (como o xfocus faz p/ o st: o fvwm usa
    // SloppyFocus — foco segue o ponteiro — entao poe o ponteiro no
    // centro da janela e da o foco a ela; sem isso as teclas iriam
    // p/ o st). Espera o MapNotify antes do SetInputFocus, senao o
    // fvwm ainda pode estar reparentando e o foco da BadMatch.
    if (wait_mapped(dpy, win))
        printf("gbx: janela mapeada\n");
    else
        printf("gbx: aviso: MapNotify nao veio em 5 s, seguindo sem foco certo\n");
    fflush(stdout);
    XWarpPointer(dpy, None, win, 0, 0, 0, 0, g_win_w / 2, g_win_h / 2);
    XSetInputFocus(dpy, win, RevertToParent, CurrentTime);
    XFlush(dpy);

    // --- XImage (escala em software) ---
    uint32_t *px = (uint32_t *)malloc((size_t)g_win_w * g_win_h * 4);
    if (!px) { printf("gbx: sem memoria p/ XImage\n"); XCloseDisplay(dpy); return 1; }
    memset(px, 0, (size_t)g_win_w * g_win_h * 4);
    XImage *xi = XCreateImage(dpy, visual, (unsigned)depth, ZPixmap, 0,
                              (char *)px, g_win_w, g_win_h, 32, 0);
    if (!xi) { printf("gbx: XCreateImage falhou\n"); free(px); XCloseDisplay(dpy); return 1; }
    GC gc = XCreateGC(dpy, win, 0, NULL);

    // --- core ---
    memset(g_cart_ram, 0, sizeof(g_cart_ram));
    memset(g_prev, 0, sizeof(g_prev));
    enum gb_init_error_e err = gb_init(&g_gb, gb_rom_read, gb_cart_ram_read,
                                        gb_cart_ram_write, gb_error, NULL);
    if (err != GB_INIT_NO_ERROR) { printf("gbx: gb_init falhou (%d)\n", (int)err); return 1; }
    g_gb.display.lcd_draw_line = lcd_draw_line;
    g_gb.direct.joypad = 0xFF;

    g_keylog = fopen("/tmp/gbx-keys", "w");
    if (!g_keylog) printf("gbx: aviso: sem /tmp/gbx-keys\n");
    fflush(stdout);

    // --- loop principal ---
    uint64_t frames = 0;
    uint64_t blits = 0;
    for (;;) {
        uint64_t t0 = now_ns();
        // Drena os eventos pendentes (padrao do xkeypty).
        while (XPending(dpy)) {
            XEvent ev;
            XNextEvent(dpy, &ev);
            if (ev.type == Expose) {
                // Repinta: o frame "mudou" p/ forcar o blit.
                memset(g_prev, 0xFF, sizeof(g_prev));
            } else if (ev.type == KeyPress) {
                handle_key(XLookupKeysym(&ev.xkey, 0), 1);
            } else if (ev.type == KeyRelease) {
                handle_key(XLookupKeysym(&ev.xkey, 0), 0);
            } else if (ev.type == ClientMessage) {
                if ((Atom)ev.xclient.data.l[0] == wm_del) g_quit = 1;
            } else if (ev.type == DestroyNotify) {
                g_quit = 1;
            }
        }
        if (g_quit) break;
        g_gb.direct.joypad = g_joy;
        gb_run_frame(&g_gb);
        frames++;
        // Blit so quando o frame mudou (dmg-acid2 e estatico).
        if (g_need_repaint || memcmp(g_frame, g_prev, sizeof(g_frame)) != 0) {
            g_need_repaint = 0;
            memcpy(g_prev, g_frame, sizeof(g_frame));
            for (int ly = 0; ly < GB_H; ly++) {
                for (int lx = 0; lx < GB_W; lx++) {
                    uint32_t c = PALETTE[g_frame[ly * GB_W + lx] & 3];
                    for (int dy = 0; dy < g_scale; dy++)
                        for (int dx = 0; dx < g_scale; dx++)
                            px[(size_t)(ly * g_scale + dy) * g_win_w + (lx * g_scale + dx)] = c;
                }
            }
            XPutImage(dpy, win, gc, xi, 0, 0, 0, 0, g_win_w, g_win_h);
            XFlush(dpy);
            blits++;
        }
        if (frames % 600 == 0) {
            printf("gbx: %llu frames (%llu blits)\n",
                   (unsigned long long)frames, (unsigned long long)blits);
            fflush(stdout);
        }
        // Pacing p/ 59,73 fps (relogio real).
        uint64_t t1 = now_ns();
        uint64_t target = t0 + FRAME_NS;
        if (t1 < target) {
            uint64_t rem = target - t1;
            struct timespec rq = { (time_t)(rem / 1000000000ull),
                                   (long)(rem % 1000000000ull) };
            nanosleep(&rq, NULL);
        }
        if (g_quit) break;
    }
    printf("gbx: sair apos %llu frames (%llu blits)\n",
           (unsigned long long)frames, (unsigned long long)blits);
    fflush(stdout);
    if (g_keylog) fclose(g_keylog);
    xi->data = NULL;
    XDestroyImage(xi);
    free(px);
    XCloseDisplay(dpy);
    return 0;
}
