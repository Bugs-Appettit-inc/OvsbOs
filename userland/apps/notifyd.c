// userland/apps/notifyd.c — servico de notificacoes do desktop
// (Fase 8 item 31).
//
// Dono do nome org.freedesktop.Notifications, objeto
// /org/freedesktop/Notifications. Interface
// org.freedesktop.Notifications (Notify, CloseNotification,
// GetCapabilities, GetServerInformation) — a mesma que o GNOME e o
// freedesktop usam, em subconjunto honesto:
//
//   Notify(app, id, icone, resumo, corpo, acoes, hints, timeout)
//     -> id. Desenha um popup no canto inferior direito (acima da
//     barra de tarefas), com expiracao, e registra no syslog.
//     As acoes e os hints sao aceitos e ignorados (o popup nao tem
//     botoes — a capability "actions" NAO e anunciada, p/ nao fingir
//     o que nao existe).
//   CloseNotification(id) -> fecha e emite NotificationClosed(id, 3).
//   GetCapabilities -> ["body"] (sempre tem corpo; sem "actions",
//     sem "icon-static", sem "persistence").
//   GetServerInformation -> ("orra-notifyd", "OvsbOS", "1.0", "1.2").
//
// A janela e override-redirect (sem decoracao do fvwm) e NAO rouba
// o foco (nunca chama XSetInputFocus — uma notificacao nao pode
// roubar o teclado do que o usuario esta digitando). Clique no popup
// fecha ele (NotificationClosed com razao 2, "dismissed by user").
//
// O popup usa a fonte bitmap propria (apps/xapp.h + font16.h), como
// os apps do item 20 — nenhum XDrawString.

#include <errno.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <syslog.h>
#include <time.h>
#include <unistd.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>

#include "../dbus/dbus-lite.h"
#include "xapp.h"

#define NOTIF_PATH "/org/freedesktop/Notifications"
#define NOTIF_IFACE "org.freedesktop.Notifications"
#define MAX_POPUPS 3
#define POP_W 400
#define POP_H 96
#define POP_MARGIN 10
#define TASKBAR_H 30

static DConn g_conn;
static uint32_t g_serial = 1;
static uint32_t g_next_id = 1;
static Display *g_dpy;
static int g_scr;
static Window g_root;
static int g_sw, g_sh;

struct popup {
    int active;
    uint32_t id;
    Window win;
    XImage *xi;
    GC gc;
    uint32_t *px;
    char summary[128];
    char body[256];
    uint64_t expire_ms; // 0 = nunca expira
};

static struct popup g_popups[MAX_POPUPS];

static uint64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000 + (uint64_t)ts.tv_nsec / 1000000;
}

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

static void emit_closed(uint32_t id, uint32_t reason) {
    DBuf body;
    dbuf_init(&body);
    dbuf_u32(&body, id);
    dbuf_u32(&body, reason);
    DMsg *s = dmsg_new_signal(g_serial++, NOTIF_PATH, NOTIF_IFACE,
                              "NotificationClosed", "uu", &body);
    dbuf_free(&body);
    if (!s) return;
    dbus_send(&g_conn, s);
    dmsg_free(s);
}

// --- desenho ---

static void popup_draw(struct popup *p) {
    uint32_t *px = p->px;
    // Fundo escuro + borda azul.
    xapp_fill(px, POP_W, 0, 0, POP_W, POP_H, 0xFF1E1E24u);
    xapp_rect(px, POP_W, 0, 0, POP_W, POP_H, 0xFF4488CCu);
    xapp_rect(px, POP_W, 1, 1, POP_W - 2, POP_H - 2, 0xFF1E1E24u);
    // Barra lateral azul.
    xapp_fill(px, POP_W, 0, 0, 6, POP_H, 0xFF4488CCu);
    // Resumo (linha 1) + corpo (linhas 2-3, truncado).
    xapp_draw_text(px, POP_W, 14, 10, p->summary, 0xFFFFFFFFu, 0xFFFFFFFFu);
    char line[128];
    size_t bl = strlen(p->body);
    size_t n1 = bl < 44 ? bl : 44;
    memcpy(line, p->body, n1);
    line[n1] = 0;
    xapp_draw_text(px, POP_W, 14, 34, line, 0xFFCCCCCCu, 0xFFFFFFFFu);
    if (bl > 44) {
        size_t n2 = bl - 44 < 44 ? bl - 44 : 44;
        memcpy(line, p->body + 44, n2);
        line[n2] = 0;
        xapp_draw_text(px, POP_W, 14, 56, line, 0xFFCCCCCCu, 0xFFFFFFFFu);
    }
    XPutImage(g_dpy, p->win, p->gc, p->xi, 0, 0, 0, 0, POP_W, POP_H);
    XFlush(g_dpy);
}

static void popup_close(struct popup *p, uint32_t reason) {
    if (!p->active) return;
    uint32_t id = p->id;
    p->active = 0;
    XUnmapWindow(g_dpy, p->win);
    XDestroyWindow(g_dpy, p->win);
    // XDestroyImage LIBERA image->data: anular antes, senao o
    // free(p->px) abaixo e double-free e corrompe o heap (o
    // crash do notifyd no CloseNotification era esse: segfault
    // no get_meta do musl). Mesmo padrao do imgview.c.
    if (p->xi) {
        p->xi->data = NULL;
        XDestroyImage(p->xi);
    }
    if (p->gc) XFreeGC(g_dpy, p->gc);
    free(p->px);
    p->xi = NULL;
    p->gc = 0;
    p->px = NULL;
    XFlush(g_dpy);
    printf("NOTIFYD: popup %u fechado (razao %u)\n", id, reason);
    fflush(stdout);
    emit_closed(id, reason);
    // Reempilha os que sobraram (sobe quem estava abaixo).
    for (int i = 0; i < MAX_POPUPS; i++) {
        if (!g_popups[i].active) continue;
        int slot = 0;
        for (int j = 0; j < i; j++)
            if (g_popups[j].active) slot++;
        int x = g_sw - POP_W - POP_MARGIN;
        int y = g_sh - TASKBAR_H - POP_MARGIN - POP_H -
                slot * (POP_H + 8);
        XMoveWindow(g_dpy, g_popups[i].win, x, y);
    }
    XFlush(g_dpy);
}

static struct popup *popup_open(const char *summary, const char *body,
                                int expire_timeout) {
    struct popup *p = NULL;
    for (int i = 0; i < MAX_POPUPS; i++) {
        if (!g_popups[i].active) {
            p = &g_popups[i];
            break;
        }
    }
    if (!p) {
        // Sem slot: fecha o mais antigo e reusa.
        p = &g_popups[0];
        popup_close(p, 4); // 4 = fechado p/ dar lugar (undefined=4)
    }
    int slot = 0;
    for (int i = 0; i < MAX_POPUPS; i++)
        if (g_popups[i].active && &g_popups[i] != p) slot++;
    int x = g_sw - POP_W - POP_MARGIN;
    int y = g_sh - TASKBAR_H - POP_MARGIN - POP_H - slot * (POP_H + 8);
    p->px = (uint32_t *)calloc((size_t)POP_W * POP_H, sizeof(uint32_t));
    if (!p->px) return NULL;
    XSetWindowAttributes at;
    at.override_redirect = True;
    at.background_pixel = BlackPixel(g_dpy, g_scr);
    p->win = XCreateWindow(g_dpy, g_root, x, y, POP_W, POP_H, 0,
                           DefaultDepth(g_dpy, g_scr), InputOutput,
                           DefaultVisual(g_dpy, g_scr),
                           CWOverrideRedirect | CWBackPixel, &at);
    if (!p->win) {
        free(p->px);
        p->px = NULL;
        return NULL;
    }
    XStoreName(g_dpy, p->win, "Notificacao");
    XSelectInput(g_dpy, p->win, ExposureMask | ButtonPressMask);
    Atom wm_del = XInternAtom(g_dpy, "WM_DELETE_WINDOW", False);
    XSetWMProtocols(g_dpy, p->win, &wm_del, 1);
    Visual *visual = DefaultVisual(g_dpy, g_scr);
    p->xi = XCreateImage(g_dpy, visual, (unsigned)DefaultDepth(g_dpy, g_scr),
                         ZPixmap, 0, (char *)p->px, POP_W, POP_H, 32, 0);
    if (!p->xi) {
        XDestroyWindow(g_dpy, p->win);
        free(p->px);
        p->px = NULL;
        return NULL;
    }
    p->gc = XCreateGC(g_dpy, p->win, 0, NULL);
    p->id = g_next_id++;
    snprintf(p->summary, sizeof(p->summary), "%s", summary);
    snprintf(p->body, sizeof(p->body), "%s", body);
    if (expire_timeout < 0) expire_timeout = 5000;
    p->expire_ms = expire_timeout == 0
                       ? 0
                       : now_ms() + (uint64_t)expire_timeout;
    p->active = 1;
    XMapWindow(g_dpy, p->win);
    XFlush(g_dpy);
    popup_draw(p);
    printf("NOTIFYD: popup %u \"%s\"\n", p->id, summary);
    fflush(stdout);
    return p;
}

// --- metodos ---

static void handle_call(DMsg *m) {
    if (strcmp(m->path, NOTIF_PATH) != 0) {
        send_error(m, "org.freedesktop.DBus.Error.UnknownObject",
                   "objeto desconhecido");
        return;
    }
    if (strcmp(m->iface, NOTIF_IFACE) != 0) {
        send_error(m, "org.freedesktop.DBus.Error.UnknownMethod",
                   "interface desconhecida neste objeto");
        return;
    }
    const char *member = m->member ? m->member : "";
    DCursor cu;
    dcur_init(&cu, m);
    if (strcmp(member, "Notify") == 0) {
        char app[64], icon[64], summary[128], body[256];
        uint32_t replaces = 0;
        int32_t timeout = 0;
        char actions[8][64];
        if (dcur_string(&cu, app, sizeof(app)) ||
            dcur_u32(&cu, &replaces) ||
            dcur_string(&cu, icon, sizeof(icon)) ||
            dcur_string(&cu, summary, sizeof(summary)) ||
            dcur_string(&cu, body, sizeof(body))) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "Notify espera (s, u, s, s, s, as, a{sv}, i)");
            return;
        }
        // as (acoes): aceitas e ignoradas (sem botoes no popup).
        int na = dcur_array_string(&cu, actions, 8);
        if (na < 0) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "array de acoes invalido");
            return;
        }
        // a{sv} (hints): aceitos e ignorados (pula o array inteiro —
        // o dcur_u32 ja alinha a 4 antes de ler o tamanho).
        {
            uint32_t n;
            if (dcur_u32(&cu, &n)) {
                send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                           "hints invalidos");
                return;
            }
            // Pula os n bytes do dict (o cursor nao tem skip de
            // dict generico — avancar o ponteiro basta aqui).
            if (cu.p + n > cu.end) {
                send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                           "hints invalidos");
                return;
            }
            cu.p += n;
        }
        if (dcur_i32(&cu, &timeout)) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "Notify espera (s, u, s, s, s, as, a{sv}, i)");
            return;
        }
        (void)app;
        (void)icon;
        struct popup *p = NULL;
        if (replaces != 0) {
            for (int i = 0; i < MAX_POPUPS; i++) {
                if (g_popups[i].active && g_popups[i].id == replaces) {
                    p = &g_popups[i];
                    break;
                }
            }
        }
        if (p) {
            snprintf(p->summary, sizeof(p->summary), "%s", summary);
            snprintf(p->body, sizeof(p->body), "%s", body);
            if (timeout < 0) timeout = 5000;
            p->expire_ms = timeout == 0 ? 0 : now_ms() + (uint64_t)timeout;
            popup_draw(p);
        } else {
            p = popup_open(summary, body, timeout);
            if (!p) {
                send_error(m, "org.freedesktop.DBus.Error.Failed",
                           "sem slot p/ popup");
                return;
            }
        }
        syslog(LOG_INFO, "notificacao: %s: %s", summary, body);
        DBuf out;
        dbuf_init(&out);
        dbuf_u32(&out, p->id);
        send_return(m, "u", &out);
        dbuf_free(&out);
        return;
    }
    if (strcmp(member, "CloseNotification") == 0) {
        uint32_t id = 0;
        if (dcur_u32(&cu, &id)) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "CloseNotification espera (u)");
            return;
        }
        for (int i = 0; i < MAX_POPUPS; i++)
            if (g_popups[i].active && g_popups[i].id == id)
                popup_close(&g_popups[i], 3);
        DBuf out;
        dbuf_init(&out);
        send_return(m, "", &out);
        dbuf_free(&out);
        return;
    }
    if (strcmp(member, "GetCapabilities") == 0) {
        DBuf out;
        dbuf_init(&out);
        size_t pos;
        dbuf_array_len_placeholder(&out, &pos);
        dbuf_string(&out, "body");
        dbuf_array_len_fill(&out, pos);
        send_return(m, "as", &out);
        dbuf_free(&out);
        return;
    }
    if (strcmp(member, "GetServerInformation") == 0) {
        DBuf out;
        dbuf_init(&out);
        dbuf_string(&out, "orra-notifyd");
        dbuf_string(&out, "OvsbOS");
        dbuf_string(&out, "1.0");
        dbuf_string(&out, "1.2");
        send_return(m, "ssss", &out);
        dbuf_free(&out);
        return;
    }
    send_error(m, "org.freedesktop.DBus.Error.UnknownMethod",
               "metodo desconhecido em Notifications");
}

int main(void) {
    printf("NOTIFYD: servico de notificacoes (item 31)\n");
    fflush(stdout);
    openlog("notifyd", LOG_PID, LOG_USER);
    g_dpy = XOpenDisplay(NULL);
    if (!g_dpy) {
        printf("NOTIFYD: sem DISPLAY (X nao esta rodando?)\n");
        return 1;
    }
    g_scr = DefaultScreen(g_dpy);
    g_root = RootWindow(g_dpy, g_scr);
    g_sw = DisplayWidth(g_dpy, g_scr);
    g_sh = DisplayHeight(g_dpy, g_scr);
    XSetErrorHandler(xapp_err_handler);
    if (dbus_connect(&g_conn) != 0) {
        printf("NOTIFYD: sem barramento, saindo\n");
        return 1;
    }
    uint32_t res = 0;
    if (dbus_request_name(&g_conn, "org.freedesktop.Notifications",
                          &res) != 0 ||
        res != 1) {
        printf("NOTIFYD: nao consegui o nome (res=%u)\n", res);
        return 1;
    }
    printf("NOTIFYD: nome org.freedesktop.Notifications (%s)\n",
           g_conn.unique_name);
    fflush(stdout);
    int xfd = ConnectionNumber(g_dpy);
    for (;;) {
        // Expiracao dos popups.
        uint64_t now = now_ms();
        for (int i = 0; i < MAX_POPUPS; i++) {
            if (g_popups[i].active && g_popups[i].expire_ms &&
                now >= g_popups[i].expire_ms)
                popup_close(&g_popups[i], 1); // 1 = expirou
        }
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
                printf("NOTIFYD: barramento caiu, saindo\n");
                return 1;
            }
            if (m->type == DBUS_MSG_METHOD_CALL) handle_call(m);
            dmsg_free(m);
        }
        if (pfds[1].revents & POLLIN) {
            while (XPending(g_dpy)) {
                XEvent ev;
                XNextEvent(g_dpy, &ev);
                if (ev.type == Expose) {
                    for (int i = 0; i < MAX_POPUPS; i++)
                        if (g_popups[i].active &&
                            g_popups[i].win == ev.xexpose.window)
                            popup_draw(&g_popups[i]);
                } else if (ev.type == ButtonPress) {
                    for (int i = 0; i < MAX_POPUPS; i++)
                        if (g_popups[i].active &&
                            g_popups[i].win == ev.xbutton.window)
                            popup_close(&g_popups[i], 2); // 2 = clicado
                }
            }
        }
    }
    return 0;
}
