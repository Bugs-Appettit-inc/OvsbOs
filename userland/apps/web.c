// OvsbOS ORRA - Navegador de texto (Fase 7 item 20).
//
// Cliente X (musl estatico + libX11, como o gbx): busca paginas
// HTTP, tira as tags HTML e mostra o texto numa janela, com links
// numerados ([1], [2]...) que se seguem com as teclas 1-9. O DNS e
// DNS-over-TCP p/ o servidor do host em 10.0.2.2:15353 (mesmo
// protocolo do nettest — o sandbox bloqueia UDP de saida, entao o
// DNS por UDP p/ o slirp nao funciona aqui; numa rede normal o DNS
// do slirp em 10.0.2.3:53 via UDP e o caminho real).
//
// Isto NAO e o Surf/WebKitGTK (ver PROGRESS.md — o WebKitGTK
// precisa de ~12 bibliotecas portadas primeiro e nao cabe nesta
// sessao): e um navegador minimo de texto, como um w3m, p/ o ORRA
// ja navegar enquanto a rede chega. Ele prova o caminho completo:
// DNS -> TCP -> HTTP -> parse HTML -> janela.
//
// Uso no st: web [url]   (padrao: http://orra.test:18081/)
// Teclas: 1-9 seguem o link, u digita nova URL (Enter busca, Esc
// cancela), Up/Down rolam, PgUp/PgDn pulam, Esc/q sai. Log no
// stdout ("web: GET <url> -> <code> <n> bytes, <m> links", "WEB OK").
//
// Base 0x32A00000 (livre: imgview 0x32400000, vidplay 0x32C00000).
// Compilado como o gbx (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <time.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/select.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

#include "xapp.h"

#define WIN_W 620
#define WIN_H 360
#define TOP_H 24
#define BOT_H 22
#define MAX_BODY (64 * 1024)
#define MAX_LINES 2048
#define MAX_LINE 200
#define MAX_LINKS 32
#define MAX_URL 256

static const uint32_t C_BG = 0xFFFFFFFFu;
static const uint32_t C_TITLE = 0xFF203040u;
static const uint32_t C_TITLE_FG = 0xFFFFFFFFu;
static const uint32_t C_FG = 0xFF101010u;
static const uint32_t C_LINK = 0xFF0040C0u;
static const uint32_t C_STATUS = 0xFFE8E8E8u;

#define DNS_HOST "10.0.2.2"
#define DNS_PORT 15353

static char *g_lines[MAX_LINES];
static int g_nlines = 0;
static int g_off = 0; // primeira linha visivel
static char g_url[MAX_URL];
static struct {
    char href[MAX_URL];
    char text[64];
} g_links[MAX_LINKS];
static int g_nlinks = 0;
static int g_status = 0;

static void free_lines(void) {
    for (int i = 0; i < g_nlines; i++) free(g_lines[i]);
    g_nlines = 0;
    g_nlinks = 0;
    g_off = 0;
}

static void add_line(const char *s) {
    if (g_nlines >= MAX_LINES) return;
    g_lines[g_nlines] = strdup(s);
    if (g_lines[g_nlines]) g_nlines++;
}

// --- rede ---

static int parse_ipv4(const char *s, uint32_t *out) {
    unsigned b[4];
    int n = 0;
    if (sscanf(s, "%u.%u.%u.%u%n", &b[0], &b[1], &b[2], &b[3], &n) != 4)
        return 0;
    if (s[n] != 0) return 0;
    for (int i = 0; i < 4; i++)
        if (b[i] > 255) return 0;
    *out = (b[0] << 24) | (b[1] << 16) | (b[2] << 8) | b[3];
    return 1;
}

// DNS-over-TCP (RFC 7766, igual ao nettest): resolve `name` p/
// um IPv4 (host order). Devolve 1 ou 0.
static int dns_lookup(const char *name, uint32_t *ip_out) {
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) return 0;
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons(DNS_PORT);
    a.sin_addr.s_addr = htonl(0x0A000202u); // 10.0.2.2
    if (connect(s, (struct sockaddr *)&a, sizeof(a)) != 0) {
        close(s);
        return 0;
    }
    unsigned char q[256];
    memset(q, 0, sizeof(q));
    q[0] = 0x43; q[1] = 0x21; // id
    q[2] = 0x01; q[3] = 0x00; // RD
    q[4] = 0; q[5] = 1;       // QDCOUNT=1
    unsigned char *p = q + 12;
    // QNAME: labels separados por ponto.
    const char *cur = name;
    while (*cur) {
        const char *dot = strchr(cur, '.');
        int len = dot ? (int)(dot - cur) : (int)strlen(cur);
        if (len <= 0 || len > 63) { close(s); return 0; }
        *p++ = (unsigned char)len;
        memcpy(p, cur, len);
        p += len;
        cur = dot ? dot + 1 : cur + len;
    }
    *p++ = 0;
    *p++ = 0; *p++ = 1; // QTYPE A
    *p++ = 0; *p++ = 1; // QCLASS IN
    unsigned qlen = (unsigned)(p - q);
    unsigned char dlen[2] = { (unsigned char)(qlen >> 8),
                              (unsigned char)(qlen & 0xFF) };
    if (send(s, dlen, 2, 0) != 2 || send(s, q, qlen, 0) != (int)qlen) {
        close(s);
        return 0;
    }
    unsigned char rlen[2];
    int got = 0;
    while (got < 2) {
        int m = recv(s, rlen + got, 2 - got, 0);
        if (m <= 0) { close(s); return 0; }
        got += m;
    }
    unsigned anslen = (unsigned)((rlen[0] << 8) | rlen[1]);
    if (anslen > 512) { close(s); return 0; }
    unsigned char ans[512];
    got = 0;
    while (got < (int)anslen) {
        int m = recv(s, ans + got, anslen - got, 0);
        if (m <= 0) { close(s); return 0; }
        got += m;
    }
    close(s);
    if (ans[0] != 0x43 || ans[1] != 0x21) return 0;
    unsigned ancount = (unsigned)((ans[6] << 8) | ans[7]);
    if (ancount == 0) return 0;
    unsigned o = 12;
    while (o < anslen && ans[o] != 0) o += 1 + ans[o];
    o += 1 + 4;
    for (unsigned k = 0; k < ancount && o + 10 <= anslen; k++) {
        if ((ans[o] & 0xC0) == 0xC0) o += 2;
        else {
            while (o < anslen && ans[o] != 0) o += 1 + ans[o];
            o += 1;
        }
        if (o + 10 > anslen) break;
        unsigned type = (unsigned)((ans[o] << 8) | ans[o + 1]);
        unsigned rdlen = (unsigned)((ans[o + 8] << 8) | ans[o + 9]);
        o += 10;
        if (type == 1 && rdlen == 4 && o + 4 <= anslen) {
            *ip_out = (unsigned)((ans[o] << 24) | (ans[o + 1] << 16) |
                                 (ans[o + 2] << 8) | ans[o + 3]);
            return 1;
        }
        o += rdlen;
    }
    return 0;
}

// Separa a URL em host/porta/path. Devolve 1 ou 0.
static int parse_url(const char *url, char *host, int *port, char *path) {
    if (strncmp(url, "http://", 7) != 0) return 0;
    const char *p = url + 7;
    const char *slash = strchr(p, '/');
    char hostport[128];
    if (slash) {
        if ((size_t)(slash - p) >= sizeof(hostport)) return 0;
        memcpy(hostport, p, slash - p);
        hostport[slash - p] = 0;
        snprintf(path, MAX_URL, "%s", slash);
    } else {
        snprintf(hostport, sizeof(hostport), "%s", p);
        snprintf(path, MAX_URL, "/");
    }
    char *colon = strchr(hostport, ':');
    *port = 80;
    if (colon) {
        *colon = 0;
        *port = atoi(colon + 1);
        if (*port <= 0 || *port > 65535) return 0;
    }
    snprintf(host, 128, "%s", hostport);
    return host[0] != 0;
}

// GET http://... — devolve o corpo (malloc, NUL-terminado) ou NULL.
// Preenche *code_out com o status HTTP.
static char *http_get(const char *url, int *code_out, long *len_out) {
    char host[128], path[MAX_URL];
    int port = 80;
    if (!parse_url(url, host, &port, path)) {
        printf("web: URL invalida %s\n", url);
        return NULL;
    }
    uint32_t ip = 0;
    if (!parse_ipv4(host, &ip)) {
        printf("web: DNS %s ...\n", host);
        fflush(stdout);
        if (!dns_lookup(host, &ip)) {
            printf("web: DNS falhou p/ %s\n", host);
            return NULL;
        }
        printf("web: DNS %s -> %u.%u.%u.%u\n", host,
               (ip >> 24) & 0xFF, (ip >> 16) & 0xFF,
               (ip >> 8) & 0xFF, ip & 0xFF);
        fflush(stdout);
    }
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) return NULL;
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons((unsigned short)port);
    a.sin_addr.s_addr = htonl(ip);
    if (connect(s, (struct sockaddr *)&a, sizeof(a)) != 0) {
        printf("web: connect falhou %s:%d\n", host, port);
        close(s);
        return NULL;
    }
    char req[512];
    snprintf(req, sizeof(req),
             "GET %s HTTP/1.0\r\nHost: %s\r\n\r\n", path, host);
    if (send(s, req, strlen(req), 0) != (int)strlen(req)) {
        close(s);
        return NULL;
    }
    char *buf = (char *)malloc(MAX_BODY + 1);
    if (!buf) { close(s); return NULL; }
    long got = 0;
    for (;;) {
        if (got >= MAX_BODY) break;
        fd_set rf;
        FD_ZERO(&rf);
        FD_SET(s, &rf);
        struct timeval tv = { 10, 0 };
        int r = select(s + 1, &rf, NULL, NULL, &tv);
        if (r <= 0) break;
        long m = recv(s, buf + got, MAX_BODY - got, 0);
        if (m < 0) break;
        if (m == 0) break; // EOF
        got += m;
    }
    close(s);
    buf[got] = 0;
    // Status: "HTTP/1.x CODE ...".
    int code = 0;
    if (got >= 12 && memcmp(buf, "HTTP/", 5) == 0)
        code = atoi(buf + 9);
    *code_out = code;
    // Corpo: depois de \r\n\r\n (ou \n\n).
    char *body = strstr(buf, "\r\n\r\n");
    long blen;
    if (body) {
        body += 4;
        blen = got - (body - buf);
    } else {
        body = strstr(buf, "\n\n");
        if (body) {
            body += 2;
            blen = got - (body - buf);
        } else {
            body = buf;
            blen = got;
        }
    }
    char *out = (char *)malloc(blen + 1);
    if (!out) { free(buf); return NULL; }
    memcpy(out, body, blen);
    out[blen] = 0;
    *len_out = blen;
    free(buf);
    return out;
}

// --- HTML -> texto ---

// Entidade HTML (&amp; etc.) em `p`; devolve o char e o tamanho.
static int html_entity(const char *p, char *out) {
    if (strncmp(p, "&amp;", 5) == 0) { *out = '&'; return 5; }
    if (strncmp(p, "&lt;", 4) == 0) { *out = '<'; return 4; }
    if (strncmp(p, "&gt;", 4) == 0) { *out = '>'; return 4; }
    if (strncmp(p, "&quot;", 6) == 0) { *out = '"'; return 6; }
    if (strncmp(p, "&nbsp;", 6) == 0) { *out = ' '; return 6; }
    if (p[1] == '#') {
        int v = 0, i = 2;
        while (p[i] >= '0' && p[i] <= '9') { v = v * 10 + (p[i] - '0'); i++; }
        if (p[i] == ';' && v > 0 && v < 127) { *out = (char)v; return i + 1; }
    }
    return 0;
}

// Quebra o texto corrido em linhas que cabem na janela (largura
// util em px). Palavras inteiras; quebra forcada se a palavra for
// maior que a linha.
static void wrap_text(const char *text, int maxw_px) {
    char line[MAX_LINE];
    int llen = 0;
    const char *p = text;
    while (*p) {
        // Nova linha explicita.
        if (*p == '\n') {
            line[llen] = 0;
            add_line(line);
            llen = 0;
            p++;
            continue;
        }
        // Proxima palavra (ate espaco ou \n).
        const char *w = p;
        while (*p && *p != ' ' && *p != '\n') p++;
        int wlen = (int)(p - w);
        // Espacos: colapsa p/ um so.
        while (*p == ' ') p++;
        if (wlen == 0) continue;
        char word[MAX_LINE];
        if (wlen >= MAX_LINE) wlen = MAX_LINE - 1;
        memcpy(word, w, wlen);
        word[wlen] = 0;
        int ww = xapp_text_width(word);
        int curw = (llen == 0) ? 0 : xapp_text_width(line);
        int need = (llen == 0) ? ww : curw + xapp_text_width(" ") + ww;
        if (need > maxw_px && llen > 0) {
            line[llen] = 0;
            add_line(line);
            llen = 0;
        }
        if (llen > 0) line[llen++] = ' ';
        if (llen + wlen >= MAX_LINE) {
            line[llen] = 0;
            add_line(line);
            llen = 0;
        }
        memcpy(line + llen, word, wlen);
        llen += wlen;
        line[llen] = 0;
    }
    if (llen > 0) {
        line[llen] = 0;
        add_line(line);
    }
}

// Renderiza o HTML: tira tags, coleta links <a href>, quebra o texto.
// Devolve 1 se renderizou algo.
static int render_html(const char *html) {
    free_lines();
    char text[MAX_BODY];
    int tlen = 0;
    int in_tag = 0, in_script = 0, in_style = 0;
    char tag[64];
    int taglen = 0;
    int in_link = 0;
    char link_href[MAX_URL];
    int link_text_start = -1;
    const char *p = html;
    while (*p && tlen < MAX_BODY - 2) {
        if (*p == '<') {
            // Le a tag.
            in_tag = 1;
            taglen = 0;
            p++;
            int closing = (*p == '/');
            if (closing) p++;
            while (*p && *p != '>' && *p != ' ' && taglen < 60) {
                tag[taglen++] = (*p >= 'A' && *p <= 'Z') ? (*p + 32) : *p;
                p++;
            }
            tag[taglen] = 0;
            // Atributos: procura href="..." no <a> de ABERTURA.
            // (O reset do link_href fica so aqui: a tag de FECHO
            // </a> NAO pode zera-lo, senao o link nunca e registrado
            // — bug achado no Boot A do dbg-apps.py: "0 links".)
            if (!closing && strcmp(tag, "a") == 0) {
                link_href[0] = 0;
                const char *h = strstr(p, "href=");
                if (h && h < strchr(p, '>')) {
                    h += 5;
                    char q = *h;
                    if (q == '"' || q == '\'') h++;
                    else q = ' ';
                    int i = 0;
                    while (*h && *h != q && *h != '>' && i < MAX_URL - 1)
                        link_href[i++] = *h++;
                    link_href[i] = 0;
                }
            }
            while (*p && *p != '>') p++;
            if (*p == '>') p++;
            in_tag = 0;
            if (strcmp(tag, "script") == 0) in_script = !closing;
            else if (strcmp(tag, "style") == 0) in_style = !closing;
            else if (strcmp(tag, "br") == 0 || strcmp(tag, "p") == 0 ||
                     strcmp(tag, "div") == 0 || strcmp(tag, "li") == 0 ||
                     strcmp(tag, "tr") == 0 || tag[0] == 'h') {
                if (tlen > 0 && text[tlen - 1] != '\n') text[tlen++] = '\n';
            } else if (strcmp(tag, "a") == 0) {
                if (!closing) {
                    in_link = 1;
                    link_text_start = tlen;
                } else if (in_link) {
                    in_link = 0;
                    // Fecha o link: "[n] texto".
                    if (g_nlinks < MAX_LINKS && link_href[0]) {
                        int n = g_nlinks;
                        snprintf(g_links[n].href, MAX_URL, "%s", link_href);
                        int tl = tlen - link_text_start;
                        if (tl > 60) tl = 60;
                        memcpy(g_links[n].text, text + link_text_start, tl);
                        g_links[n].text[tl] = 0;
                        g_nlinks++;
                        // Insere o "[n]" antes do texto do link.
                        char num[8];
                        snprintf(num, sizeof(num), "[%d] ", n + 1);
                        int nl = (int)strlen(num);
                        memmove(text + link_text_start + nl,
                                text + link_text_start,
                                tlen - link_text_start);
                        memcpy(text + link_text_start, num, nl);
                        tlen += nl;
                    }
                }
            }
            continue;
        }
        if (in_script || in_style) { p++; continue; }
        if (*p == '&') {
            char c = 0;
            int n = html_entity(p, &c);
            if (n > 0) { text[tlen++] = c; p += n; continue; }
        }
        if (*p == '\n' || *p == '\r' || *p == '\t') {
            if (tlen > 0 && text[tlen - 1] != ' ' && text[tlen - 1] != '\n')
                text[tlen++] = ' ';
            p++;
            continue;
        }
        text[tlen++] = *p++;
    }
    text[tlen] = 0;
    wrap_text(text, WIN_W - 16);
    return g_nlines > 0;
}

// Resolve href relativo contra a URL atual.
static void resolve_href(const char *href, char *out) {
    if (strncmp(href, "http://", 7) == 0) {
        snprintf(out, MAX_URL, "%s", href);
        return;
    }
    // host[:porta] da URL atual.
    char host[128], path[MAX_URL];
    int port = 80;
    if (!parse_url(g_url, host, &port, path)) {
        snprintf(out, MAX_URL, "%s", href);
        return;
    }
    if (href[0] == '/') {
        if (port == 80) snprintf(out, MAX_URL, "http://%s%s", host, href);
        else snprintf(out, MAX_URL, "http://%s:%d%s", host, port, href);
        return;
    }
    // Relativo ao diretorio do path atual.
    char dir[MAX_URL];
    snprintf(dir, sizeof(dir), "%s", path);
    char *slash = strrchr(dir, '/');
    if (slash) slash[1] = 0;
    else snprintf(dir, sizeof(dir), "/");
    if (port == 80) snprintf(out, MAX_URL, "http://%s%s%s", host, dir, href);
    else snprintf(out, MAX_URL, "http://%s:%d%s%s", host, port, dir, href);
}

static int g_quit = 0;

// Busca a URL, renderiza e loga. Devolve 1 se mostrou a pagina.
static int fetch(const char *url) {
    snprintf(g_url, sizeof(g_url), "%s", url);
    int code = 0;
    long blen = 0;
    char *body = http_get(url, &code, &blen);
    if (!body) {
        printf("WEB FAIL fetch %s\n", url);
        fflush(stdout);
        return 0;
    }
    int ok = render_html(body);
    printf("web: GET %s -> %d %ld bytes, %d links, %d linhas\n",
           url, code, blen, g_nlinks, g_nlines);
    fflush(stdout);
    free(body);
    if (code != 200) {
        printf("WEB FAIL status %d\n", code);
        fflush(stdout);
        return 0;
    }
    if (ok) {
        printf("WEB OK %s\n", url);
        fflush(stdout);
    }
    return ok;
}

static int visible_rows(void) {
    return (WIN_H - TOP_H - BOT_H) / FONT16_H;
}

static void draw(uint32_t *px, const char *urlbar, int urlbar_len) {
    xapp_fill(px, WIN_W, 0, 0, WIN_W, WIN_H, C_BG);
    xapp_fill(px, WIN_W, 0, 0, WIN_W, TOP_H, C_TITLE);
    char title[MAX_URL + 16];
    snprintf(title, sizeof(title), "web - %s", g_url);
    xapp_draw_text(px, WIN_W, 6, 4, title, C_TITLE_FG, 0xFFFFFFFFu);
    int rows = visible_rows();
    for (int i = 0; i < rows; i++) {
        int idx = g_off + i;
        if (idx >= g_nlines) break;
        int y = TOP_H + i * FONT16_H;
        // Link "[n] texto" em azul: detecta o prefixo "[n] ".
        const char *line = g_lines[idx];
        if (line[0] == '[' && line[2] == ']' && line[1] >= '1' &&
            line[1] <= '9') {
            xapp_draw_text(px, WIN_W, 8, y, line, C_LINK, 0xFFFFFFFFu);
        } else {
            xapp_draw_text(px, WIN_W, 8, y, line, C_FG, 0xFFFFFFFFu);
        }
    }
    xapp_fill(px, WIN_W, 0, WIN_H - BOT_H, WIN_W, BOT_H, C_STATUS);
    char st[300];
    if (urlbar) {
        char ub[280];
        snprintf(ub, sizeof(ub), "URL: %s_", urlbar);
        (void)urlbar_len;
        xapp_draw_text(px, WIN_W, 6, WIN_H - BOT_H + 3, ub, C_FG, 0xFFFFFFFFu);
    } else {
        snprintf(st, sizeof(st), "%d links — 1-9 segue link, u nova URL, setas rolam, Esc sai",
                 g_nlinks);
        xapp_draw_text(px, WIN_W, 6, WIN_H - BOT_H + 3, st, C_FG, 0xFFFFFFFFu);
    }
}

int main(int argc, char **argv) {
    const char *start = argc > 1 ? argv[1] : "http://orra.test:18081/";
    printf("web: navegador de texto ORRA — %s\n", start);
    fflush(stdout);

    Window win;
    Display *dpy = xapp_open_window("web - navegador", WIN_W, WIN_H, &win);
    if (!dpy) return 1;
    int scr = DefaultScreen(dpy);
    Visual *visual = DefaultVisual(dpy, scr);
    int depth = DefaultDepth(dpy, scr);
    XSelectInput(dpy, win, ExposureMask | KeyPressMask | StructureNotifyMask);
    Atom wm_del = XInternAtom(dpy, "WM_DELETE_WINDOW", False);

    uint32_t *px = (uint32_t *)malloc((size_t)WIN_W * WIN_H * 4);
    if (!px) { printf("web: sem memoria\n"); XCloseDisplay(dpy); return 1; }
    XImage *xi = XCreateImage(dpy, visual, (unsigned)depth, ZPixmap, 0,
                              (char *)px, WIN_W, WIN_H, 32, 0);
    if (!xi) { printf("web: XCreateImage falhou\n"); free(px); XCloseDisplay(dpy); return 1; }
    GC gc = XCreateGC(dpy, win, 0, NULL);

    fetch(start);
    int need_redraw = 1;
    int url_mode = 0;
    char urlbuf[MAX_URL];
    int urllen = 0;
    urlbuf[0] = 0;

    while (!g_quit) {
        if (need_redraw) {
            draw(px, url_mode ? urlbuf : NULL, urllen);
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
            if (url_mode) {
                if (ks == XK_Escape) {
                    url_mode = 0;
                    need_redraw = 1;
                } else if (ks == XK_Return) {
                    url_mode = 0;
                    if (urllen > 0) {
                        char u[MAX_URL];
                        snprintf(u, sizeof(u), "%s", urlbuf);
                        if (strncmp(u, "http://", 7) != 0) {
                            char tmp[MAX_URL];
                            snprintf(tmp, sizeof(tmp), "http://%s", u);
                            snprintf(u, sizeof(u), "%s", tmp);
                        }
                        fetch(u);
                    }
                    need_redraw = 1;
                } else if (ks == XK_BackSpace) {
                    if (urllen > 0) urlbuf[--urllen] = 0;
                    need_redraw = 1;
                } else {
                    char buf[16];
                    int n = XLookupString(&ev.xkey, buf, sizeof(buf) - 1, NULL, NULL);
                    if (n > 0 && urllen + n < MAX_URL - 1) {
                        memcpy(urlbuf + urllen, buf, n);
                        urllen += n;
                        urlbuf[urllen] = 0;
                        need_redraw = 1;
                    }
                }
                continue;
            }
            switch (ks) {
            case XK_Escape: case XK_q:
                g_quit = 1; break;
            case XK_Up:
                if (g_off > 0) { g_off--; need_redraw = 1; }
                break;
            case XK_Down:
                if (g_off < g_nlines - visible_rows()) { g_off++; need_redraw = 1; }
                break;
            case XK_Page_Up:
                g_off -= visible_rows();
                if (g_off < 0) g_off = 0;
                need_redraw = 1;
                break;
            case XK_Page_Down:
                g_off += visible_rows();
                if (g_off > g_nlines - visible_rows()) g_off = g_nlines - visible_rows();
                if (g_off < 0) g_off = 0;
                need_redraw = 1;
                break;
            case XK_u:
                url_mode = 1;
                urllen = 0;
                urlbuf[0] = 0;
                need_redraw = 1;
                break;
            default:
                if (ks >= XK_1 && ks <= XK_9) {
                    int n = (int)(ks - XK_1);
                    if (n < g_nlinks) {
                        char target[MAX_URL];
                        resolve_href(g_links[n].href, target);
                        printf("web: link %d -> %s\n", n + 1, target);
                        fflush(stdout);
                        fetch(target);
                        need_redraw = 1;
                    }
                }
                break;
            }
        } else if (ev.type == ClientMessage) {
            if ((Atom)ev.xclient.data.l[0] == wm_del) g_quit = 1;
        } else if (ev.type == DestroyNotify) {
            g_quit = 1;
        }
    }
    printf("web: sair (%s)\n", g_url);
    fflush(stdout);
    xi->data = NULL;
    XDestroyImage(xi);
    free(px);
    free_lines();
    XCloseDisplay(dpy);
    return 0;
}
