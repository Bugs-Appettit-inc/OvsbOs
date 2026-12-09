// userland/apps/displaytest.c — teste headless do item 39 (Fase 9).
//
// Roda no console com o desktop PARADO (display livre) ou no inicio
// do boot, antes do X subir. Se o X JA estiver no ar, o displaytest
// o mata (SIGKILL no pid de /tmp/xserver.pid) e espera o wrapper
// liberar o display — o xdm respawna o servidor depois; a janela
// entre a liberacao e o novo claim cabe os modesets (milissegundos
// cada). So se o display continuar reivindicado apos ~5 s e que os
// checks de modeset dao SKIP (nao FAIL) — trocar o modo por baixo
// do X e proibido de proposito (ioctl devolve -EBUSY).
// Checks:
//   1. FBIOGET_VSCREENINFO le o tamanho atual (>0).
//   2. modeset p/ 640x480 (se livre): FB_INFO novo = 640x480.
//   3. volta p/ 1280x800: FB_INFO novo = 1280x800.
//   4. clamp: 2560x1440 -> FB_INFO = 1920x1080; volta p/ 1280x800.
//   5. invalido: 0x0 -> -EINVAL (22).
//   6. EBUSY: reivindica o display p/ si mesmo e tenta o modeset
//      -> -EBUSY (16); libera. (Se o X ja e dono, o proprio claim
//      da -EBUSY — mesmo comportamento, outro caminho.)
//   7. D-Bus (se houver barramento): Set/Get/GetAll da chave de
//      teste `displaytest.probe` (nao toca em display.resolution)
//      + persistencia em arquivo.
// Imprime "DISPLAYTEST PASS n/n (SKIP m)" ou "DISPLAYTEST FAIL ..."
// e sai 0/1. A saida vai p/ o serial (o harness le os marcadores).

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>

#include "../dbus/dbus-lite.h"

#define FB_SET_RESOLUTION 0x460B
#define FB_CLAIM_DISPLAY 0x4607
#define FB_RELEASE_DISPLAY 0x4609

static int g_pass = 0, g_fail = 0, g_skip = 0;
static int g_fb = -1;

static void check(const char *name, int ok) {
    printf("DISPLAYTEST %s %s\n", ok ? "PASS" : "FAIL", name);
    fflush(stdout);
    if (ok) g_pass++; else g_fail++;
}

static void skip(const char *name) {
    printf("DISPLAYTEST SKIP %s\n", name);
    fflush(stdout);
    g_skip++;
}

// Le (w, h) via FBIOGET_VSCREENINFO (Linux 0x4600, 160 bytes).
static int fb_get(int *w, int *h) {
    unsigned char buf[160];
    memset(buf, 0, sizeof(buf));
    if (ioctl(g_fb, 0x4600, buf) != 0) return -1;
    unsigned int rw, rh;
    memcpy(&rw, buf, 4);
    memcpy(&rh, buf + 4, 4);
    *w = (int)rw;
    *h = (int)rh;
    return 0;
}

// ioctl FB_SET_RESOLUTION. Devolve 0 ou -errno.
static int fb_set(int w, int h) {
    unsigned int arg[2];
    arg[0] = (unsigned int)w;
    arg[1] = (unsigned int)h;
    if (ioctl(g_fb, FB_SET_RESOLUTION, arg) != 0) return -errno;
    return 0;
}

// Mata o servidor X (pid em /tmp/xserver.pid) p/ liberar o
// display e espera a liberacao (sonda no-op ate ~5 s). O wrapper
// xdm-server e o claimer: quando o X morre ele libera o display
// e sai; o xdm respawna o servidor depois. So mata UMA vez — se
// o display continuar reivindicado (o respawn ja reivindicou),
// devolve -1 e o chamador da SKIP nos modesets.
static int kill_x_server(int w0, int h0) {
    FILE *f = fopen("/tmp/xserver.pid", "r");
    if (!f) return -1;
    int pid = 0;
    if (fscanf(f, "%d", &pid) != 1 || pid <= 0) {
        fclose(f);
        return -1;
    }
    fclose(f);
    printf("DISPLAYTEST: display reivindicado — matando X (pid %d)\n", pid);
    fflush(stdout);
    if (kill(pid, SIGKILL) != 0) return -1;
    for (int i = 0; i < 50; i++) {
        if (fb_set(w0, h0) == 0) return 0;
        usleep(100000);
    }
    return -1;
}

static int dbus_set_probe(DConn *c, const char *val) {
    DBuf body;
    dbuf_init(&body);
    dbuf_string(&body, "org.orra.Settings");
    dbuf_string(&body, "displaytest.probe");
    dbuf_signature(&body, "s");
    dbuf_align(&body, 4);
    dbuf_string(&body, val);
    DMsg *call = dmsg_new_call(c->next_serial++, "org.orra.Settings",
                               "/org/orra/Settings",
                               "org.freedesktop.DBus.Properties",
                               "Set", "ssv", &body);
    dbuf_free(&body);
    if (!call) return -1;
    DMsg *rep = dbus_call(c, call, 5000);
    dmsg_free(call);
    int ok = rep && rep->type == DBUS_MSG_METHOD_RETURN;
    dmsg_free(rep);
    return ok ? 0 : -1;
}

static int dbus_get_probe(DConn *c, char *out, size_t out_sz) {
    DBuf body;
    dbuf_init(&body);
    dbuf_string(&body, "org.orra.Settings");
    dbuf_string(&body, "displaytest.probe");
    DMsg *call = dmsg_new_call(c->next_serial++, "org.orra.Settings",
                               "/org/orra/Settings",
                               "org.freedesktop.DBus.Properties",
                               "Get", "ss", &body);
    dbuf_free(&body);
    if (!call) return -1;
    DMsg *rep = dbus_call(c, call, 5000);
    dmsg_free(call);
    int ok = -1;
    if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
        DCursor cu;
        dcur_init(&cu, rep);
        if (dcur_variant_string(&cu, out, out_sz) == 0) ok = 0;
    }
    dmsg_free(rep);
    return ok;
}

int main(void) {
    printf("DISPLAYTEST: teste do item 39 (resolucao do display)\n");
    fflush(stdout);
    g_fb = open("/dev/fb0", O_RDONLY);
    if (g_fb < 0) {
        printf("DISPLAYTEST FAIL sem /dev/fb0\n");
        return 1;
    }
    int w0 = 0, h0 = 0;
    check("FBIOGET_VSCREENINFO le tamanho atual",
          fb_get(&w0, &h0) == 0 && w0 > 0 && h0 > 0);
    if (w0 > 0 && h0 > 0)
        printf("DISPLAYTEST atual: %dx%d\n", w0, h0);

    // Sonda: o display esta livre? Um modeset no-op no tamanho
    // atual devolve 0 livre, -EBUSY reivindicado. Reivindicado:
    // mata o X uma vez e tenta de novo (o xdm respawna depois).
    int probe = fb_set(w0, h0);
    int free_display = (probe == 0);
    if (probe != 0 && probe != -16)
        printf("DISPLAYTEST sonda: modeset no-op devolveu %d\n", probe);
    if (!free_display && probe == -16 && kill_x_server(w0, h0) == 0) {
        printf("DISPLAYTEST: display livre apos matar o X\n");
        fflush(stdout);
        free_display = 1;
    }

    if (free_display) {
        int w, h;
        check("modeset 640x480",
              fb_set(640, 480) == 0 && fb_get(&w, &h) == 0 &&
              w == 640 && h == 480);
        check("volta 1280x800",
              fb_set(1280, 800) == 0 && fb_get(&w, &h) == 0 &&
              w == 1280 && h == 800);
        check("clamp 2560x1440 -> 1920x1080",
              fb_set(2560, 1440) == 0 && fb_get(&w, &h) == 0 &&
              w == 1920 && h == 1080);
        check("volta do clamp p/ 1280x800",
              fb_set(1280, 800) == 0 && fb_get(&w, &h) == 0 &&
              w == 1280 && h == 800);
        check("0x0 -> -EINVAL", fb_set(0, 0) == -22);
        // EBUSY: reivindica p/ si mesmo e tenta o modeset.
        long r = ioctl(g_fb, FB_CLAIM_DISPLAY, (unsigned long)getpid());
        if (r == 0) {
            check("modeset com display reivindicado -> -EBUSY",
                  fb_set(800, 600) == -16);
            ioctl(g_fb, FB_RELEASE_DISPLAY, 0);
            check("display liberado (modeset volta a funcionar)",
                  fb_set(1280, 800) == 0);
        } else {
            skip("claim p/ teste de EBUSY (rc inesperado)");
        }
    } else {
        skip("modeset 640x480 (display reivindicado)");
        skip("volta 1280x800 (display reivindicado)");
        skip("clamp 2560x1440 -> 1920x1080 (display reivindicado)");
        skip("volta do clamp p/ 1280x800 (display reivindicado)");
        skip("0x0 -> -EINVAL (display reivindicado)");
        // O proprio claim ja prova o EBUSY por outro caminho.
        long r = ioctl(g_fb, FB_CLAIM_DISPLAY, (unsigned long)getpid());
        check("claim com X dono -> -EBUSY", r != 0 && errno == 16);
    }

    // D-Bus: so com barramento (sessao logada).
    DConn c;
    if (dbus_connect(&c) != 0) {
        skip("D-Bus Set/Get (sem barramento)");
        skip("D-Bus GetAll (sem barramento)");
        skip("persistencia em arquivo (sem barramento)");
    } else {
        check("D-Bus Set displaytest.probe",
              dbus_set_probe(&c, "1024x768") == 0);
        char val[256] = {0};
        check("D-Bus Get displaytest.probe",
              dbus_get_probe(&c, val, sizeof(val)) == 0 &&
              strcmp(val, "1024x768") == 0);
        // GetAll contem a chave.
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, "org.orra.Settings");
        DMsg *call = dmsg_new_call(c.next_serial++, "org.orra.Settings",
                                   "/org/orra/Settings",
                                   "org.freedesktop.DBus.Properties",
                                   "GetAll", "s", &body);
        dbuf_free(&body);
        DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char keys[16][64], vals[16][256];
            int n = dcur_dict_string(&cu, keys, vals, 16);
            for (int i = 0; i < n; i++)
                if (strcmp(keys[i], "displaytest.probe") == 0 &&
                    strcmp(vals[i], "1024x768") == 0)
                    good = 1;
        }
        check("D-Bus GetAll tem displaytest.probe", good);
        dmsg_free(rep);
        dbus_disconnect(&c);
        FILE *f = fopen("/home/etc/orra-settings", "r");
        if (!f) f = fopen("/tmp/orra-settings", "r");
        if (!f) {
            const char *home = getenv("HOME");
            if (home) {
                char p[192];
                snprintf(p, sizeof(p), "%s/.orra-settings", home);
                f = fopen(p, "r");
            }
        }
        int found = 0;
        if (f) {
            char line[512];
            while (fgets(line, sizeof(line), f))
                if (strstr(line, "displaytest.probe=1024x768")) found = 1;
            fclose(f);
        }
        check("settings persistido em arquivo", found);
    }

    close(g_fb);
    printf("DISPLAYTEST %s %d/%d (SKIP %d)\n",
           g_fail ? "FAIL" : "PASS", g_pass, g_pass + g_fail, g_skip);
    fflush(stdout);
    // Resultado em arquivo (o harness le no host via debugfs, como
    // o logintest): /home sobrevive ao reboot, /tmp vale no boot.
    FILE *rf = fopen("/home/displaytest-result.txt", "w");
    if (!rf) rf = fopen("/tmp/displaytest-result.txt", "w");
    if (rf) {
        fprintf(rf, "DISPLAYTEST %s %d/%d (SKIP %d)\n",
                g_fail ? "FAIL" : "PASS", g_pass, g_pass + g_fail, g_skip);
        fclose(rf);
    }
    return g_fail ? 1 : 0;
}
