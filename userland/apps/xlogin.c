// userland/apps/xlogin.c — tela de login grafica (Fase 8 item 23).
//
// O greeter do desktop: janela fullscreen override-redirect (sem WM
// ainda — o X acabou de subir), teclado+ponteiro agarrados, lista
// de usuarios do /etc/passwd (selecao padrao: mateus), campo de
// senha com pontos. Setas/clicam mudam o usuario; Enter verifica a
// senha via lc_verify_password (overlay do shadow, como o login de
// console). Senha errada mostra "Senha incorreta" e limpa o campo.
//
// Sucesso: escreve /tmp/.xlogin ("uid gid nome home\n", lido pelo
// xstart p/ subir a sessao como o usuario), registra a sessao no
// utmp/wtmp (linha ":0", pid 0 — o supervisor atualiza com o pid do
// xsession), imprime "XLOGIN: login ok usuario=<nome> uid=<n>" e
// sai 0. Saida != 0 = erro fatal (sem display, sem usuarios) — o
// xstart retenta o greeter.
//
// Roda como root (le o overlay do shadow). O desenho usa a fonte
// bitmap propria (apps/xapp.h + font16.h), como o lockd.c.
//
// Base 0x36200000.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

#include "logincommon.h"
#include "utmp.h"
#include "xapp.h"

#define MAX_USERS 16

struct greeter_user {
    char name[64];
    int uid;
    int gid;
    char home[128];
};

static struct greeter_user g_users[MAX_USERS];
static int g_nusers = 0;
static int g_sel = 0;
static char g_pw[64];
static int g_pwlen = 0;
static int g_wrong = 0;

static Display *g_dpy;
static int g_scr;
static Window g_root;
static int g_sw, g_sh;
static Window g_win = 0;
static XImage *g_xi = NULL;
static GC g_gc = 0;
static uint32_t *g_px = NULL;

#define LIST_W 300
#define LIST_Y 110
#define ROW_H 36

static int g_list_x = 170; // (largura - LIST_W) / 2, calculado no main

static void login_draw(void) {
    uint32_t *px = g_px;
    int lx = g_list_x;
    // Fundo escuro total.
    xapp_fill(px, g_sw, 0, 0, g_sw, g_sh, 0xFF14141Au);
    // Titulo.
    xapp_draw_text(px, g_sw,
                   (g_sw - xapp_text_width("OvsbOS ORRA")) / 2, 36,
                   "OvsbOS ORRA", 0xFFFFFFFFu, 0xFFFFFFFFu);
    xapp_draw_text(px, g_sw,
                   (g_sw - xapp_text_width("Escolha o usuario e digite a senha")) / 2,
                   64, "Escolha o usuario e digite a senha",
                   0xFFCCCCCCu, 0xFFFFFFFFu);
    // Lista de usuarios.
    for (int i = 0; i < g_nusers; i++) {
        int y = LIST_Y + i * ROW_H;
        if (i == g_sel) {
            xapp_fill(px, g_sw, lx, y, LIST_W, ROW_H - 4, 0xFF4488CCu);
            xapp_draw_text(px, g_sw, lx + 12, y + 8, g_users[i].name,
                           0xFFFFFFFFu, 0xFFFFFFFFu);
        } else {
            xapp_fill(px, g_sw, lx, y, LIST_W, ROW_H - 4, 0xFF1E1E24u);
            xapp_draw_text(px, g_sw, lx + 12, y + 8, g_users[i].name,
                           0xFFCCCCCCu, 0xFFFFFFFFu);
        }
    }
    // Campo de senha.
    int fy = LIST_Y + g_nusers * ROW_H + 24;
    xapp_draw_text(px, g_sw, lx, fy - 20, "Senha:",
                   0xFFCCCCCCu, 0xFFFFFFFFu);
    xapp_rect(px, g_sw, lx, fy, LIST_W, 32, 0xFF888888u);
    char stars[65];
    int n = g_pwlen < 64 ? g_pwlen : 64;
    for (int i = 0; i < n; i++) stars[i] = '*';
    stars[n] = 0;
    xapp_draw_text(px, g_sw, lx + 8, fy + 8, stars, 0xFFFFFFFFu,
                   0xFFFFFFFFu);
    if (g_wrong) {
        xapp_draw_text(px, g_sw, lx, fy + 44, "Senha incorreta",
                       0xFFFF5555u, 0xFFFFFFFFu);
    }
    xapp_draw_text(px, g_sw,
                   (g_sw - xapp_text_width("Setas escolhem o usuario - Enter entra")) / 2,
                   g_sh - 32, "Setas escolhem o usuario - Enter entra",
                   0xFF888888u, 0xFFFFFFFFu);
    XPutImage(g_dpy, g_win, g_gc, g_xi, 0, 0, 0, 0, g_sw, g_sh);
    XFlush(g_dpy);
}

static int load_users(void) {
    char *data = lc_read_file("/etc/passwd", NULL);
    if (!data) {
        return 0;
    }
    char *save = NULL;
    for (char *line = strtok_r(data, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        if (g_nusers >= MAX_USERS) {
            break;
        }
        struct pw_entry e;
        if (!lc_parse_passwd_line(line, &e)) {
            continue;
        }
        // So usuarios com shell de login (pula contas de sistema
        // sem shell — o passwd so tem root/mateus/convidado hoje,
        // todos com /bin/sh).
        if (e.shell[0] == 0 || strcmp(e.shell, "/sbin/nologin") == 0) {
            continue;
        }
        struct greeter_user *u = &g_users[g_nusers++];
        strncpy(u->name, e.name, sizeof(u->name) - 1);
        u->uid = (int)e.uid;
        u->gid = (int)e.gid;
        strncpy(u->home, e.home, sizeof(u->home) - 1);
    }
    free(data);
    // Selecao padrao: mateus (o usuario do dia a dia); senao o 1o.
    g_sel = 0;
    for (int i = 0; i < g_nusers; i++) {
        if (strcmp(g_users[i].name, "mateus") == 0) {
            g_sel = i;
            break;
        }
    }
    return g_nusers;
}

static int login_ok(void) {
    struct greeter_user *u = &g_users[g_sel];
    g_pw[g_pwlen] = 0;
    if (!lc_verify_password(u->name, g_pw)) {
        printf("XLOGIN: senha incorreta\n");
        fflush(stdout);
        g_wrong = 1;
        g_pwlen = 0;
        g_pw[0] = 0;
        login_draw();
        return 0;
    }
    // Sucesso: arquivo de sessao p/ o xstart + utmp/wtmp.
    FILE *f = fopen("/tmp/.xlogin", "w");
    if (!f) {
        printf("XLOGIN: nao consegui escrever /tmp/.xlogin\n");
        fflush(stdout);
        return 0;
    }
    fprintf(f, "%d %d %s %s\n", u->uid, u->gid, u->name, u->home);
    fclose(f);
    utmp_write(u->name, ":0", 0);
    printf("XLOGIN: login ok usuario=%s uid=%d\n", u->name, u->uid);
    fflush(stdout);
    return 1;
}

static void handle_key(XKeyEvent *ev) {
    char buf[16];
    KeySym ks;
    int n = XLookupString(ev, buf, sizeof(buf) - 1, &ks, NULL);
    if (ks == XK_Return || ks == XK_KP_Enter) {
        if (login_ok()) {
            // Sai do loop principal: o main ve g_done.
            g_pwlen = -1; // sentinela: login OK
        }
        return;
    }
    if (ks == XK_Up) {
        if (g_sel > 0) {
            g_sel--;
            g_wrong = 0;
            login_draw();
        }
        return;
    }
    if (ks == XK_Down) {
        if (g_sel < g_nusers - 1) {
            g_sel++;
            g_wrong = 0;
            login_draw();
        }
        return;
    }
    if (ks == XK_BackSpace) {
        if (g_pwlen > 0) {
            g_pwlen--;
            g_pw[g_pwlen] = 0;
        }
        g_wrong = 0;
        login_draw();
        return;
    }
    if (ks == XK_Escape) return; // sem saida pela janela
    if (n > 0 && g_pwlen >= 0 && g_pwlen < 63) {
        for (int i = 0; i < n && g_pwlen < 63; i++) {
            if (buf[i] >= 0x20 && buf[i] < 0x7f) g_pw[g_pwlen++] = buf[i];
        }
        g_pw[g_pwlen] = 0;
        g_wrong = 0;
        login_draw();
    }
}

static void handle_button(XButtonEvent *ev) {
    // Clicar numa linha da lista seleciona o usuario.
    int y = ev->y;
    if (y >= LIST_Y && y < LIST_Y + g_nusers * ROW_H) {
        int idx = (y - LIST_Y) / ROW_H;
        if (idx >= 0 && idx < g_nusers && idx != g_sel) {
            g_sel = idx;
            g_wrong = 0;
            login_draw();
        }
    }
}

int main(void) {
    if (load_users() == 0) {
        printf("XLOGIN: sem usuarios em /etc/passwd\n");
        return 1;
    }
    g_dpy = XOpenDisplay(NULL);
    if (!g_dpy) {
        printf("XLOGIN: sem DISPLAY (X nao esta rodando?)\n");
        return 1;
    }
    g_scr = DefaultScreen(g_dpy);
    g_root = RootWindow(g_dpy, g_scr);
    g_sw = DisplayWidth(g_dpy, g_scr);
    g_sh = DisplayHeight(g_dpy, g_scr);
    g_list_x = (g_sw - LIST_W) / 2;
    XSetErrorHandler(xapp_err_handler);
    g_px = (uint32_t *)calloc((size_t)g_sw * g_sh, sizeof(uint32_t));
    if (!g_px) {
        return 1;
    }
    XSetWindowAttributes at;
    at.override_redirect = True;
    at.background_pixel = BlackPixel(g_dpy, g_scr);
    g_win = XCreateWindow(g_dpy, g_root, 0, 0, g_sw, g_sh, 0,
                          DefaultDepth(g_dpy, g_scr), InputOutput,
                          DefaultVisual(g_dpy, g_scr),
                          CWOverrideRedirect | CWBackPixel, &at);
    if (!g_win) {
        return 1;
    }
    XStoreName(g_dpy, g_win, "Login - OvsbOS ORRA");
    XSelectInput(g_dpy, g_win,
                 ExposureMask | KeyPressMask | ButtonPressMask);
    Visual *visual = DefaultVisual(g_dpy, g_scr);
    g_xi = XCreateImage(g_dpy, visual, (unsigned)DefaultDepth(g_dpy, g_scr),
                        ZPixmap, 0, (char *)g_px, g_sw, g_sh, 32, 0);
    if (!g_xi) {
        return 1;
    }
    g_gc = XCreateGC(g_dpy, g_win, 0, NULL);
    XMapWindow(g_dpy, g_win);
    XRaiseWindow(g_dpy, g_win);
    XSetInputFocus(g_dpy, g_win, RevertToParent, CurrentTime);
    int kr = XGrabKeyboard(g_dpy, g_win, False, GrabModeAsync,
                           GrabModeAsync, CurrentTime);
    int pr = XGrabPointer(g_dpy, g_win, False,
                          ButtonPressMask | ButtonReleaseMask |
                              PointerMotionMask,
                          GrabModeAsync, GrabModeAsync, None, None,
                          CurrentTime);
    if (kr != GrabSuccess || pr != GrabSuccess) {
        printf("XLOGIN: aviso: grab teclado=%d ponteiro=%d\n", kr, pr);
        fflush(stdout);
    }
    XFlush(g_dpy);
    login_draw();
    printf("XLOGIN: tela de login no ar\n");
    fflush(stdout);
    for (;;) {
        XEvent ev;
        XNextEvent(g_dpy, &ev);
        if (ev.type == Expose) {
            login_draw();
        } else if (ev.type == KeyPress) {
            handle_key(&ev.xkey);
            if (g_pwlen == -1) {
                break; // login OK
            }
        } else if (ev.type == ButtonPress) {
            handle_button(&ev.xbutton);
        }
    }
    XUngrabKeyboard(g_dpy, CurrentTime);
    XUngrabPointer(g_dpy, CurrentTime);
    XCloseDisplay(g_dpy);
    return 0;
}
