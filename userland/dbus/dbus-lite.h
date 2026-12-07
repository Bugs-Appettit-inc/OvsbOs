// userland/dbus/dbus-lite.h — biblioteca cliente D-Bus minima (Fase 8 item 31).
//
// Protocolo de fio REAL do D-Bus (little-endian), sem libdbus: AUTH
// EXTERNAL (o daemon confere o uid via SO_PEERCRED), HELLO, method
// calls, replies, errors, sinais. Subconjunto de tipos: y b n q i u
// x t d s o g, arrays, structs, variantes e dict entries — o
// suficiente p/ Notify (a{sv}), Properties (v, a{sv}) e os metodos
// do org.freedesktop.DBus.
//
// Regras de alinhamento (spec do D-Bus): todo alinhamento e relativo
// ao inicio da mensagem. Como o array de campos do cabecalho comeca
// no offset 16 (multiplo de 8) e o corpo comeca alinhado a 8, montar
// campos e corpo em buffers separados com alinhamento relativo ao
// inicio do buffer da o mesmo layout. O cursor de leitura alinha
// relativo ao inicio da mensagem (campo `base`).
//
// Limites honestos: mensagem maxima 64 KiB; sem suporte a fd passing
// (UNIX_FDS), sem big-endian, sem autenticacao ANONYMOUS (so
// EXTERNAL), sem system bus (so session bus).

#ifndef ORRA_DBUS_LITE_H
#define ORRA_DBUS_LITE_H

#include <stdint.h>
#include <stddef.h>

#define DBUS_MAX_MSG 65536
#define DBUS_BUS_ADDRESS_DEFAULT "unix:path=/tmp/dbus-session"

// Mensagem: 1=METHOD_CALL, 2=METHOD_RETURN, 3=ERROR, 4=SIGNAL.
#define DBUS_MSG_METHOD_CALL 1
#define DBUS_MSG_METHOD_RETURN 2
#define DBUS_MSG_ERROR 3
#define DBUS_MSG_SIGNAL 4

// --- buffer crescente (writer) ---
typedef struct {
    uint8_t *data;
    size_t len, cap;
} DBuf;

void dbuf_init(DBuf *b);
void dbuf_free(DBuf *b);
int dbuf_put(DBuf *b, const void *p, size_t n);
// Alinha b->len p/ multiplo de a (relativo ao inicio do buffer).
int dbuf_align(DBuf *b, size_t a);
int dbuf_u8(DBuf *b, uint8_t v);
int dbuf_u16(DBuf *b, uint16_t v);
int dbuf_u32(DBuf *b, uint32_t v);
int dbuf_u64(DBuf *b, uint64_t v);
int dbuf_i32(DBuf *b, int32_t v);
int dbuf_bool(DBuf *b, int v);
// STRING: u32 len + bytes + NUL (alinhamento 4).
int dbuf_string(DBuf *b, const char *s);
// SIGNATURE: u8 len + bytes + NUL (alinhamento 1).
int dbuf_signature(DBuf *b, const char *s);
// Reserva o u32 de tamanho de um array; devolve a posicao p/
// dbuf_array_len_fill. O tamanho e len_atual - (pos + 4).
int dbuf_array_len_placeholder(DBuf *b, size_t *pos_out);
void dbuf_array_len_fill(DBuf *b, size_t pos);
// Campo de cabecalho: struct { BYTE codigo; VARIANT valor }.
// `sig` e a assinatura do valor ("s", "o", "u"); o valor ja vem
// montado em `val` (corpo da variante, sem a assinatura).
int dbuf_header_field(DBuf *b, uint8_t code, const char *sig, DBuf *val);

// --- mensagem ---
typedef struct {
    uint8_t *data; // buffer dono (liberar com dmsg_free)
    size_t len;
    uint8_t type;
    uint8_t flags;
    uint32_t serial;
    uint32_t reply_serial; // 0 se ausente
    // Ponteiros p/ dentro de data (strings ja NUL-terminadas no fio).
    const char *path;
    const char *iface;
    const char *member;
    const char *dest;
    const char *sender;
    const char *error_name;
    const char *signature; // assinatura do corpo ("" se ausente)
    size_t body_off;
} DMsg;

// Monta uma mensagem a partir dos campos + corpo ja montado.
// `fields` e o array de campos do cabecalho (DBuf montado com
// dbuf_header_field); `body_sig` e a assinatura do corpo ("" ou
// NULL = sem corpo). O serial e atribuido pelo chamador.
DMsg *dmsg_assemble(uint8_t type, uint8_t flags, uint32_t serial,
                    DBuf *fields, const char *body_sig, DBuf *body);
DMsg *dmsg_new_call(uint32_t serial, const char *dest, const char *path,
                    const char *iface, const char *member,
                    const char *body_sig, DBuf *body);
DMsg *dmsg_new_return(uint32_t serial, uint32_t reply_serial,
                      const char *dest, const char *body_sig, DBuf *body);
DMsg *dmsg_new_error(uint32_t serial, uint32_t reply_serial,
                     const char *dest, const char *name, const char *msg);
DMsg *dmsg_new_signal(uint32_t serial, const char *path,
                      const char *iface, const char *member,
                      const char *body_sig, DBuf *body);
void dmsg_free(DMsg *m);
// Parse do buffer (nao copia: os ponteiros apontam p/ dentro de
// data; o DMsg passa a ser dono do buffer). Devolve 0 ok, -1 erro.
int dmsg_parse(DMsg *m, uint8_t *data, size_t len);
// Copia da mensagem com o campo SENDER (re)escrito — o que o daemon
// faz ao encaminhar (o cliente nunca manda SENDER; so o daemon poe).
DMsg *dmsg_clone_with_sender(DMsg *m, const char *sender);

// --- conexao ---
typedef struct {
    int fd;
    uint32_t next_serial;
    char unique_name[32];
    char guid[33];
    // Sinais que chegaram durante um dbus_call (antes do reply):
    // o dbus_call os guarda aqui em vez de descartar, e o
    // dbus_wait_signal os drena primeiro. Sem isso, um sinal
    // emitido pelo servico antes do reply (ex.: o notifyd emite
    // NotificationClosed antes de responder o CloseNotification)
    // se perdia e o dbus_wait_signal dava timeout.
    DMsg *pending[4];
    int n_pending;
} DConn;

// Conecta no barramento de sessao (DBUS_SESSION_BUS_ADDRESS ou o
// padrao), faz AUTH EXTERNAL + BEGIN + HELLO. Tenta por ate 5 s
// (o daemon pode ainda estar subindo quando o servico arranca).
// Devolve 0 ok, -1 erro.
int dbus_connect(DConn *c);
void dbus_disconnect(DConn *c);
// Escreve todos os bytes (loop; o write do kernel pode ser parcial
// — ver do_write em syscall.rs). Devolve 0 ok, -1 erro/EOF.
int dbus_write_all(int fd, const uint8_t *buf, size_t len);
// Le exatamente len bytes (loop; 0 = EOF). Devolve 0 ok, -1 erro/EOF.
int dbus_read_exact(int fd, uint8_t *buf, size_t len);
// Le UMA mensagem completa (bloqueia ate chegar). Devolve 0 ok,
// -1 EOF/erro (o DMsg nao e alocado nesse caso).
int dbus_read_msg(DConn *c, DMsg **out);
// Envia a mensagem. Devolve 0 ok, -1 erro.
int dbus_send(DConn *c, DMsg *m);
// Chamada sincrona: envia e espera o reply com o mesmo serial.
// Sinais que chegarem no meio sao GUARDADOS na fila pending da
// conexao (nao descartados — ver DConn) p/ o dbus_wait_signal.
// Timeout em ms. Devolve o reply (METHOD_RETURN ou ERROR) ou
// NULL em timeout/EOF.
DMsg *dbus_call(DConn *c, DMsg *call, int timeout_ms);
// Le mensagens ate chegar um SIGNAL (ou timeout). Devolve o sinal
// ou NULL. Usado pelo dbustest p/ provar o broadcast do daemon.
// Devolve os sinais na ordem de chegada: o chamador filtra por
// member — o primeiro pode ser um sinal antigo guardado (ex.: o
// NameAcquired que o daemon manda apos o HELLO).
DMsg *dbus_wait_signal(DConn *c, int timeout_ms);
// Atalhos p/ o daemon (org.freedesktop.DBus).
int dbus_request_name(DConn *c, const char *name, uint32_t *res_out);
int dbus_add_match(DConn *c, const char *rule);
int dbus_call_noargs(DConn *c, const char *dest, const char *path,
                     const char *iface, const char *member, DMsg **reply_out);

// --- cursor de leitura do corpo ---
typedef struct {
    const uint8_t *base; // inicio da mensagem (p/ alinhamento)
    const uint8_t *p;
    const uint8_t *end;
} DCursor;

void dcur_init(DCursor *cu, DMsg *m);
int dcur_u8(DCursor *cu, uint8_t *v);
int dcur_u32(DCursor *cu, uint32_t *v);
int dcur_i32(DCursor *cu, int32_t *v);
int dcur_u64(DCursor *cu, uint64_t *v);
int dcur_bool(DCursor *cu, int *v);
// Le STRING/OBJECT_PATH (copia com NUL; trunca se nao couber).
int dcur_string(DCursor *cu, char *out, size_t out_sz);
// Le a assinatura de uma variante (sem o valor).
int dcur_variant_sig(DCursor *cu, char *out, size_t out_sz);
// Le variante contendo string ("s"): pula a assinatura e le o valor.
int dcur_variant_string(DCursor *cu, char *out, size_t out_sz);
// Le variante contendo uint32 ("u").
int dcur_variant_u32(DCursor *cu, uint32_t *v);
// Le variante contendo booleano ("b").
int dcur_variant_bool(DCursor *cu, int *v);
// Pula uma variante inteira (qualquer tipo basico ou array de string).
int dcur_variant_skip(DCursor *cu);
// Array de strings: le o tamanho e itera. Devolve o numero de
// elementos lidos ou -1 em erro. `out[i]` tem ate 63 chars + NUL.
int dcur_array_string(DCursor *cu, char out[][64], int max);
// Dict a{sv} com valores string: le ate `max` pares chave/valor.
// Devolve o numero de pares ou -1 em erro.
int dcur_dict_string(DCursor *cu, char keys[][64], char vals[][256], int max);

#endif
