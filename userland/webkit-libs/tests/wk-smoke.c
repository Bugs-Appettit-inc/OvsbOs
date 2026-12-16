/* wk-smoke.c — smoke test headless das libs WebKitGTK (Lia).
 * Testa sem X: glib, cairo+pango, gdk-pixbuf, sqlite3, icu, jpeg,
 * webp, xslt, gcrypt, libsoup (criação da sessão) e epoxy (link).
 * Imprime "SECAO OK/FAIL" por seção e sai 0 só se tudo passar.
 * Compilado pelo userland/Makefile (base 0x36A00000).
 */
#define U_STATIC_IMPLEMENTATION
#include <stdio.h>
#include <string.h>
#include <glib.h>
#include <cairo.h>
#include <pango/pangocairo.h>
#include <gdk-pixbuf/gdk-pixbuf.h>
#include <sqlite3.h>
#include <unicode/utypes.h>
#include <unicode/uclean.h>
#include <unicode/ucal.h>
#include <jpeglib.h>
#include <webp/encode.h>
#include <webp/demux.h>
#include <libxml/parser.h>
#include <libxslt/xslt.h>
#include <libxslt/xsltconfig.h>
#include <libxslt/transform.h>
#include <gcrypt.h>
#include <libsoup/soup.h>
#include <epoxy/gl.h>
#include <epoxy/egl.h>

static int fails = 0;
#define CHECK(name, cond) do { \
    printf("%s %s\n", (cond) ? "OK  " : "FAIL", name); \
    if (!(cond)) fails++; \
} while (0)

/* Saída: stdout; com argv[1], vai p/ o arquivo (o shell do ORRA não
 * tem redirecionamento `>`): o harness lê o arquivo via debugfs. */
int main(int argc, char **argv)
{
    if (argc > 1) {
        if (!freopen(argv[1], "w", stdout)) {
            printf("WK-SMOKE FAIL (freopen %s)\n", argv[1]);
            return 1;
        }
    }
    /* glib */
    {
        GHashTable *h = g_hash_table_new(g_str_hash, g_str_equal);
        g_hash_table_insert(h, (gpointer)"chave", (gpointer)"valor");
        CHECK("glib", g_strcmp0((const char *)g_hash_table_lookup(h, "chave"), "valor") == 0
              && g_strcmp0(glib_check_version(2, 56, 0), NULL) == 0);
        g_hash_table_destroy(h);
        printf("  glib %u.%u.%u\n", glib_major_version, glib_minor_version, glib_micro_version);
    }
    /* cairo + pango: desenha texto num surface em memória e conta pixels */
    {
        cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 200, 100);
        cairo_t *cr = cairo_create(s);
        cairo_set_source_rgb(cr, 1, 1, 1);
        cairo_paint(cr);
        cairo_set_source_rgb(cr, 0, 0, 0);
        PangoLayout *l = pango_cairo_create_layout(cr);
        pango_layout_set_text(l, "Hello ORRA", -1);
        PangoFontDescription *fd = pango_font_description_from_string("Sans 20");
        pango_layout_set_font_description(l, fd);
        pango_cairo_show_layout(cr, l);
        unsigned char *data = cairo_image_surface_get_data(s);
        int stride = cairo_image_surface_get_stride(s), n = 0;
        for (int y = 0; y < 100; y++)
            for (int x = 0; x < 200; x++)
                if (data[y * stride + x * 4 + 0] != 0xFF) n++;
        CHECK("cairo+pango", n > 100);
        printf("  cairo %s pango %s pixels-pretos=%d\n",
               cairo_version_string(), pango_version_string(), n);
        pango_font_description_free(fd);
        g_object_unref(l);
        cairo_destroy(cr);
        cairo_surface_destroy(s);
    }
    /* gdk-pixbuf: cria pixbuf, salva PNG em memória */
    {
        GdkPixbuf *p = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 16, 16);
        gdk_pixbuf_fill(p, 0xFF0000FF);
        gchar *buf = NULL; gsize len = 0; GError *err = NULL;
        gboolean ok = gdk_pixbuf_save_to_buffer(p, &buf, &len, "png", &err, NULL);
        CHECK("gdk-pixbuf", ok && len > 50 && buf[1] == 'P' && buf[2] == 'N' && buf[3] == 'G');
        printf("  gdk-pixbuf png-bytes=%lu\n", (unsigned long)len);
        g_free(buf);
        g_object_unref(p);
    }
    /* sqlite3: :memory:, insert + select */
    {
        sqlite3 *db = NULL;
        int rc = sqlite3_open(":memory:", &db);
        sqlite3_exec(db, "CREATE TABLE t(a); INSERT INTO t VALUES(42);", NULL, NULL, NULL);
        sqlite3_stmt *st = NULL;
        sqlite3_prepare_v2(db, "SELECT a FROM t", -1, &st, NULL);
        rc = sqlite3_step(st);
        int v = (rc == SQLITE_ROW) ? sqlite3_column_int(st, 0) : -1;
        CHECK("sqlite3", v == 42);
        printf("  sqlite3 %s\n", sqlite3_libversion());
        sqlite3_finalize(st);
        sqlite3_close(db);
    }
    /* icu: inicializa e formata uma data */
    {
        UErrorCode ec = U_ZERO_ERROR;
        u_init(&ec);
        UCalendar *cal = ucal_open(NULL, 0, "pt_BR", UCAL_DEFAULT, &ec);
        CHECK("icu", U_SUCCESS(ec) && cal != NULL);
        printf("  icu %s\n", U_ICU_VERSION);
        if (cal) ucal_close(cal);
    }
    /* jpeg: comprime 8x8 p/ memória */
    {
        struct jpeg_compress_struct c;
        struct jpeg_error_mgr e;
        unsigned char out[4096], *row[8];
        unsigned char img[8 * 8 * 3];
        memset(img, 0x80, sizeof img);
        c.err = jpeg_std_error(&e);
        jpeg_create_compress(&c);
        unsigned char *dst = out; unsigned long dstlen = sizeof out;
        jpeg_mem_dest(&c, &dst, &dstlen);
        c.image_width = 8; c.image_height = 8;
        c.input_components = 3; c.in_color_space = JCS_RGB;
        jpeg_set_defaults(&c);
        jpeg_start_compress(&c, TRUE);
        for (int y = 0; y < 8; y++) { row[y] = img + y * 8 * 3; jpeg_write_scanlines(&c, row + y, 1); }
        jpeg_finish_compress(&c);
        CHECK("jpeg", dstlen > 50 && out[0] == 0xFF && out[1] == 0xD8);
        printf("  jpeg bytes=%lu\n", dstlen);
        jpeg_destroy_compress(&c);
    }
    /* webp: encode + demux de 8x8 */
    {
        uint8_t img[8 * 8 * 4];
        memset(img, 0x40, sizeof img);
        uint8_t *out = NULL;
        size_t n = WebPEncodeRGBA(img, 8, 8, 8 * 4, 90, &out);
        WebPData d = { out, n };
        WebPDemuxer *dm = WebPDemux(&d);
        CHECK("webp", n > 20 && dm != NULL && WebPDemuxGetI(dm, WEBP_FF_CANVAS_WIDTH) == 8);
        printf("  webp bytes=%lu\n", (unsigned long)n);
        if (dm) WebPDemuxDelete(dm);
        WebPFree(out);
    }
    /* xslt + gcrypt */
    {
        xmlInitParser();
        xsltInit();
        const char *v = xsltEngineVersion;
        gcry_check_version(NULL);
        CHECK("xslt+gcrypt", v != NULL && gcry_control(GCRYCTL_INITIALIZATION_FINISHED, 0) == 0);
        printf("  xslt %s gcrypt %s\n", v, gcry_check_version(NULL));
        xsltCleanupGlobals();
        xmlCleanupParser();
    }
    /* libsoup: cria sessão (sem rede — a rede é testada no wk-soup) */
    {
        SoupSession *s = soup_session_new();
        CHECK("libsoup", s != NULL);
        printf("  libsoup %u.%u.%u\n", soup_get_major_version(), soup_get_minor_version(), soup_get_micro_version());
        if (s) g_object_unref(s);
    }
    /* epoxy: link (epoxy_has_egl resolve via dlopen em runtime; sem
     * .so no initramfs ela retorna false — esperado aqui) */
    {
        int has_egl = epoxy_has_egl();
        printf("  epoxy has_egl=%d (0 esperado: sem libEGL.so no initramfs)\n", has_egl);
        CHECK("epoxy-link", 1);
    }

    printf(fails ? "WK-SMOKE FAIL (%d)\n" : "WK-SMOKE PASS\n", fails);
    return fails ? 1 : 0;
}
