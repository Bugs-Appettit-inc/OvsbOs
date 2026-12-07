// userland/audio/audio-lite.h — biblioteca cliente do daemon de audio
// do ORRA (Fase 8 item 33).
//
// O daemon (`/bin/audiod`) e o dono exclusivo do /dev/dsp: ele mixa
// os fluxos PCM de varios clientes (48 kHz S16 stereo) com volume
// por cliente + volume master, e expoe controle de volume/mute. O
// protocolo de fio e proprio e minimo (frames little-endian sobre
// socket Unix stream em /tmp/orra-audio) — nao e PipeWire nem
// PulseAudio (ver PROGRESS.md, item 33, o porquê).
//
// Frame: [u32 tipo][u32 tamanho][payload]. Tipos:
//   1 PCM      — payload = frames S16_LE stereo (multiplo de 4 B)
//   2 SETVOL   — payload = u32 volume do cliente (0-100)
//   3 SETNAME  — payload = nome do cliente (bytes, sem NUL)
//   4 QUIT     — payload vazio; o daemon drena o resto do buffer
//                do cliente e responde DRAINED antes de fechar
//   5 CTL      — payload = comando de texto (ex.: "vol 50")
//   6 CTL_REPLY — payload = linha de texto (resposta ao CTL)
//   7 DRAINED  — payload vazio; resposta ao QUIT
//
// Limites honestos: payload maximo 64 KiB por frame; sem
// renegociacao de formato (sempre 48 kHz S16 stereo — o formato
// fixo do /dev/dsp AC97); sem captura (o daemon so faz playback).

#ifndef ORRA_AUDIO_LITE_H
#define ORRA_AUDIO_LITE_H

#include <stdint.h>
#include <stddef.h>

#define ORRA_AUDIO_PATH "/tmp/orra-audio"
#define AUDIO_MAX_PAYLOAD 65536

#define AUDIO_MSG_PCM 1
#define AUDIO_MSG_SETVOL 2
#define AUDIO_MSG_SETNAME 3
#define AUDIO_MSG_QUIT 4
#define AUDIO_MSG_CTL 5
#define AUDIO_MSG_CTL_REPLY 6
#define AUDIO_MSG_DRAINED 7

// Conecta ao daemon. Devolve o fd ou -1 (errno em errno).
int audio_connect(void);
// Envia um frame completo (tipo + payload). 0 ok, -1 erro.
int audio_send_frame(int fd, uint32_t type, const void *payload, uint32_t len);
// Recebe um frame completo. `timeout_ms` < 0 = espera sem limite.
// Devolve 0 ok (tipo em *type_out, payload em buf, tamanho em
// *len_out), -1 erro, -2 timeout. O payload nunca passa de
// AUDIO_MAX_PAYLOAD; buf precisa ter pelo menos esse tamanho.
int audio_recv_frame(int fd, uint32_t *type_out, uint8_t *buf,
                     uint32_t *len_out, int timeout_ms);
// Escreve PCM (multiplo de 4 B) no daemon (frame PCM). 0 ok, -1 erro.
int audio_write_pcm(int fd, const void *buf, size_t len);
// Volume do proprio cliente (0-100). 0 ok, -1 erro.
int audio_set_volume(int fd, unsigned vol);
// Nome do cliente (p/ o `mixer list`). 0 ok, -1 erro.
int audio_set_name(int fd, const char *name);
// Envia QUIT e espera o DRAINED (o daemon drena o buffer do
// cliente antes de responder — sem isso o fim do audio seria
// descartado no close). `timeout_s` em segundos. 0 ok (drenado),
// -1 erro/timeout.
int audio_quit_wait_drained(int fd, int timeout_s);
// Envia um comando CTL e le as linhas de resposta ate o "OK" ou
// "ERR ..." final. As linhas (sem o OK/ERR final) vao p/ `out`
// (NUL-terminado, no maximo out_len-1 bytes). 0 ok, -1 erro
// (inclui "ERR ..." do daemon).
int audio_ctl(const char *cmd, char *out, size_t out_len);
// Fecha a conexao (sem esperar dreno — p/ o caso de erro).
void audio_close(int fd);

#endif
