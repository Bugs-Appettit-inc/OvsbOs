// /bin/audiod — daemon de audio em userspace (Fase 8 item 33).
//
// O dono exclusivo do /dev/dsp no desktop: aceita varios clientes
// no socket Unix /tmp/orra-audio, mixa os fluxos PCM (48 kHz S16
// stereo, o formato fixo do AC97) com volume por cliente + volume
// master, e toca o mix no /dev/dsp. Controle de volume/mute por
// mensagens CTL no mesmo socket (ver userland/audio/audio-lite.h).
//
// Single-threaded, poll() sobre o ouvinte + clientes + /dev/dsp
// (mesmo molde do dbus-daemon, item 31). Cada cliente tem um anel
// de 256 KiB (1,36 s de audio) — o cliente escreve rapido e o
// daemon drena em tempo real; quando o anel enche, o cliente
// bloqueia no send (flow control pelo proprio socket).
//
// Dreno exato: quando o cliente manda QUIT (ou fecha a conexao), o
// daemon NAO descarta o resto do anel — marca o cliente como
// "draining" e continua mixando ate o anel esvaziar; so entao
// responde DRAINED (QUIT) e fecha. Sem isso o fim de cada musica
// seria cortado.
//
// Sobe pelo xstart (desktop), depois do dbus-daemon. Sem o AC97
// (QEMU sem -device AC97) sai com erro — sem som, sem daemon.

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#include "../audio/audio-lite.h"

#define MAX_CLIENTS 16
#define RING_BYTES (256 * 1024) // 1,36 s por cliente
#define MIX_FRAMES 512          // 2048 B por chunk mixado
#define MIX_BYTES (MIX_FRAMES * 4)

struct client {
    int used;
    int fd;            // -1 se ja fechado (draining por EOF)
    int id;
    int draining;      // QUIT/EOF recebido: sem mais dados, so drena
    int want_drained;  // responde DRAINED quando o anel esvaziar
    int drained_sent;  // DRAINED ja enviado; esperando o EOF do cliente
    int streaming;     // ja mandou ao menos um frame PCM
    unsigned vol;      // 0-100 (padrao 100)
    char name[32];
    uint8_t *ring;     // RING_BYTES
    size_t head;       // posicao de escrita (bytes, modulo RING_BYTES)
    size_t tail;       // posicao de leitura (bytes, modulo RING_BYTES)
    size_t used_bytes; // bytes no anel
    uint8_t inbuf[AUDIO_MAX_PAYLOAD + 8];
    size_t inlen;
};

static struct client g_clients[MAX_CLIENTS];
static int g_next_id = 1;
static unsigned g_master_vol = 100;
static int g_muted = 0;
static int g_dsp = -1;

static void logline(const char *s) {
    printf("AUDIOD: %s\n", s);
    fflush(stdout);
}

// --- anel por cliente ---

static size_t ring_free(struct client *c) {
    return RING_BYTES - c->used_bytes;
}

// Copia `n` bytes p/ o anel (o chamador garante espaco).
static void ring_push(struct client *c, const uint8_t *p, size_t n) {
    size_t first = RING_BYTES - c->head;
    if (first > n) first = n;
    memcpy(c->ring + c->head, p, first);
    if (n > first) memcpy(c->ring, p + first, n - first);
    c->head = (c->head + n) % RING_BYTES;
    c->used_bytes += n;
}

// Copia ate `n` bytes DO anel p/ `p` (sem avancar — o mix usa
// ring_consume depois). Devolve os bytes copiados.
static size_t ring_peek(struct client *c, uint8_t *p, size_t n) {
    if (n > c->used_bytes) n = c->used_bytes;
    size_t first = RING_BYTES - c->tail;
    if (first > n) first = n;
    memcpy(p, c->ring + c->tail, first);
    if (n > first) memcpy(p + first, c->ring, n - first);
    return n;
}

static void ring_consume(struct client *c, size_t n) {
    if (n > c->used_bytes) n = c->used_bytes;
    c->tail = (c->tail + n) % RING_BYTES;
    c->used_bytes -= n;
}

// --- clientes ---

static struct client *client_alloc(int fd) {
    for (int i = 0; i < MAX_CLIENTS; i++) {
        if (g_clients[i].used) continue;
        struct client *c = &g_clients[i];
        memset(c, 0, sizeof(*c));
        c->used = 1;
        c->fd = fd;
        c->id = g_next_id++;
        c->vol = 100;
        snprintf(c->name, sizeof(c->name), "cliente-%d", c->id);
        c->ring = (uint8_t *)malloc(RING_BYTES);
        if (!c->ring) {
            c->used = 0;
            return NULL;
        }
        return c;
    }
    return NULL;
}

static void drop_client(struct client *c) {
    char msg[80];
    snprintf(msg, sizeof(msg), "cliente %d (%s) saiu", c->id, c->name);
    logline(msg);
    if (c->fd >= 0) close(c->fd);
    free(c->ring);
    c->ring = NULL;
    c->used = 0;
}

// Ha trabalho de mix pendente? (algum cliente com dados, ou algum
// cliente streaming conectado — nesse caso o mix e silencio, p/
// manter o fluxo continuo enquanto o cliente esta ativo.)
static int mix_pending(void) {
    for (int i = 0; i < MAX_CLIENTS; i++) {
        struct client *c = &g_clients[i];
        if (!c->used) continue;
        if (c->used_bytes > 0) return 1;
        if (c->streaming && !c->draining && c->fd >= 0) return 1;
    }
    return 0;
}

static int clamp16(int v) {
    if (v > 32767) return 32767;
    if (v < -32768) return -32768;
    return v;
}

// Mixa um chunk (512 frames) e escreve no /dev/dsp. Devolve 0 ok,
// -1 erro de escrita.
static int mix_once(void) {
    static int16_t mix[MIX_FRAMES * 2];
    static uint8_t tmp[MIX_BYTES];
    unsigned eff_master = g_muted ? 0 : g_master_vol;
    for (int f = 0; f < MIX_FRAMES * 2; f++) mix[f] = 0;
    int any_data = 0;
    for (int i = 0; i < MAX_CLIENTS; i++) {
        struct client *c = &g_clients[i];
        if (!c->used || c->used_bytes == 0) continue;
        any_data = 1;
        size_t n = ring_peek(c, tmp, MIX_BYTES);
        size_t frames = n / 4;
        unsigned eff = (c->vol * eff_master) / 100; // 0-100
        for (size_t f = 0; f < frames * 2; f++) {
            int s = (int)(int16_t)(tmp[f * 2] | (tmp[f * 2 + 1] << 8));
            mix[f] += clamp16((s * (int)eff) / 100);
        }
        ring_consume(c, frames * 4);
    }
    // Clamp final (a soma de varios clientes pode passar de int16).
    static uint8_t out[MIX_BYTES];
    for (int f = 0; f < MIX_FRAMES * 2; f++) {
        int v = clamp16((int)mix[f]);
        out[f * 2] = (uint8_t)(v & 0xFF);
        out[f * 2 + 1] = (uint8_t)((v >> 8) & 0xFF);
    }
    (void)any_data;
    ssize_t w = write(g_dsp, out, MIX_BYTES);
    if (w != MIX_BYTES) {
        char msg[64];
        snprintf(msg, sizeof(msg), "erro: write dsp=%d", (int)w);
        logline(msg);
        return -1;
    }
    // Cliente em draining com o anel vazio: dreno completo.
    // Envia o DRAINED e MANTEM o cliente ate o EOF dele — fechar
    // o fd logo apos o send pode descartar o frame antes do
    // cliente ler (o close marca o endpoint como morto; o peer
    // ve POLLHUP). O cliente fecha sozinho apos ler o DRAINED e
    // o EOF derruba o slot (ver client_eof).
    for (int i = 0; i < MAX_CLIENTS; i++) {
        struct client *c = &g_clients[i];
        if (!c->used || !c->draining || c->used_bytes > 0) continue;
        if (c->fd < 0) {
            drop_client(c);
            continue;
        }
        if (c->want_drained && !c->drained_sent) {
            audio_send_frame(c->fd, AUDIO_MSG_DRAINED, NULL, 0);
            c->drained_sent = 1;
            c->want_drained = 0;
        } else if (!c->want_drained && !c->drained_sent) {
            // Draining por EOF com fd aberto nao acontece (o EOF
            // fecha o fd) — por seguranca, derruba.
            drop_client(c);
        }
    }
    return 0;
}

// --- comandos CTL (texto) ---

static int ctl_handle(struct client *c, const char *cmd, size_t len) {
    char buf[128];
    char reply[256];
    char logbuf[160];
    if (len >= sizeof(buf)) len = sizeof(buf) - 1;
    memcpy(buf, cmd, len);
    buf[len] = 0;
    snprintf(logbuf, sizeof(logbuf), "ctl '%s' (cliente %d)", buf, c->id);
    logline(logbuf);

    // Parse simples por prefixo.
    if (strncmp(buf, "vol", 3) == 0 && (buf[3] == 0 || buf[3] == ' ')) {
        if (buf[3] == 0) {
            snprintf(reply, sizeof(reply), "volume=%u", g_master_vol);
            audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
            audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "OK", 2);
            return 0;
        }
        int v = atoi(buf + 4);
        if (v < 0 || v > 100) {
            audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "ERR volume 0-100", 16);
            return 0;
        }
        g_master_vol = (unsigned)v;
        snprintf(reply, sizeof(reply), "OK volume=%u", g_master_vol);
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
        return 0;
    }
    if (strcmp(buf, "mute") == 0) {
        g_muted = 1;
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "OK mute=1", 9);
        return 0;
    }
    if (strcmp(buf, "unmute") == 0) {
        g_muted = 0;
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "OK mute=0", 9);
        return 0;
    }
    if (strcmp(buf, "status") == 0) {
        int nclients = 0;
        for (int i = 0; i < MAX_CLIENTS; i++)
            if (g_clients[i].used) nclients++;
        snprintf(reply, sizeof(reply), "volume=%u", g_master_vol);
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
        snprintf(reply, sizeof(reply), "mute=%d", g_muted);
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
        snprintf(reply, sizeof(reply), "clientes=%d", nclients);
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
        snprintf(reply, sizeof(reply), "tocando=%d", mix_pending() ? 1 : 0);
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "OK", 2);
        return 0;
    }
    if (strcmp(buf, "list") == 0) {
        for (int i = 0; i < MAX_CLIENTS; i++) {
            struct client *cl = &g_clients[i];
            if (!cl->used) continue;
            snprintf(reply, sizeof(reply), "cliente %d %s vol=%u buf=%u frames",
                     cl->id, cl->name, cl->vol, (unsigned)(cl->used_bytes / 4));
            audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
        }
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "OK", 2);
        return 0;
    }
    if (strncmp(buf, "clientvol ", 10) == 0) {
        int id = 0, v = -1;
        if (sscanf(buf + 10, "%d %d", &id, &v) == 2 && v >= 0 && v <= 100) {
            for (int i = 0; i < MAX_CLIENTS; i++) {
                struct client *cl = &g_clients[i];
                if (cl->used && cl->id == id) {
                    cl->vol = (unsigned)v;
                    snprintf(reply, sizeof(reply), "OK cliente %d vol=%u", id, cl->vol);
                    audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, reply, (uint32_t)strlen(reply));
                    return 0;
                }
            }
        }
        audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "ERR sem esse cliente", 19);
        return 0;
    }
    audio_send_frame(c->fd, AUDIO_MSG_CTL_REPLY, "ERR comando desconhecido", 23);
    return 0;
}

// --- frames de um cliente ---

// Processa os frames completos em c->inbuf. Devolve 0 ok, -1 p/
// derrubar o cliente (frame invalido).
static int client_feed(struct client *c) {
    for (;;) {
        if (c->inlen < 8) return 0;
        uint32_t type = (uint32_t)c->inbuf[0] |
                        ((uint32_t)c->inbuf[1] << 8) |
                        ((uint32_t)c->inbuf[2] << 16) |
                        ((uint32_t)c->inbuf[3] << 24);
        uint32_t len = (uint32_t)c->inbuf[4] |
                       ((uint32_t)c->inbuf[5] << 8) |
                       ((uint32_t)c->inbuf[6] << 16) |
                       ((uint32_t)c->inbuf[7] << 24);
        if (len > AUDIO_MAX_PAYLOAD) return -1;
        if (c->inlen < 8 + len) return 0; // frame incompleto: espera
        uint8_t *pl = c->inbuf + 8;
        switch (type) {
        case AUDIO_MSG_PCM: {
            if (c->draining) break; // ignora PCM depois do QUIT
            if (len % 4 != 0) return -1;
            if (len > ring_free(c)) {
                // Anel cheio: descarta o frame (o cliente ja esta
                // bloqueado no send — o daemon leu o frame mas nao
                // cabe; descartar evita travar o fluxo. O caso
                // normal nao chega aqui: o poll so inclui o cliente
                // quando ha espaco p/ ao menos 4 KiB.
                break;
            }
            c->streaming = 1;
            ring_push(c, pl, len);
            break;
        }
        case AUDIO_MSG_SETVOL:
            if (len == 4) {
                unsigned v = (unsigned)pl[0] | ((unsigned)pl[1] << 8) |
                             ((unsigned)pl[2] << 16) | ((unsigned)pl[3] << 24);
                if (v <= 100) c->vol = v;
            }
            break;
        case AUDIO_MSG_SETNAME:
            if (len < sizeof(c->name)) {
                memcpy(c->name, pl, len);
                c->name[len] = 0;
            }
            break;
        case AUDIO_MSG_QUIT:
            if (!c->draining) {
                c->draining = 1;
                c->want_drained = 1;
                // Anel ja vazio: responde na hora, mas NAO fecha —
                // o cliente fecha apos ler o DRAINED (ver mix_once).
                if (c->used_bytes == 0) {
                    audio_send_frame(c->fd, AUDIO_MSG_DRAINED, NULL, 0);
                    c->drained_sent = 1;
                    c->want_drained = 0;
                }
            }
            break;
        case AUDIO_MSG_CTL:
            if (c->fd >= 0) ctl_handle(c, (const char *)pl, len);
            break;
        default:
            return -1; // tipo desconhecido
        }
        size_t total = 8 + len;
        memmove(c->inbuf, c->inbuf + total, c->inlen - total);
        c->inlen -= total;
    }
}

static void client_eof(struct client *c) {
    // EOF: sem mais dados; o resto do anel ainda toca (draining).
    if (c->used_bytes == 0) {
        drop_client(c);
        return;
    }
    c->draining = 1;
    c->want_drained = 0;
    if (c->fd >= 0) {
        close(c->fd);
        c->fd = -1;
    }
    char msg[80];
    snprintf(msg, sizeof(msg), "cliente %d (%s) fechou, drenando %u frames",
             c->id, c->name, (unsigned)(c->used_bytes / 4));
    logline(msg);
}

int main(void) {
    printf("AUDIOD: daemon de audio (item 33) — mixer em /tmp/orra-audio\n");
    fflush(stdout);
    g_dsp = open("/dev/dsp", O_WRONLY);
    if (g_dsp < 0) {
        printf("AUDIOD: sem /dev/dsp (sem AC97) — saindo\n");
        fflush(stdout);
        return 1;
    }
    int fmt = 0x10; // AFMT_S16_LE
    if (ioctl(g_dsp, 0xC0045005, &fmt) != 0) {
        printf("AUDIOD: setfmt falhou\n");
        return 1;
    }
    int speed = 48000;
    if (ioctl(g_dsp, 0xC0045002, &speed) != 0) {
        printf("AUDIOD: speed falhou\n");
        return 1;
    }
    int ch = 2;
    if (ioctl(g_dsp, 0xC0045006, &ch) != 0) {
        printf("AUDIOD: channels falhou\n");
        return 1;
    }

    int listener = socket(AF_UNIX, SOCK_STREAM, 0);
    if (listener < 0) {
        printf("AUDIOD: socket falhou errno=%d\n", errno);
        return 1;
    }
    struct sockaddr_un sa;
    memset(&sa, 0, sizeof(sa));
    sa.sun_family = AF_UNIX;
    strcpy(sa.sun_path, ORRA_AUDIO_PATH);
    unlink(ORRA_AUDIO_PATH); // resto de um daemon morto (respawn)
    if (bind(listener, (struct sockaddr *)&sa, sizeof(sa)) != 0) {
        printf("AUDIOD: bind %s falhou errno=%d\n", ORRA_AUDIO_PATH, errno);
        return 1;
    }
    if (listen(listener, 16) != 0) {
        printf("AUDIOD: listen falhou errno=%d\n", errno);
        return 1;
    }
    printf("AUDIOD: pronto (48kHz S16 stereo, volume master 100)\n");
    fflush(stdout);

    for (;;) {
        struct pollfd pfds[1 + MAX_CLIENTS + 1];
        int nfds = 0;
        int dsp_idx = -1;
        pfds[nfds].fd = listener;
        pfds[nfds].events = POLLIN;
        pfds[nfds].revents = 0;
        nfds++;
        for (int i = 0; i < MAX_CLIENTS; i++) {
            struct client *c = &g_clients[i];
            if (!c->used || c->fd < 0) continue;
            // So inclui o cliente quando ha espaco p/ ao menos um
            // frame de 4 KiB — sem isso o poll retornaria na hora
            // para sempre (POLLIN com o anel cheio = busy loop).
            // Conexoes so-CTL nunca enchem o anel e ficam sempre.
            // Cliente com DRAINED enviado fica sempre (p/ ver o
            // EOF dele e derrubar o slot — sem isso o slot vaza).
            if (ring_free(c) < 4096 && !c->drained_sent) continue;
            pfds[nfds].fd = c->fd;
            pfds[nfds].events = POLLIN;
            pfds[nfds].revents = 0;
            nfds++;
        }
        // O /dev/dsp so entra no poll quando ha mix pendente — sem
        // isso o POLLOUT (anel quase sempre com espaco) faria o
        // poll retornar na hora para sempre (busy loop).
        if (mix_pending()) {
            dsp_idx = nfds;
            pfds[nfds].fd = g_dsp;
            pfds[nfds].events = POLLOUT;
            pfds[nfds].revents = 0;
            nfds++;
        }
        int r = poll(pfds, nfds, 100);
        if (r < 0) {
            if (errno == EINTR) continue;
            continue;
        }
        if (r == 0) {
            // Timeout: mesmo sem evento, drena o que houver (o
            // cliente pode ter enchido o anel entre polls).
            if (mix_pending() && dsp_idx < 0) {
                // dsp nao estava no poll (mix ficou pendente depois
                // do ultimo mix) — tenta escrever direto: o
                // write_pcm bloqueia (yield) ate um slot livrar.
                mix_once();
            }
            continue;
        }
        if (pfds[0].revents & POLLIN) {
            int fd = accept(listener, NULL, NULL);
            if (fd >= 0) {
                struct client *c = client_alloc(fd);
                if (!c) {
                    printf("AUDIOD: sem slot p/ cliente novo\n");
                    fflush(stdout);
                    close(fd);
                } else {
                    char msg[80];
                    snprintf(msg, sizeof(msg), "cliente %d conectado", c->id);
                    logline(msg);
                }
            }
        }
        for (int i = 1; i < nfds; i++) {
            if (i == dsp_idx) continue;
            short rev = pfds[i].revents;
            if (!rev) continue;
            struct client *c = NULL;
            for (int j = 0; j < MAX_CLIENTS; j++) {
                if (g_clients[j].used && g_clients[j].fd == pfds[i].fd) {
                    c = &g_clients[j];
                    break;
                }
            }
            if (!c) continue;
            if (rev & (POLLHUP | POLLERR)) {
                client_eof(c);
                continue;
            }
            if (rev & POLLIN) {
                size_t space = sizeof(c->inbuf) - c->inlen;
                size_t chunk = space < 4096 ? space : 4096;
                if (chunk == 0) {
                    drop_client(c);
                    continue;
                }
                ssize_t n = read(c->fd, c->inbuf + c->inlen, chunk);
                if (n < 0) {
                    if (errno == EINTR || errno == EAGAIN) continue;
                    client_eof(c);
                    continue;
                }
                if (n == 0) {
                    client_eof(c);
                    continue;
                }
                c->inlen += (size_t)n;
                if (client_feed(c) != 0) drop_client(c);
            }
        }
        // /dev/dsp gravavel + mix pendente: um chunk por iteracao
        // (o poll volta na hora enquanto houver espaco + dados).
        if (dsp_idx >= 0 && (pfds[dsp_idx].revents & POLLOUT)) {
            if (mix_pending()) mix_once();
        }
    }
    return 0;
}
