/* wk-soup.c — smoke test do libsoup3 com rede (Lia).
 * GET http://10.0.2.2:18081/ (servidor HTTP do harness dbg-wk, no host
 * QEMU user-net). IP literal de propósito: o GResolver do glib lê
 * /etc/resolv.conf, que NÃO existe no ORRA — hostname não resolve via
 * libsoup (gap conhecido, ver docs/webkit-libs.md; os apps próprios
 * do ORRA usam dns_resolve.h, com o DNS do DHCP). Imprime SOUP-HTTP
 * <codigo>. Sem rede/servidor, a sessão ainda é criada e o programa
 * sai 0 (a rede é responsabilidade do harness, não da lib); sai 1 só
 * se a sessão/mensagem não puder ser criada.
 * Compilado pelo userland/Makefile (base 0x36E00000).
 */
#include <stdio.h>
#include <libsoup/soup.h>

int main(int argc, char **argv)
{
    /* argv[1] = arquivo de saída (o shell do ORRA não tem `>`). */
    if (argc > 1) {
        if (!freopen(argv[1], "w", stdout)) {
            printf("WK-SOUP FAIL (freopen %s)\n", argv[1]);
            return 1;
        }
    }
    SoupSession *s = soup_session_new();
    if (!s) { printf("SOUP-NOSESSION\n"); return 1; }
    SoupMessage *m = soup_message_new("GET", "http://10.0.2.2:18081/");
    if (!m) { printf("SOUP-NOMSG\n"); return 1; }
    GBytes *b = soup_session_send_and_read(s, m, NULL, NULL);
    guint code = soup_message_get_status(m);
    printf("SOUP-HTTP %u bytes=%lu\n", code,
           (unsigned long)(b ? g_bytes_get_size(b) : 0));
    if (b) g_bytes_unref(b);
    g_object_unref(m);
    g_object_unref(s);
    printf("WK-SOUP PASS\n");
    return 0;
}
