// userland/apps/dbus-daemon.c — daemon do barramento de sessao D-Bus
// (Fase 8 item 31).
//
// Um barramento D-Bus de verdade (protocolo de fio), em subconjunto:
// AUTH EXTERNAL (uid conferido via SO_PEERCRED, como o dbus-daemon
// no Linux), HELLO com nome unico :1.N, RequestName/ReleaseName,
// ListNames, NameHasOwner, GetNameOwner, GetId, AddMatch/RemoveMatch,
// GetConnectionUnixUser/ProcessID, roteamento de method calls e
// replies pelo nome de destino, broadcast de sinais por match rules
// e NameOwnerChanged/NameAcquired.
//
// Single-threaded, poll() sobre o ouvinte + clientes (max 16).
// Sem ativacao de servicos (nao ha .service files — os servicos do
// desktop sobem pelo xstart e pedem o nome no boot; um metodo p/
// nome sem dono devolve ServiceUnknown, como no D-Bus real).
//
// Endereco: unix:path=/tmp/dbus-session (o mesmo do
// DBUS_SESSION_BUS_ADDRESS que o xstart exporta p/ o desktop).
// Sem system bus (fora do escopo do item 31 — ver PROGRESS.md).

#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <sys/un.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#include "../dbus/dbus-lite.h"

#define BUS_PATH "/tmp/dbus-session"
#define BUS_GUID "1234567890abcdef1234567890abcdef"
#define MAX_CLIENTS 16
#define MAX_NAMES 4
#define MAX_MATCHES 8
#define NAME_LEN 128
#define RULE_LEN 256

struct client {
    int used;
    int fd;
    int state; // 0=auth (NUL+linha), 1=esperando BEGIN, 2=ativo
    uint32_t uid;
    uint32_t pid;
    char unique[16];
    char owned[MAX_NAMES][NAME_LEN];
    int n_owned;
    char matches[MAX_MATCHES][RULE_LEN];
    int n_matches;
    uint8_t inbuf[DBUS_MAX_MSG];
    size_t inlen;
};

static struct client g_clients[MAX_CLIENTS];
static int g_next_unique = 1;
static uint32_t g_daemon_serial = 1;

static struct client *client_alloc(void) {
    for (int i = 0; i < MAX_CLIENTS; i++) {
        if (!g_clients[i].used) {
            memset(&g_clients[i], 0, sizeof(g_clients[i]));
            g_clients[i].used = 1;
            g_clients[i].fd = -1;
            return &g_clients[i];
        }
    }
    return NULL;
}

static struct client *client_by_fd(int fd) {
    for (int i = 0; i < MAX_CLIENTS; i++)
        if (g_clients[i].used && g_clients[i].fd == fd) return &g_clients[i];
    return NULL;
}

static struct client *client_by_name(const char *name) {
    for (int i = 0; i < MAX_CLIENTS; i++) {
        if (!g_clients[i].used) continue;
        if (strcmp(g_clients[i].unique, name) == 0) return &g_clients[i];
        for (int j = 0; j < g_clients[i].n_owned; j++)
            if (strcmp(g_clients[i].owned[j], name) == 0)
                return &g_clients[i];
    }
    return NULL;
}

static int client_owns(struct client *c, const char *name) {
    for (int j = 0; j < c->n_owned; j++)
        if (strcmp(c->owned[j], name) == 0) return 1;
    return 0;
}

// --- envio ---

static int send_msg_to(struct client *c, DMsg *m) {
    if (dbus_write_all(c->fd, m->data, m->len) != 0) return -1;
    return 0;
}

static void send_error(struct client *c, DMsg *call, const char *name,
                       const char *msg) {
    DMsg *e = dmsg_new_error(g_daemon_serial++, call->serial,
                             call->sender ? call->sender : c->unique,
                             name, msg);
    if (!e) return;
    send_msg_to(c, e);
    dmsg_free(e);
}

static void send_return_u32(struct client *c, DMsg *call, uint32_t v) {
    DBuf body;
    dbuf_init(&body);
    dbuf_u32(&body, v);
    DMsg *r = dmsg_new_return(g_daemon_serial++, call->serial,
                              call->sender ? call->sender : c->unique,
                              "u", &body);
    dbuf_free(&body);
    if (!r) return;
    send_msg_to(c, r);
    dmsg_free(r);
}

static void send_return_bool(struct client *c, DMsg *call, int v) {
    DBuf body;
    dbuf_init(&body);
    dbuf_bool(&body, v);
    DMsg *r = dmsg_new_return(g_daemon_serial++, call->serial,
                              call->sender ? call->sender : c->unique,
                              "b", &body);
    dbuf_free(&body);
    if (!r) return;
    send_msg_to(c, r);
    dmsg_free(r);
}

static void send_return_string(struct client *c, DMsg *call,
                               const char *s) {
    DBuf body;
    dbuf_init(&body);
    dbuf_string(&body, s);
    DMsg *r = dmsg_new_return(g_daemon_serial++, call->serial,
                              call->sender ? call->sender : c->unique,
                              "s", &body);
    dbuf_free(&body);
    if (!r) return;
    send_msg_to(c, r);
    dmsg_free(r);
}

static void send_return_empty(struct client *c, DMsg *call) {
    DBuf body;
    dbuf_init(&body);
    DMsg *r = dmsg_new_return(g_daemon_serial++, call->serial,
                              call->sender ? call->sender : c->unique,
                              "", &body);
    dbuf_free(&body);
    if (!r) return;
    send_msg_to(c, r);
    dmsg_free(r);
}

// Sinal do proprio barramento (sender org.freedesktop.DBus).
static void bus_signal(const char *member, const char *sig, DBuf *body) {
    DMsg *s = dmsg_new_signal(g_daemon_serial++, "/org/freedesktop/DBus",
                              "org.freedesktop.DBus", member, sig, body);
    if (!s) return;
    // Reescreve o sender p/ org.freedesktop.DBus.
    DMsg *f = dmsg_clone_with_sender(s, "org.freedesktop.DBus");
    dmsg_free(s);
    if (!f) return;
    for (int i = 0; i < MAX_CLIENTS; i++) {
        if (!g_clients[i].used || g_clients[i].state != 2) continue;
        send_msg_to(&g_clients[i], f);
    }
    dmsg_free(f);
}

static void name_owner_changed(const char *name, const char *old_owner,
                               const char *new_owner) {
    DBuf body;
    dbuf_init(&body);
    dbuf_string(&body, name);
    dbuf_string(&body, old_owner);
    dbuf_string(&body, new_owner);
    bus_signal("NameOwnerChanged", "sss", &body);
    dbuf_free(&body);
}

// --- match rules ---

// Extrai o valor de `key='...'` da regra (ou NULL se ausente).
static const char *rule_get(const char *rule, const char *key, char *out,
                            size_t out_sz) {
    size_t kl = strlen(key);
    const char *p = rule;
    while (*p) {
        while (*p == ' ' || *p == ',') p++;
        if (strncmp(p, key, kl) == 0 && p[kl] == '=') {
            p += kl + 1;
            if (*p != '\'') return NULL;
            p++;
            size_t i = 0;
            while (*p && *p != '\'' && i + 1 < out_sz) out[i++] = *p++;
            out[i] = 0;
            return out;
        }
        while (*p && *p != ',') p++;
    }
    return NULL;
}

static int rule_matches(const char *rule, const char *sender,
                        const char *path, const char *iface,
                        const char *member) {
    char val[128];
    if (rule_get(rule, "type", val, sizeof(val)) &&
        strcmp(val, "signal") != 0)
        return 0;
    if (rule_get(rule, "sender", val, sizeof(val)) && sender &&
        strcmp(val, sender) != 0)
        return 0;
    if (rule_get(rule, "path", val, sizeof(val)) && path &&
        strcmp(val, path) != 0)
        return 0;
    if (rule_get(rule, "interface", val, sizeof(val)) && iface &&
        strcmp(val, iface) != 0)
        return 0;
    if (rule_get(rule, "member", val, sizeof(val)) && member &&
        strcmp(val, member) != 0)
        return 0;
    return 1;
}

// --- metodos do org.freedesktop.DBus ---

static void handle_bus_method(struct client *c, DMsg *m) {
    const char *member = m->member ? m->member : "";
    if (strcmp(m->path, "/org/freedesktop/DBus") != 0 ||
        strcmp(m->iface, "org.freedesktop.DBus") != 0) {
        send_error(c, m, "org.freedesktop.DBus.Error.UnknownMethod",
                   "metodo fora do /org/freedesktop/DBus");
        return;
    }
    DCursor cu;
    dcur_init(&cu, m);
    if (strcmp(member, "Hello") == 0) {
        // Nome unico ja atribuido no accept (antes do HELLO o
        // cliente ainda nao tem nome — atribuir aqui e o correto).
        if (c->unique[0]) {
            send_error(c, m, "org.freedesktop.DBus.Error.Failed",
                       "Hello ja enviado");
            return;
        }
        snprintf(c->unique, sizeof(c->unique), ":1.%d", g_next_unique++);
        send_return_string(c, m, c->unique);
        // NameAcquired p/ o proprio nome unico.
        DBuf body;
        dbuf_init(&body);
        dbuf_string(&body, c->unique);
        DMsg *s = dmsg_new_signal(g_daemon_serial++,
                                  "/org/freedesktop/DBus",
                                  "org.freedesktop.DBus", "NameAcquired",
                                  "s", &body);
        dbuf_free(&body);
        if (s) {
            DMsg *f = dmsg_clone_with_sender(s, "org.freedesktop.DBus");
            dmsg_free(s);
            if (f) {
                send_msg_to(c, f);
                dmsg_free(f);
            }
        }
        printf("DBUS: cliente %s conectado (uid=%u pid=%u)\n", c->unique,
               c->uid, c->pid);
        fflush(stdout);
        return;
    }
    // O resto exige Hello antes.
    if (!c->unique[0]) {
        send_error(c, m, "org.freedesktop.DBus.Error.AccessDenied",
                   "Hello antes de qualquer metodo");
        return;
    }
    if (strcmp(member, "RequestName") == 0) {
        char name[NAME_LEN];
        uint32_t flags;
        if (dcur_string(&cu, name, sizeof(name)) ||
            dcur_u32(&cu, &flags)) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "RequestName espera (s, u)");
            return;
        }
        (void)flags;
        struct client *owner = client_by_name(name);
        uint32_t res;
        if (owner == c) {
            res = 4; // AlreadyOwner
        } else if (owner) {
            res = 3; // Exists
        } else if (c->n_owned >= MAX_NAMES) {
            send_error(c, m, "org.freedesktop.DBus.Error.LimitsExceeded",
                       "muitos nomes por conexao");
            return;
        } else {
            snprintf(c->owned[c->n_owned++], NAME_LEN, "%s", name);
            res = 1; // PrimaryOwner
            printf("DBUS: %s pediu nome %s\n", c->unique, name);
            fflush(stdout);
            name_owner_changed(name, "", c->unique);
        }
        send_return_u32(c, m, res);
        return;
    }
    if (strcmp(member, "ReleaseName") == 0) {
        char name[NAME_LEN];
        if (dcur_string(&cu, name, sizeof(name))) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "ReleaseName espera (s)");
            return;
        }
        uint32_t res;
        if (!client_owns(c, name)) {
            res = client_by_name(name) ? 3 : 2; // NotOwner / NonExistent
        } else {
            for (int j = 0; j < c->n_owned; j++) {
                if (strcmp(c->owned[j], name) == 0) {
                    memmove(&c->owned[j], &c->owned[j + 1],
                            (size_t)(c->n_owned - j - 1) * NAME_LEN);
                    c->n_owned--;
                    break;
                }
            }
            res = 1; // Released
            name_owner_changed(name, c->unique, "");
        }
        send_return_u32(c, m, res);
        return;
    }
    if (strcmp(member, "ListNames") == 0) {
        DBuf body;
        dbuf_init(&body);
        size_t pos;
        dbuf_array_len_placeholder(&body, &pos);
        dbuf_string(&body, "org.freedesktop.DBus");
        for (int i = 0; i < MAX_CLIENTS; i++) {
            if (!g_clients[i].used || !g_clients[i].unique[0]) continue;
            dbuf_string(&body, g_clients[i].unique);
            for (int j = 0; j < g_clients[i].n_owned; j++)
                dbuf_string(&body, g_clients[i].owned[j]);
        }
        dbuf_array_len_fill(&body, pos);
        DMsg *r = dmsg_new_return(g_daemon_serial++, m->serial,
                                  m->sender ? m->sender : c->unique,
                                  "as", &body);
        dbuf_free(&body);
        if (r) {
            send_msg_to(c, r);
            dmsg_free(r);
        }
        return;
    }
    if (strcmp(member, "NameHasOwner") == 0) {
        char name[NAME_LEN];
        if (dcur_string(&cu, name, sizeof(name))) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "NameHasOwner espera (s)");
            return;
        }
        // O proprio barramento e dono do nome org.freedesktop.DBus.
        send_return_bool(c, m,
                         strcmp(name, "org.freedesktop.DBus") == 0 ||
                             client_by_name(name) != NULL);
        return;
    }
    if (strcmp(member, "GetNameOwner") == 0) {
        char name[NAME_LEN];
        if (dcur_string(&cu, name, sizeof(name))) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "GetNameOwner espera (s)");
            return;
        }
        if (strcmp(name, "org.freedesktop.DBus") == 0) {
            send_return_string(c, m, "org.freedesktop.DBus");
            return;
        }
        struct client *o = client_by_name(name);
        if (!o) {
            send_error(c, m, "org.freedesktop.DBus.Error.NameHasNoOwner",
                       "nome sem dono no barramento");
            return;
        }
        send_return_string(c, m, o->unique);
        return;
    }
    if (strcmp(member, "GetId") == 0) {
        send_return_string(c, m, "orra-00000000000000000000000000000001");
        return;
    }
    if (strcmp(member, "AddMatch") == 0) {
        char rule[RULE_LEN];
        if (dcur_string(&cu, rule, sizeof(rule))) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "AddMatch espera (s)");
            return;
        }
        if (c->n_matches < MAX_MATCHES)
            snprintf(c->matches[c->n_matches++], RULE_LEN, "%s", rule);
        send_return_empty(c, m);
        return;
    }
    if (strcmp(member, "RemoveMatch") == 0) {
        char rule[RULE_LEN];
        if (dcur_string(&cu, rule, sizeof(rule))) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "RemoveMatch espera (s)");
            return;
        }
        for (int j = 0; j < c->n_matches; j++) {
            if (strcmp(c->matches[j], rule) == 0) {
                memmove(&c->matches[j], &c->matches[j + 1],
                        (size_t)(c->n_matches - j - 1) * RULE_LEN);
                c->n_matches--;
                break;
            }
        }
        send_return_empty(c, m);
        return;
    }
    if (strcmp(member, "GetConnectionUnixUser") == 0) {
        char name[NAME_LEN];
        if (dcur_string(&cu, name, sizeof(name))) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "GetConnectionUnixUser espera (s)");
            return;
        }
        struct client *o = client_by_name(name);
        if (!o) {
            if (strcmp(name, "org.freedesktop.DBus") == 0) {
                // O barramento responde por si mesmo (uid do daemon).
                send_return_u32(c, m, (uint32_t)getuid());
                return;
            }
            send_error(c, m, "org.freedesktop.DBus.Error.NameHasNoOwner",
                       "nome sem dono no barramento");
            return;
        }
        send_return_u32(c, m, o->uid);
        return;
    }
    if (strcmp(member, "GetConnectionUnixProcessID") == 0) {
        char name[NAME_LEN];
        if (dcur_string(&cu, name, sizeof(name))) {
            send_error(c, m, "org.freedesktop.DBus.Error.InvalidArgs",
                       "GetConnectionUnixProcessID espera (s)");
            return;
        }
        struct client *o = client_by_name(name);
        if (!o) {
            if (strcmp(name, "org.freedesktop.DBus") == 0) {
                send_return_u32(c, m, (uint32_t)getpid());
                return;
            }
            send_error(c, m, "org.freedesktop.DBus.Error.NameHasNoOwner",
                       "nome sem dono no barramento");
            return;
        }
        send_return_u32(c, m, o->pid);
        return;
    }
    send_error(c, m, "org.freedesktop.DBus.Error.UnknownMethod",
               "metodo desconhecido no org.freedesktop.DBus");
}

// --- roteamento ---

static void route_message(struct client *from, DMsg *m) {
    if (m->type == DBUS_MSG_METHOD_CALL) {
        const char *dest = m->dest ? m->dest : "";
        if (strcmp(dest, "org.freedesktop.DBus") == 0) {
            handle_bus_method(from, m);
            return;
        }
        if (!dest[0]) {
            send_error(from, m,
                       "org.freedesktop.DBus.Error.ServiceUnknown",
                       "chamada sem destino");
            return;
        }
        struct client *to = client_by_name(dest);
        if (!to) {
            char msg[256];
            snprintf(msg, sizeof(msg),
                     "nome '%s' sem dono no barramento", dest);
            send_error(from, m,
                       "org.freedesktop.DBus.Error.ServiceUnknown", msg);
            return;
        }
        DMsg *f = dmsg_clone_with_sender(m, from->unique);
        if (!f) return;
        if (send_msg_to(to, f) != 0) {
            // O destino morreu no meio do envio: erro p/ o chamador.
            send_error(from, m,
                       "org.freedesktop.DBus.Error.ServiceUnknown",
                       "destino desconectou");
        }
        dmsg_free(f);
        return;
    }
    if (m->type == DBUS_MSG_METHOD_RETURN || m->type == DBUS_MSG_ERROR) {
        const char *dest = m->dest ? m->dest : "";
        struct client *to = client_by_name(dest);
        if (!to) return; // reply p/ quem ja foi embora: descarta
        DMsg *f = dmsg_clone_with_sender(m, from->unique);
        if (!f) return;
        send_msg_to(to, f);
        dmsg_free(f);
        return;
    }
    if (m->type == DBUS_MSG_SIGNAL) {
        DMsg *f = dmsg_clone_with_sender(m, from->unique);
        if (!f) return;
        if (m->dest && m->dest[0]) {
            struct client *to = client_by_name(m->dest);
            if (to) send_msg_to(to, f);
        } else {
            for (int i = 0; i < MAX_CLIENTS; i++) {
                if (!g_clients[i].used || g_clients[i].state != 2)
                    continue;
                if (&g_clients[i] == from) continue;
                for (int j = 0; j < g_clients[i].n_matches; j++) {
                    if (rule_matches(g_clients[i].matches[j], from->unique,
                                     m->path, m->iface, m->member)) {
                        send_msg_to(&g_clients[i], f);
                        break;
                    }
                }
            }
        }
        dmsg_free(f);
        return;
    }
    // Tipo desconhecido: ignora.
}

// --- entrada por cliente ---

// Procura uma linha completa (\n) no buffer. Devolve o tamanho da
// linha (incluindo o \n) ou 0 se incompleta.
static size_t find_line(struct client *c) {
    for (size_t i = 0; i < c->inlen; i++)
        if (c->inbuf[i] == '\n') return i + 1;
    return 0;
}

static void drop_client(struct client *c) {
    if (!c->used) return;
    printf("DBUS: cliente %s desconectou\n",
           c->unique[0] ? c->unique : "(sem hello)");
    fflush(stdout);
    // Libera os nomes com NameOwnerChanged (o D-Bus real faz isso).
    for (int j = 0; j < c->n_owned; j++)
        name_owner_changed(c->owned[j], c->unique, "");
    if (c->fd >= 0) close(c->fd);
    c->used = 0;
    c->fd = -1;
}

// Processa o que chegou no buffer (auth ou mensagens binarias).
// Devolve 0 ok, -1 p/ derrubar o cliente.
static int client_feed(struct client *c) {
    for (;;) {
        if (c->state == 0) {
            // Precisa do NUL inicial + uma linha completa.
            if (c->inlen < 1) return 0;
            if (c->inbuf[0] != 0) return -1;
            size_t ll = find_line(c);
            if (ll == 0) return 0;
            char line[256];
            size_t n = ll < sizeof(line) - 1 ? ll : sizeof(line) - 1;
            memcpy(line, c->inbuf + 1, n - 1);
            line[n - 1] = 0;
            // Tira o \r\n do fim.
            size_t L = strlen(line);
            while (L > 0 && (line[L - 1] == '\r' || line[L - 1] == '\n'))
                line[--L] = 0;
            memmove(c->inbuf, c->inbuf + ll, c->inlen - ll);
            c->inlen -= ll;
            // "AUTH EXTERNAL <uid hex>" (ou "AUTH" sozinho p/
            // negociar — o cliente da lib sempre manda EXTERNAL).
            unsigned int uid = 0;
            if (sscanf(line, "AUTH EXTERNAL %x", &uid) == 1) {
                if (uid != c->uid) {
                    const char *rej = "REJECTED EXTERNAL\r\n";
                    dbus_write_all(c->fd, (const uint8_t *)rej,
                                   strlen(rej));
                    return -1;
                }
                char ok[128];
                snprintf(ok, sizeof(ok), "OK " BUS_GUID "\r\n");
                if (dbus_write_all(c->fd, (const uint8_t *)ok,
                                   strlen(ok)) != 0)
                    return -1;
                c->state = 1;
                continue;
            }
            if (strcmp(line, "AUTH") == 0) {
                const char *rej = "REJECTED EXTERNAL\r\n";
                dbus_write_all(c->fd, (const uint8_t *)rej, strlen(rej));
                return -1;
            }
            return -1; // linha de auth invalida
        }
        if (c->state == 1) {
            size_t ll = find_line(c);
            if (ll == 0) return 0;
            char line[64];
            size_t n = ll < sizeof(line) - 1 ? ll : sizeof(line) - 1;
            memcpy(line, c->inbuf, n);
            line[n] = 0;
            size_t L = strlen(line);
            while (L > 0 && (line[L - 1] == '\r' || line[L - 1] == '\n'))
                line[--L] = 0;
            memmove(c->inbuf, c->inbuf + ll, c->inlen - ll);
            c->inlen -= ll;
            if (strcmp(line, "BEGIN") != 0) return -1;
            c->state = 2;
            continue;
        }
        // state 2: mensagens binarias.
        if (c->inlen < 16) return 0;
        uint8_t *h = c->inbuf;
        if (h[0] != 'l' || h[3] != 1) return -1;
        uint32_t blen = (uint32_t)h[4] | ((uint32_t)h[5] << 8) |
                        ((uint32_t)h[6] << 16) | ((uint32_t)h[7] << 24);
        uint32_t flen = (uint32_t)h[12] | ((uint32_t)h[13] << 8) |
                        ((uint32_t)h[14] << 16) | ((uint32_t)h[15] << 24);
        size_t total = 16 + flen;
        total += (8 - (total % 8)) % 8;
        total += blen;
        if (total > DBUS_MAX_MSG) return -1;
        if (c->inlen < total) return 0;
        DMsg *m = (DMsg *)calloc(1, sizeof(*m));
        if (!m) return -1;
        uint8_t *data = (uint8_t *)malloc(total);
        if (!data) {
            free(m);
            return -1;
        }
        memcpy(data, c->inbuf, total);
        if (dmsg_parse(m, data, total) != 0) {
            dmsg_free(m);
            return -1;
        }
        memmove(c->inbuf, c->inbuf + total, c->inlen - total);
        c->inlen -= total;
        route_message(c, m);
        dmsg_free(m);
        // O roteamento pode ter derrubado este cliente (ex.: o
        // destino morreu e o send falhou)? Nao — o drop so acontece
        // no read/close. Continua o loop p/ outras mensagens.
    }
}

int main(void) {
    printf("DBUS: daemon do barramento de sessao (item 31)\n");
    fflush(stdout);
    int listener = socket(AF_UNIX, SOCK_STREAM, 0);
    if (listener < 0) {
        printf("DBUS: socket falhou errno=%d\n", errno);
        return 1;
    }
    struct sockaddr_un sa;
    memset(&sa, 0, sizeof(sa));
    sa.sun_family = AF_UNIX;
    strcpy(sa.sun_path, BUS_PATH);
    // Bind: o kernel libera um ouvinte velho cujo dono morreu
    // (ver socket.rs bind) — o respawn do daemon funciona.
    if (bind(listener, (struct sockaddr *)&sa, sizeof(sa)) != 0) {
        printf("DBUS: bind %s falhou errno=%d\n", BUS_PATH, errno);
        return 1;
    }
    if (listen(listener, 16) != 0) {
        printf("DBUS: listen falhou errno=%d\n", errno);
        return 1;
    }
    printf("DBUS: ouvindo em %s\n", BUS_PATH);
    fflush(stdout);
    for (;;) {
        struct pollfd pfds[1 + MAX_CLIENTS];
        int nfds = 0;
        pfds[nfds].fd = listener;
        pfds[nfds].events = POLLIN;
        pfds[nfds].revents = 0;
        nfds++;
        for (int i = 0; i < MAX_CLIENTS; i++) {
            if (!g_clients[i].used) continue;
            pfds[nfds].fd = g_clients[i].fd;
            pfds[nfds].events = POLLIN;
            pfds[nfds].revents = 0;
            nfds++;
        }
        int r = poll(pfds, nfds, 100);
        if (r < 0) {
            if (errno == EINTR) continue;
            continue;
        }
        if (r == 0) continue;
        if (pfds[0].revents & POLLIN) {
            int fd = accept(listener, NULL, NULL);
            if (fd >= 0) {
                struct client *c = client_alloc();
                if (!c) {
                    printf("DBUS: sem slot p/ cliente novo\n");
                    fflush(stdout);
                    close(fd);
                } else {
                    struct ucred uc;
                    socklen_t len = sizeof(uc);
                    if (getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &uc,
                                   &len) == 0) {
                        c->uid = uc.uid;
                        c->pid = (uint32_t)uc.pid;
                    } else {
                        c->uid = 0;
                        c->pid = 0;
                    }
                    c->fd = fd;
                    c->state = 0;
                    c->inlen = 0;
                }
            }
        }
        for (int i = 1; i < nfds; i++) {
            short rev = pfds[i].revents;
            if (!rev) continue;
            struct client *c = client_by_fd(pfds[i].fd);
            if (!c) continue;
            if (rev & (POLLHUP | POLLERR)) {
                drop_client(c);
                continue;
            }
            if (rev & POLLIN) {
                if (c->inlen >= DBUS_MAX_MSG) {
                    drop_client(c);
                    continue;
                }
                size_t space = DBUS_MAX_MSG - c->inlen;
                size_t chunk = space < 4096 ? space : 4096;
                ssize_t n = read(c->fd, c->inbuf + c->inlen, chunk);
                if (n < 0) {
                    if (errno == EINTR || errno == EAGAIN) continue;
                    drop_client(c);
                    continue;
                }
                if (n == 0) {
                    drop_client(c);
                    continue;
                }
                c->inlen += (size_t)n;
                if (client_feed(c) != 0) drop_client(c);
            }
        }
    }
    return 0;
}
