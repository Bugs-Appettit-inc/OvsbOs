// userland/audio/audio-lite.c — biblioteca cliente do daemon de audio
// do ORRA (Fase 8 item 33). Ver audio-lite.h (protocolo de frames).
//
// Compilado como C++ pelo g++ musl (mesmo molde dos apps musl) —
// por isso o codigo evita inicializadores designados e usa so
// construcoes validas em C e C++.

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#include "audio-lite.h"

static int write_all(int fd, const void *buf, size_t len) {
    const uint8_t *p = (const uint8_t *)buf;
    while (len > 0) {
        ssize_t n = write(fd, p, len);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1;
        p += n;
        len -= (size_t)n;
    }
    return 0;
}

// Le exatamente len bytes (com timeout por poll). Devolve 0 ok,
// -1 erro/EOF, -2 timeout.
static int read_all_timeout(int fd, void *buf, size_t len, int timeout_ms) {
    uint8_t *p = (uint8_t *)buf;
    while (len > 0) {
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int r;
        if (timeout_ms < 0) {
            r = poll(&pfd, 1, -1);
        } else {
            r = poll(&pfd, 1, timeout_ms);
        }
        if (r < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (r == 0) return -2;
        if (pfd.revents & (POLLHUP | POLLERR)) return -1;
        if (!(pfd.revents & POLLIN)) continue;
        ssize_t n = read(fd, p, len);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1; // EOF
        p += n;
        len -= (size_t)n;
    }
    return 0;
}

static void put32le(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)(v & 0xFF);
    p[1] = (uint8_t)((v >> 8) & 0xFF);
    p[2] = (uint8_t)((v >> 16) & 0xFF);
    p[3] = (uint8_t)((v >> 24) & 0xFF);
}

static uint32_t get32le(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

int audio_connect(void) {
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    struct sockaddr_un sa;
    memset(&sa, 0, sizeof(sa));
    sa.sun_family = AF_UNIX;
    strncpy(sa.sun_path, ORRA_AUDIO_PATH, sizeof(sa.sun_path) - 1);
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

int audio_send_frame(int fd, uint32_t type, const void *payload, uint32_t len) {
    if (len > AUDIO_MAX_PAYLOAD) return -1;
    uint8_t hdr[8];
    put32le(hdr, type);
    put32le(hdr + 4, len);
    if (write_all(fd, hdr, 8) != 0) return -1;
    if (len > 0 && write_all(fd, payload, len) != 0) return -1;
    return 0;
}

int audio_recv_frame(int fd, uint32_t *type_out, uint8_t *buf,
                     uint32_t *len_out, int timeout_ms) {
    uint8_t hdr[8];
    int r = read_all_timeout(fd, hdr, 8, timeout_ms);
    if (r != 0) return r; // -1 erro, -2 timeout
    uint32_t type = get32le(hdr);
    uint32_t len = get32le(hdr + 4);
    if (len > AUDIO_MAX_PAYLOAD) return -1;
    if (len > 0) {
        r = read_all_timeout(fd, buf, len, timeout_ms);
        if (r != 0) return r;
    }
    *type_out = type;
    *len_out = len;
    return 0;
}

int audio_write_pcm(int fd, const void *buf, size_t len) {
    if (len == 0) return 0;
    if (len % 4 != 0) return -1; // frames S16 stereo de 4 B
    const uint8_t *p = (const uint8_t *)buf;
    while (len > 0) {
        size_t chunk = len > AUDIO_MAX_PAYLOAD ? AUDIO_MAX_PAYLOAD : len;
        if (audio_send_frame(fd, AUDIO_MSG_PCM, p, (uint32_t)chunk) != 0)
            return -1;
        p += chunk;
        len -= chunk;
    }
    return 0;
}

int audio_set_volume(int fd, unsigned vol) {
    if (vol > 100) vol = 100;
    uint8_t b[4];
    put32le(b, vol);
    return audio_send_frame(fd, AUDIO_MSG_SETVOL, b, 4);
}

int audio_set_name(int fd, const char *name) {
    size_t n = strlen(name);
    if (n > 31) n = 31;
    return audio_send_frame(fd, AUDIO_MSG_SETNAME, name, (uint32_t)n);
}

int audio_quit_wait_drained(int fd, int timeout_s) {
    if (audio_send_frame(fd, AUDIO_MSG_QUIT, NULL, 0) != 0) return -1;
    // O daemon responde DRAINED quando o resto do buffer tocou.
    // Sem o reply, o cliente sairia antes do fim do audio.
    static uint8_t buf[AUDIO_MAX_PAYLOAD];
    uint32_t type = 0, len = 0;
    int r = audio_recv_frame(fd, &type, buf, &len, timeout_s * 1000);
    if (r != 0) return -1;
    if (type != AUDIO_MSG_DRAINED) return -1;
    return 0;
}

int audio_ctl(const char *cmd, char *out, size_t out_len) {
    int fd = audio_connect();
    if (fd < 0) return -1;
    int rc = -1;
    size_t used = 0;
    if (audio_send_frame(fd, AUDIO_MSG_CTL, cmd, (uint32_t)strlen(cmd)) != 0)
        goto done;
    // Le linhas de resposta ate o OK/ERR final.
    static uint8_t buf[AUDIO_MAX_PAYLOAD];
    for (;;) {
        uint32_t type = 0, len = 0;
        int r = audio_recv_frame(fd, &type, buf, &len, 10000);
        if (r != 0) goto done;
        if (type != AUDIO_MSG_CTL_REPLY) goto done;
        if (len >= 2 && memcmp(buf, "OK", 2) == 0 &&
            (len == 2 || buf[2] == ' ')) {
            rc = 0;
            break;
        }
        if (len >= 3 && memcmp(buf, "ERR", 3) == 0) {
            rc = -1;
            break;
        }
        // Linha de dados: copia p/ out (com \n entre linhas).
        if (out && out_len > 0) {
            size_t room = out_len - 1 - used;
            size_t take = len < room ? len : room;
            memcpy(out + used, buf, take);
            used += take;
            if (used < out_len - 1) out[used++] = '\n';
        }
    }
done:
    if (out && out_len > 0) out[used < out_len ? used : out_len - 1] = 0;
    close(fd);
    return rc;
}

void audio_close(int fd) {
    close(fd);
}
