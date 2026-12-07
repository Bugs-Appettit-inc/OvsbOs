# audiod.c - Daemon de áudio em userspace (mixer) (Item 33)

**Caminho do Código:** `userland/apps/audiod.c`, binário `/bin/audiod` (base `0x35200000`), lançado pelo `xstart` após o dbus-daemon
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [audio-lite.c](../audio/audio-lite.c.md) (frames), `/dev/dsp` AC97 ([ac97.rs](../../../kernel/docs/drivers/ac97.rs.md)), sockets AF_UNIX ([socket.rs](../../../kernel/docs/kernel/socket.rs.md))
**É dependência de:** [mixer.c](mixer.c.md) (CTL), [audiotest.c](audiotest.c.md) (teste), [wavplay.c](wavplay.c.md) (toca via ele)

## 📌 Responsabilidade
- O dono do `/dev/dsp` no desktop: aceita vários clientes no socket Unix `/tmp/orra-audio`, mixa os fluxos PCM (48 kHz S16 stereo) com volume por cliente + volume master (+ mute), e toca o mix no `/dev/dsp`. É o "mixer + PipeWire/PulseAudio" do ORRA no escopo viável: mixagem e controle de volume em userspace, sem portar o PulseAudio/PipeWire de verdade (ver PROGRESS.md, item 33, o porquê).

## ⚙️ Detalhes de Implementação
- **Single-threaded, `poll()`** sobre o ouvinte + até 16 clientes + `/dev/dsp` (mesmo molde do dbus-daemon, item 31). Cada cliente tem um anel de 256 KiB (1,36 s de áudio) — o cliente escreve rápido e o daemon drena em tempo real; quando o anel enche, o cliente bloqueia no send (flow control pelo próprio socket).
- **Mix:** um chunk de 2048 B (512 frames) por iteração; cada amostra é escalada por `vol_cliente * vol_master / 10000` (mute = master efetivo 0), somada em int32 com clamp por cliente e clamp final em int16. Quando um cliente streaming está conectado mas sem dados, o mix é silêncio — o fluxo fica contínuo enquanto há cliente ativo (é o que torna o mute observável no WAV do harness).
- **`/dev/dsp` no poll só quando há mix pendente:** o POLLOUT do dsp (anel quase sempre com espaço) faria o poll retornar na hora para sempre (busy loop). O mesmo vale para clientes com o anel cheio (só entram no poll com ≥ 4 KiB livres) — exceto clientes com DRAINED enviado, que ficam sempre (para ver o EOF deles).
- **Dreno exato:** QUIT (ou EOF) marca o cliente como `draining` — o resto do anel continua mixando até esvaziar; só então o daemon responde DRAINED (QUIT) e o cliente fecha. Sem isso o fim de cada música seria cortado. O DRAINED é enviado sem fechar o fd (o close logo após o send pode descartar o frame antes do cliente ler — o peer vê POLLHUP); o slot cai no EOF do cliente.
- **CTL (texto, mesmo socket):** `vol [N]` (mostra/ajusta o master 0-100), `mute`/`unmute`, `status` (volume, mute, nº de clientes, tocando), `list` (um `cliente <id> <nome> vol=<v> buf=<frames>` por cliente), `clientvol <id> <vol>`. Cada CTL é logado no serial (`AUDIOD: ctl '...'`) — é por ele que o harness prova que o `mixer` CLI chegou ao daemon.
- **Sem AC97** (QEMU sem `-device AC97`): o open do `/dev/dsp` falha e o daemon sai com erro — sem som, sem daemon.

## 🔗 Interligações
- **Conexão com Kernel:** `/dev/dsp` (open/write/ioctl OSS + `poll` POLLOUT quando o anel tem espaço); socket AF_UNIX stream com bind em `/tmp/orra-audio` (o `unlink` antes do bind limpa o resto de um daemon morto — respawn).
- **Conexão com Userland:** é o centro do item 33 — sem ele nenhum app toca via mixer (o `wavplay` cai para o `/dev/dsp` direto).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só playback (sem captura); formato fixo 48 kHz S16 stereo; até 16 clientes; o volume é em software (o mixer de hardware do AC97 fica no máximo — o driver não expõe ioctl de mixer); escritores diretos no `/dev/dsp` (ex.: `sndtest`) continuam funcionando, mas furam o mixer (o `SND_BUSY` do driver serializa os writes — é o mesmo comportamento do OSS direto furando o PulseAudio no Linux).
- **Validado no QEMU 2026-12-07** (`tests/dbg-audio.py`, Boot A): mix 440+660, meio volume, clientvol e mute provados no WAV por Goertzel; `WAVPLAY PASS` via audiod.
