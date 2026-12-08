// userland/apps/settingsd.c — servico de configuracoes do desktop
// (Fase 8 item 31).
//
// Dono do nome org.orra.Settings, objeto /org/orra/Settings.
// Interface org.freedesktop.DBus.Properties (Get/Set/GetAll) sobre
// a interface org.orra.Settings — o padrao que clientes D-Bus de
// verdade usam p/ configuracao. Valores: so strings (variante "s").
//
// Persistencia: $HOME/.orra-settings quando o HOME e uma home de
// usuario (Fase 8 item 23 — cada usuario tem as suas configuracoes),
// senao o legado /home/etc/orra-settings (ext2, sobrevive ao
// reboot) e, em ultimo caso, /tmp/orra-settings (tmpfs) — o mesmo
// padrao de fallback do overlay de shadow do item 30 (passwd).
// Formato: uma linha `chave=valor` por configuracao.
//
// Emite o sinal PropertiesChanged a cada Set. Sem chaves predefinidas
// — qualquer chave string vale (o desktop usa `wallpaper`, e o
// usuario pode guardar outras via dbus-send).
//
// Sem interface de rede nem senha: o barramento de sessao e local e
// so processos do desktop falam com ele.

#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "../dbus/dbus-lite.h"

#define SETTINGS_IFACE "org.orra.Settings"
#define SETTINGS_PATH "/org/orra/Settings"
#define MAX_KEYS 64
#define KEY_LEN 64
#define VAL_LEN 256

static struct {
    char key[KEY_LEN];
    char val[VAL_LEN];
} g_store[MAX_KEYS];
static int g_n = 0;
static DConn g_conn;
static uint32_t g_serial = 1;

static char g_user_path[160];

static const char *store_path(void) {
    // Home do usuario primeiro (Fase 8 item 23): o $HOME vem do
    // env da sessao e o settingsd roda como o usuario logado, entao
    // o arquivo nasce com o dono certo.
    const char *home = getenv("HOME");
    if (home && strncmp(home, "/home/", 6) == 0) {
        snprintf(g_user_path, sizeof(g_user_path), "%s/.orra-settings",
                 home);
        FILE *f = fopen(g_user_path, "r");
        if (f) {
            fclose(f);
            return g_user_path;
        }
        // Nao existe ainda: tenta criar (a home e do usuario).
        f = fopen(g_user_path, "w");
        if (f) {
            fclose(f);
            return g_user_path;
        }
    }
    // Tenta o persistente primeiro (o /home pode nao estar montado
    // — nesse caso o fopen falha e cai p/ o /tmp).
    mkdir("/home/etc", 0755);
    FILE *f = fopen("/home/etc/orra-settings", "r");
    if (f) {
        fclose(f);
        return "/home/etc/orra-settings";
    }
    return "/tmp/orra-settings";
}

static const char *store_path_save(void) {
    const char *home = getenv("HOME");
    if (home && strncmp(home, "/home/", 6) == 0) {
        snprintf(g_user_path, sizeof(g_user_path), "%s/.orra-settings",
                 home);
        FILE *f = fopen(g_user_path, "w");
        if (f) {
            fclose(f);
            return g_user_path;
        }
    }
    mkdir("/home/etc", 0755);
    FILE *f = fopen("/home/etc/orra-settings", "w");
    if (f) {
        fclose(f);
        return "/home/etc/orra-settings";
    }
    return "/tmp/orra-settings";
}

static void store_load(void) {
    const char *path = store_path();
    FILE *f = fopen(path, "r");
    if (!f) {
        printf("SETTINGSD: sem arquivo (%s), comecando vazio\n", path);
        fflush(stdout);
        return;
    }
    char line[KEY_LEN + VAL_LEN + 2];
    while (fgets(line, sizeof(line), f)) {
        char *eq = strchr(line, '=');
        if (!eq) continue;
        *eq = 0;
        char *val = eq + 1;
        size_t L = strlen(val);
        while (L > 0 && (val[L - 1] == '\n' || val[L - 1] == '\r'))
            val[--L] = 0;
        if (g_n >= MAX_KEYS) break;
        snprintf(g_store[g_n].key, KEY_LEN, "%s", line);
        snprintf(g_store[g_n].val, VAL_LEN, "%s", val);
        g_n++;
    }
    fclose(f);
    printf("SETTINGSD: %d chaves de %s\n", g_n, path);
    fflush(stdout);
}

static void store_save(void) {
    const char *path = store_path_save();
    FILE *f = fopen(path, "w");
    if (!f) {
        printf("SETTINGSD: nao consegui salvar em %s\n", path);
        fflush(stdout);
        return;
    }
    for (int i = 0; i < g_n; i++)
        fprintf(f, "%s=%s\n", g_store[i].key, g_store[i].val);
    fclose(f);
}

static const char *store_get(const char *key) {
    for (int i = 0; i < g_n; i++)
        if (strcmp(g_store[i].key, key) == 0) return g_store[i].val;
    return NULL;
}

static void store_set(const char *key, const char *val) {
    for (int i = 0; i < g_n; i++) {
        if (strcmp(g_store[i].key, key) == 0) {
            snprintf(g_store[i].val, VAL_LEN, "%s", val);
            store_save();
            return;
        }
    }
    if (g_n >= MAX_KEYS) return;
    snprintf(g_store[g_n].key, KEY_LEN, "%s", key);
    snprintf(g_store[g_n].val, VAL_LEN, "%s", val);
    g_n++;
    store_save();
}

// --- respostas ---

static void send_error(DMsg *call, const char *name, const char *msg) {
    DMsg *e = dmsg_new_error(g_serial++, call->serial, call->sender,
                             name, msg);
    if (!e) return;
    dbus_send(&g_conn, e);
    dmsg_free(e);
}

static void send_return(DMsg *call, const char *sig, DBuf *body) {
    DMsg *r = dmsg_new_return(g_serial++, call->serial, call->sender,
                              sig, body);
    if (!r) return;
    dbus_send(&g_conn, r);
    dmsg_free(r);
}

static void emit_properties_changed(const char *prop, const char *val) {
    DBuf body;
    dbuf_init(&body);
    dbuf_string(&body, SETTINGS_IFACE);
    // a{sv} com 1 entrada: { prop: variant(s) val }.
    size_t pos;
    dbuf_array_len_placeholder(&body, &pos);
    dbuf_align(&body, 8);
    dbuf_string(&body, prop);
    dbuf_signature(&body, "s");
    dbuf_align(&body, 4);
    dbuf_string(&body, val);
    dbuf_array_len_fill(&body, pos);
    // as vazio (propriedades invalidadas).
    size_t pos2;
    dbuf_array_len_placeholder(&body, &pos2);
    dbuf_array_len_fill(&body, pos2);
    DMsg *s = dmsg_new_signal(g_serial++, SETTINGS_PATH,
                              "org.freedesktop.DBus.Properties",
                              "PropertiesChanged", "sa{sv}as", &body);
    dbuf_free(&body);
    if (!s) return;
    dbus_send(&g_conn, s);
    dmsg_free(s);
}

static const char *kIntrospectXml =
    "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\"\n"
    " \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n"
    "<node>\n"
    "  <interface name=\"org.freedesktop.DBus.Properties\">\n"
    "    <method name=\"Get\">\n"
    "      <arg name=\"interface\" type=\"s\" direction=\"in\"/>\n"
    "      <arg name=\"property\" type=\"s\" direction=\"in\"/>\n"
    "      <arg name=\"value\" type=\"v\" direction=\"out\"/>\n"
    "    </method>\n"
    "    <method name=\"Set\">\n"
    "      <arg name=\"interface\" type=\"s\" direction=\"in\"/>\n"
    "      <arg name=\"property\" type=\"s\" direction=\"in\"/>\n"
    "      <arg name=\"value\" type=\"v\" direction=\"in\"/>\n"
    "    </method>\n"
    "    <method name=\"GetAll\">\n"
    "      <arg name=\"interface\" type=\"s\" direction=\"in\"/>\n"
    "      <arg name=\"props\" type=\"a{sv}\" direction=\"out\"/>\n"
    "    </method>\n"
    "    <signal name=\"PropertiesChanged\">\n"
    "      <arg name=\"interface\" type=\"s\"/>\n"
    "      <arg name=\"changed\" type=\"a{sv}\"/>\n"
    "      <arg name=\"invalidated\" type=\"as\"/>\n"
    "    </signal>\n"
    "  </interface>\n"
    "  <interface name=\"org.freedesktop.DBus.Introspectable\">\n"
    "    <method name=\"Introspect\">\n"
    "      <arg name=\"xml\" type=\"s\" direction=\"out\"/>\n"
    "    </method>\n"
    "  </interface>\n"
    "  <interface name=\"org.freedesktop.DBus.Peer\">\n"
    "    <method name=\"Ping\"/>\n"
    "  </interface>\n"
    "</node>\n";

static void handle_call(DMsg *m) {
    if (strcmp(m->path, SETTINGS_PATH) != 0) {
        send_error(m, "org.freedesktop.DBus.Error.UnknownObject",
                   "objeto desconhecido");
        return;
    }
    const char *member = m->member ? m->member : "";
    const char *iface = m->iface ? m->iface : "";
    DCursor cu;
    dcur_init(&cu, m);
    if (strcmp(iface, "org.freedesktop.DBus.Peer") == 0 &&
        strcmp(member, "Ping") == 0) {
        DBuf body;
        dbuf_init(&body);
        send_return(m, "", &body);
        dbuf_free(&body);
        return;
    }
    if (strcmp(iface, "org.freedesktop.DBus.Introspectable") == 0 &&
        strcmp(member, "Introspect") == 0) {
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, kIntrospectXml);
        send_return(m, "s", &body);
        dbuf_free(&body);
        return;
    }
    if (strcmp(iface, "org.freedesktop.DBus.Properties") != 0) {
        send_error(m, "org.freedesktop.DBus.Error.UnknownMethod",
                   "interface desconhecida neste objeto");
        return;
    }
    if (strcmp(member, "Get") == 0) {
        char ifn[128], prop[KEY_LEN];
        if (dcur_string(&cu, ifn, sizeof(ifn)) ||
            dcur_string(&cu, prop, sizeof(prop))) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "Get espera (s, s)");
            return;
        }
        if (strcmp(ifn, SETTINGS_IFACE) != 0) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "interface desconhecida");
            return;
        }
        const char *val = store_get(prop);
        if (!val) {
            send_error(m, "org.freedesktop.DBus.Error.UnknownProperty",
                       "propriedade inexistente");
            return;
        }
        DBuf body;
        dbuf_init(&body);
        dbuf_signature(&body, "s");
        dbuf_align(&body, 4);
        dbuf_string(&body, val);
        send_return(m, "v", &body);
        dbuf_free(&body);
        return;
    }
    if (strcmp(member, "Set") == 0) {
        char ifn[128], prop[KEY_LEN], val[VAL_LEN];
        if (dcur_string(&cu, ifn, sizeof(ifn)) ||
            dcur_string(&cu, prop, sizeof(prop))) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "Set espera (s, s, v)");
            return;
        }
        if (strcmp(ifn, SETTINGS_IFACE) != 0) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "interface desconhecida");
            return;
        }
        if (dcur_variant_string(&cu, val, sizeof(val)) != 0) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "Set so aceita variante com string");
            return;
        }
        store_set(prop, val);
        printf("SETTINGSD: %s = %s\n", prop, val);
        fflush(stdout);
        emit_properties_changed(prop, val);
        DBuf body;
        dbuf_init(&body);
        send_return(m, "", &body);
        dbuf_free(&body);
        return;
    }
    if (strcmp(member, "GetAll") == 0) {
        char ifn[128];
        if (dcur_string(&cu, ifn, sizeof(ifn))) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "GetAll espera (s)");
            return;
        }
        if (strcmp(ifn, SETTINGS_IFACE) != 0) {
            send_error(m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "interface desconhecida");
            return;
        }
        DBuf body;
        dbuf_init(&body);
        size_t pos;
        dbuf_array_len_placeholder(&body, &pos);
        for (int i = 0; i < g_n; i++) {
            dbuf_align(&body, 8);
            dbuf_string(&body, g_store[i].key);
            dbuf_signature(&body, "s");
            dbuf_align(&body, 4);
            dbuf_string(&body, g_store[i].val);
        }
        dbuf_array_len_fill(&body, pos);
        send_return(m, "a{sv}", &body);
        dbuf_free(&body);
        return;
    }
    send_error(m, "org.freedesktop.DBus.Error.UnknownMethod",
               "metodo desconhecido em Properties");
}

int main(void) {
    printf("SETTINGSD: servico de configuracoes (item 31)\n");
    fflush(stdout);
    store_load();
    if (dbus_connect(&g_conn) != 0) {
        printf("SETTINGSD: sem barramento, saindo\n");
        return 1;
    }
    uint32_t res = 0;
    if (dbus_request_name(&g_conn, "org.orra.Settings", &res) != 0 ||
        res != 1) {
        printf("SETTINGSD: nao consegui o nome (res=%u)\n", res);
        return 1;
    }
    printf("SETTINGSD: nome org.orra.Settings (%s)\n", g_conn.unique_name);
    fflush(stdout);
    for (;;) {
        struct pollfd pfd;
        pfd.fd = g_conn.fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int r = poll(&pfd, 1, 100);
        if (r < 0) {
            if (errno == EINTR) continue;
            continue;
        }
        if (r == 0) continue;
        if (pfd.revents & (POLLIN | POLLHUP | POLLERR)) {
            DMsg *m = NULL;
            if (dbus_read_msg(&g_conn, &m) != 0) {
                printf("SETTINGSD: barramento caiu, saindo\n");
                return 1;
            }
            if (m->type == DBUS_MSG_METHOD_CALL) handle_call(m);
            // Sinais p/ nos (ex.: NameOwnerChanged): ignorados.
            dmsg_free(m);
        }
    }
    return 0;
}
