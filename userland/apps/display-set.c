// userland/apps/display-set.c — CLI do seletor de resolucao do
// display (Fase 9 item 39).
//
// Uso:
//   display-set --list            lista os modos (640x480..1920x1080)
//   display-set --get             mostra o modo atual do fb + o gravado
//   display-set 1280x800          grava e reinicia o desktop no novo modo
//   display-set 1920 1080         idem (dois args)
//
// Fluxo do modo novo:
//   1. valida contra a lista de modos do item 39;
//   2. D-Bus Properties.Set org.orra.Settings display.resolution
//      (melhor esforco: sem barramento — console, antes do login —
//      so avisa e segue, a copia de sistema abaixo basta);
//   3. escreve a copia de sistema /home/etc/orra-settings (fallback
//      /tmp/orra-settings): e ela que o /bin/xstart le ANTES do login
//      p/ aplicar o modo via ioctl FB_SET_RESOLUTION — a copia do
//      usuario ($HOME/.orra-settings) so existe depois do login e o
//      supervisor nao sabe qual usuario vai logar;
//   4. mata o xdm (pid em /tmp/xdm.pid, escrito pelo xstart): o
//      xstart sai e o init o respawna; o xstart novo aplica o modo
//      gravado e sobe o X nele. Sem pid (desktop parado) so grava e
//      avisa que o modo vale no proximo desktop.
// Troca na hora sem reiniciar esta FORA do item 39: o Xfbdev le o
// tamanho do framebuffer so quando sobe.

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

#include "../dbus/dbus-lite.h"

#define SETTINGS_KEY "display.resolution"
#define SYS_FILE "/home/etc/orra-settings"
#define TMP_FILE "/tmp/orra-settings"
#define XDM_PIDFILE "/tmp/xdm.pid"

// Modos do item 39 (640x480 ate 1920x1080). O driver limita (clamp)
// qualquer pedido acima do teto, mas a interface so oferece estes.
static const int kModes[][2] = {
    {640, 480}, {800, 600}, {1024, 768}, {1280, 800},
    {1366, 768}, {1600, 900}, {1920, 1080},
};
#define N_MODES (sizeof(kModes) / sizeof(kModes[0]))

static int mode_ok(int w, int h) {
    for (size_t i = 0; i < N_MODES; i++)
        if (kModes[i][0] == w && kModes[i][1] == h) return 1;
    return 0;
}

// Le o tamanho atual do fb via FBIOGET_VSCREENINFO (Linux 0x4600,
// 160 bytes: xres@0, yres@4). Devolve 0 ou -1.
static int fb_current(int *w, int *h) {
    int fd = open("/dev/fb0", O_RDONLY);
    if (fd < 0) return -1;
    unsigned char buf[160];
    memset(buf, 0, sizeof(buf));
    int r = ioctl(fd, 0x4600, buf);
    close(fd);
    if (r != 0) return -1;
    unsigned int rw, rh;
    memcpy(&rw, buf, 4);
    memcpy(&rh, buf + 4, 4);
    *w = (int)rw;
    *h = (int)rh;
    return 0;
}

// D-Bus Properties.Set org.orra.Settings display.resolution = "WxH".
// Devolve 0 em sucesso, -1 sem barramento ou com erro.
static int dbus_set(const char *mode) {
    DConn c;
    if (dbus_connect(&c) != 0) return -1;
    DBuf body;
    dbuf_init(&body);
    dbuf_string(&body, "org.orra.Settings");
    dbuf_string(&body, SETTINGS_KEY);
    dbuf_signature(&body, "s");
    dbuf_align(&body, 4);
    dbuf_string(&body, mode);
    DMsg *call = dmsg_new_call(c.next_serial++, "org.orra.Settings",
                               "/org/orra/Settings",
                               "org.freedesktop.DBus.Properties",
                               "Set", "ssv", &body);
    dbuf_free(&body);
    if (!call) {
        dbus_disconnect(&c);
        return -1;
    }
    DMsg *rep = dbus_call(&c, call, 5000);
    dmsg_free(call);
    int ok = rep && rep->type == DBUS_MSG_METHOD_RETURN;
    dmsg_free(rep);
    dbus_disconnect(&c);
    return ok ? 0 : -1;
}

// D-Bus Properties.Get org.orra.Settings display.resolution.
// Devolve 0 e preenche out, ou -1.
static int dbus_get(char *out, size_t out_sz) {
    DConn c;
    if (dbus_connect(&c) != 0) return -1;
    DBuf body;
    dbuf_init(&body);
    dbuf_string(&body, "org.orra.Settings");
    dbuf_string(&body, SETTINGS_KEY);
    DMsg *call = dmsg_new_call(c.next_serial++, "org.orra.Settings",
                               "/org/orra/Settings",
                               "org.freedesktop.DBus.Properties",
                               "Get", "ss", &body);
    dbuf_free(&body);
    if (!call) {
        dbus_disconnect(&c);
        return -1;
    }
    DMsg *rep = dbus_call(&c, call, 5000);
    dmsg_free(call);
    int ok = -1;
    if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
        DCursor cu;
        dcur_init(&cu, rep);
        if (dcur_variant_string(&cu, out, out_sz) == 0) ok = 0;
    }
    dmsg_free(rep);
    dbus_disconnect(&c);
    return ok;
}

// Le o valor da chave num arquivo de configuracoes (uma linha
// `chave=valor`). Devolve 0 e preenche out, ou -1.
static int file_get(const char *path, char *out, size_t out_sz) {
    FILE *f = fopen(path, "r");
    if (!f) return -1;
    char line[512];
    int found = -1;
    size_t klen = strlen(SETTINGS_KEY);
    while (fgets(line, sizeof(line), f)) {
        if (strncmp(line, SETTINGS_KEY, klen) == 0 && line[klen] == '=') {
            char *v = line + klen + 1;
            size_t L = strlen(v);
            while (L > 0 && (v[L - 1] == '\n' || v[L - 1] == '\r'))
                v[--L] = 0;
            snprintf(out, out_sz, "%s", v);
            found = 0;
            break;
        }
    }
    fclose(f);
    return found;
}

// Escreve (ou substitui) a chave num arquivo de configuracoes,
// preservando as outras linhas. Devolve 0 ou -1.
static int file_set(const char *path, const char *mode) {
    char lines[64][512];
    int n = 0;
    int replaced = 0;
    FILE *f = fopen(path, "r");
    if (f) {
        while (n < 64 && fgets(lines[n], sizeof(lines[n]), f)) {
            if (strncmp(lines[n], SETTINGS_KEY, strlen(SETTINGS_KEY)) == 0 &&
                lines[n][strlen(SETTINGS_KEY)] == '=') {
                snprintf(lines[n], sizeof(lines[n]), "%s=%s\n",
                         SETTINGS_KEY, mode);
                replaced = 1;
            }
            n++;
        }
        fclose(f);
    }
    if (!replaced && n < 64) {
        snprintf(lines[n], sizeof(lines[n]), "%s=%s\n", SETTINGS_KEY, mode);
        n++;
    }
    f = fopen(path, "w");
    if (!f) return -1;
    for (int i = 0; i < n; i++) fputs(lines[i], f);
    fclose(f);
    return 0;
}

// Grava a copia de sistema: /home/etc (ext2, sobrevive ao reboot);
// sem /home montado, /tmp (vale ate o reboot — o desktop reinicia
// no mesmo boot). Devolve 0 ou -1.
static int write_system(const char *mode) {
    mkdir("/home/etc", 0755);
    if (file_set(SYS_FILE, mode) == 0) return 0;
    return file_set(TMP_FILE, mode);
}

static long read_pidfile(const char *path) {
    FILE *f = fopen(path, "r");
    if (!f) return 0;
    long pid = 0;
    if (fscanf(f, "%ld", &pid) != 1) pid = 0;
    fclose(f);
    return pid;
}

// Reinicia o desktop: SIGTERM no xdm, ate 3 s; se nao morrer,
// SIGKILL. Devolve 0 (xdm morreu ou nem existia), -1 se o pid
// existe mas nao conseguimos matar.
static int restart_desktop(void) {
    long pid = read_pidfile(XDM_PIDFILE);
    if (pid <= 0) {
        printf("display-set: desktop parado (sem %s) — modo vale no "
               "proximo desktop\n", XDM_PIDFILE);
        return 0;
    }
    if (kill((pid_t)pid, SIGTERM) != 0) {
        if (errno == ESRCH) {
            printf("display-set: xdm %ld ja morreu — modo vale no "
                   "proximo desktop\n", pid);
            return 0;
        }
        fprintf(stderr, "display-set: nao consegui matar o xdm %ld: %s\n",
                pid, strerror(errno));
        return -1;
    }
    for (int i = 0; i < 30; i++) {
        if (kill((pid_t)pid, 0) != 0) {
            printf("display-set: desktop reiniciando no novo modo\n");
            return 0;
        }
        usleep(100000);
    }
    if (kill((pid_t)pid, SIGKILL) != 0 && errno != ESRCH) {
        fprintf(stderr, "display-set: xdm %ld nao morreu: %s\n",
                pid, strerror(errno));
        return -1;
    }
    printf("display-set: desktop reiniciando no novo modo\n");
    return 0;
}

static void usage(void) {
    fprintf(stderr,
            "uso: display-set --list | --get | <LARGURA>x<ALTURA> | "
            "<LARGURA> <ALTURA>\n"
            "  modos: 640x480 800x600 1024x768 1280x800 1366x768 "
            "1600x900 1920x1080\n");
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--list") == 0) {
        int w = 0, h = 0;
        if (fb_current(&w, &h) == 0)
            printf("atual: %dx%d\n", w, h);
        for (size_t i = 0; i < N_MODES; i++)
            printf("%dx%d%s\n", kModes[i][0], kModes[i][1],
                   (w == kModes[i][0] && h == kModes[i][1]) ? " *" : "");
        return 0;
    }
    if (argc == 2 && strcmp(argv[1], "--get") == 0) {
        int w = 0, h = 0;
        if (fb_current(&w, &h) == 0)
            printf("fb atual: %dx%d\n", w, h);
        else
            printf("fb atual: ? (sem /dev/fb0)\n");
        char val[64];
        if (dbus_get(val, sizeof(val)) == 0)
            printf("configurado (D-Bus): %s\n", val);
        else if (file_get(SYS_FILE, val, sizeof(val)) == 0)
            printf("configurado (sistema): %s\n", val);
        else if (file_get(TMP_FILE, val, sizeof(val)) == 0)
            printf("configurado (tmp): %s\n", val);
        else
            printf("configurado: (nenhum — padrao do host)\n");
        return 0;
    }
    int w = 0, h = 0;
    if (argc == 2) {
        if (sscanf(argv[1], "%dx%d", &w, &h) != 2) {
            usage();
            return 2;
        }
    } else if (argc == 3) {
        w = atoi(argv[1]);
        h = atoi(argv[2]);
    } else {
        usage();
        return 2;
    }
    if (!mode_ok(w, h)) {
        fprintf(stderr, "display-set: modo %dx%d fora da lista "
                "(use --list)\n", w, h);
        return 2;
    }
    char mode[32];
    snprintf(mode, sizeof(mode), "%dx%d", w, h);
    if (dbus_set(mode) != 0)
        printf("display-set: aviso: sem barramento D-Bus (a "
               "configuracao fica so na copia de sistema)\n");
    if (write_system(mode) != 0) {
        fprintf(stderr, "display-set: nao consegui gravar a configuracao "
                "(nem %s nem %s)\n", SYS_FILE, TMP_FILE);
        return 1;
    }
    printf("display-set: resolucao %s gravada\n", mode);
    return restart_desktop();
}
