# display-set.c - CLI do seletor de resolucao do display (Item 39)

**Caminho do Código:** `userland/apps/display-set.c`, binário `/bin/display-set` (base `0x36A00000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md) (barramento), `settingsd` (servico)
**É dependência de:** `display-settings.c` (a janela delega a aplicacao p/ ca)

## 📌 Responsabilidade
- Gravar a resolucao escolhida (`display.resolution`, ex.: `1280x800`) e reiniciar o desktop no novo modo — o fluxo do item 39: D-Bus `Properties.Set` no `org.orra.Settings` + copia de sistema `/home/etc/orra-settings` (fallback `/tmp/orra-settings`) + SIGTERM no xdm (pid em `/tmp/xdm.pid`). O `xstart` novo aplica o modo antes de subir o X.

## ⚙️ Detalhes de Implementação
- **Uso:** `display-set --list` (modos, com `*` no atual), `display-set --get` (fb atual + configurado), `display-set 1280x800` ou `display-set 1920 1080`.
- **Modos:** 640x480, 800x600, 1024x768, 1280x800, 1366x768, 1600x900, 1920x1080 — fora da lista, erro 2. O driver limita (clamp) qualquer pedido acima do teto, mas a interface so oferece estes.
- **Por que duas copias:** a copia do usuario (`$HOME/.orra-settings`, escrita pelo `settingsd` no Set) so existe depois do login e o supervisor nao sabe qual usuario vai logar; a copia de sistema e o que o `xstart` le ANTES do login.
- **D-Bus e melhor esforco:** sem barramento (console, antes do login) so avisa e segue — a copia de sistema basta p/ o modo valer.
- **Restart:** SIGTERM no xdm, ate 3 s de espera, SIGKILL se nao morrer. Sem pidfile (desktop parado) so grava e avisa que o modo vale no proximo desktop. Exit 0 ok, 1 falha ao gravar/matar, 2 uso/modo invalido.

## 🔗 Interligações
- **Conexão com Userland:** `xstart.c` le a copia de sistema e aplica via ioctl `FB_SET_RESOLUTION`; `settingsd` persiste a copia do usuario no Set.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** troca na hora sem reiniciar esta FORA do item 39 — o Xfbdev le o tamanho do framebuffer so quando sobe, por isso o restart do desktop faz parte do fluxo.
- **Validado no QEMU 2026-12-08** (`tests/dbg-resolution.py`): ver o PROGRESS.md do item 39.
