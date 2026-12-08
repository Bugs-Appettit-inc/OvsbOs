// OvsbOS ORRA - curl (Fase 8 item 22).
//
// Ferramenta de download estilo curl (HTTP): busca uma URL e joga
// o corpo no stdout ou num arquivo (-o). E o que o usuario pediu
// ("dar curl e instalar um pacote") — o `pkg` usa o mesmo cliente
// HTTP (apps/http_get.h) por baixo.
//
// Uso:
//   curl [-o arquivo] <url>     baixa http://... (200 = OK)
//   curl --help
//
// Sem HTTPS (sem stack TLS no ORRA ainda — https:// e rejeitado
// com erro claro). Sem redirecionamento (3xx nao e seguido —
// limitacao honesta, ver PROGRESS.md, item 22). Sem chunked
// (HTTP/1.0 + Content-Length ou EOF).
//
// Saida: o corpo vai p/ stdout (ou o arquivo); o status vai p/
// stderr ("curl: <url> -> <code> <n> bytes"). Exit: 0 = OK (200),
// 1 = erro de uso/rede, 22 = HTTP != 200.
//
// Base 0x35800000 (livre: audiotest 0x35600000, egl-test
// 0x36000000). Compilado como o mixer (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <errno.h>

#include "http_get.h"

static void usage(void) {
    fprintf(stderr,
        "uso: curl [-o arquivo] <url>\n"
        "  baixa http://... (sem https — sem TLS no ORRA ainda)\n");
}

int main(int argc, char **argv) {
    const char *outpath = NULL;
    const char *url = NULL;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "-o") == 0) {
            if (i + 1 >= argc) { usage(); return 1; }
            outpath = argv[++i];
        } else if (strcmp(argv[i], "--help") == 0 ||
                   strcmp(argv[i], "-h") == 0) {
            usage();
            return 0;
        } else if (argv[i][0] == '-') {
            fprintf(stderr, "curl: opcao desconhecida %s\n", argv[i]);
            usage();
            return 1;
        } else if (!url) {
            url = argv[i];
        } else {
            fprintf(stderr, "curl: uma URL por vez\n");
            usage();
            return 1;
        }
    }
    if (!url) { usage(); return 1; }
    if (strncmp(url, "https://", 8) == 0) {
        fprintf(stderr,
            "curl: https nao suportado (sem TLS no ORRA ainda)\n");
        return 1;
    }
    int outfd = 1;
    if (outpath) {
        outfd = open(outpath, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (outfd < 0) {
            fprintf(stderr, "curl: nao abro %s (%s)\n", outpath,
                    strerror(errno));
            return 1;
        }
    }
    int code = 0;
    long bytes = 0;
    int r = orra_http_get_to_fd(url, outfd, &code, &bytes);
    if (outpath) close(outfd);
    if (r != 0) {
        fprintf(stderr, "curl: falhou %s\n", url);
        // Correcao do item 30 (2026-12-08): na falha de rede o
        // parcial tambem e apagado — antes o arquivo vazio (0 bytes)
        // ficava no disco (so o status != 200 apagava).
        if (outpath) unlink(outpath);
        return 1;
    }
    fprintf(stderr, "curl: %s -> %d %ld bytes\n", url, code, bytes);
    if (code != 200) {
        if (outpath) unlink(outpath); // nao deixa arquivo parcial
        return 22;
    }
    return 0;
}
