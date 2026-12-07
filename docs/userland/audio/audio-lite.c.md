# audio-lite.c - Biblioteca cliente do daemon de áudio (Item 33)

**Caminho do Código:** `userland/audio/audio-lite.c`, `userland/audio/audio-lite.h`
**Linguagem:** C (compilado como C++ pelo `g++` musl, como o resto do userland)
**Depende de:** sockets AF_UNIX do kernel ([socket.rs](../../../kernel/docs/kernel/socket.rs.md)), `poll()` ([syscall.rs](../../../kernel/docs/kernel/syscall.rs.md))
**É dependência de:** [audiod.c](../apps/audiod.c.md) (daemon), [mixer.c](../apps/mixer.c.md) (CLI), [audiotest.c](../apps/audiotest.c.md) (teste), [wavplay.c](../apps/wavplay.c.md) (player WAV via daemon)

## 📌 Responsabilidade
- Cliente do daemon de áudio (`/bin/audiod`): conectar no socket Unix `/tmp/orra-audio`, enviar PCM (48 kHz S16 stereo), volume/nome do cliente, QUIT com espera do dreno, e comandos CTL (volume master, mute, lista) — protocolo de fio próprio e mínimo (frames little-endian, ver o header). Sem PipeWire/PulseAudio: o protocolo nativo é o equivalente viável no ORRA (ver PROGRESS.md, item 33).

## ⚙️ Detalhes de Implementação
- **Frame:** `[u32 tipo][u32 tamanho][payload]` (little-endian). Tipos: 1 PCM, 2 SETVOL, 3 SETNAME, 4 QUIT, 5 CTL, 6 CTL_REPLY, 7 DRAINED. Payload máximo 64 KiB por frame.
- **`audio_send_frame` / `audio_recv_frame`:** escrita/leitura em loop (o `do_write` do kernel retorna após o primeiro write parcial); o recv usa `poll()` com timeout (o `read_all_timeout` só lê quando há dado — sem ele, um `read` bloqueante sem timeout travaria o cliente se o daemon morresse).
- **`audio_write_pcm`:** parte o PCM em frames de no máximo 64 KiB (um tom de 3 s tem 576 KiB — 9 frames).
- **`audio_quit_wait_drained`:** manda QUIT e espera o DRAINED (o daemon drena o resto do anel do cliente antes de responder). Sem isso o fim de cada música seria cortado no close (o daemon descartaria o resto do anel).
- **`audio_ctl`:** abre uma conexão só-CTL, manda o comando e lê as linhas de resposta até o `OK`/`ERR` final (as linhas de dados vão para o buffer `out`, com `\n`).

## 🔗 Interligações
- **Conexão com Kernel:** socket AF_UNIX stream (`socket.rs`); `poll()` misto (socket + `/dev/dsp` no daemon).
- **Conexão com Userland:** é a base de todo o item 33 — daemon, mixer, audiotest e wavplay usam só ela.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** formato fixo 48 kHz S16 stereo (o do `/dev/dsp` AC97 — sem renegociação); sem captura; sem fd passing; o `audio_ctl` tem timeout fixo de 10 s por reply.
- **Validado no QEMU 2026-12-07** (`tests/dbg-audio.py`, Boot A): `AUDIOTEST PASS` nos 4 modos (mix, vol, clientvol, mute) + `WAVPLAY PASS` via audiod.
