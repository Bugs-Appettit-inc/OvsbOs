# mixer.c - Mixer de linha de comando (Item 33)

**Caminho do Código:** `userland/apps/mixer.c`, binário `/bin/mixer` (base `0x35400000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [audio-lite.c](../audio/audio-lite.c.md) (`audio_ctl`), [audiod.c](audiod.c.md) (daemon)
**É dependência de:** nada (CLI; o `audiotest` usa `audio_ctl` direto)

## 📌 Responsabilidade
- O `amixer` do ORRA: fala com o `/bin/audiod` pelo socket `/tmp/orra-audio` (mensagens CTL) e imprime a resposta. Sem o daemon no ar: `MIXER FAIL` (exit 1).

## ⚙️ Detalhes de Implementação
- **Comandos:** sem argumento = `status` (volume master, mute, nº de clientes, tocando); `vol` (mostra) / `vol N` (ajusta 0-100); `mute` / `unmute`; `list` (clientes com volume e buffer); `clientvol <id> <vol>` (volume de um cliente). A tradução comando → texto CTL é só um `snprintf` — o trabalho real (parse + reply) está no `audiod`.
- **Saída:** as linhas de dados do reply vão para o stdout; o `OK` final não é impresso (só decide o exit code).

## 🔗 Interligações
- **Conexão com Userland:** cliente fino do `audiod` — compartilha o `audio_ctl` com o `audiotest`.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só o que o protocolo CTL expõe (sem per-app persistido, sem perfis); a validação do CLI no harness é pelo log do daemon (`AUDIOD: ctl '...'` no serial) + a saída visível no st (PNG), não por parse do stdout — o harness não lê o pty.
- **Validado no QEMU 2026-12-07** (`tests/dbg-audio.py`, Boot A): `mixer status` / `vol` / `list` chegam ao daemon (CTL no serial).
