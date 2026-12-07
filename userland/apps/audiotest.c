// /bin/audiotest — teste do daemon de audio (Fase 8 item 33).
//
// Exercita o /bin/audiod de ponta a ponta (mixagem, volume master,
// volume por cliente, mute) com tons gerados aqui mesmo (seno por
// tabela, mesmo molde do sndtest — sem libm). A prova de audio de
// verdade esta no host: o harness (tests/dbg-audio.py) grava o PCM
// com o audiodev wav do QEMU e analisa por Goertzel.
//
// Modos (um por invocacao):
//   audiotest mix       — 2 clientes ao mesmo tempo: 440 Hz + 660 Hz,
//                         3 s. O WAV tem que ter os dois tons juntos.
//   audiotest vol       — volume master 50, 440 Hz 2 s, volume 100.
//                         O RMS do tom tem que ser ~metade do cheio.
//   audiotest clientvol — cliente A 440 Hz com vol 0 + cliente B
//                         660 Hz com vol 100, 2 s. O WAV so tem 660.
//   audiotest mute      — mute, 440 Hz 2 s, unmute. O WAV tem que
//                         ter silencio nesse trecho.
//
// Saida: "AUDIOTEST PASS <modo>" / "AUDIOTEST FAIL <modo> <passo>"
// (exit 0/1) + um arquivo por modo em /home/audiotest-<modo>.txt
// (fallback /tmp/audiotest-<modo>.txt sem /home montado) — o
// harness le o arquivo no host via debugfs (Boot B).

#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include "../audio/audio-lite.h"

#define RATE 48000
#define AMP 12000
#define CHUNK_FRAMES 1024

static short sintab[1024];

static double taylor_sin(double x) {
    double x2 = x * x;
    return x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0 * (1.0 - x2 / 110.0)))));
}

static void build_sintab(void) {
    for (int i = 0; i < 1024; i++) {
        double a = 6.28318530717958647692 * i / 1024.0;
        double x;
        int sign = 1;
        if (a < 1.57079632679489661923) {
            x = a;
        } else if (a < 3.14159265358979323846) {
            x = 3.14159265358979323846 - a;
        } else if (a < 4.71238898038468985769) {
            x = a - 3.14159265358979323846;
            sign = -1;
        } else {
            x = 6.28318530717958647692 - a;
            sign = -1;
        }
        sintab[i] = (short)(sign * taylor_sin(x) * 32767.0);
    }
}

// Toca `seconds` segundos do tom `freq` no daemon (cliente novo).
// Devolve 0 ok, -1 erro (passo em *fail_step).
static int play_tone(const char *name, unsigned freq, unsigned seconds,
                     int vol, const char **fail_step) {
    int fd = audio_connect();
    if (fd < 0) {
        *fail_step = "connect";
        return -1;
    }
    if (audio_set_name(fd, name) != 0) {
        *fail_step = "setname";
        audio_close(fd);
        return -1;
    }
    if (vol >= 0 && audio_set_volume(fd, (unsigned)vol) != 0) {
        *fail_step = "setvol";
        audio_close(fd);
        return -1;
    }
    static short buf[CHUNK_FRAMES * 2];
    unsigned long long step = ((unsigned long long)freq * 1024 * 65536) / RATE;
    unsigned long long ph = 0;
    unsigned frames_left = seconds * RATE;
    while (frames_left > 0) {
        unsigned n = frames_left > CHUNK_FRAMES ? CHUNK_FRAMES : frames_left;
        for (unsigned i = 0; i < n; i++) {
            short s = sintab[(ph >> 16) & 1023];
            short v = (short)((s * AMP) / 32767);
            buf[i * 2] = v;
            buf[i * 2 + 1] = v;
            ph += step;
        }
        if (audio_write_pcm(fd, buf, n * 4) != 0) {
            *fail_step = "write";
            audio_close(fd);
            return -1;
        }
        frames_left -= n;
    }
    // QUIT + espera o dreno: sem isso o fim do tom seria cortado
    // (o daemon descartaria o resto do anel no close).
    if (audio_quit_wait_drained(fd, 60) != 0) {
        *fail_step = "drain";
        audio_close(fd);
        return -1;
    }
    audio_close(fd);
    return 0;
}

// Manda um CTL e ignora a resposta (o daemon loga no serial).
static int ctl(const char *cmd) {
    static char out[1024];
    out[0] = 0;
    return audio_ctl(cmd, out, sizeof(out));
}

static void record(const char *mode, int ok) {
    char line[64];
    snprintf(line, sizeof(line), "AUDIOTEST %s %s\n", ok ? "PASS" : "FAIL", mode);
    // Um arquivo por modo (em vez de append num unico): no Boot A,
    // 4 appends num so arquivo deixaram so a ultima linha no disco
    // (20 bytes, so o mute) — o append no ext2 nao se comportou
    // como esperado (mecanismo nao isolado; ver PROGRESS.md, item
    // 33). Com um arquivo por modo nao ha append e o harness
    // confere os 4 arquivos via debugfs.
    char path[64];
    snprintf(path, sizeof(path), "/home/audiotest-%s.txt", mode);
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) {
        snprintf(path, sizeof(path), "/tmp/audiotest-%s.txt", mode);
        fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    }
    if (fd >= 0) {
        ssize_t w = write(fd, line, strlen(line));
        (void)w;
        close(fd);
    }
    printf("%s", line);
    fflush(stdout);
}

static int run_mix(void) {
    // Dois filhos ao mesmo tempo: o fork garante que os dois
    // conectem juntos (a mixagem so existe se os dois fluxos
    // chegarem ao daemon no mesmo trecho).
    pid_t a = fork();
    if (a == 0) {
        const char *step = "";
        int r = play_tone("tone-440", 440, 3, -1, &step);
        _exit(r == 0 ? 0 : 1);
    }
    pid_t b = fork();
    if (b == 0) {
        const char *step = "";
        int r = play_tone("tone-660", 660, 3, -1, &step);
        _exit(r == 0 ? 0 : 1);
    }
    int sa = 0, sb = 0;
    waitpid(a, &sa, 0);
    waitpid(b, &sb, 0);
    return (WIFEXITED(sa) && WEXITSTATUS(sa) == 0 &&
            WIFEXITED(sb) && WEXITSTATUS(sb) == 0) ? 0 : -1;
}

static int run_clientvol(void) {
    pid_t a = fork();
    if (a == 0) {
        const char *step = "";
        int r = play_tone("tone-440-mudo", 440, 2, 0, &step);
        _exit(r == 0 ? 0 : 1);
    }
    pid_t b = fork();
    if (b == 0) {
        const char *step = "";
        int r = play_tone("tone-660", 660, 2, 100, &step);
        _exit(r == 0 ? 0 : 1);
    }
    int sa = 0, sb = 0;
    waitpid(a, &sa, 0);
    waitpid(b, &sb, 0);
    return (WIFEXITED(sa) && WEXITSTATUS(sa) == 0 &&
            WIFEXITED(sb) && WEXITSTATUS(sb) == 0) ? 0 : -1;
}

int main(int argc, char **argv) {
    if (argc < 2) {
        printf("uso: audiotest <mix|vol|clientvol|mute>\n");
        return 1;
    }
    build_sintab();
    const char *mode = argv[1];
    const char *step = "";
    int rc = -1;
    if (strcmp(mode, "mix") == 0) {
        printf("AUDIOTEST mix: 440Hz + 660Hz, 3s, 2 clientes\n");
        fflush(stdout);
        rc = run_mix();
        step = "mix";
    } else if (strcmp(mode, "vol") == 0) {
        printf("AUDIOTEST vol: master 50, 440Hz 2s, master 100\n");
        fflush(stdout);
        if (ctl("vol 50") != 0) {
            step = "ctl-vol50";
        } else if (play_tone("tone-440", 440, 2, -1, &step) != 0) {
            // step ja vem do play_tone
        } else if (ctl("vol 100") != 0) {
            step = "ctl-vol100";
        } else {
            rc = 0;
        }
    } else if (strcmp(mode, "clientvol") == 0) {
        printf("AUDIOTEST clientvol: A 440Hz vol 0 + B 660Hz vol 100, 2s\n");
        fflush(stdout);
        rc = run_clientvol();
        step = "clientvol";
    } else if (strcmp(mode, "mute") == 0) {
        printf("AUDIOTEST mute: mute, 440Hz 2s, unmute\n");
        fflush(stdout);
        if (ctl("mute") != 0) {
            step = "ctl-mute";
        } else if (play_tone("tone-440", 440, 2, -1, &step) != 0) {
            // step ja vem do play_tone
        } else if (ctl("unmute") != 0) {
            step = "ctl-unmute";
        } else {
            rc = 0;
        }
    } else {
        printf("AUDIOTEST FAIL modo desconhecido: %s\n", mode);
        return 1;
    }
    if (rc == 0) {
        record(mode, 1);
        return 0;
    }
    printf("AUDIOTEST FAIL %s %s\n", mode, step);
    fflush(stdout);
    record(mode, 0);
    return 1;
}
