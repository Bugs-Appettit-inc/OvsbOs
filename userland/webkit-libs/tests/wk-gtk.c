/* wk-gtk.c — smoke test do GTK3 com X (Lia).
 * gtk_init_check + janela 320x200 + alguns ciclos do main loop.
 * Precisa do X no ar (DISPLAY=:0 ou --display :0). Sem display:
 * imprime GTK-NODISPLAY e sai 2 (não é crash, é falta de X).
 * O arquivo de saída é o primeiro argv restante após o
 * gtk_init_check (o shell do ORRA não tem `>`); aceita
 * `--display :0` antes dele (o gtk_init_check consome).
 * Compilado pelo userland/Makefile (base 0x36C00000).
 */
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <gtk/gtk.h>

int main(int argc, char **argv)
{
    /* O X sobe depois dos servicos (xstart/X demoram sob TCG): tenta
     * por ate 60 s antes de declarar falta de display. */
    int inited = 0;
    for (int t = 0; t < 60; t++) {
        if (gtk_init_check(&argc, &argv)) { inited = 1; break; }
        sleep(1);
    }
    if (!inited) {
        printf("GTK-NODISPLAY\n");
        return 2;
    }
    /* Arquivo de saída: primeiro arg restante que não é opção. */
    const char *outfile = NULL;
    for (int i = 1; i < argc; i++) {
        if (argv[i][0] != '-') { outfile = argv[i]; break; }
    }
    if (outfile) {
        if (!freopen(outfile, "w", stdout)) {
            printf("WK-GTK FAIL (freopen %s)\n", outfile);
            return 1;
        }
    }
    printf("GTK-INIT OK gtk=%u.%u.%u\n",
           gtk_get_major_version(), gtk_get_minor_version(), gtk_get_micro_version());
    GtkWidget *w = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(w), "wk-gtk");
    gtk_window_set_default_size(GTK_WINDOW(w), 320, 200);
    GtkWidget *label = gtk_label_new("Ola ORRA GTK");
    gtk_container_add(GTK_CONTAINER(w), label);
    gtk_widget_show_all(w);
    for (int i = 0; i < 20; i++)
        while (gtk_events_pending()) gtk_main_iteration();
    int ww = 0, hh = 0;
    gtk_window_get_size(GTK_WINDOW(w), &ww, &hh);
    printf("GTK-WINDOW %dx%d\n", ww, hh);
    printf((ww >= 100 && hh >= 100) ? "WK-GTK PASS\n" : "WK-GTK FAIL\n");
    return (ww >= 100 && hh >= 100) ? 0 : 1;
}
