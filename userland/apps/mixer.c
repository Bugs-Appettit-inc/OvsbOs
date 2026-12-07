// /bin/mixer — mixer de linha de comando (Fase 8 item 33).
//
// Fala com o /bin/audiod pelo socket /tmp/orra-audio (mensagens
// CTL — ver userland/audio/audio-lite.h). Estilo `amixer`:
//
//   mixer              — status (volume master, mute, clientes)
//   mixer vol          — mostra o volume master
//   mixer vol N        — volume master 0-100
//   mixer mute         — muta (volume efetivo 0, sem perder o valor)
//   mixer unmute       — desmuta
//   mixer list         — lista os clientes com volume e buffer
//   mixer clientvol <id> <vol> — volume de um cliente (0-100)
//
// Sem o daemon no ar: "MIXER FAIL sem audiod" (exit 1). O mixer
// nao toca audio — so manda o CTL e imprime a resposta.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../audio/audio-lite.h"

static int run_ctl(const char *cmd) {
    static char out[4096];
    out[0] = 0;
    if (audio_ctl(cmd, out, sizeof(out)) != 0) {
        printf("MIXER FAIL %s\n", cmd);
        return 1;
    }
    if (out[0]) printf("%s", out);
    return 0;
}

int main(int argc, char **argv) {
    if (argc < 2) {
        return run_ctl("status");
    }
    if (strcmp(argv[1], "vol") == 0) {
        if (argc < 3) return run_ctl("vol");
        char cmd[32];
        snprintf(cmd, sizeof(cmd), "vol %s", argv[2]);
        return run_ctl(cmd);
    }
    if (strcmp(argv[1], "mute") == 0) return run_ctl("mute");
    if (strcmp(argv[1], "unmute") == 0) return run_ctl("unmute");
    if (strcmp(argv[1], "status") == 0) return run_ctl("status");
    if (strcmp(argv[1], "list") == 0) return run_ctl("list");
    if (strcmp(argv[1], "clientvol") == 0) {
        if (argc < 4) {
            printf("uso: mixer clientvol <id> <vol>\n");
            return 1;
        }
        char cmd[64];
        snprintf(cmd, sizeof(cmd), "clientvol %s %s", argv[2], argv[3]);
        return run_ctl(cmd);
    }
    printf("uso: mixer [vol [N] | mute | unmute | status | list | clientvol <id> <vol>]\n");
    return 1;
}
