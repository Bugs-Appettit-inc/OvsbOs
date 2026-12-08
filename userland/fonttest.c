/* fonttest — diagnostico das fontes core do X (item 23, XDM).
 * Abre o display, imprime o font path (XGetFontPath), lista as
 * fontes (XListFonts) e testa XLoadQueryFont p/ varios nomes.
 * Tambem testa o VFS (opendir/readdir + fopen do fonts.dir) e
 * tenta XSetFontPath p/ /usr/share/fonts/X11/misc — o Xfbdev
 * sobe com o font path so "built-ins" (o -fp do Xservers nao
 * pega) e o greeter nao carrega nenhuma fonte core.
 * Imprime tudo no stdout (sem buffer: o serial e lido por polling
 * — se o programa travar/morrer no meio, o que ja foi impresso se
 * perde no buffer do stdio; roda manual no st com o desktop no ar).
 */
#include <X11/Xlib.h>
#include <stdio.h>
#include <dirent.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <errno.h>
#include <unistd.h>
#ifndef O_NOFOLLOW
#define O_NOFOLLOW 0400000
#endif

int main(void)
{
    /* Saida sem buffer: o fonttest roda no Xsetup_0 e o serial e
     * lido por polling — sem isso, se o programa travar/morrer
     * no meio (ex.: no XSetFontPath), o que ja foi impresso se
     * perde no buffer do stdio. */
    setvbuf(stdout, NULL, _IONBF, 0);
    /* 1. VFS: o diretorio de fontes lista? o fonts.dir le? */
    DIR *dir = opendir("/usr/share/fonts/X11/misc");
    printf("FONTTEST: opendir(/usr/share/fonts/X11/misc) = %s\n",
           dir ? "OK" : "FALHOU");
    if (dir) {
        struct dirent *e;
        int n = 0;
        while ((e = readdir(dir)) && n < 20) {
            printf("FONTTEST:   entry[%d] %s\n", n, e->d_name);
            n++;
        }
        closedir(dir);
    }
    FILE *f = fopen("/usr/share/fonts/X11/misc/fonts.dir", "r");
    printf("FONTTEST: fopen(fonts.dir) = %s\n", f ? "OK" : "FALHOU");
    if (f) {
        char buf[256];
        int n = 0;
        while (fgets(buf, sizeof buf, f) && n < 4) {
            printf("FONTTEST:   fonts.dir: %s", buf);
            n++;
        }
        fclose(f);
    }
    FILE *g = fopen("/usr/share/fonts/X11/misc/9x15.pcf.gz", "r");
    printf("FONTTEST: fopen(9x15.pcf.gz) = %s\n", g ? "OK" : "FALHOU");
    if (g) {
        unsigned char hdr[2];
        size_t r = fread(hdr, 1, 2, g);
        printf("FONTTEST:   9x15.pcf.gz leu %zu bytes, hdr=%02x %02x (gzip=1f 8b)\n",
               r, hdr[0], hdr[1]);
        fclose(g);
    }

    /* 1b. Reproduz os passos exatos do FontFileReadDirectory do
     * X (libXfont): open com O_NOFOLLOW + fstat + fscanf "%d" +
     * fscanf "%s %[^\n]" — e onde ele falha que o font path cai
     * p/ "built-ins". */
    {
        int fd = open("/usr/share/fonts/X11/misc/fonts.dir",
                      O_RDONLY | O_NOFOLLOW);
        printf("FONTTEST: open(fonts.dir, O_RDONLY|O_NOFOLLOW) = %d (errno=%d)\n",
               fd, fd < 0 ? errno : 0);
        if (fd >= 0) {
            struct stat st;
            int r = fstat(fd, &st);
            printf("FONTTEST: fstat(fd) = %d (errno=%d) size=%lld mtime=%lld\n",
                   r, r < 0 ? errno : 0,
                   (long long)st.st_size, (long long)st.st_mtime);
            FILE *ff = fdopen(fd, "r");
            printf("FONTTEST: fdopen = %s\n", ff ? "OK" : "FALHOU");
            if (ff) {
                int nfonts2 = -1, cnt = fscanf(ff, "%d\n", &nfonts2);
                printf("FONTTEST: fscanf(\"%%d\") cnt=%d num_fonts=%d\n",
                       cnt, nfonts2);
                char fn1[1024], fn2[1024];
                int c2 = fscanf(ff, "%1023s %1023[^\n]\n", fn1, fn2);
                printf("FONTTEST: fscanf(entry) cnt=%d file=[%s] font=[%s]\n",
                       c2, c2 >= 1 ? fn1 : "?", c2 >= 2 ? fn2 : "?");
                fclose(ff);
            } else {
                close(fd);
            }
        }
        int fda = open("/usr/share/fonts/X11/misc/fonts.alias",
                       O_RDONLY | O_NOFOLLOW);
        printf("FONTTEST: open(fonts.alias, O_RDONLY|O_NOFOLLOW) = %d (errno=%d)\n",
               fda, fda < 0 ? errno : 0);
        if (fda >= 0) close(fda);
    }

    /* 2. X: font path atual, fontes, XLoadQueryFont. */
    Display *d = XOpenDisplay(":0");
    if (!d) { printf("FONTTEST: XOpenDisplay falhou\n"); return 1; }

    int npaths = 0;
    char **paths = XGetFontPath(d, &npaths);
    printf("FONTTEST: font path (%d):\n", npaths);
    for (int i = 0; i < npaths; i++)
        printf("FONTTEST:   [%d] %s\n", i, paths[i]);

    int nfonts = 0;
    char **fonts = XListFonts(d, "*", 100, &nfonts);
    printf("FONTTEST: XListFonts(\"*\") = %d fontes\n", nfonts);
    for (int i = 0; i < nfonts && i < 20; i++)
        printf("FONTTEST:   fonte[%d] %s\n", i, fonts[i]);

    const char *names[] = {
        "fixed", "9x15", "10x20", "cursor",
        "-misc-fixed-medium-r-normal--20-200-75-75-c-100-iso10646-1",
        "-misc-fixed-medium-r-normal--15-140-75-75-c-90-iso10646-1",
        "-misc-fixed-medium-r-semicondensed--13-120-75-75-c-60-iso10646-1",
        NULL
    };
    for (int i = 0; names[i]; i++) {
        XFontStruct *fn = XLoadQueryFont(d, names[i]);
        printf("FONTTEST: XLoadQueryFont(%s) = %s\n",
               names[i], fn ? "OK" : "FALHOU");
        if (fn) XFreeFont(d, fn);
    }

    /* 3. Tenta por o misc-pcf no font path em tempo de execucao
     * (as .pcf descomprimidas — as .pcf.gz do misc dao BadAlloc). */
    char *newpath[2] = { "/usr/share/fonts/X11/misc-pcf", "built-ins" };
    XSetFontPath(d, newpath, 2);
    XSync(d, False);
    paths = XGetFontPath(d, &npaths);
    printf("FONTTEST: font path apos XSetFontPath (%d):\n", npaths);
    for (int i = 0; i < npaths; i++)
        printf("FONTTEST:   [%d] %s\n", i, paths[i]);
    fonts = XListFonts(d, "*", 100, &nfonts);
    printf("FONTTEST: XListFonts(\"*\") apos set = %d fontes\n", nfonts);
    for (int i = 0; i < nfonts && i < 20; i++)
        printf("FONTTEST:   fonte[%d] %s\n", i, fonts[i]);
    for (int i = 0; names[i]; i++) {
        XFontStruct *fn = XLoadQueryFont(d, names[i]);
        printf("FONTTEST: apos set: XLoadQueryFont(%s) = %s\n",
               names[i], fn ? "OK" : "FALHOU");
        if (fn) XFreeFont(d, fn);
    }
    XCloseDisplay(d);
    printf("FONTTEST: fim\n");
    return 0;
}
