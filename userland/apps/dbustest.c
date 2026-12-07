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
