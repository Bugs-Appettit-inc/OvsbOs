// OvsbOS ORRA - ola, programa de exemplo do pacote `ola`
// (Fase 8 item 22).
//
// NAO e um programa do /bin: e o payload do pacote de exemplo
// `ola-1.0.orra` — o harness o empacota com tools/mkpkg.py e o
// `pkg install ola` o deixa em /home/bin/ola (com o dado em
// /home/share/ola.txt). Imprime a saudacao e o conteudo do
// arquivo de dados, p/ o pkgtest provar que binario + dados foram
// instalados. O nome e `ola` (e nao `hello`) porque o /bin/hello
// do initramfs ja existe e sombrearia o programa instalado no PATH.
//
// Base 0x35E00000 (livre: pkgtest 0x35C00000, egl-test 0x36000000).
// Compilado como o mixer (ver userland/Makefile).

#include <stdio.h>

int main(int argc, char **argv) {
    printf("Ola do pacote ORRA! (ola 1.0, argv0=%s)\n",
           argc > 0 ? argv[0] : "?");
    FILE *f = fopen("/home/share/ola.txt", "r");
    if (f) {
        char buf[128];
        if (fgets(buf, sizeof(buf), f)) printf("share: %s", buf);
        fclose(f);
    } else {
        printf("share: sem /home/share/ola.txt\n");
    }
    return 0;
}
