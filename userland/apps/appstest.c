// OvsbOS ORRA - Teste headless dos apps (Fase 7 item 20).
//
// Binario musl estatico (como o musljob): valida os motores que os
// apps usam, sem janela — p/ o harness rodar no st antes dos apps
// interativos. Checks (cada um imprime APPSTEST <nome> OK/FAIL):
//   WAV: header do /music/test.wav (44,1 kHz, 2 ch, 16 bit, frames>0)
//   PNG: header IHDR do /wallpaper.png (magic + dimensoes)
//   FS:  lista /bin (getdents via opendir) e confere os 5 apps
//   WEB: DNS real p/ example.com (dns_resolve.h: DHCP opcao 6
//        por UDP/TCP, fallback 8.8.8.8) + HTTP GET p/ 10.0.2.2:18081
//        (servidor do host no harness) com "200" e corpo com "ORRA"
//   VID: header ORRV do /video/test.ovv (frames>0)
//
// Final: "APPSTEST PASS n/5" (exit 0) ou "APPSTEST FAIL n/5" (exit 1).
// O WEB depende do servidor HTTP do host (tests/dbg-apps.py),
// como o nettest depende do dele. O DNS nao depende mais do stub
// 10.0.2.2:15353 (correcao do teste manual, pre-requisito do item 22).
//
// Base 0x32E00000 (livre: vidplay 0x32C00000, wavplay 0x33200000).
// Compilado como o musljob (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
#include <dirent.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>

#include "dns_resolve.h"

static int g_pass = 0;
static int g_total = 0;

static void check(const char *name, int ok) {
    g_total++;
    if (ok) g_pass++;
    printf("APPSTEST %s %s\n", name, ok ? "OK" : "FAIL");
    fflush(stdout);
}

static uint16_t rd16(const unsigned char *p) {
    return (uint16_t)(p[0] | (p[1] << 8));
}
static uint32_t rd32(const unsigned char *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}
static uint32_t rd32be(const unsigned char *p) {
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) |
           ((uint32_t)p[2] << 8) | (uint32_t)p[3];
}

// --- WAV: parse do header, sem tocar ---
static int test_wav(void) {
    FILE *f = fopen("/music/test.wav", "rb");
    if (!f) return 0;
    unsigned char hdr[44];
    if (fread(hdr, 1, 44, f) != 44) { fclose(f); return 0; }
    fclose(f);
    if (memcmp(hdr, "RIFF", 4) != 0 || memcmp(hdr + 8, "WAVE", 4) != 0)
        return 0;
    uint16_t fmt = rd16(hdr + 20), ch = rd16(hdr + 22);
    uint32_t rate = rd32(hdr + 24);
    uint16_t bits = rd16(hdr + 34);
    printf("appstest: wav %uHz %uch %ubit fmt=%u\n", rate, ch, bits, fmt);
    return fmt == 1 && ch == 2 && bits == 16 && rate == 44100;
}

// --- PNG: magic + IHDR (largura/altura), sem decodificar ---
static int test_png(void) {
    FILE *f = fopen("/wallpaper.png", "rb");
    if (!f) return 0;
    unsigned char hdr[33];
    if (fread(hdr, 1, 33, f) != 33) { fclose(f); return 0; }
    fclose(f);
    static const unsigned char magic[8] =
        { 137, 80, 78, 71, 13, 10, 26, 10 };
    if (memcmp(hdr, magic, 8) != 0) return 0;
    if (memcmp(hdr + 12, "IHDR", 4) != 0) return 0;
    uint32_t w = rd32be(hdr + 16), h = rd32be(hdr + 20);
    printf("appstest: png %ux%u\n", w, h);
    return w > 0 && h > 0;
}

// --- FS: lista /bin e confere os 5 apps ---
static int test_fs(void) {
    DIR *d = opendir("/bin");
    if (!d) return 0;
    int n = 0;
    struct dirent *de;
    while ((de = readdir(d)) != NULL) n++;
    closedir(d);
    const char *apps[] = { "/bin/fm", "/bin/imgview", "/bin/web",
                           "/bin/vidplay", "/bin/wavplay" };
    int found = 0;
    for (int i = 0; i < 5; i++)
        if (access(apps[i], X_OK) == 0) found++;
    printf("appstest: /bin com %d entradas, apps %d/5\n", n, found);
    return n > 10 && found == 5;
}

// --- WEB: DNS + HTTP GET no servidor do host ---
static int test_web(void) {
    uint32_t ip = 0;
    if (!orra_dns_lookup("example.com", &ip)) {
        printf("appstest: web dns falhou\n");
        return 0;
    }
    printf("appstest: web dns example.com -> %u.%u.%u.%u\n",
           (ip >> 24) & 0xFF, (ip >> 16) & 0xFF,
           (ip >> 8) & 0xFF, ip & 0xFF);
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) return 0;
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons(18081);
    a.sin_addr.s_addr = htonl(0x0A000202u); // 10.0.2.2
    if (connect(s, (struct sockaddr *)&a, sizeof(a)) != 0) {
        close(s);
        return 0;
    }
    const char *req = "GET / HTTP/1.0\r\nHost: orra\r\n\r\n";
    if (send(s, req, strlen(req), 0) != (int)strlen(req)) {
        close(s);
        return 0;
    }
    char buf[8192];
    long got = 0;
    for (int i = 0; i < 10 && got < (long)sizeof(buf) - 1; i++) {
        long m = recv(s, buf + got, sizeof(buf) - 1 - got, 0);
        if (m < 0) { close(s); return 0; }
        if (m == 0) break;
        got += m;
        if (strstr(buf, "ORRA") != NULL) break;
    }
    close(s);
    buf[got] = 0;
    int ok200 = strstr(buf, "200") != NULL;
    int okorra = strstr(buf, "ORRA") != NULL;
    printf("appstest: web http %ld bytes 200=%d orra=%d\n",
           got, ok200, okorra);
    return ok200 && okorra;
}

// --- VID: header ORRV ---
static int test_vid(void) {
    FILE *f = fopen("/video/test.ovv", "rb");
    if (!f) return 0;
    unsigned char hdr[20];
    if (fread(hdr, 1, 20, f) != 20) { fclose(f); return 0; }
    fclose(f);
    if (memcmp(hdr, "ORRV", 4) != 0) return 0;
    uint32_t w = rd32(hdr + 4), h = rd32(hdr + 8);
    uint32_t fps = rd32(hdr + 12), n = rd32(hdr + 16);
    printf("appstest: vid %ux%u %ufps %u frames\n", w, h, fps, n);
    return w == 160 && h == 120 && fps == 12 && n == 60;
}

int main(void) {
    printf("APPSTEST inicio\n");
    fflush(stdout);
    check("WAV", test_wav());
    check("PNG", test_png());
    check("FS", test_fs());
    check("WEB", test_web());
    check("VID", test_vid());
    printf("APPSTEST %s %d/%d\n",
           (g_pass == g_total) ? "PASS" : "FAIL", g_pass, g_total);
    fflush(stdout);
    return (g_pass == g_total) ? 0 : 1;
}
