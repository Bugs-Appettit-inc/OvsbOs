// OvsbOS ORRA - Player de video (Fase 7 item 20).
//
// Cliente X (musl estatico + libX11, como o gbx): toca um video no
// formato ORRV (header "ORRV" + u32 w/h/fps/nframes + frames RGB24
// crus — gerado no host por tools/genmedia.py a partir do testsrc do
// ffmpeg) com audio WAV opcional (2o argumento; mesmo parser do
// wavplay, reamostrado p/ 48 kHz S16 stereo, um chunk de audio por
// frame, antes de mostrar o frame). Pacing por clock_gettime/
// nanosleep (relogio real, como o gbx).
//
// Uso no st: vidplay <video.ovv> [audio.wav]
// Teclas: Esc/q para (sai no meio), Espaco pausa/retoma. Log no
// stdout ("vidplay: <arq> <w>x<h> <fps>fps <n> frames",
// "VIDPLAY PASS frames=<n> audio=<bytes>").
//
// Base 0x32C00000 (livre: web 0x32A00000, wavplay 0x33200000).
// Compilado como o gbx (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/ioctl.h>
#include <time.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

#include "xapp.h"

#define WIN_W 620
#define WIN_H 360
#define TOP_H 24
#define BOT_H 22

static const uint32_t C_BG = 0xFF000000u;
static const uint32_t C_TITLE = 0xFF203040u;
static const uint32_t C_TITLE_FG = 0xFFFFFFFFu;
static const uint32_t C_FG = 0xFF101010u;
static const uint32_t C_STATUS = 0xFFE8E8E8u;

static uint32_t rd32le(const unsigned char *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}
static uint16_t rd16le(const unsigned char *p) {
    return (uint16_t)(p[0] | (p[1] << 8));
}

static uint64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

// Carrega um WAV e devolve o PCM reamostrado p/ 48 kHz S16 stereo
// (mesma interpolacao linear do wavplay). Devolve NULL sem audio.
static short *load_audio(const char *path, uint32_t *frames_out) {
    FILE *f = fopen(path, "rb");
    if (!f) { printf("vidplay: sem audio (%s)\n", path); return NULL; }
    fseek(f, 0, SEEK_END);
    long fsize = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (fsize <= 0 || fsize > 8 * 1024 * 1024) { fclose(f); return NULL; }
    unsigned char *data = (unsigned char *)malloc(fsize);
    if (!data) { fclose(f); return NULL; }
    if (fread(data, 1, fsize, f) != (size_t)fsize) {
        free(data); fclose(f); return NULL;
    }
    fclose(f);
    if (fsize < 44 || memcmp(data, "RIFF", 4) != 0 ||
        memcmp(data + 8, "WAVE", 4) != 0) {
        free(data); return NULL;
    }
    uint16_t audio_fmt = 0, channels = 0, bits = 0;
    uint32_t rate = 0;
    unsigned char *pcm = NULL;
    uint32_t pcm_bytes = 0;
    long off = 12;
    while (off + 8 <= fsize) {
        uint32_t clen = rd32le(data + off + 4);
        if (memcmp(data + off, "fmt ", 4) == 0 && clen >= 16) {
            audio_fmt = rd16le(data + off + 8);
            channels = rd16le(data + off + 10);
            rate = rd32le(data + off + 12);
            bits = rd16le(data + off + 22);
        } else if (memcmp(data + off, "data", 4) == 0) {
            pcm = data + off + 8;
            pcm_bytes = clen;
            break;
        }
        off += 8 + (long)clen + (clen & 1);
    }
    if (!pcm || audio_fmt != 1 || (channels != 1 && channels != 2) ||
        (bits != 8 && bits != 16) || rate == 0) {
        free(data); return NULL;
    }
    uint32_t bps = bits / 8;
    uint32_t in_frames = pcm_bytes / (bps * channels);
    if (in_frames < 2) { free(data); return NULL; }
    uint32_t out_frames = (uint32_t)(((uint64_t)in_frames * 48000) / rate);
    short *out = (short *)malloc((size_t)out_frames * 4);
    if (!out) { free(data); return NULL; }
    for (uint32_t i = 0; i < out_frames; i++) {
        uint64_t pos = (uint64_t)i * rate;
        uint32_t idx = (uint32_t)(pos / 48000);
        uint32_t frac = (uint32_t)((pos % 48000) * 65536 / 48000);
        if (idx >= in_frames - 1) idx = in_frames - 2;
        for (int c = 0; c < 2; c++) {
            int sc = (channels == 2) ? c : 0;
            long s0, s1;
            const unsigned char *p0 = pcm + ((size_t)idx * channels + sc) * bps;
            const unsigned char *p1 = p0 + (size_t)channels * bps;
            if (bits == 16) {
                s0 = (int16_t)rd16le(p0);
                s1 = (int16_t)rd16le(p1);
            } else {
                s0 = ((int)p0[0] - 128) << 8;
                s1 = ((int)p1[0] - 128) << 8;
            }
            out[i * 2 + c] = (short)(s0 + ((s1 - s0) * (long)frac) / 65536);
        }
    }
    free(data);
    *frames_out = out_frames;
    return out;
}

int main(int argc, char **argv) {
    // Default interno (mesmo padrao do fm/web/gbx): sem argumento,
    // toca o video de teste com o audio de teste. O st roda busybox
    // ash — os defaults dos blocos do shell (ovsb#) nao chegam la.
    const char *path = argc > 1 ? argv[1] : "/video/test.ovv";
    const char *audiopath = argc > 2 ? argv[2] : "/video/test.wav";
    FILE *f = fopen(path, "rb");
    if (!f) {
        printf("VIDPLAY FAIL open %s\n", path);
        return 1;
    }
    unsigned char hdr[20];
    if (fread(hdr, 1, 20, f) != 20 || memcmp(hdr, "ORRV", 4) != 0) {
        printf("VIDPLAY FAIL magic %s\n", path);
        fclose(f);
        return 1;
    }
    uint32_t vw = rd32le(hdr + 4), vh = rd32le(hdr + 8);
    uint32_t fps = rd32le(hdr + 12), nframes = rd32le(hdr + 16);
    if (vw == 0 || vh == 0 || fps == 0 || nframes == 0 || vw > 640 || vh > 480) {
        printf("VIDPLAY FAIL header %ux%u %ufps %u frames\n", vw, vh, fps, nframes);
        fclose(f);
        return 1;
    }
    printf("vidplay: %s %ux%u %ufps %u frames\n", path, vw, vh, fps, nframes);
    fflush(stdout);

    // Audio opcional (2o argumento): abre o /dev/dsp ja.
    short *audio = NULL;
    uint32_t audio_frames = 0;
    int dsp = -1;
    long audio_written = 0;
    if (audiopath) {
        audio = load_audio(audiopath, &audio_frames);
        if (audio) {
            dsp = open("/dev/dsp", O_WRONLY);
            if (dsp >= 0) {
                int fmt = 0x10;
                int speed = 48000, ch = 2;
                ioctl(dsp, 0xC0045005, &fmt);
                ioctl(dsp, 0xC0045002, &speed);
                ioctl(dsp, 0xC0045006, &ch);
                printf("vidplay: audio %s %u frames 48kHz\n", audiopath, audio_frames);
            } else {
                printf("vidplay: aviso: sem /dev/dsp (sem audio)\n");
            }
            fflush(stdout);
        }
    }
    uint32_t audio_per_frame = (dsp >= 0 && audio)
        ? (uint32_t)((uint64_t)audio_frames / nframes) : 0;

    Window win;
    Display *dpy = xapp_open_window("vidplay - player de video",
                                    WIN_W, WIN_H, &win);
    if (!dpy) { fclose(f); return 1; }
    int scr = DefaultScreen(dpy);
    Visual *visual = DefaultVisual(dpy, scr);
    int depth = DefaultDepth(dpy, scr);
    XSelectInput(dpy, win, ExposureMask | KeyPressMask | StructureNotifyMask);
    Atom wm_del = XInternAtom(dpy, "WM_DELETE_WINDOW", False);

    uint32_t *px = (uint32_t *)malloc((size_t)WIN_W * WIN_H * 4);
    if (!px) { printf("vidplay: sem memoria\n"); XCloseDisplay(dpy); fclose(f); return 1; }
    XImage *xi = XCreateImage(dpy, visual, (unsigned)depth, ZPixmap, 0,
                              (char *)px, WIN_W, WIN_H, 32, 0);
    if (!xi) { printf("vidplay: XCreateImage falhou\n"); free(px); XCloseDisplay(dpy); fclose(f); return 1; }
    GC gc = XCreateGC(dpy, win, 0, NULL);

    // Escala inteira que cabe na area de video.
    int aw = WIN_W, ah = WIN_H - TOP_H - BOT_H;
    int scale = 1;
    while ((int)(vw * (scale + 1)) <= aw && (int)(vh * (scale + 1)) <= ah) scale++;
    int dw = (int)vw * scale, dh = (int)vh * scale;
    int ox = (aw - dw) / 2, oy = TOP_H + (ah - dh) / 2;
    unsigned char *frame = (unsigned char *)malloc((size_t)vw * vh * 3);
    if (!frame) { printf("vidplay: sem memoria p/ frame\n"); return 1; }

    uint64_t frame_ns = 1000000000ull / fps;
    uint64_t t0 = now_ns();
    uint32_t shown = 0;
    int quit = 0, paused = 0;
    uint64_t pause_total = 0, pause_start = 0;
    char status[128];
    snprintf(status, sizeof(status), "tocando %s", path);
    while (shown < nframes && !quit) {
        // Eventos (nao-bloqueante): Esc/q sai, Espaco pausa.
        while (XPending(dpy)) {
            XEvent ev;
            XNextEvent(dpy, &ev);
            if (ev.type == KeyPress) {
                KeySym ks = XLookupKeysym(&ev.xkey, 0);
                if (ks == XK_Escape || ks == XK_q) quit = 1;
                else if (ks == XK_space) {
                    paused = !paused;
                    if (paused) { pause_start = now_ns(); snprintf(status, sizeof(status), "pausado"); }
                    else { pause_total += now_ns() - pause_start; snprintf(status, sizeof(status), "tocando %s", path); }
                }
            } else if (ev.type == ClientMessage) {
                if ((Atom)ev.xclient.data.l[0] == wm_del) quit = 1;
            } else if (ev.type == DestroyNotify) {
                quit = 1;
            }
        }
        if (quit) break;
        if (paused) {
            struct timespec rq = { 0, 50000000 };
            nanosleep(&rq, NULL);
            continue;
        }
        // Le o frame; se o arquivo acabou antes, para (fail).
        if (fread(frame, 1, (size_t)vw * vh * 3, f) != (size_t)vw * vh * 3) {
            printf("VIDPLAY FAIL frame %u incompleto\n", shown);
            fflush(stdout);
            quit = 1;
            break;
        }
        // Audio do frame (antes de mostrar, p/ o som nao atrasar).
        if (dsp >= 0 && audio && audio_per_frame > 0) {
            uint32_t aidx = shown * audio_per_frame;
            uint32_t an = audio_per_frame;
            if (aidx + an > audio_frames) an = audio_frames - aidx;
            if (an > 0) {
                long w = write(dsp, audio + (size_t)aidx * 2, (long)(an * 4));
                if (w > 0) audio_written += w;
            }
        }
        // Desenha o frame escalado.
        xapp_fill(px, WIN_W, 0, 0, WIN_W, WIN_H, C_BG);
        xapp_fill(px, WIN_W, 0, 0, WIN_W, TOP_H, C_TITLE);
        const char *base = strrchr(path, '/');
        base = base ? base + 1 : path;
        char title[600];
        snprintf(title, sizeof(title), "vidplay - %s (%ux%u %ufps)", base, vw, vh, fps);
        xapp_draw_text(px, WIN_W, 6, 4, title, C_TITLE_FG, 0xFFFFFFFFu);
        for (int dy = 0; dy < dh; dy++) {
            int src_y = dy / scale;
            for (int dx = 0; dx < dw; dx++) {
                int src_x = dx / scale;
                const unsigned char *p = frame + ((size_t)src_y * vw + src_x) * 3;
                px[(size_t)(oy + dy) * WIN_W + (ox + dx)] =
                    0xFF000000u | ((uint32_t)p[0] << 16) |
                    ((uint32_t)p[1] << 8) | p[2];
            }
        }
        char st[256];
        snprintf(st, sizeof(st), "%s — frame %u/%u, Esc sai, Espaco pausa",
                 status, shown + 1, nframes);
        xapp_fill(px, WIN_W, 0, WIN_H - BOT_H, WIN_W, BOT_H, C_STATUS);
        xapp_draw_text(px, WIN_W, 6, WIN_H - BOT_H + 3, st, C_FG, 0xFFFFFFFFu);
        XPutImage(dpy, win, gc, xi, 0, 0, 0, 0, WIN_W, WIN_H);
        XFlush(dpy);
        shown++;
        if (shown % 30 == 0) {
            printf("vidplay: frame %u/%u\n", shown, nframes);
            fflush(stdout);
        }
        // Pacing: espera ate o instante do proximo frame.
        uint64_t target = t0 + pause_total + (uint64_t)shown * frame_ns;
        uint64_t now = now_ns();
        if (now < target) {
            uint64_t rem = target - now;
            struct timespec rq = { (time_t)(rem / 1000000000ull),
                                   (long)(rem % 1000000000ull) };
            nanosleep(&rq, NULL);
        }
    }
    if (dsp >= 0) {
        ioctl(dsp, 0x5001, 0); // SYNC
        close(dsp);
    }
    fclose(f);
    printf("VIDPLAY %s frames=%u/%u audio=%ld bytes\n",
           (shown == nframes) ? "PASS" : "PARCIAL", shown, nframes, audio_written);
    fflush(stdout);
    xi->data = NULL;
    XDestroyImage(xi);
    free(px);
    free(frame);
    free(audio);
    XCloseDisplay(dpy);
    return (shown == nframes) ? 0 : 1;
}
