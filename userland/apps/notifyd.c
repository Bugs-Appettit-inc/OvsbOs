// userland/apps/notifyd.c — servico de notificacoes do desktop
// (Fase 8 item 31), balao estilo Toca (Fase 10, acabamento).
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
// Balao do Toca (notif.c, 340x82, max. 4 empilhados): fundo degrade
// #1C2433 -> #121722 + brilho branco na metade de cima + contorno
// azul + barra esquerda 4 px (degrade c1 -> c2); icone do OvsbOS 32 em
// (16,25); titulo (negrito) baseline y=26; texto (pequena) baselines
// y=46 e y=62 (quebra em 2 linhas, max. 264 px); "x" de fechar em
// (324,16); dura 6000 ms + esmaece 600 ms. Boas-vindas do Toca:
// "Bem-vindo ao OvsbOS!" / "Clique no menu para abrir os
// aplicativos. Alt+F2 executa comandos."
//
// A janela e override-redirect (sem decoracao do fvwm) e NAO rouba
// o foco (nunca chama XSetInputFocus — uma notificacao nao pode
// roubar o teclado do que o usuario esta digitando). Clique no popup
// fecha ele (NotificationClosed com razao 2, "dismissed by user").
//
// Historico: os titulos vao p/ /tmp/notifyd-history (max. 8, o mais
// recente por ultimo) e as nao lidas p/ /tmp/notifyd-unread — o menu
// do sino (/bin/menu-sino) e o relogio (FvwmScript-OvsbClock) leem.
// A chave "notificacoes" do settingsd desliga os baloes (o historico
// continua sendo gravado; as nao lidas nao contam).
//
// O popup usa a fonte bitmap propria (apps/xapp.h + font16.h), como
// os apps do item 20 — nenhum XDrawString. A fonte e ASCII
// (0x20-0x7E), por isso os acentos sao dobrados p/ ASCII antes de
// desenhar (ex.: "Notificação" -> "Notificacao").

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

#define STB_IMAGE_IMPLEMENTATION
#include "../wallpaper/stb_image.h"

#include "../dbus/dbus-lite.h"
#include "xapp.h"

#define NOTIF_PATH "/org/freedesktop/Notifications"
#define NOTIF_IFACE "org.freedesktop.Notifications"
#define MAX_POPUPS 4
#define POP_W 340
#define POP_H 82
#define POP_MARGIN 10
#define TASKBAR_H 40
#define FADE_MS 600
#define HIST_MAX 8
#define HIST_PATH "/tmp/notifyd-history"
#define UNREAD_PATH "/tmp/notifyd-unread"

static DConn g_conn;
static uint32_t g_serial = 1;
static uint32_t g_next_id = 1;
static Display *g_dpy;
static int g_scr;
static Window g_root;
static int g_sw, g_sh;
// Icone do OvsbOS 32 (RGBA, carregado 1x no main; NULL se falhar).
static unsigned char *g_ovsb;
static int g_ovsb_w, g_ovsb_h;

struct popup {
    int active;
    uint32_t id;
    Window win;
    XImage *xi;
    GC gc;
    uint32_t *px;   // buffer exibido (XImage)
    uint32_t *base; // balao opaco (o fade escala p/ px)
    int alpha;      // alfa atual (0-255)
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

// --- UTF-8 -> ASCII (a fonte bitmap e ASCII 0x20-0x7E) ---

static char fold_latin1(unsigned char c1, unsigned char c2) {
    // Sequencia UTF-8 de 2 bytes (0xC0-0xDF, 0x80-0xBF): mapeia os
    // acentuados latinos p/ a base. Fora da tabela, volta 0 (pula).
    if (c1 == 0xC3) {
        switch (c2) {
        case 0x80: case 0x81: case 0x82: case 0x83: case 0x84: case 0x85:
            return 'A';
        case 0x87: return 'C';
        case 0x88: case 0x89: case 0x8A: case 0x8B: return 'E';
        case 0x8C: case 0x8D: case 0x8E: case 0x8F: return 'I';
        case 0x91: return 'N';
        case 0x92: case 0x93: case 0x94: case 0x95: case 0x96: return 'O';
        case 0x99: case 0x9A: case 0x9B: case 0x9C: return 'U';
        case 0x9F: return 'Y';
        case 0xA0: case 0xA1: case 0xA2: case 0xA3: case 0xA4: case 0xA5:
            return 'a';
        case 0xA7: return 'c';
        case 0xA8: case 0xA9: case 0xAA: case 0xAB: return 'e';
        case 0xAC: case 0xAD: case 0xAE: case 0xAF: return 'i';
        case 0xB1: return 'n';
        case 0xB2: case 0xB3: case 0xB4: case 0xB5: case 0xB6: return 'o';
        case 0xB9: case 0xBA: case 0xBB: case 0xBC: return 'u';
        case 0xBF: return 'y';
        default: return 0;
        }
    }
    if (c1 == 0xC2) {
        // Pontuacao latina comum: "«" -> '"', "»" -> '"', "·" -> '.'
        if (c2 == 0xAB || c2 == 0xBB) return '"';
        if (c2 == 0xB7) return '.';
        return 0;
    }
    return 0;
}

static void fold_utf8(char *dst, size_t dstsz, const char *src) {
    size_t o = 0;
    for (const unsigned char *p = (const unsigned char *)src; *p && o + 1 < dstsz;) {
        unsigned char c = *p;
        if (c < 0x80) {
            dst[o++] = (char)c;
            p++;
        } else if ((c & 0xE0) == 0xC0 && p[1]) {
            char f = fold_latin1(c, p[1]);
            if (f) dst[o++] = f;
            p += 2;
        } else {
            // 3+ bytes (ex.: "—", "·", emoji): pula a sequencia.
            int n = (c & 0xF0) == 0xE0 ? 3 : (c & 0xF8) == 0xF0 ? 4 : 1;
            p += n;
        }
    }
    dst[o] = 0;
}

// --- desenho ---

// Mistura a cor (0xAARRGGBB, alfa a) sobre o pixel destino.
static uint32_t blend(uint32_t dst, uint32_t src, int a) {
    int sr = (src >> 16) & 0xFF, sg = (src >> 8) & 0xFF, sb = src & 0xFF;
    int dr = (dst >> 16) & 0xFF, dg = (dst >> 8) & 0xFF, db = dst & 0xFF;
    int r = (sr * a + dr * (255 - a)) / 255;
    int g = (sg * a + dg * (255 - a)) / 255;
    int b = (sb * a + db * (255 - a)) / 255;
    return 0xFF000000u | ((uint32_t)r << 16) | ((uint32_t)g << 8) | (uint32_t)b;
}

static void grad_v(uint32_t *px, int stride, int x, int y, int w, int h,
                   uint32_t c0, uint32_t c1) {
    for (int yy = 0; yy < h; yy++) {
        int t = h <= 1 ? 0 : yy * 255 / (h - 1);
        int r = (((c0 >> 16) & 0xFF) * (255 - t) + ((c1 >> 16) & 0xFF) * t) / 255;
        int g = (((c0 >> 8) & 0xFF) * (255 - t) + ((c1 >> 8) & 0xFF) * t) / 255;
        int b = ((c0 & 0xFF) * (255 - t) + (c1 & 0xFF) * t) / 255;
        uint32_t c = 0xFF000000u | ((uint32_t)r << 16) | ((uint32_t)g << 8) | (uint32_t)b;
        for (int xx = 0; xx < w; xx++)
            px[(y + yy) * stride + x + xx] = c;
    }
}

// Quebra o corpo em ate 2 linhas (max. 264 px cada, medido pela
// fonte). Devolve o n. de linhas; line1/line2 recebem o texto.
static int wrap_body(const char *body, char *line1, size_t l1sz,
                     char *line2, size_t l2sz) {
    line1[0] = 0;
    line2[0] = 0;
    // Linha 1: cabe a frase inteira?
    if (xapp_text_width(body) <= 264) {
        snprintf(line1, l1sz, "%s", body);
        return 1;
    }
    // Quebra por palavras.
    char tmp[256];
    snprintf(tmp, sizeof(tmp), "%s", body);
    char *save = NULL;
    char *word = strtok_r(tmp, " ", &save);
    char cur[256] = "";
    int line = 1;
    while (word) {
        char cand[256];
        if (cur[0])
            snprintf(cand, sizeof(cand), "%s %s", cur, word);
        else
            snprintf(cand, sizeof(cand), "%s", word);
        if (xapp_text_width(cand) <= 264) {
            snprintf(cur, sizeof(cur), "%s", cand);
        } else {
            if (line == 1) {
                snprintf(line1, l1sz, "%s", cur);
                snprintf(cur, sizeof(cur), "%s", word);
                line = 2;
            } else {
                // 2a linha cheia: trunca (o Toca corta o resto).
                break;
            }
        }
        word = strtok_r(NULL, " ", &save);
    }
    if (line == 1) {
        snprintf(line1, l1sz, "%s", cur);
        return 1;
    }
    snprintf(line2, l2sz, "%s", cur);
    return 2;
}

// Desenha o balao opaco em p->base (o fade escala p/ p->px).
static void popup_draw(struct popup *p) {
    uint32_t *px = p->base;
    // Fundo degrade #1C2433 -> #121722.
    grad_v(px, POP_W, 0, 0, POP_W, POP_H, 0xFF1C2433u, 0xFF121722u);
    // Brilho branco 0x1E -> 0x04 na metade de cima (1,1,338,41).
    for (int yy = 1; yy < 42; yy++) {
        int a = 0x1E - (0x1E - 0x04) * (yy - 1) / 40;
        for (int xx = 1; xx < POP_W - 1; xx++)
            px[yy * POP_W + xx] = blend(px[yy * POP_W + xx], 0xFFFFFFFFu, a);
    }
    // Contorno na cor de destaque (alfa 0xA0).
    for (int xx = 0; xx < POP_W; xx++) {
        px[xx] = blend(px[xx], 0xFF2B74D6u, 0xA0);
        px[(POP_H - 1) * POP_W + xx] = blend(px[(POP_H - 1) * POP_W + xx], 0xFF2B74D6u, 0xA0);
    }
    for (int yy = 0; yy < POP_H; yy++) {
        px[yy * POP_W] = blend(px[yy * POP_W], 0xFF2B74D6u, 0xA0);
        px[yy * POP_W + POP_W - 1] = blend(px[yy * POP_W + POP_W - 1], 0xFF2B74D6u, 0xA0);
    }
    // Barra esquerda 4 px (y=14..68), degrade c1 -> c2.
    grad_v(px, POP_W, 0, 14, 4, 55, 0xFF5AA7F0u, 0xFF2B74D6u);
    // Icone do OvsbOS 32 em (16,25).
    if (g_ovsb) {
        for (int yy = 0; yy < g_ovsb_h; yy++) {
            for (int xx = 0; xx < g_ovsb_w; xx++) {
                const unsigned char *s = g_ovsb + (yy * g_ovsb_w + xx) * 4;
                int a = s[3];
                if (!a) continue;
                int dx = 16 + xx, dy = 25 + yy;
                if (dx < 0 || dx >= POP_W || dy < 0 || dy >= POP_H) continue;
                uint32_t src = 0xFF000000u | ((uint32_t)s[0] << 16) |
                               ((uint32_t)s[1] << 8) | (uint32_t)s[2];
                px[dy * POP_W + dx] = blend(px[dy * POP_W + dx], src, a);
            }
        }
    }
    // Titulo (baseline y=26 -> topo ~13) + corpo (baselines 46/62).
    char title[128], body[256];
    fold_utf8(title, sizeof(title), p->summary);
    fold_utf8(body, sizeof(body), p->body);
    xapp_draw_text(px, POP_W, 60, 13, title, 0xFFFFFFFFu, 0xFFFFFFFFu);
    char l1[128], l2[128];
    int n = wrap_body(body, l1, sizeof(l1), l2, sizeof(l2));
    xapp_draw_text(px, POP_W, 60, 33, l1, 0xFFDFE6F0u, 0xFFFFFFFFu);
    if (n > 1)
        xapp_draw_text(px, POP_W, 60, 49, l2, 0xFFDFE6F0u, 0xFFFFFFFFu);
    // "x" de fechar em (324,16).
    xapp_draw_text(px, POP_W, 324, 10, "x", 0xFFAAAAAAu, 0xFFFFFFFFu);
}

// Apresenta o balao com o alfa atual (o fade escurece p/ preto — o
// papel de parede e escuro, entao o escurecimento parece um fade).
static void popup_present(struct popup *p) {
    int a = p->alpha;
    if (a >= 255) {
        memcpy(p->px, p->base, (size_t)POP_W * POP_H * sizeof(uint32_t));
    } else if (a <= 0) {
        memset(p->px, 0, (size_t)POP_W * POP_H * sizeof(uint32_t));
    } else {
        for (size_t i = 0; i < (size_t)POP_W * POP_H; i++) {
            uint32_t c = p->base[i];
            int r = ((c >> 16) & 0xFF) * a / 255;
            int g = ((c >> 8) & 0xFF) * a / 255;
            int b = (c & 0xFF) * a / 255;
            p->px[i] = 0xFF000000u | ((uint32_t)r << 16) | ((uint32_t)g << 8) | (uint32_t)b;
        }
    }
    XPutImage(g_dpy, p->win, p->gc, p->xi, 0, 0, 0, 0, POP_W, POP_H);
    XFlush(g_dpy);
}

static void popup_reflow(void) {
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
    free(p->base);
    p->xi = NULL;
    p->gc = 0;
    p->px = NULL;
    p->base = NULL;
    XFlush(g_dpy);
    printf("NOTIFYD: popup %u fechado (razao %u)\n", id, reason);
    fflush(stdout);
    emit_closed(id, reason);
    popup_reflow();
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
    p->base = (uint32_t *)calloc((size_t)POP_W * POP_H, sizeof(uint32_t));
    if (!p->px || !p->base) {
        free(p->px);
        free(p->base);
        p->px = NULL;
        p->base = NULL;
        return NULL;
    }
    XSetWindowAttributes at;
    at.override_redirect = True;
    at.background_pixel = BlackPixel(g_dpy, g_scr);
    p->win = XCreateWindow(g_dpy, g_root, x, y, POP_W, POP_H, 0,
                           DefaultDepth(g_dpy, g_scr), InputOutput,
                           DefaultVisual(g_dpy, g_scr),
                           CWOverrideRedirect | CWBackPixel, &at);
    if (!p->win) {
        free(p->px);
        free(p->base);
        p->px = NULL;
        p->base = NULL;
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
        free(p->base);
        p->px = NULL;
        p->base = NULL;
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
    p->alpha = 255;
    p->active = 1;
    XMapWindow(g_dpy, p->win);
    XFlush(g_dpy);
    popup_draw(p);
    popup_present(p);
    printf("NOTIFYD: popup %u \"%s\"\n", p->id, summary);
    fflush(stdout);
    return p;
}

// --- historico + nao lidas ---

static int notificacoes_ligadas(void) {
    // Chave "notificacoes" do settingsd ($HOME/.orra-settings, com
    // fallback em /home/etc/orra-settings e /tmp/orra-settings).
    // Padrao: ligada (1).
    const char *home = getenv("HOME");
    char path[256];
    const char *cands[3];
    int n = 0;
    if (home && home[0]) {
        snprintf(path, sizeof(path), "%s/.orra-settings", home);
        cands[n++] = path;
    }
    cands[n++] = "/home/etc/orra-settings";
    cands[n++] = "/tmp/orra-settings";
    for (int i = 0; i < n; i++) {
        FILE *f = fopen(cands[i], "r");
        if (!f) continue;
        char line[256];
        int v = 1;
        while (fgets(line, sizeof(line), f)) {
            if (strncmp(line, "notificacoes=", 13) == 0) {
                v = line[13] == '0' ? 0 : 1;
                break;
            }
        }
        fclose(f);
        return v;
    }
    return 1;
}

static void hist_add(const char *summary) {
    // Le o historico (max. 8 titulos), acrescenta o novo e reescreve.
    char titles[HIST_MAX][128];
    int n = 0;
    FILE *f = fopen(HIST_PATH, "r");
    if (f) {
        char line[256];
        while (n < HIST_MAX && fgets(line, sizeof(line), f)) {
            size_t l = strlen(line);
            while (l && (line[l - 1] == '\n' || line[l - 1] == '\r'))
                line[--l] = 0;
            if (!l) continue;
            snprintf(titles[n], sizeof(titles[n]), "%s", line);
            n++;
        }
        fclose(f);
    }
    char folded[128];
    fold_utf8(folded, sizeof(folded), summary);
    if (n >= HIST_MAX) {
        memmove(titles[0], titles[1], (HIST_MAX - 1) * sizeof(titles[0]));
        n = HIST_MAX - 1;
    }
    snprintf(titles[n], sizeof(titles[n]), "%s", folded);
    n++;
    f = fopen(HIST_PATH, "w");
    if (!f) return;
    for (int i = 0; i < n; i++)
        fprintf(f, "%s\n", titles[i]);
    fclose(f);
}

static void unread_inc(void) {
    int n = 0;
    FILE *f = fopen(UNREAD_PATH, "r");
    if (f) {
        if (fscanf(f, "%d", &n) != 1) n = 0;
        fclose(f);
    }
    f = fopen(UNREAD_PATH, "w");
    if (!f) return;
    fprintf(f, "%d\n", n + 1);
    fclose(f);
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
        // Historico sempre; balao + nao lidas so com notificacoes ligadas.
        hist_add(summary);
        int ligadas = notificacoes_ligadas();
        struct popup *p = NULL;
        if (!ligadas) {
            // Sem balao: responde com um id valido (o chamador nao
            // precisa saber que o balao foi suprimido).
            DBuf out;
            dbuf_init(&out);
            dbuf_u32(&out, g_next_id++);
            send_return(m, "u", &out);
            dbuf_free(&out);
            return;
        }
        unread_inc();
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
            p->alpha = 255;
            popup_draw(p);
            popup_present(p);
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
    // Icone do OvsbOS 32 (o balao desenha ele; sem ele, o balao sai sem icone).
    {
        int comp = 0;
        g_ovsb = stbi_load("/usr/share/fvwm3/images/toca/ovsb-32.png",
                            &g_ovsb_w, &g_ovsb_h, &comp, 4);
        if (!g_ovsb)
            printf("NOTIFYD: sem icone ovsb-32.png (%s)\n", stbi_failure_reason());
    }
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
        // Expiracao + fade dos popups.
        uint64_t now = now_ms();
        for (int i = 0; i < MAX_POPUPS; i++) {
            if (!g_popups[i].active || !g_popups[i].expire_ms) continue;
            if (now >= g_popups[i].expire_ms) {
                popup_close(&g_popups[i], 1); // 1 = expirou
            } else if (now + FADE_MS >= g_popups[i].expire_ms) {
                int a = (int)((g_popups[i].expire_ms - now) * 255 / FADE_MS);
                if (a != g_popups[i].alpha) {
                    g_popups[i].alpha = a;
                    popup_present(&g_popups[i]);
                }
            }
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
                            popup_present(&g_popups[i]);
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
