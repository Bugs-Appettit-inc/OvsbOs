// userland/apps/dbustest.c — teste headless do item 31 (D-Bus).
//
// Mesmo molde do logintest (item 30): roda checks contra o
// barramento de sessao e escreve /home/dbustest-result.txt (ou
// /tmp/dbustest-result.txt sem /home), lido no host via debugfs.
// Imprime "DBUSTEST PASS n/N" no fim (ou "DBUSTEST FAIL").
//
// Passo 1 (barramento): connect/Hello, GetId, ListNames,
// NameHasOwner, GetNameOwner, RequestName/ReleaseName, erro
// ServiceUnknown e erro UnknownMethod.
// Passo 2 (servicos): Notify, Properties, ScreenSaver (a ampliar).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../dbus/dbus-lite.h"

static int g_pass = 0, g_total = 0;
static FILE *g_out = NULL;

static void check(const char *name, int ok) {
    g_total++;
    if (ok) g_pass++;
    printf("DBUSTEST %s %s\n", ok ? "PASS" : "FAIL", name);
    fflush(stdout);
    if (g_out) fprintf(g_out, "%s %s\n", ok ? "PASS" : "FAIL", name);
}

// Chamada sem args p/ org.freedesktop.DBus. Devolve o reply ou NULL.
static DMsg *bus_call(DConn *c, const char *member) {
    DMsg *rep = NULL;
    if (dbus_call_noargs(c, "org.freedesktop.DBus", "/org/freedesktop/DBus",
                         "org.freedesktop.DBus", member, &rep) != 0)
        return NULL;
    return rep;
}

static int str_in_list(char names[][64], int n, const char *want) {
    for (int i = 0; i < n; i++)
        if (strcmp(names[i], want) == 0) return 1;
    return 0;
}

int main(void) {
    printf("DBUSTEST: teste do barramento D-Bus (item 31)\n");
    fflush(stdout);
    g_out = fopen("/home/dbustest-result.txt", "w");
    if (!g_out) g_out = fopen("/tmp/dbustest-result.txt", "w");

    DConn c;
    uint32_t notif_id = 0;
    int ok = dbus_connect(&c) == 0;
    check("connect+hello", ok);
    if (!ok) goto done;
    check("unique-name :1.", c.unique_name[0] == ':' && c.unique_name[1] == '1' &&
                               c.unique_name[2] == '.');

    // GetId
    {
        DMsg *rep = bus_call(&c, "GetId");
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char id[64];
            good = dcur_string(&cu, id, sizeof(id)) == 0 && id[0] != 0;
        }
        check("GetId", good);
        dmsg_free(rep);
    }
    // ListNames: tem org.freedesktop.DBus e o proprio nome unico.
    {
        DMsg *rep = bus_call(&c, "ListNames");
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char names[32][64];
            int n = dcur_array_string(&cu, names, 32);
            good = n > 0 && str_in_list(names, n, "org.freedesktop.DBus") &&
                   str_in_list(names, n, c.unique_name);
        }
        check("ListNames", good);
        dmsg_free(rep);
    }
    // NameHasOwner: true p/ o daemon, false p/ nome inexistente.
    {
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, "org.freedesktop.DBus");
        DMsg *call = dmsg_new_call(c.next_serial++, "org.freedesktop.DBus",
                                   "/org/freedesktop/DBus",
                                   "org.freedesktop.DBus", "NameHasOwner",
                                   "s", &body);
        dbuf_free(&body);
        DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            int b = 0;
            good = dcur_bool(&cu, &b) == 0 && b == 1;
        }
        check("NameHasOwner(daemon)=true", good);
        dmsg_free(rep);
    }
    {
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, "org.nonexistent.X");
        DMsg *call = dmsg_new_call(c.next_serial++, "org.freedesktop.DBus",
                                   "/org/freedesktop/DBus",
                                   "org.freedesktop.DBus", "NameHasOwner",
                                   "s", &body);
        dbuf_free(&body);
        DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            int b = -1;
            good = dcur_bool(&cu, &b) == 0 && b == 0;
        }
        check("NameHasOwner(inexistente)=false", good);
        dmsg_free(rep);
    }
    // GetNameOwner(org.freedesktop.DBus) == org.freedesktop.DBus.
    {
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, "org.freedesktop.DBus");
        DMsg *call = dmsg_new_call(c.next_serial++, "org.freedesktop.DBus",
                                   "/org/freedesktop/DBus",
                                   "org.freedesktop.DBus", "GetNameOwner",
                                   "s", &body);
        dbuf_free(&body);
        DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char owner[64];
            good = dcur_string(&cu, owner, sizeof(owner)) == 0 &&
                   strcmp(owner, "org.freedesktop.DBus") == 0;
        }
        check("GetNameOwner(daemon)", good);
        dmsg_free(rep);
    }
    // RequestName / ListNames / ReleaseName.
    {
        uint32_t res = 0;
        int r = dbus_request_name(&c, "org.orra.dbustest", &res);
        check("RequestName=PrimaryOwner", r == 0 && res == 1);
        DMsg *rep = bus_call(&c, "ListNames");
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char names[32][64];
            int n = dcur_array_string(&cu, names, 32);
            good = n > 0 && str_in_list(names, n, "org.orra.dbustest");
        }
        check("ListNames tem org.orra.dbustest", good);
        dmsg_free(rep);
        // ReleaseName
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, "org.orra.dbustest");
        DMsg *call = dmsg_new_call(c.next_serial++, "org.freedesktop.DBus",
                                   "/org/freedesktop/DBus",
                                   "org.freedesktop.DBus", "ReleaseName",
                                   "s", &body);
        dbuf_free(&body);
        rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            uint32_t v = 0;
            good = dcur_u32(&cu, &v) == 0 && v == 1;
        }
        check("ReleaseName=Released", good);
        dmsg_free(rep);
    }
    // GetConnectionUnixUser(proprio nome) == 0 (root, via SO_PEERCRED).
    {
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, c.unique_name);
        DMsg *call = dmsg_new_call(c.next_serial++, "org.freedesktop.DBus",
                                   "/org/freedesktop/DBus",
                                   "org.freedesktop.DBus",
                                   "GetConnectionUnixUser", "s", &body);
        dbuf_free(&body);
        DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            uint32_t uid = 99;
            good = dcur_u32(&cu, &uid) == 0 && uid == 0;
        }
        check("GetConnectionUnixUser(self)=0", good);
        dmsg_free(rep);
    }
    // Erro ServiceUnknown: chamada p/ destino sem dono.
    {
        DMsg *rep = NULL;
        int r = dbus_call_noargs(&c, "org.nonexistent.X", "/x",
                                 "org.x.Iface", "Foo", &rep);
        int good = 0;
        if (r == 0 && rep && rep->type == DBUS_MSG_ERROR &&
            rep->error_name &&
            strcmp(rep->error_name,
                   "org.freedesktop.DBus.Error.ServiceUnknown") == 0)
            good = 1;
        check("erro ServiceUnknown", good);
        dmsg_free(rep);
    }
    // Erro UnknownMethod: metodo inexistente no org.freedesktop.DBus.
    {
        DMsg *rep = bus_call(&c, "MetodoQueNaoExiste");
        int good = 0;
        if (rep && rep->type == DBUS_MSG_ERROR && rep->error_name &&
            strcmp(rep->error_name,
                   "org.freedesktop.DBus.Error.UnknownMethod") == 0)
            good = 1;
        check("erro UnknownMethod", good);
        dmsg_free(rep);
    }

    // --- Passo 2: servicos do desktop ---
    // ListNames tem os tres servicos.
    {
        DMsg *rep = bus_call(&c, "ListNames");
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char names[32][64];
            int n = dcur_array_string(&cu, names, 32);
            good = n > 0 &&
                   str_in_list(names, n, "org.freedesktop.Notifications") &&
                   str_in_list(names, n, "org.orra.Settings") &&
                   str_in_list(names, n, "org.freedesktop.ScreenSaver");
        }
        check("ListNames tem os 3 servicos", good);
        dmsg_free(rep);
    }
    // Notify -> id >= 1.
    {
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, "dbustest");
        dbuf_u32(&body, 0); // replaces_id
        dbuf_string(&body, "");
        dbuf_string(&body, "Teste D-Bus");
        dbuf_string(&body, "notificacao do dbustest");
        size_t pos;
        dbuf_array_len_placeholder(&body, &pos); // as vazio
        dbuf_array_len_fill(&body, pos);
        size_t pos2;
        dbuf_array_len_placeholder(&body, &pos2); // a{sv} vazio
        dbuf_array_len_fill(&body, pos2);
        dbuf_i32(&body, 5000);
        DMsg *call = dmsg_new_call(c.next_serial++,
                                   "org.freedesktop.Notifications",
                                   "/org/freedesktop/Notifications",
                                   "org.freedesktop.Notifications",
                                   "Notify", "susssasa{sv}i", &body);
        dbuf_free(&body);
        DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        int good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            good = dcur_u32(&cu, &notif_id) == 0 && notif_id >= 1;
        }
        check("Notify -> id", good);
        dmsg_free(rep);
    }
    // GetCapabilities contem "body".
    {
        DMsg *rep = NULL;
        int r = dbus_call_noargs(&c, "org.freedesktop.Notifications",
                                 "/org/freedesktop/Notifications",
                                 "org.freedesktop.Notifications",
                                 "GetCapabilities", &rep);
        int good = 0;
        if (r == 0 && rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char caps[8][64];
            int n = dcur_array_string(&cu, caps, 8);
            good = n > 0 && str_in_list(caps, n, "body");
        }
        check("GetCapabilities tem body", good);
        dmsg_free(rep);
    }
    // GetServerInformation: nome "orra-notifyd".
    {
        DMsg *rep = NULL;
        int r = dbus_call_noargs(&c, "org.freedesktop.Notifications",
                                 "/org/freedesktop/Notifications",
                                 "org.freedesktop.Notifications",
                                 "GetServerInformation", &rep);
        int good = 0;
        if (r == 0 && rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char name[64];
            good = dcur_string(&cu, name, sizeof(name)) == 0 &&
                   strcmp(name, "orra-notifyd") == 0;
        }
        check("GetServerInformation=orra-notifyd", good);
        dmsg_free(rep);
    }
    // Properties.Set wallpaper -> Get -> mesmo valor.
    {
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, "org.orra.Settings");
        dbuf_string(&body, "wallpaper");
        dbuf_signature(&body, "s");
        dbuf_align(&body, 4);
        dbuf_string(&body, "/wallpaper.png");
        DMsg *call = dmsg_new_call(c.next_serial++, "org.orra.Settings",
                                   "/org/orra/Settings",
                                   "org.freedesktop.DBus.Properties",
                                   "Set", "ssv", &body);
        dbuf_free(&body);
        DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        int good = rep && rep->type == DBUS_MSG_METHOD_RETURN;
        check("Properties.Set wallpaper", good);
        dmsg_free(rep);
        // Get
        DBuf body2;
        dbuf_init(&body2);
        dbuf_string(&body2, "org.orra.Settings");
        dbuf_string(&body2, "wallpaper");
        call = dmsg_new_call(c.next_serial++, "org.orra.Settings",
                             "/org/orra/Settings",
                             "org.freedesktop.DBus.Properties", "Get",
                             "ss", &body2);
        dbuf_free(&body2);
        rep = call ? dbus_call(&c, call, 5000) : NULL;
        dmsg_free(call);
        good = 0;
        if (rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            char val[256];
            good = dcur_variant_string(&cu, val, sizeof(val)) == 0 &&
                   strcmp(val, "/wallpaper.png") == 0;
        }
        check("Properties.Get wallpaper", good);
        dmsg_free(rep);
    }
    // GetAll contem wallpaper=/wallpaper.png.
    {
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
            for (int i = 0; i < n; i++) {
                if (strcmp(keys[i], "wallpaper") == 0 &&
                    strcmp(vals[i], "/wallpaper.png") == 0)
                    good = 1;
            }
        }
        check("GetAll tem wallpaper", good);
        dmsg_free(rep);
    }
    // Arquivo de persistencia existe (em /home ou /tmp).
    {
        FILE *f = fopen("/home/etc/orra-settings", "r");
        if (!f) f = fopen("/tmp/orra-settings", "r");
        check("settings persistido em arquivo", f != NULL);
        if (f) fclose(f);
    }
    // ScreenSaver GetActive -> false (tela desbloqueada).
    {
        DMsg *rep = NULL;
        int r = dbus_call_noargs(&c, "org.freedesktop.ScreenSaver",
                                 "/org/freedesktop/ScreenSaver",
                                 "org.freedesktop.ScreenSaver",
                                 "GetActive", &rep);
        int good = 0;
        if (r == 0 && rep && rep->type == DBUS_MSG_METHOD_RETURN) {
            DCursor cu;
            dcur_init(&cu, rep);
            int b = -1;
            good = dcur_bool(&cu, &b) == 0 && b == 0;
        }
        check("ScreenSaver GetActive=false", good);
        dmsg_free(rep);
    }
    // Sinal: AddMatch + CloseNotification(id) -> NotificationClosed.
    {
        int mr = dbus_add_match(
            &c, "type='signal',interface='org.freedesktop.Notifications',"
                "member='NotificationClosed'");
        int good = mr == 0;
        if (good && notif_id) {
            DBuf body;
            dbuf_init(&body);
            dbuf_u32(&body, notif_id);
            DMsg *call = dmsg_new_call(c.next_serial++,
                                       "org.freedesktop.Notifications",
                                       "/org/freedesktop/Notifications",
                                       "org.freedesktop.Notifications",
                                       "CloseNotification", "u", &body);
            dbuf_free(&body);
            DMsg *rep = call ? dbus_call(&c, call, 5000) : NULL;
            dmsg_free(call);
            dmsg_free(rep);
            // O dbus_wait_signal pode devolver primeiro um sinal
            // antigo guardado no pending pelo dbus_call (o
            // NameAcquired que o daemon manda apos o HELLO, e que
            // chegou durante um dbus_call anterior) — pular sinais
            // com outro member ate achar o NotificationClosed.
            DMsg *sig = NULL;
            for (int tries = 0; tries < 5 && !sig; tries++) {
                DMsg *s = dbus_wait_signal(&c, 1000);
                if (!s) break;
                if (s->member &&
                    strcmp(s->member, "NotificationClosed") == 0)
                    sig = s;
                else
                    dmsg_free(s);
            }
            if (sig) {
                DCursor cu;
                dcur_init(&cu, sig);
                uint32_t id = 0, reason = 0;
                if (dcur_u32(&cu, &id) == 0 &&
                    dcur_u32(&cu, &reason) == 0 && id == notif_id)
                    good = 1;
                else
                    good = 0;
            } else {
                good = 0;
            }
            dmsg_free(sig);
        }
        check("sinal NotificationClosed", good);
    }

    dbus_disconnect(&c);
done:
    printf("DBUSTEST %s %d/%d\n", g_pass == g_total ? "PASS" : "FAIL",
           g_pass, g_total);
    fflush(stdout);
    if (g_out) {
        fprintf(g_out, "DBUSTEST %s %d/%d\n",
                g_pass == g_total ? "PASS" : "FAIL", g_pass, g_total);
        fclose(g_out);
    }
    return g_pass == g_total ? 0 : 1;
}
