// OvsbOS ORRA - Player de musica WAV (Fase 7 item 20).
//
// Binario musl estatico (como o musljob): le um WAV (RIFF, PCM
// 8/16-bit, mono/stereo, qualquer taxa), reamostra p/ 48 kHz S16
// stereo por interpolacao linear (o /dev/dsp AC97 so aceita 48 kHz —
// ver kernel/src/drivers/ac97.rs, SND_RATE) e toca via audiod
// (daemon mixer, item 33 — audio-lite.h), com fallback p/ o
// /dev/dsp direto (ioctls SNDCTL_DSP_SETFMT/SPEED/CHANNELS + SYNC,
// mesmo protocolo do sndtest) quando o daemon nao esta no ar.
//
// Uso no st: wavplay <arquivo.wav>
// Log no stdout p/ o harness ("WAVPLAY <arq> <taxa>Hz <ch>ch
// <bits>bit <frames> frames -> 48kHz", "WAVPLAY PASS bytes=<n>").
// A prova de audio de verdade esta no host: o harness grava o PCM
// com o audiodev wav do QEMU e confere a melodia por Goertzel.
//
// Base 0x33200000 (livre: vidplay 0x32C00000, egl-test 0x36000000).
// Compilado como o musljob (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/ioctl.h>

#include "../audio/audio-lite.h"

#define RATE_OUT 48000
#define CHUNK_FRAMES 1024

// Saida de audio: via audiod (daemon mixer, item 33) ou direto no
// /dev/dsp (fallback sem o daemon — o comportamento antigo).
static int g_audio_fd = -1; // >= 0: via audiod
static int g_dsp_fd = -1;   // >= 0: via /dev/dsp

static long audio_write_chunk(const short *buf, long bytes) {
    if (g_audio_fd >= 0) {
        if (audio_write_pcm(g_audio_fd, buf, (size_t)bytes) != 0) return -1;
        return bytes;
    }
    return write(g_dsp_fd, buf, bytes);
}

static void fail(const char *step, long got) {
    printf("WAVPLAY FAIL %s got=%ld\n", step, got);
    fflush(stdout);
    exit(1);
}

// Le u16/u32 little-endian do buffer.
static uint16_t rd16(const unsigned char *p) {
    return (uint16_t)(p[0] | (p[1] << 8));
}
static uint32_t rd32(const unsigned char *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

int main(int argc, char **argv) {
    // Default interno (mesmo padrao do fm/web/gbx): sem argumento,
    // toca a musica de teste. O st roda busybox ash — os defaults dos
    // blocos do shell (ovsb#) nao chegam la, entao o default vive aqui.
    const char *path = argc > 1 ? argv[1] : "/music/test.wav";
    FILE *f = fopen(path, "rb");
    if (!f) {
        printf("WAVPLAY FAIL open %s\n", path);
        return 1;
    }
    fseek(f, 0, SEEK_END);
    long fsize = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (fsize <= 0 || fsize > 8 * 1024 * 1024) {
        printf("WAVPLAY FAIL tamanho %ld\n", fsize);
        fclose(f);
        return 1;
    }
    unsigned char *data = (unsigned char *)malloc(fsize);
    if (!data) { printf("WAVPLAY FAIL memoria\n"); fclose(f); return 1; }
    if (fread(data, 1, fsize, f) != (size_t)fsize) {
        printf("WAVPLAY FAIL leitura\n");
        free(data); fclose(f);
        return 1;
    }
    fclose(f);
    if (fsize < 44 || memcmp(data, "RIFF", 4) != 0 ||
        memcmp(data + 8, "WAVE", 4) != 0) {
        printf("WAVPLAY FAIL riff\n");
        free(data);
        return 1;
    }
    // Varre os chunks: fmt + data (pode haver LIST/fact no meio).
    uint16_t audio_fmt = 0, channels = 0, bits = 0;
    uint32_t rate = 0;
    unsigned char *pcm = NULL;
    uint32_t pcm_bytes = 0;
    long off = 12;
    while (off + 8 <= fsize) {
        uint32_t clen = rd32(data + off + 4);
        if (memcmp(data + off, "fmt ", 4) == 0 && clen >= 16) {
            audio_fmt = rd16(data + off + 8);
            channels = rd16(data + off + 10);
            rate = rd32(data + off + 12);
            bits = rd16(data + off + 22);
        } else if (memcmp(data + off, "data", 4) == 0) {
            pcm = data + off + 8;
            pcm_bytes = clen;
            break;
        }
        off += 8 + (long)clen + (clen & 1); // chunks sao pares
    }
    if (!pcm || audio_fmt != 1 || (channels != 1 && channels != 2) ||
        (bits != 8 && bits != 16) || rate == 0) {
        printf("WAVPLAY FAIL fmt fmt=%u ch=%u bits=%u rate=%u\n",
               audio_fmt, channels, bits, rate);
        free(data);
        return 1;
    }
    uint32_t bytes_per_sample = bits / 8;
    uint32_t in_frames = pcm_bytes / (bytes_per_sample * channels);
    if (in_frames < 2) {
        printf("WAVPLAY FAIL curto %u frames\n", in_frames);
        free(data);
        return 1;
    }
    printf("WAVPLAY %s %uHz %uch %ubit %u frames -> 48kHz\n",
           path, rate, channels, bits, in_frames);
    fflush(stdout);

    // Item 33: toca via audiod (mixer em userspace) quando o daemon
    // esta no ar; sem ele, o fallback direto no /dev/dsp (o
    // comportamento antigo — ex.: sem desktop).
    g_audio_fd = audio_connect();
    if (g_audio_fd >= 0) {
        audio_set_name(g_audio_fd, "wavplay");
        printf("WAVPLAY via audiod\n");
        fflush(stdout);
    } else {
        int fd = open("/dev/dsp", O_WRONLY);
        if (fd < 0) fail("open-dsp", fd);
        g_dsp_fd = fd;
        int fmt = 0x10; // AFMT_S16_LE
        if (ioctl(fd, 0xC0045005, &fmt) != 0) fail("setfmt", -1);
        int speed = 48000;
        if (ioctl(fd, 0xC0045002, &speed) != 0) fail("speed", -1);
        int ch = 2;
        if (ioctl(fd, 0xC0045006, &ch) != 0) fail("channels", -1);
        printf("WAVPLAY via /dev/dsp (sem audiod)\n");
        fflush(stdout);
    }

    // Reamostragem por interpolacao linear (ponto fixo Q16):
    // pos_in = out_idx * rate_in / 48000. Amostra de entrada i
    // (mono: duplica; 8-bit: (x-128)<<8; 16-bit: direto).
    static short outbuf[CHUNK_FRAMES * 2];
    uint32_t out_frames = (uint32_t)(((uint64_t)in_frames * RATE_OUT) / rate);
    long total = 0;
    uint32_t out_idx = 0;
    while (out_idx < out_frames) {
        uint32_t n = out_frames - out_idx;
        if (n > CHUNK_FRAMES) n = CHUNK_FRAMES;
        for (uint32_t i = 0; i < n; i++) {
            uint64_t pos = ((uint64_t)(out_idx + i) * rate) ;
            uint32_t idx = (uint32_t)(pos / RATE_OUT);
            uint32_t frac = (uint32_t)((pos % RATE_OUT) * 65536 / RATE_OUT);
            if (idx >= in_frames - 1) idx = in_frames - 2;
            for (int c = 0; c < 2; c++) {
                int sc = (channels == 2) ? c : 0;
                long s0, s1;
                const unsigned char *p0 = pcm + ((size_t)idx * channels + sc) * bytes_per_sample;
                const unsigned char *p1 = p0 + (size_t)channels * bytes_per_sample;
                if (bits == 16) {
                    s0 = (int16_t)rd16(p0);
                    s1 = (int16_t)rd16(p1);
                } else {
                    s0 = ((int)p0[0] - 128) << 8;
                    s1 = ((int)p1[0] - 128) << 8;
                }
                long v = s0 + ((s1 - s0) * (long)frac) / 65536;
                outbuf[i * 2 + c] = (short)v;
            }
        }
        long w = audio_write_chunk(outbuf, (long)(n * 4));
        if (w != (long)(n * 4)) fail("write", w);
        total += w;
        out_idx += n;
    }
    // Via audiod: QUIT + espera o dreno (o fim da musica nao pode
    // ser cortado); via /dev/dsp: SYNC (drena, como o sndtest).
    if (g_audio_fd >= 0) {
        if (audio_quit_wait_drained(g_audio_fd, 60) != 0) fail("drain", -1);
        audio_close(g_audio_fd);
    } else {
        if (ioctl(g_dsp_fd, 0x5001, 0) != 0) fail("sync", -1);
        close(g_dsp_fd);
    }
    printf("WAVPLAY PASS bytes=%ld frames=%u\n", total, out_frames);
    fflush(stdout);
    free(data);
    return 0;
}
