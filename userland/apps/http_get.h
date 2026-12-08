// OvsbOS ORRA - Cliente HTTP minimo (Fase 8 item 22).
//
// Header-only, p/ os programas musl do gerenciador de pacotes
// (`curl` e `pkg`). Faz GET HTTP/1.0 e despeja o corpo num fd
// (arquivo ou stdout) em streaming — sem carregar o corpo inteiro
// na memoria (o `web.c` tem o proprio http_get com MAX_BODY de
// 64 KiB; um pacote pode ser maior que isso).
//
// Resolve o host com o resolver real (dns_resolve.h): IP literal
// ou nome (cadeia DHCP-UDP -> DHCP-TCP -> 8.8.8.8-UDP -> 8.8.8.8-
// TCP). Sem HTTPS (sem stack TLS no ORRA ainda — ver PROGRESS.md,
// item 22): URL https:// e rejeitada com erro claro.
//
// Proxy HTTP (Fase 8 item 22, prova do pacote real): se a variavel
// `http_proxy` (ou `HTTP_PROXY`) estiver definida, o GET vai pelo
// proxy — conecta no proxy e manda `GET <url absoluta> HTTP/1.0`
// (forma absoluta). E o caminho de rede de qualquer rede que exige
// proxy (no sandbox da VM, o proxy 198.19.0.1:3128 e a unica saida
// p/ a internet de verdade; numa rede normal sem proxy a variavel
// fica vazia e o acesso e direto). `no_proxy` (ou `NO_PROXY`,
// lista separada por virgula, nome exato ou sufixo) desvia hosts;
// IP literal privado (10/8, 172.16/12, 192.168/16, 127/8) nunca
// vai pelo proxy — o proxy nao alcanca a rede do slirp (o repo do
// harness em 10.0.2.2 ficaria inalcançavel).
//
// Uso: http_get_to_fd(url, outfd, &code, &bytes) — devolve 0 e o
// codigo HTTP em *code (200 = OK) com *bytes de corpo escritos, ou
// -1 (erro de rede/URL). O chamador decide o que fazer com um
// codigo != 200 (o `curl` sai 22; o `pkg` aborta a instalacao).

#ifndef ORRA_HTTP_GET_H
#define ORRA_HTTP_GET_H

#include <stdio.h>
#include <string.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>
#include <fcntl.h>
#include <errno.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/select.h>

#include "dns_resolve.h"

#define ORRA_HTTP_MAX_URL 512
#define ORRA_HTTP_HDR_MAX 4096
#define ORRA_HTTP_CHUNK 8192
#define ORRA_HTTP_TIMEOUT_S 10
// O timeout do select() no ORRA e medido em iteracoes do
// escalonador, nao em tempo real (ver PROGRESS.md, item 32): um
// select de 10 s pode voltar em ~1 ms de parede com 0 ("timeout").
// Por isso o loop tolera varios timeouts seguidos antes de
// desistir — sem isso um servidor lento (ou o TCG lento) truncava
// o download no primeiro select vazio.
#define ORRA_HTTP_MAX_STALLS 200

// "1.2.3.4" -> u32 em host order. Devolve 1 ou 0.
static int orra_http_parse_ipv4(const char *s, uint32_t *out) {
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

// Separa a URL em host/porta/path. So http:// (https: rejeitado).
// Devolve 1 ou 0.
static int orra_http_parse_url(const char *url, char *host, int *port,
                               char *path) {
    if (strncmp(url, "https://", 8) == 0) return 0; // sem TLS
    if (strncmp(url, "http://", 7) != 0) return 0;
    const char *p = url + 7;
    const char *slash = strchr(p, '/');
    char hostport[128];
    if (slash) {
        if ((size_t)(slash - p) >= sizeof(hostport)) return 0;
        memcpy(hostport, p, slash - p);
        hostport[slash - p] = 0;
        snprintf(path, ORRA_HTTP_MAX_URL, "%s", slash);
    } else {
        snprintf(hostport, sizeof(hostport), "%s", p);
        snprintf(path, ORRA_HTTP_MAX_URL, "/");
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

// --- proxy HTTP ---
//
// Le `http_proxy` (ou `HTTP_PROXY`): "http://host:port",
// "http://host" (porta 3128) ou "host:port". Devolve 1 (proxy
// configurado, host/porta preenchidos) ou 0 (sem proxy).
static int orra_http_proxy(char *host, int *port) {
    const char *p = getenv("http_proxy");
    if (!p || !*p) p = getenv("HTTP_PROXY");
    if (!p || !*p) return 0;
    if (strncmp(p, "http://", 7) == 0) p += 7;
    char hp[128];
    snprintf(hp, sizeof(hp), "%s", p);
    // Corta um eventual path ("http://host:port/").
    char *slash = strchr(hp, '/');
    if (slash) *slash = 0;
    char *colon = strchr(hp, ':');
    *port = 3128;
    if (colon) {
        *colon = 0;
        *port = atoi(colon + 1);
        if (*port <= 0 || *port > 65535) return 0;
    }
    snprintf(host, 128, "%s", hp);
    return host[0] != 0;
}

// 1 se `host` esta no no_proxy (nome exato ou sufixo ".entrada")
// ou e IP literal privado (o proxy nao alcanca essas redes).
static int orra_http_no_proxy(const char *host) {
    uint32_t ip = 0;
    if (orra_http_parse_ipv4(host, &ip)) {
        unsigned b0 = (ip >> 24) & 0xff, b1 = (ip >> 16) & 0xff;
        if (b0 == 10 || b0 == 127) return 1;
        if (b0 == 192 && b1 == 168) return 1;
        if (b0 == 172 && b1 >= 16 && b1 <= 31) return 1;
    }
    const char *np = getenv("no_proxy");
    if (!np || !*np) np = getenv("NO_PROXY");
    if (!np) return 0;
    size_t hlen = strlen(host);
    const char *p = np;
    while (*p) {
        while (*p == ' ' || *p == ',') p++;
        if (!*p) break;
        const char *e = p;
        while (*e && *e != ',') e++;
        size_t n = (size_t)(e - p);
        while (n > 0 && p[n - 1] == ' ') n--;
        if (n == hlen && strncmp(p, host, n) == 0) return 1;
        if (n < hlen && hlen > n + 1 && host[hlen - n - 1] == '.' &&
            strncmp(host + hlen - n, p, n) == 0)
            return 1;
        p = e;
    }
    return 0;
}

// Escreve tudo (loop p/ write parcial). Devolve 0 ou -1.
static int orra_http_write_all(int fd, const char *buf, long n) {
    long done = 0;
    while (done < n) {
        long m = write(fd, buf + done, (size_t)(n - done));
        if (m <= 0) return -1;
        done += m;
    }
    return 0;
}

// Espera o socket ficar legivel (select). Devolve 1 (legivel),
// 0 (timeout — tolerado, ver ORRA_HTTP_MAX_STALLS) ou -1 (erro).
static int orra_http_wait_readable(int s) {
    fd_set rf;
    FD_ZERO(&rf);
    FD_SET(s, &rf);
    struct timeval tv = { ORRA_HTTP_TIMEOUT_S, 0 };
    int r = select(s + 1, &rf, NULL, NULL, &tv);
    if (r < 0) return -1;
    return r > 0 ? 1 : 0;
}

// GET http://... — corpo em streaming p/ `outfd`.
// Devolve 0 (resposta lida; *code_out = status HTTP, *bytes_out =
// bytes de corpo escritos) ou -1 (erro de rede/URL/resposta).
static int orra_http_get_to_fd(const char *url, int outfd,
                               int *code_out, long *bytes_out) {
    char host[128], path[ORRA_HTTP_MAX_URL];
    int port = 80;
    if (!orra_http_parse_url(url, host, &port, path)) return -1;
    // Proxy: conecta no proxy e pede a URL absoluta; sem proxy (ou
    // host em no_proxy / IP privado), conecta direto no alvo.
    char phost[128];
    int pport = 0;
    int use_proxy = orra_http_proxy(phost, &pport) &&
                    !orra_http_no_proxy(host);
    const char *conn_host = use_proxy ? phost : host;
    int conn_port = use_proxy ? pport : port;
    uint32_t ip = 0;
    if (!orra_http_parse_ipv4(conn_host, &ip)) {
        if (!orra_dns_lookup(conn_host, &ip)) return -1;
    }
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) return -1;
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons((unsigned short)conn_port);
    a.sin_addr.s_addr = htonl(ip);
    if (connect(s, (struct sockaddr *)&a, sizeof(a)) != 0) {
        close(s);
        return -1;
    }
    char req[1024];
    if (use_proxy) {
        // Forma absoluta; o Host continua sendo o da origem.
        if (port == 80)
            snprintf(req, sizeof(req),
                     "GET %s HTTP/1.0\r\nHost: %s\r\n\r\n", url, host);
        else
            snprintf(req, sizeof(req),
                     "GET %s HTTP/1.0\r\nHost: %s:%d\r\n\r\n",
                     url, host, port);
    } else if (port == 80)
        snprintf(req, sizeof(req), "GET %s HTTP/1.0\r\nHost: %s\r\n\r\n",
                 path, host);
    else
        snprintf(req, sizeof(req),
                 "GET %s HTTP/1.0\r\nHost: %s:%d\r\n\r\n",
                 path, host, port);
    if (orra_http_write_all(s, req, (long)strlen(req)) != 0) {
        close(s);
        return -1;
    }
    // Le o cabecalho (ate \r\n\r\n) num buffer de 4 KiB. O corpo
    // que vier junto no mesmo recv ja e despejado em seguida.
    char hdr[ORRA_HTTP_HDR_MAX];
    long hlen = 0;
    int stalls = 0;
    int hdr_done = 0;
    while (!hdr_done) {
        if (hlen >= ORRA_HTTP_HDR_MAX) { close(s); return -1; }
        int w = orra_http_wait_readable(s);
        if (w < 0) { close(s); return -1; }
        if (w == 0) {
            if (++stalls > ORRA_HTTP_MAX_STALLS) { close(s); return -1; }
            continue;
        }
        stalls = 0;
        long m = recv(s, hdr + hlen, ORRA_HTTP_HDR_MAX - hlen, 0);
        if (m <= 0) { close(s); return -1; }
        hlen += m;
        hdr[hlen] = 0;
        if (strstr(hdr, "\r\n\r\n")) hdr_done = 1;
    }
    // Status: "HTTP/1.x CODE ...".
    int code = 0;
    if (hlen >= 12 && memcmp(hdr, "HTTP/", 5) == 0)
        code = atoi(hdr + 9);
    *code_out = code;
    // Corpo: depois de \r\n\r\n. Content-Length, se houver, diz
    // quantos bytes escrever (sem esperar o EOF — o servidor pode
    // manter a conexao aberta); sem ele, le ate o EOF.
    char *body = strstr(hdr, "\r\n\r\n");
    long body_in_hdr = 0;
    if (body) {
        body += 4;
        body_in_hdr = hlen - (body - hdr);
    } else {
        body = hdr;
    }
    long want = -1; // -1 = ate o EOF
    const char *cl = strstr(hdr, "Content-Length:");
    if (!cl) cl = strstr(hdr, "content-length:");
    if (cl) {
        cl += 15;
        while (*cl == ' ' || *cl == '\t') cl++;
        want = atol(cl);
        if (want < 0) want = -1;
    }
    long written = 0;
    if (body_in_hdr > 0) {
        long take = body_in_hdr;
        if (want >= 0 && take > want) take = want;
        if (orra_http_write_all(outfd, body, take) != 0) {
            close(s);
            return -1;
        }
        written += take;
    }
    char chunk[ORRA_HTTP_CHUNK];
    stalls = 0;
    while (want < 0 || written < want) {
        long need = ORRA_HTTP_CHUNK;
        if (want >= 0 && want - written < need) need = want - written;
        int w = orra_http_wait_readable(s);
        if (w < 0) { close(s); return -1; }
        if (w == 0) {
            if (++stalls > ORRA_HTTP_MAX_STALLS) { close(s); return -1; }
            continue;
        }
        stalls = 0;
        long m = recv(s, chunk, (size_t)need, 0);
        if (m < 0) { close(s); return -1; }
        if (m == 0) break; // EOF
        if (orra_http_write_all(outfd, chunk, m) != 0) {
            close(s);
            return -1;
        }
        written += m;
    }
    close(s);
    *bytes_out = written;
    return 0;
}

#endif // ORRA_HTTP_GET_H
