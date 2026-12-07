// userland/apps/dbus-send.c — cliente D-Bus de linha de comando
// (Fase 8 item 31).
//
// Uso: dbus-send DESTINO CAMINHO INTERFACE.METODO [ARGS...]
//   s: texto        string
//   u: 123          uint32
//   i: -5           int32
//   b: 0|1          booleano
//   o: /caminho     object path
//   as: a,b,c       array de strings (vazio = array vazio)
//   a{sv}:          dict vazio (so vazio — dict com conteudo nao cabe
//                   na linha de comando sem um parser maior)
//   vs: texto       variante contendo string
//
// Exemplos:
//   dbus-send org.freedesktop.Notifications /org/freedesktop/Notifications \
//       org.freedesktop.Notifications.Notify \
//       s:teste u:0 s: s:"Ola ORRA" s:"notificacao" as: a{sv}: i:5000
//   dbus-send org.orra.Settings /org/orra/Settings \
//       org.freedesktop.DBus.Properties.Set \
//       s:org.orra.Settings s:wallpaper vs:/wallpaper.png
//   dbus-send org.freedesktop.ScreenSaver /org/freedesktop/ScreenSaver \
//       org.freedesktop.ScreenSaver.Lock
//
// Imprime o reply (um valor por linha) ou o erro. So barramento de
// sessao (sem --system: nao ha system bus no ORRA).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../dbus/dbus-lite.h"

static void usage(void) {
    fprintf(stderr,
            "uso: dbus-send DESTINO CAMINHO INTERFACE.METODO [ARGS...]\n"
            "  tipos: s: u: i: b: o: as: a{sv}: vs:\n");
}

// Decodifica o corpo do reply pela assinatura e imprime.
static void print_reply(DMsg *m) {
    if (m->type == DBUS_MSG_ERROR) {
        DCursor cu;
        dcur_init(&cu, m);
        char msg[256] = {0};
        dcur_string(&cu, msg, sizeof(msg));
        printf("error: %s: %s\n",
               m->error_name ? m->error_name : "(sem nome)", msg);
        fflush(stdout);
        return;
    }
    const char *sig = m->signature ? m->signature : "";
    DCursor cu;
    dcur_init(&cu, m);
    int idx = 0;
    for (const char *p = sig; *p; p++) {
        printf("reply[%d]: ", idx++);
        switch (*p) {
        case 's':
        case 'o': {
            char v[512];
            if (dcur_string(&cu, v, sizeof(v))) { printf("?\n"); break; }
            printf("%s\n", v);
            break;
        }
        case 'u': {
            uint32_t v;
            if (dcur_u32(&cu, &v)) { printf("?\n"); break; }
            printf("%u\n", v);
            break;
        }
        case 'i': {
            int32_t v;
            if (dcur_i32(&cu, &v)) { printf("?\n"); break; }
            printf("%d\n", v);
            break;
        }
        case 'b': {
            int v;
            if (dcur_bool(&cu, &v)) { printf("?\n"); break; }
            printf("%s\n", v ? "true" : "false");
            break;
        }
        case 'v': {
            char v[512];
            if (dcur_variant_string(&cu, v, sizeof(v))) {
                uint32_t u;
                // Tenta variante u32 (o cursor ja consumiu a
                // assinatura — nao da p/ voltar; erro honesto).
                (void)u;
                printf("? (variante nao-string)\n");
                break;
            }
            printf("%s\n", v);
            break;
        }
        case 'a': {
            if (p[1] == 's') {
                char arr[16][64];
                int n = dcur_array_string(&cu, arr, 16);
                if (n < 0) { printf("?\n"); break; }
                printf("[");
                for (int i = 0; i < n; i++)
                    printf("%s%s", i ? ", " : "", arr[i]);
                printf("]\n");
                p++; // consome o 's' do "as"
            } else if (p[1] == '{') {
                // a{sv}: dict com valores string.
                char keys[16][64], vals[16][256];
                int n = dcur_dict_string(&cu, keys, vals, 16);
                if (n < 0) { printf("?\n"); break; }
                printf("{");
                for (int i = 0; i < n; i++)
                    printf("%s%s=%s", i ? ", " : "", keys[i], vals[i]);
                printf("}\n");
                p += 4; // consome "{sv}"
            } else {
                printf("? (array nao suportado)\n");
            }
            break;
        }
        default:
            printf("? (tipo %c)\n", *p);
            break;
        }
        fflush(stdout);
    }
    if (idx == 0) printf("reply: (vazio)\n");
    fflush(stdout);
}

int main(int argc, char **argv) {
    if (argc < 4) {
        usage();
        return 2;
    }
    const char *dest = argv[1];
    const char *path = argv[2];
    const char *method = argv[3];
    // Separa INTERFACE.METODO no ultimo ponto.
    const char *dot = strrchr(method, '.');
    if (!dot || dot == method || !dot[1]) {
        fprintf(stderr, "dbus-send: metodo precisa ser INTERFACE.METODO\n");
        return 2;
    }
    char iface[128];
    size_t il = (size_t)(dot - method);
    if (il >= sizeof(iface)) return 2;
    memcpy(iface, method, il);
    iface[il] = 0;
    const char *member = dot + 1;

    DConn c;
    if (dbus_connect(&c) != 0) {
        fprintf(stderr, "dbus-send: sem barramento\n");
        return 1;
    }
    DBuf body;
    dbuf_init(&body);
    char sig[64];
    size_t sl = 0;
    sig[0] = 0;
    int bad = 0;
    for (int i = 4; i < argc && !bad; i++) {
        const char *a = argv[i];
        if (strncmp(a, "s:", 2) == 0) {
            if (sl + 1 >= sizeof(sig) || dbuf_string(&body, a + 2)) bad = 1;
            else sig[sl++] = 's';
        } else if (strncmp(a, "u:", 2) == 0) {
            if (sl + 1 >= sizeof(sig) ||
                dbuf_u32(&body, (uint32_t)strtoul(a + 2, NULL, 0)))
                bad = 1;
            else sig[sl++] = 'u';
        } else if (strncmp(a, "i:", 2) == 0) {
            if (sl + 1 >= sizeof(sig) ||
                dbuf_i32(&body, (int32_t)strtol(a + 2, NULL, 0)))
                bad = 1;
            else sig[sl++] = 'i';
        } else if (strncmp(a, "b:", 2) == 0) {
            if (sl + 1 >= sizeof(sig) ||
                dbuf_bool(&body, atoi(a + 2) != 0))
                bad = 1;
            else sig[sl++] = 'b';
        } else if (strncmp(a, "o:", 2) == 0) {
            if (sl + 1 >= sizeof(sig) || dbuf_string(&body, a + 2)) bad = 1;
            else sig[sl++] = 'o';
        } else if (strncmp(a, "as:", 3) == 0) {
            if (sl + 2 >= sizeof(sig)) { bad = 1; break; }
            sig[sl++] = 'a';
            sig[sl++] = 's';
            size_t pos;
            if (dbuf_array_len_placeholder(&body, &pos)) { bad = 1; break; }
            const char *v = a + 3;
            if (*v) {
                char tmp[512];
                snprintf(tmp, sizeof(tmp), "%s", v);
                char *save = NULL;
                for (char *t = strtok_r(tmp, ",", &save); t;
                     t = strtok_r(NULL, ",", &save)) {
                    if (dbuf_string(&body, t)) { bad = 1; break; }
                }
            }
            dbuf_array_len_fill(&body, pos);
        } else if (strcmp(a, "a{sv}:") == 0) {
            if (sl + 5 >= sizeof(sig)) { bad = 1; break; }
            memcpy(sig + sl, "a{sv}", 5);
            sl += 5;
            size_t pos;
            if (dbuf_array_len_placeholder(&body, &pos)) bad = 1;
            else dbuf_array_len_fill(&body, pos);
        } else if (strncmp(a, "vs:", 3) == 0) {
            if (sl + 1 >= sizeof(sig)) { bad = 1; break; }
            sig[sl++] = 'v';
            if (dbuf_signature(&body, "s") ||
                dbuf_align(&body, 4) ||
                dbuf_string(&body, a + 3))
                bad = 1;
        } else {
            fprintf(stderr, "dbus-send: arg desconhecido '%s'\n", a);
            bad = 1;
        }
    }
    sig[sl] = 0;
    if (bad) {
        dbuf_free(&body);
        dbus_disconnect(&c);
        return 2;
    }
    DMsg *call = dmsg_new_call(c.next_serial++, dest, path, iface, member,
                               sig, &body);
    dbuf_free(&body);
    if (!call) {
        dbus_disconnect(&c);
        return 1;
    }
    DMsg *rep = dbus_call(&c, call, 5000);
    dmsg_free(call);
    if (!rep) {
        printf("error: timeout (sem reply em 5 s)\n");
        dbus_disconnect(&c);
        return 1;
    }
    print_reply(rep);
    int rc = rep->type == DBUS_MSG_ERROR ? 1 : 0;
    dmsg_free(rep);
    dbus_disconnect(&c);
    return rc;
}
