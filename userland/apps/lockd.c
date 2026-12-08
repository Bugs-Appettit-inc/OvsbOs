// userland/apps/lockd.c — bloqueador de tela do desktop (Fase 8 item 31).
//
// Dono do nome org.freedesktop.ScreenSaver, objeto
// /org/freedesktop/ScreenSaver. Metodos:
//
//   Lock() -> mostra a tela de bloqueio (janela fullscreen
//     override-redirect, teclado+ponteiro agarrados) e emite o sinal
//     ActiveChanged(true).
//   GetActive() -> b (true com a tela bloqueada).
//
// O desbloqueio e SO pela janela: digita a senha e Enter. A senha
// e a do usuario da sessao (Fase 8 item 23 — o lockd le
// /tmp/.xlogin p/ saber de quem checar; sem .xlogin, cai p/ root,
// que era o comportamento do item 31, quando o desktop rodava
// como root). Senha errada mostra "Senha incorreta" e limpa o
// campo; nao ha saida pela janela (Esc nao desbloqueia, fechar a
// janela pelo WM e impossivel — override-redirect sem decoracao).
//
// Metodos Inhibit/UnInhibit/Lock com inibicao NAO existem aqui:
// o ORRA nao tem rastreio de ociosidade (sem extensao X screensaver)
// nem inibidores persistentes — um cliente que chamar Inhibit recebe
// UnknownMethod, que e a resposta honesta do D-Bus p/ metodo nao
// implementado, em vez de um cookie falso.
//
// O desenho usa a fonte bitmap propria (apps/xapp.h + font16.h),
// como os apps do item 20.

#include <errno.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

#include "../dbus/dbus-lite.h"
#include "logincommon.h"
#include "xapp.h"

#define SAVER_PATH "/org/freedesktop/ScreenSaver"
#define SAVER_IFACE "org.freedesktop.ScreenSaver"

static DConn g_conn;
static uint32_t g_serial = 1;
static Display *g_dpy;
static int g_scr;
static Window g_root;
static int g_sw, g_sh;
static Window g_win = 0;
static XImage *g_xi = NULL;
static GC g_gc = 0;
static uint32_t *g_px = NULL;
static int g_active = 0;
static char g_pw[64];
static int g_pwlen = 0;
static int g_wrong = 0; // 1 = mostrou "Senha incorreta"

#define BOX_W 440
#define BOX_H 200

static void send_error(DMsg *call, const char *name, const char *msg) {
    DMsg *e = dmsg_new_error(g_serial++, call->serial, call->sender,
                             name, msg);
    if (!e) return;
    dbus_send(&g_conn, e);
    dmsg_free(e);
}

static void send_return(DMsg *call, const char *sig, DBuf *body) {
    DMsg *r = dmsg_new_return(g_serial++, call->serial, call->sender,
                              sig, body);
    if (!r) return;
    dbus_send(&g_conn, r);
    dmsg_free(r);
}

static void emit_active_changed(int active) {
    DBuf body;
    dbuf_init(&body);
    dbuf_bool(&body, active);
    DMsg *s = dmsg_new_signal(g_serial++, SAVER_PATH, SAVER_IFACE,
                              "ActiveChanged", "b", &body);
    dbuf_free(&body);
    if (!s) return;
    dbus_send(&g_conn, s);
    dmsg_free(s);
}

// Usuario da sessao (Fase 8 item 23): lido de /tmp/.xlogin
// ("uid gid nome home", escrito pelo greeter) na hora do Lock —
// preguicoso porque o lockd sobe antes de qualquer bloqueio e o
// .xlogin ja existe entao. Sem .xlogin (sessao antiga): root.
static const char *session_user(void) {
    static char user[64] = {0};
    static int tried = 0;
    if (tried) {
        return user[0] ? user : "root";
    }
    tried = 1;
    FILE *f = fopen("/tmp/.xlogin", "r");
    if (!f) {
        return "root";
    }
    int uid, gid;
    char home[128];
    if (fscanf(f, "%d %d %63s %127s", &uid, &gid, user, home) != 4) {
        user[0] = 0;
    }
    fclose(f);
    return user[0] ? user : "root";
}

static void lock_draw(void) {
    uint32_t *px = g_px;
    // Fundo preto total.
    xapp_fill(px, g_sw, 0, 0, g_sw, g_sh, 0xFF000000u);
    // Caixa central.
    int bx = (g_sw - BOX_W) / 2;
    int by = (g_sh - BOX_H) / 2;
    xapp_fill(px, g_sw, bx, by, BOX_W, BOX_H, 0xFF1E1E24u);
    xapp_rect(px, g_sw, bx, by, BOX_W, BOX_H, 0xFF4488CCu);
    xapp_draw_text(px, g_sw, bx + 24, by + 24, "Tela bloqueada",
                   0xFFFFFFFFu, 0xFFFFFFFFu);
    xapp_draw_text(px, g_sw, bx + 24, by + 56,
                   "Digite a sua senha p/ desbloquear",
                   0xFFCCCCCCu, 0xFFFFFFFFu);
    // Campo de senha: retangulo + asteriscos.
    xapp_rect(px, g_sw, bx + 24, by + 96, BOX_W - 48, 32, 0xFF888888u);
    char stars[65];
    int n = g_pwlen < 64 ? g_pwlen : 64;
    for (int i = 0; i < n; i++) stars[i] = '*';
    stars[n] = 0;
    xapp_draw_text(px, g_sw, bx + 32, by + 104, stars, 0xFFFFFFFFu,
                   0xFFFFFFFFu);
    if (g_wrong) {
        xapp_draw_text(px, g_sw, bx + 24, by + 144, "Senha incorreta",
                       0xFFFF5555u, 0xFFFFFFFFu);
    }
    XPutImage(g_dpy, g_win, g_gc, g_xi, 0, 0, 0, 0, g_sw, g_sh);
    XFlush(g_dpy);
}

static void lock_show(void) {
    if (g_active) return;
    if (!g_win) {
        g_px = (uint32_t *)calloc((size_t)g_sw * g_sh, sizeof(uint32_t));
        if (!g_px) return;
        XSetWindowAttributes at;
        at.override_redirect = True;
        at.background_pixel = BlackPixel(g_dpy, g_scr);
        g_win = XCreateWindow(g_dpy, g_root, 0, 0, g_sw, g_sh, 0,
                              DefaultDepth(g_dpy, g_scr), InputOutput,
                              DefaultVisual(g_dpy, g_scr),
                              CWOverrideRedirect | CWBackPixel, &at);
        if (!g_win) {
            free(g_px);
            g_px = NULL;
            return;
        }
        XStoreName(g_dpy, g_win, "Tela bloqueada");
        XSelectInput(g_dpy, g_win,
                     ExposureMask | KeyPressMask | ButtonPressMask);
        Visual *visual = DefaultVisual(g_dpy, g_scr);
        g_xi = XCreateImage(g_dpy, visual,
                            (unsigned)DefaultDepth(g_dpy, g_scr), ZPixmap,
                            0, (char *)g_px, g_sw, g_sh, 32, 0);
        if (!g_xi) {
            XDestroyWindow(g_dpy, g_win);
            g_win = 0;
            free(g_px);
            g_px = NULL;
            return;
        }
        g_gc = XCreateGC(g_dpy, g_win, 0, NULL);
    }
    g_pwlen = 0;
    g_pw[0] = 0;
    g_wrong = 0;
    XMapWindow(g_dpy, g_win);
    XRaiseWindow(g_dpy, g_win);
    // Agarra teclado e ponteiro NA JANELA DE BLOQUEIO, com
    // owner_events=False: todas as teclas vao p/ ela, nao p/ a
    // janela que tinha o foco (com owner_events=True na raiz, a
    // senha digitada cairia no st — bug classico de locker).
    int kr = XGrabKeyboard(g_dpy, g_win, False, GrabModeAsync,
                           GrabModeAsync, CurrentTime);
    int pr = XGrabPointer(g_dpy, g_win, False,
                          ButtonPressMask | ButtonReleaseMask |
                              PointerMotionMask,
                          GrabModeAsync, GrabModeAsync, None, None,
                          CurrentTime);
    if (kr != GrabSuccess || pr != GrabSuccess) {
        printf("LOCKD: aviso: grab teclado=%d ponteiro=%d\n", kr, pr);
        fflush(stdout);
    }
    XFlush(g_dpy);
    lock_draw();
    g_active = 1;
    printf("LOCKD: tela bloqueada\n");
    fflush(stdout);
    emit_active_changed(1);
}

static void lock_hide(void) {
    if (!g_active) return;
    XUngrabKeyboard(g_dpy, CurrentTime);
    XUngrabPointer(g_dpy, CurrentTime);
    XUnmapWindow(g_dpy, g_win);
    XFlush(g_dpy);
    g_active = 0;
    g_pwlen = 0;
    g_pw[0] = 0;
    g_wrong = 0;
    printf("LOCKD: tela desbloqueada\n");
    fflush(stdout);
    emit_active_changed(0);
}

static void handle_key(XKeyEvent *ev) {
    char buf[16];
    KeySym ks;
    int n = XLookupString(ev, buf, sizeof(buf) - 1, &ks, NULL);
    if (ks == XK_Return || ks == XK_KP_Enter) {
        g_pw[g_pwlen] = 0;
        if (lc_verify_password(session_user(), g_pw)) {
            lock_hide();
        } else {
            g_wrong = 1;
            g_pwlen = 0;
            g_pw[0] = 0;
            lock_draw();
        }
        return;
    }
    if (ks == XK_BackSpace) {
        if (g_pwlen > 0) {
            g_pwlen--;
            g_pw[g_pwlen] = 0;
        }
        g_wrong = 0;
        lock_draw();
        return;
    }
    if (ks == XK_Escape) return; // sem saida pela janela
    if (n > 0 && g_pwlen < 63) {
        for (int i = 0; i < n && g_pwlen < 63; i++) {
            if (buf[i] >= 0x20 && buf[i] < 0x7f) g_pw[g_pwlen++] = buf[i];
        }
        g_pw[g_pwlen] = 0;
        g_wrong = 0;
        lock_draw();
    }
}

static void handle_call(DMsg *m) {
    if (strcmp(m->path, SAVER_PATH) != 0) {
        send_error(m, "org.freedesktop.DBus.Error.UnknownObject",
                   "objeto desconhecido");
        return;
    }
    if (strcmp(m->iface, SAVER_IFACE) != 0) {
        send_error(m, "org.freedesktop.DBus.Error.UnknownMethod",
                   "interface desconhecida neste objeto");
        return;
    }
    const char *member = m->member ? m->member : "";
    if (strcmp(member, "Lock") == 0) {
        lock_show();
        DBuf body;
        dbuf_init(&body);
        send_return(m, "", &body);
        dbuf_free(&body);
        return;
    }
    if (strcmp(member, "GetActive") == 0) {
        DBuf body;
        dbuf_init(&body);
        dbuf_bool(&body, g_active);
        send_return(m, "b", &body);
        dbuf_free(&body);
        return;
    }
    // Inhibit/UnInhibit/GetActiveTime/SimulateUserActivity: nao
    // implementados (sem ociosidade nem inibidores) — UnknownMethod.
    send_error(m, "org.freedesktop.DBus.Error.UnknownMethod",
               "metodo desconhecido em ScreenSaver");
}

int main(void) {
    printf("LOCKD: bloqueador de tela (item 31)\n");
    fflush(stdout);
    g_dpy = XOpenDisplay(NULL);
    if (!g_dpy) {
        printf("LOCKD: sem DISPLAY (X nao esta rodando?)\n");
        return 1;
    }
    g_scr = DefaultScreen(g_dpy);
    g_root = RootWindow(g_dpy, g_scr);
    g_sw = DisplayWidth(g_dpy, g_scr);
    g_sh = DisplayHeight(g_dpy, g_scr);
    XSetErrorHandler(xapp_err_handler);
    if (dbus_connect(&g_conn) != 0) {
        printf("LOCKD: sem barramento, saindo\n");
        return 1;
    }
    uint32_t res = 0;
    if (dbus_request_name(&g_conn, "org.freedesktop.ScreenSaver",
                          &res) != 0 ||
        res != 1) {
        printf("LOCKD: nao consegui o nome (res=%u)\n", res);
        return 1;
    }
    printf("LOCKD: nome org.freedesktop.ScreenSaver (%s)\n",
           g_conn.unique_name);
    fflush(stdout);
    int xfd = ConnectionNumber(g_dpy);
    for (;;) {
        struct pollfd pfds[2];
        pfds[0].fd = g_conn.fd;
        pfds[0].events = POLLIN;
        pfds[0].revents = 0;
        pfds[1].fd = xfd;
        pfds[1].events = POLLIN;
        pfds[1].revents = 0;
        int r = poll(pfds, 2, 100);
        if (r < 0) {
            if (errno == EINTR) continue;
            continue;
        }
        if (r == 0) continue;
        if (pfds[0].revents & (POLLIN | POLLHUP | POLLERR)) {
            DMsg *m = NULL;
            if (dbus_read_msg(&g_conn, &m) != 0) {
                printf("LOCKD: barramento caiu, saindo\n");
                return 1;
            }
            if (m->type == DBUS_MSG_METHOD_CALL) handle_call(m);
            dmsg_free(m);
        }
        if (pfds[1].revents & POLLIN) {
            while (XPending(g_dpy)) {
                XEvent ev;
                XNextEvent(g_dpy, &ev);
                if (ev.type == Expose && g_active) {
                    lock_draw();
                } else if (ev.type == KeyPress && g_active) {
                    handle_key(&ev.xkey);
                }
            }
        }
    }
    return 0;
}
