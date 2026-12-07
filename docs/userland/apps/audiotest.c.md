# audiotest.c - Teste do daemon de áudio (Item 33)

**Caminho do Código:** `userland/apps/audiotest.c`, binário `/bin/audiotest` (base `0x35600000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [audio-lite.c](../audio/audio-lite.c.md) (cliente), [audiod.c](audiod.c.md) (daemon)
**É dependência de:** `tests/dbg-audio.py` (harness — a prova de áudio está no WAV do host)

## 📌 Responsabilidade
- Exercitar o `/bin/audiod` de ponta a ponta (mixagem, volume master, volume por cliente, mute) com tons gerados aqui mesmo (seno por tabela, mesmo molde do `sndtest` — sem libm). Um modo por invocação; a prova de verdade está no host (o harness grava o PCM com o audiodev wav do QEMU e analisa por Goertzel).

## ⚙️ Detalhes de Implementação
- **Modos:** `mix` (2 filhos ao mesmo tempo: 440 Hz + 660 Hz, 3 s — o fork garante que os dois conectem juntos, senão não há mixagem); `vol` (CTL `vol 50`, 440 Hz 2 s, CTL `vol 100` — o RMS do tom tem que ser ~metade do cheio); `clientvol` (filho A 440 Hz com vol 0 + filho B 660 Hz com vol 100, 2 s — o WAV só tem 660); `mute` (CTL `mute`, 440 Hz 2 s, CTL `unmute` — o WAV tem silêncio nesse trecho).
- **Tom:** seno por tabela de 1024 entradas (Taylor em double, sem libm — copiado do `sndtest`), amplitude 12000 (sem clip), fase contínua por acumulador Q16.
- **Dreno:** cada tom termina com QUIT + espera do DRAINED (60 s de timeout) — sem isso o fim do tom seria cortado no close.
- **Resultado:** `AUDIOTEST PASS <modo>` / `AUDIOTEST FAIL <modo> <passo>` no stdout + um arquivo por modo em `/home/audiotest-<modo>.txt` (fallback `/tmp/audiotest-<modo>.txt` sem `/home` montado) — o harness lê os arquivos no host via debugfs (Boot B).

## 🔗 Interligações
- **Conexão com Userland:** cliente do `audiod` como qualquer app (o `wavplay` faz o mesmo caminho).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** o teste só prova o que o WAV mostra — se o daemon underrunar muito sob TCG, os tons saem com falhas e o Goertzel do harness reprova (o critério tolera blocos de borda, mas não buracos grandes).
- **Validado no QEMU 2026-12-07** (`tests/dbg-audio.py`, Boot A): `AUDIOTEST PASS` nos 4 modos.
