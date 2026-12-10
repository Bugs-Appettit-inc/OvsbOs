// OvsbOS ORRA - xptr: registra a posicao do ponteiro do X.
//
// Diagnostico do bug da "parede invisivel" do mouse (2026-12-10):
// o cursor as vezes para numa posicao e so passa dela com movimento
// rapido. Para achar onde o delta morre (kernel, X ou QEMU), este
// cliente X minimo abre o display e faz XQueryPointer na raiz a cada
// 100 ms, anexando "t_ms x y" em /home/xptr.log (disco ext2 — o
// harness le no host via debugfs apos o shutdown).
//
// Uso: xptr [intervalo_ms] [arquivo] — roda ate ser morto.
// Base 0x30200000 (livre, alinhada a 2 MB: dnstest 0x30000000 tem 8 KB).
// Ferramenta de teste — NAO vai no xstart normal.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <X11/Xlib.h>

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int main(int argc, char **argv) {
    int interval = argc > 1 ? atoi(argv[1]) : 100;
    const char *path = argc > 2 ? argv[2] : "/home/xptr.log";
    if (interval < 10)
        interval = 10;
    Display *dpy = XOpenDisplay(NULL);
    if (!dpy) {
        fprintf(stderr, "xptr: sem display\n");
        return 1;
    }
    Window root = DefaultRootWindow(dpy);
    FILE *f = fopen(path, "w");
    if (!f) {
        fprintf(stderr, "xptr: nao abre %s\n", path);
        return 1;
    }
    setvbuf(f, NULL, _IONBF, 0);
    fprintf(f, "# xptr t_ms x y\n");
    printf("xptr: log aberto %s (intervalo %d ms)\n", path, interval);
    fflush(stdout);
    long t0 = now_ms();
    int n = 0;
    for (;;) {
        Window r, c;
        int rx, ry, wx, wy;
        unsigned int mask;
        if (XQueryPointer(dpy, root, &r, &c, &rx, &ry, &wx, &wy, &mask)) {
            fprintf(f, "%ld %d %d\n", now_ms() - t0, rx, ry);
            if ((++n % 10) == 0) {
                printf("xptr: t=%ld x=%d y=%d\n", now_ms() - t0, rx, ry);
                fflush(stdout);
            }
        }
        usleep((useconds_t)interval * 1000);
    }
    return 0;
}
