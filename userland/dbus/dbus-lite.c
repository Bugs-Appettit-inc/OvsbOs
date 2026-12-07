// userland/dbus/dbus-lite.c — biblioteca cliente D-Bus minima (Fase 8 item 31).
//
// Ver dbus-lite.h p/ o contrato. Implementacao direta sobre
// read/write/poll do socket AF_UNIX (o kernel nao tem recvmsg com
// SCM_CREDENTIALS — o AUTH EXTERNAL usa SO_PEERCRED no lado do
// daemon, como o dbus-daemon de verdade faz no Linux).

#include <errno.h>
#include <poll.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#include "dbus-lite.h"

// --- DBuf ---

void dbuf_init(DBuf *b) {
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
}

void dbuf_free(DBuf *b) {
    free(b->data);
    b->data = NULL;
    b->len = b->cap = 0;
}

int dbuf_put(DBuf *b, const void *p, size_t n) {
    if (b->len + n > b->cap) {
        size_t nc = b->cap ? b->cap * 2 : 128;
        while (nc < b->len + n) nc *= 2;
        uint8_t *nd = (uint8_t *)realloc(b->data, nc);
        if (!nd) return -1;
        b->data = nd;
        b->cap = nc;
    }
    memcpy(b->data + b->len, p, n);
    b->len += n;
    return 0;
}

int dbuf_align(DBuf *b, size_t a) {
    size_t pad = (a - (b->len % a)) % a;
    static const uint8_t zero[8] = {0};
    if (pad) return dbuf_put(b, zero, pad);
    return 0;
}

int dbuf_u8(DBuf *b, uint8_t v) { return dbuf_put(b, &v, 1); }

int dbuf_u16(DBuf *b, uint16_t v) {
    if (dbuf_align(b, 2)) return -1;
    uint8_t p[2] = {(uint8_t)v, (uint8_t)(v >> 8)};
    return dbuf_put(b, p, 2);
}

int dbuf_u32(DBuf *b, uint32_t v) {
    if (dbuf_align(b, 4)) return -1;
    uint8_t p[4] = {(uint8_t)v, (uint8_t)(v >> 8), (uint8_t)(v >> 16),
                    (uint8_t)(v >> 24)};
    return dbuf_put(b, p, 4);
}

int dbuf_u64(DBuf *b, uint64_t v) {
    if (dbuf_align(b, 8)) return -1;
    uint8_t p[8];
    for (int i = 0; i < 8; i++) p[i] = (uint8_t)(v >> (8 * i));
    return dbuf_put(b, p, 8);
}

int dbuf_i32(DBuf *b, int32_t v) { return dbuf_u32(b, (uint32_t)v); }

int dbuf_bool(DBuf *b, int v) { return dbuf_u32(b, v ? 1 : 0); }

int dbuf_string(DBuf *b, const char *s) {
    if (dbuf_align(b, 4)) return -1;
    uint32_t n = (uint32_t)strlen(s);
    if (dbuf_u32(b, n)) return -1;
    if (dbuf_put(b, s, n)) return -1;
    return dbuf_u8(b, 0);
}

int dbuf_signature(DBuf *b, const char *s) {
    uint8_t n = (uint8_t)strlen(s);
    if (dbuf_u8(b, n)) return -1;
    if (dbuf_put(b, s, n)) return -1;
    return dbuf_u8(b, 0);
}

int dbuf_array_len_placeholder(DBuf *b, size_t *pos_out) {
    if (dbuf_align(b, 4)) return -1;
    *pos_out = b->len;
    return dbuf_u32(b, 0);
}

void dbuf_array_len_fill(DBuf *b, size_t pos) {
    uint32_t n = (uint32_t)(b->len - (pos + 4));
    b->data[pos] = (uint8_t)n;
    b->data[pos + 1] = (uint8_t)(n >> 8);
    b->data[pos + 2] = (uint8_t)(n >> 16);
    b->data[pos + 3] = (uint8_t)(n >> 24);
}

int dbuf_header_field(DBuf *b, uint8_t code, const char *sig, DBuf *val) {
    if (dbuf_align(b, 8)) return -1;
    if (dbuf_u8(b, code)) return -1;
    if (dbuf_signature(b, sig)) return -1;
    // O valor da variante alinha relativo ao inicio da mensagem;
    // no buffer de campos, o offset 0 = offset 16 da mensagem
    // (multiplo de 8), entao o alinhamento relativo vale.
    switch (sig[0]) {
    case 's':
    case 'o':
        if (dbuf_align(b, 4)) return -1;
        break;
    case 'u':
    case 'b':
    case 'i':
        if (dbuf_align(b, 4)) return -1;
        break;
    case 'g':
        break; // alinhamento 1
    default:
        return -1;
    }
    return dbuf_put(b, val->data, val->len);
}

// --- montagem de mensagem ---

static int dbuf_field_str(DBuf *f, uint8_t code, char sig, const char *s) {
    DBuf v;
    dbuf_init(&v);
    int r = -1;
    if (sig == 's' || sig == 'o') r = dbuf_string(&v, s);
    else if (sig == 'g') r = dbuf_signature(&v, s);
    if (r == 0) {
        char sg[2] = {sig, 0};
        r = dbuf_header_field(f, code, sg, &v);
    }
    dbuf_free(&v);
    return r;
}

static int dbuf_field_u32(DBuf *f, uint8_t code, uint32_t v) {
    DBuf vb;
    dbuf_init(&vb);
    int r = dbuf_u32(&vb, v);
    if (r == 0) r = dbuf_header_field(f, code, "u", &vb);
    dbuf_free(&vb);
    return r;
}

DMsg *dmsg_assemble(uint8_t type, uint8_t flags, uint32_t serial,
                    DBuf *fields, const char *body_sig, DBuf *body) {
    size_t flen = fields ? fields->len : 0;
    size_t blen = body ? body->len : 0;
    // Corpo alinhado a 8 apos o cabecalho (16 + campos).
    size_t hdr = 16 + flen;
    size_t pad = (8 - (hdr % 8)) % 8;
    size_t total = hdr + pad + blen;
    if (total > DBUS_MAX_MSG) return NULL;
    uint8_t *data = (uint8_t *)malloc(total);
    if (!data) return NULL;
    DMsg *m = (DMsg *)calloc(1, sizeof(*m));
    if (!m) {
        free(data);
        return NULL;
    }
    data[0] = 'l';
    data[1] = type;
    data[2] = flags;
    data[3] = 1;
    data[4] = (uint8_t)blen;
    data[5] = (uint8_t)(blen >> 8);
    data[6] = (uint8_t)(blen >> 16);
    data[7] = (uint8_t)(blen >> 24);
    data[8] = (uint8_t)serial;
    data[9] = (uint8_t)(serial >> 8);
    data[10] = (uint8_t)(serial >> 16);
    data[11] = (uint8_t)(serial >> 24);
    data[12] = (uint8_t)flen;
    data[13] = (uint8_t)(flen >> 8);
    data[14] = (uint8_t)(flen >> 16);
    data[15] = (uint8_t)(flen >> 24);
    if (flen) memcpy(data + 16, fields->data, flen);
    memset(data + hdr, 0, pad);
    if (blen) memcpy(data + hdr + pad, body->data, blen);
    m->data = data;
    m->len = total;
    // Preenche os campos parseados sem re-parsear (o parse valida
    // tudo de novo — mais simples e prova o proprio montador).
    if (dmsg_parse(m, data, total) != 0) {
        dmsg_free(m);
        return NULL;
    }
    (void)body_sig;
    return m;
}

// Monta os campos comuns de uma chamada/retorno/sinal.
static DBuf *dmsg_fields_call(const char *dest, const char *path,
                              const char *iface, const char *member,
                              const char *body_sig) {
    DBuf *f = (DBuf *)malloc(sizeof(*f));
    if (!f) return NULL;
    dbuf_init(f);
    if (path && dbuf_field_str(f, 1, 'o', path)) goto fail;
    if (iface && dbuf_field_str(f, 2, 's', iface)) goto fail;
    if (member && dbuf_field_str(f, 3, 's', member)) goto fail;
    if (dest && dbuf_field_str(f, 6, 's', dest)) goto fail;
    if (body_sig && body_sig[0] && dbuf_field_str(f, 8, 'g', body_sig))
        goto fail;
    return f;
fail:
    dbuf_free(f);
    free(f);
    return NULL;
}

DMsg *dmsg_new_call(uint32_t serial, const char *dest, const char *path,
                    const char *iface, const char *member,
                    const char *body_sig, DBuf *body) {
    DBuf *f = dmsg_fields_call(dest, path, iface, member, body_sig);
    if (!f) return NULL;
    DMsg *m = dmsg_assemble(DBUS_MSG_METHOD_CALL, 0, serial, f, body_sig,
                            body);
    dbuf_free(f);
    free(f);
    return m;
}

DMsg *dmsg_new_return(uint32_t serial, uint32_t reply_serial,
                      const char *dest, const char *body_sig, DBuf *body) {
    DBuf f;
    dbuf_init(&f);
    if (dbuf_field_u32(&f, 5, reply_serial)) goto fail;
    if (dest && dbuf_field_str(&f, 6, 's', dest)) goto fail;
    if (body_sig && body_sig[0] && dbuf_field_str(&f, 8, 'g', body_sig))
        goto fail;
    {
        DMsg *m = dmsg_assemble(DBUS_MSG_METHOD_RETURN, 0x01, serial, &f,
                                body_sig, body);
        dbuf_free(&f);
        return m;
    }
fail:
    dbuf_free(&f);
    return NULL;
}

DMsg *dmsg_new_error(uint32_t serial, uint32_t reply_serial,
                     const char *dest, const char *name, const char *msg) {
    DBuf body;
    dbuf_init(&body);
    DBuf f;
    dbuf_init(&f);
    DMsg *m = NULL;
    if (dbuf_string(&body, msg)) goto out;
    if (dbuf_field_u32(&f, 5, reply_serial)) goto out;
    if (dest && dbuf_field_str(&f, 6, 's', dest)) goto out;
    if (dbuf_field_str(&f, 4, 's', name)) goto out;
    if (dbuf_field_str(&f, 8, 'g', "s")) goto out;
    m = dmsg_assemble(DBUS_MSG_ERROR, 0x01, serial, &f, "s", &body);
out:
    dbuf_free(&body);
    dbuf_free(&f);
    return m;
}

DMsg *dmsg_new_signal(uint32_t serial, const char *path,
                      const char *iface, const char *member,
                      const char *body_sig, DBuf *body) {
    DBuf *f = dmsg_fields_call(NULL, path, iface, member, body_sig);
    if (!f) return NULL;
    DMsg *m = dmsg_assemble(DBUS_MSG_SIGNAL, 0x01, serial, f, body_sig,
                            body);
    dbuf_free(f);
    free(f);
    return m;
}

void dmsg_free(DMsg *m) {
    if (!m) return;
    free(m->data);
    free(m);
}

// --- parse ---

static uint32_t rd_u32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) |
           ((uint32_t)p[3] << 24);
}

static int dmsg_parse_variant(DMsg *m, const uint8_t *p, const uint8_t *end,
                              uint8_t code, size_t *adv) {
    // p aponta p/ a assinatura (u8 len + bytes + NUL). Devolve o
    // avanco total (assinatura + valor) em *adv.
    if (p >= end) return -1;
    uint8_t sl = *p;
    if (p + 1 + sl + 1 > end) return -1;
    const char *sig = (const char *)(p + 1);
    if (sig[sl] != 0) return -1;
    const uint8_t *v = p + 1 + sl + 1;
    size_t vlen = 0;
    switch (sig[0]) {
    case 's':
    case 'o': {
        // string: alinha a 4 (relativo ao inicio da mensagem).
        size_t off = (size_t)(v - m->data);
        size_t al = (4 - (off % 4)) % 4;
        v += al;
        if (v + 4 > end) return -1;
        uint32_t n = rd_u32(v);
        if (v + 4 + n + 1 > end) return -1;
        if (v[4 + n] != 0) return -1;
        const char *s = (const char *)(v + 4);
        vlen = 4 + n + 1; // v ja avancou o `al` acima
        switch (code) {
        case 1: m->path = s; break;
        case 2: m->iface = s; break;
        case 3: m->member = s; break;
        case 4: m->error_name = s; break;
        case 6: m->dest = s; break;
        case 7: m->sender = s; break;
        default: break;
        }
        break;
    }
    case 'u': {
        size_t off = (size_t)(v - m->data);
        size_t al = (4 - (off % 4)) % 4;
        v += al;
        if (v + 4 > end) return -1;
        if (code == 5) m->reply_serial = rd_u32(v);
        vlen = 4; // v ja avancou o `al` acima
        break;
    }
    case 'g': {
        if (v >= end) return -1;
        uint8_t gl = *v;
        if (v + 1 + gl + 1 > end) return -1;
        if (code == 8) m->signature = (const char *)(v + 1);
        vlen = 1 + gl + 1;
        break;
    }
    default:
        return -1; // tipo nao suportado no cabecalho
    }
    *adv = (size_t)((v + vlen) - p);
    return 0;
}

int dmsg_parse(DMsg *m, uint8_t *data, size_t len) {
    memset(m, 0, sizeof(*m));
    m->data = data;
    m->len = len;
    m->signature = "";
    if (len < 16) return -1;
    if (data[0] != 'l') return -1; // so little-endian
    if (data[3] != 1) return -1;   // versao do protocolo
    m->type = data[1];
    m->flags = data[2];
    uint32_t blen = rd_u32(data + 4);
    m->serial = rd_u32(data + 8);
    uint32_t flen = rd_u32(data + 12);
    if (16 + flen > len) return -1;
    size_t hdr = 16 + flen;
    size_t pad = (8 - (hdr % 8)) % 8;
    if (hdr + pad + blen != len) return -1;
    m->body_off = hdr + pad;
    // Campos do cabecalho: array de structs { BYTE; VARIANT }.
    const uint8_t *p = data + 16;
    const uint8_t *end = data + 16 + flen;
    while (p < end) {
        // Struct alinhada a 8 (relativo ao inicio da mensagem).
        size_t off = (size_t)(p - data);
        size_t al = (8 - (off % 8)) % 8;
        p += al;
        if (p >= end) break;
        uint8_t code = *p++;
        size_t adv = 0;
        if (dmsg_parse_variant(m, p, end, code, &adv) != 0) return -1;
        p += adv;
    }
    return 0;
}

DMsg *dmsg_clone_with_sender(DMsg *m, const char *sender) {
    // Reconstroi a mensagem com o campo SENDER (re)escrito e o
    // corpo copiado byte a byte. Usado pelo daemon ao encaminhar.
    DBuf f;
    dbuf_init(&f);
    DBuf body;
    dbuf_init(&body);
    DMsg *out = NULL;
    if (m->path && dbuf_field_str(&f, 1, 'o', m->path)) goto done;
    if (m->iface && dbuf_field_str(&f, 2, 's', m->iface)) goto done;
    if (m->member && dbuf_field_str(&f, 3, 's', m->member)) goto done;
    if (m->error_name && dbuf_field_str(&f, 4, 's', m->error_name))
        goto done;
    if (m->reply_serial && dbuf_field_u32(&f, 5, m->reply_serial))
        goto done;
    if (m->dest && dbuf_field_str(&f, 6, 's', m->dest)) goto done;
    if (dbuf_field_str(&f, 7, 's', sender)) goto done;
    if (m->signature && m->signature[0] &&
        dbuf_field_str(&f, 8, 'g', m->signature))
        goto done;
    if (m->len > m->body_off) {
        if (dbuf_put(&body, m->data + m->body_off, m->len - m->body_off))
            goto done;
    }
    // Serial novo: o daemon usa o serial da mensagem original
    // (o destinatario casa o reply pelo reply_serial, nao pelo
    // serial da chamada — o serial so precisa ser unico por
    // remetente, e o remetente original ja o garantiu).
    out = dmsg_assemble(m->type, m->flags, m->serial, &f,
                        m->signature ? m->signature : "", &body);
done:
    dbuf_free(&f);
    dbuf_free(&body);
    return out;
}

// --- conexao ---

static uint64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000 + (uint64_t)ts.tv_nsec / 1000000;
}

int dbus_write_all(int fd, const uint8_t *buf, size_t len) {
    size_t off = 0;
    while (off < len) {
        size_t chunk = len - off;
        if (chunk > 4096) chunk = 4096; // do_write limita a 4096
        ssize_t n = write(fd, buf + off, chunk);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1; // EOF no write = peer morto
        off += (size_t)n;
    }
    return 0;
}

int dbus_read_exact(int fd, uint8_t *buf, size_t len) {
    size_t off = 0;
    while (off < len) {
        size_t chunk = len - off;
        if (chunk > 4096) chunk = 4096;
        ssize_t n = read(fd, buf + off, chunk);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1; // EOF
        off += (size_t)n;
    }
    return 0;
}

// Le uma linha terminada em \n (max len-1 chars + NUL).
static int read_line(int fd, char *out, size_t out_sz) {
    size_t n = 0;
    while (n + 1 < out_sz) {
        char c;
        ssize_t r = read(fd, &c, 1);
        if (r < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (r == 0) return -1; // EOF
        out[n++] = c;
        if (c == '\n') break;
    }
    out[n] = 0;
    return 0;
}

int dbus_connect(DConn *c) {
    memset(c, 0, sizeof(*c));
    c->fd = -1;
    const char *addr = getenv("DBUS_SESSION_BUS_ADDRESS");
    if (!addr || !*addr) addr = DBUS_BUS_ADDRESS_DEFAULT;
    // So unix:path= (o abstrato do X nao e usado aqui).
    const char *prefix = "unix:path=";
    if (strncmp(addr, prefix, strlen(prefix)) != 0) return -1;
    const char *path = addr + strlen(prefix);
    uint64_t deadline = now_ms() + 5000;
    int fd = -1;
    DMsg *hello = NULL;
    DMsg *rep = NULL;
    for (;;) {
        fd = socket(AF_UNIX, SOCK_STREAM, 0);
        if (fd < 0) return -1;
        struct sockaddr_un sa;
        memset(&sa, 0, sizeof(sa));
        sa.sun_family = AF_UNIX;
        size_t plen = strlen(path);
        if (plen >= sizeof(sa.sun_path)) {
            close(fd);
            return -1;
        }
        memcpy(sa.sun_path, path, plen + 1);
        if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) == 0) break;
        close(fd);
        fd = -1;
        if (now_ms() >= deadline) return -1;
        struct timespec rq = {0, 100 * 1000000};
        nanosleep(&rq, NULL);
    }
    c->fd = fd;
    c->next_serial = 1;
    // 1o byte: NUL (o daemon associa o SO_PEERCRED a conexao).
    uint8_t nul = 0;
    if (dbus_write_all(fd, &nul, 1) != 0) goto fail;
    // AUTH EXTERNAL <uid em hex>\r\n
    char line[128];
    snprintf(line, sizeof(line), "AUTH EXTERNAL %x\r\n", (unsigned)getuid());
    if (dbus_write_all(fd, (uint8_t *)line, strlen(line)) != 0) goto fail;
    char resp[256];
    if (read_line(fd, resp, sizeof(resp)) != 0) goto fail;
    if (strncmp(resp, "OK ", 3) != 0) goto fail;
    // Guarda o guid (depois do "OK ").
    {
        const char *g = resp + 3;
        size_t i = 0;
        while (g[i] && g[i] != '\r' && g[i] != '\n' && i < 32) {
            c->guid[i] = g[i];
            i++;
        }
        c->guid[i] = 0;
    }
    if (dbus_write_all(fd, (const uint8_t *)"BEGIN\r\n", 7) != 0) goto fail;
    // HELLO
    DBuf empty;
    dbuf_init(&empty);
    hello = dmsg_new_call(c->next_serial++,
                          "org.freedesktop.DBus",
                          "/org/freedesktop/DBus",
                          "org.freedesktop.DBus", "Hello", "", &empty);
    dbuf_free(&empty);
    if (!hello) goto fail;
    rep = dbus_call(c, hello, 5000);
    dmsg_free(hello);
    if (!rep) goto fail;
    if (rep->type != DBUS_MSG_METHOD_RETURN) {
        dmsg_free(rep);
        goto fail;
    }
    DCursor cu;
    dcur_init(&cu, rep);
    if (dcur_string(&cu, c->unique_name, sizeof(c->unique_name)) != 0) {
        dmsg_free(rep);
        goto fail;
    }
    dmsg_free(rep);
    return 0;
fail:
    if (c->fd >= 0) close(c->fd);
    c->fd = -1;
    return -1;
}

void dbus_disconnect(DConn *c) {
    if (c->fd >= 0) close(c->fd);
    c->fd = -1;
}

int dbus_read_msg(DConn *c, DMsg **out) {
    uint8_t hdr[16];
    if (dbus_read_exact(c->fd, hdr, 16) != 0) return -1;
    if (hdr[0] != 'l' || hdr[3] != 1) return -1;
    uint32_t blen = rd_u32(hdr + 4);
    uint32_t flen = rd_u32(hdr + 12);
    size_t total = 16 + flen;
    total += (8 - (total % 8)) % 8;
    total += blen;
    if (total > DBUS_MAX_MSG || total < 16) return -1;
    uint8_t *data = (uint8_t *)malloc(total);
    if (!data) return -1;
    memcpy(data, hdr, 16);
    if (dbus_read_exact(c->fd, data + 16, total - 16) != 0) {
        free(data);
        return -1;
    }
    DMsg *m = (DMsg *)calloc(1, sizeof(*m));
    if (!m) {
        free(data);
        return -1;
    }
    if (dmsg_parse(m, data, total) != 0) {
        dmsg_free(m);
        return -1;
    }
    *out = m;
    return 0;
}

int dbus_send(DConn *c, DMsg *m) {
    return dbus_write_all(c->fd, m->data, m->len);
}

// Espera uma mensagem (com timeout). Devolve 0 com *out, -1 timeout/EOF.
static int dbus_read_msg_timeout(DConn *c, DMsg **out, int timeout_ms) {
    uint64_t deadline = now_ms() + (uint64_t)timeout_ms;
    for (;;) {
        struct pollfd pfd;
        pfd.fd = c->fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int r = poll(&pfd, 1, 10);
        if (r < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (r > 0 && (pfd.revents & (POLLIN | POLLHUP | POLLERR))) {
            return dbus_read_msg(c, out);
        }
        if (now_ms() >= deadline) return -1;
    }
}

DMsg *dbus_call(DConn *c, DMsg *call, int timeout_ms) {
    uint32_t serial = call->serial;
    if (dbus_send(c, call) != 0) return NULL;
    uint64_t deadline = now_ms() + (uint64_t)timeout_ms;
    for (;;) {
        int left = (int)(deadline - now_ms());
        if (left < 0) left = 0;
        DMsg *m = NULL;
        if (dbus_read_msg_timeout(c, &m, left) != 0) return NULL;
        if ((m->type == DBUS_MSG_METHOD_RETURN ||
             m->type == DBUS_MSG_ERROR) &&
            m->reply_serial == serial) {
            return m;
        }
        // Sinal (ou reply de outra chamada): guarda os sinais p/
        // o dbus_wait_signal; o resto descarta.
        if (m->type == DBUS_MSG_SIGNAL && c->n_pending < 4) {
            c->pending[c->n_pending++] = m;
        } else {
            dmsg_free(m);
        }
        if (now_ms() >= deadline) return NULL;
    }
}

DMsg *dbus_wait_signal(DConn *c, int timeout_ms) {
    // Drena primeiro os sinais guardados por um dbus_call anterior.
    if (c->n_pending > 0) {
        DMsg *s = c->pending[0];
        for (int i = 1; i < c->n_pending; i++)
            c->pending[i - 1] = c->pending[i];
        c->n_pending--;
        return s;
    }
    uint64_t deadline = now_ms() + (uint64_t)timeout_ms;
    for (;;) {
        int left = (int)(deadline - now_ms());
        if (left < 0) left = 0;
        DMsg *m = NULL;
        if (dbus_read_msg_timeout(c, &m, left) != 0) return NULL;
        if (m->type == DBUS_MSG_SIGNAL) return m;
        dmsg_free(m);
        if (now_ms() >= deadline) return NULL;
    }
}

int dbus_request_name(DConn *c, const char *name, uint32_t *res_out) {
    DBuf body;
    dbuf_init(&body);
    int r = -1;
    uint32_t res = 0;
    DMsg *call = NULL;
    DMsg *rep = NULL;
    if (dbuf_string(&body, name)) goto out;
    if (dbuf_u32(&body, 0)) goto out; // flags: nenhum
    call = dmsg_new_call(c->next_serial++, "org.freedesktop.DBus",
                         "/org/freedesktop/DBus",
                         "org.freedesktop.DBus", "RequestName",
                         "su", &body);
    if (!call) goto out;
    rep = dbus_call(c, call, 5000);
    if (!rep) goto out;
    if (rep->type == DBUS_MSG_METHOD_RETURN) {
        DCursor cu;
        dcur_init(&cu, rep);
        if (dcur_u32(&cu, &res) == 0) {
            if (res_out) *res_out = res;
            r = 0;
        }
    }
out:
    dmsg_free(rep);
    dmsg_free(call);
    dbuf_free(&body);
    return r;
}

int dbus_add_match(DConn *c, const char *rule) {
    DBuf body;
    dbuf_init(&body);
    int r = -1;
    DMsg *call = NULL;
    DMsg *rep = NULL;
    if (dbuf_string(&body, rule)) goto out;
    call = dmsg_new_call(c->next_serial++, "org.freedesktop.DBus",
                         "/org/freedesktop/DBus",
                         "org.freedesktop.DBus", "AddMatch", "s",
                         &body);
    if (!call) goto out;
    rep = dbus_call(c, call, 5000);
    if (!rep) goto out;
    if (rep->type == DBUS_MSG_METHOD_RETURN) r = 0;
out:
    dmsg_free(rep);
    dmsg_free(call);
    dbuf_free(&body);
    return r;
}

int dbus_call_noargs(DConn *c, const char *dest, const char *path,
                     const char *iface, const char *member,
                     DMsg **reply_out) {
    DBuf body;
    dbuf_init(&body);
    DMsg *call = dmsg_new_call(c->next_serial++, dest, path, iface, member,
                               "", &body);
    dbuf_free(&body);
    if (!call) return -1;
    DMsg *rep = dbus_call(c, call, 5000);
    dmsg_free(call);
    if (!rep) return -1;
    *reply_out = rep;
    return 0;
}

// --- cursor ---

void dcur_init(DCursor *cu, DMsg *m) {
    cu->base = m->data;
    cu->p = m->data + m->body_off;
    cu->end = m->data + m->len;
}

static int dcur_align(DCursor *cu, size_t a) {
    size_t off = (size_t)(cu->p - cu->base);
    size_t pad = (a - (off % a)) % a;
    if (cu->p + pad > cu->end) return -1;
    cu->p += pad;
    return 0;
}

static int dcur_bytes(DCursor *cu, void *out, size_t n) {
    if (cu->p + n > cu->end) return -1;
    memcpy(out, cu->p, n);
    cu->p += n;
    return 0;
}

int dcur_u8(DCursor *cu, uint8_t *v) { return dcur_bytes(cu, v, 1); }

int dcur_u32(DCursor *cu, uint32_t *v) {
    if (dcur_align(cu, 4)) return -1;
    uint8_t b[4];
    if (dcur_bytes(cu, b, 4)) return -1;
    *v = rd_u32(b);
    return 0;
}

int dcur_i32(DCursor *cu, int32_t *v) {
    uint32_t u;
    if (dcur_u32(cu, &u)) return -1;
    *v = (int32_t)u;
    return 0;
}

int dcur_u64(DCursor *cu, uint64_t *v) {
    if (dcur_align(cu, 8)) return -1;
    uint8_t b[8];
    if (dcur_bytes(cu, b, 8)) return -1;
    uint64_t x = 0;
    for (int i = 0; i < 8; i++) x |= (uint64_t)b[i] << (8 * i);
    *v = x;
    return 0;
}

int dcur_bool(DCursor *cu, int *v) {
    uint32_t u;
    if (dcur_u32(cu, &u)) return -1;
    *v = u != 0;
    return 0;
}

int dcur_string(DCursor *cu, char *out, size_t out_sz) {
    if (dcur_align(cu, 4)) return -1;
    uint32_t n;
    if (dcur_u32(cu, &n)) return -1;
    if (cu->p + n + 1 > cu->end) return -1;
    size_t cpy = n < out_sz - 1 ? n : out_sz - 1;
    memcpy(out, cu->p, cpy);
    out[cpy] = 0;
    cu->p += n + 1; // bytes + NUL
    return 0;
}

int dcur_variant_sig(DCursor *cu, char *out, size_t out_sz) {
    uint8_t n;
    if (dcur_u8(cu, &n)) return -1;
    if (cu->p + n + 1 > cu->end) return -1;
    size_t cpy = n < out_sz - 1 ? n : out_sz - 1;
    memcpy(out, cu->p, cpy);
    out[cpy] = 0;
    cu->p += n + 1;
    return 0;
}

int dcur_variant_string(DCursor *cu, char *out, size_t out_sz) {
    char sig[16];
    if (dcur_variant_sig(cu, sig, sizeof(sig))) return -1;
    if (strcmp(sig, "s") != 0) return -1;
    return dcur_string(cu, out, out_sz);
}

int dcur_variant_u32(DCursor *cu, uint32_t *v) {
    char sig[16];
    if (dcur_variant_sig(cu, sig, sizeof(sig))) return -1;
    if (strcmp(sig, "u") != 0) return -1;
    return dcur_u32(cu, v);
}

int dcur_variant_bool(DCursor *cu, int *v) {
    char sig[16];
    if (dcur_variant_sig(cu, sig, sizeof(sig))) return -1;
    if (strcmp(sig, "b") != 0) return -1;
    return dcur_bool(cu, v);
}

int dcur_variant_skip(DCursor *cu) {
    char sig[16];
    if (dcur_variant_sig(cu, sig, sizeof(sig))) return -1;
    switch (sig[0]) {
    case 's':
    case 'o': {
        char tmp[8];
        return dcur_string(cu, tmp, sizeof(tmp));
    }
    case 'u':
    case 'i':
    case 'b': {
        uint32_t u;
        return dcur_u32(cu, &u);
    }
    case 'x':
    case 't':
    case 'd': {
        uint64_t u;
        return dcur_u64(cu, &u);
    }
    case 'y': {
        uint8_t u;
        return dcur_u8(cu, &u);
    }
    case 'a': {
        // Array: u32 len + conteudo (so 'as' e suportado aqui).
        if (dcur_align(cu, 4)) return -1;
        uint32_t n;
        if (dcur_u32(cu, &n)) return -1;
        if (cu->p + n > cu->end) return -1;
        cu->p += n;
        return 0;
    }
    default:
        return -1;
    }
}

int dcur_array_string(DCursor *cu, char out[][64], int max) {
    if (dcur_align(cu, 4)) return -1;
    uint32_t n;
    if (dcur_u32(cu, &n)) return -1;
    if (cu->p + n > cu->end) return -1;
    const uint8_t *arr_end = cu->p + n;
    int count = 0;
    while (cu->p < arr_end && count < max) {
        if (dcur_string(cu, out[count], 64)) return -1;
        count++;
    }
    cu->p = arr_end;
    return count;
}

int dcur_dict_string(DCursor *cu, char keys[][64], char vals[][256],
                     int max) {
    if (dcur_align(cu, 4)) return -1;
    uint32_t n;
    if (dcur_u32(cu, &n)) return -1;
    if (cu->p + n > cu->end) return -1;
    const uint8_t *arr_end = cu->p + n;
    int count = 0;
    while (cu->p < arr_end && count < max) {
        // Dict entry: struct alinhada a 8.
        if (dcur_align(cu, 8)) return -1;
        if (dcur_string(cu, keys[count], 64)) return -1;
        if (dcur_variant_string(cu, vals[count], 256)) {
            // Valor nao-string: este helper so suporta valores
            // string (o GetAll do settingsd so guarda strings).
            return -1;
        }
        count++;
    }
    cu->p = arr_end;
    return count;
}
