# lockd.c - Bloqueador de tela via D-Bus (Item 31)

**Caminho do Código:** `userland/apps/lockd.c`, binário `/bin/lockd` (base `0x34C00000`), nome `org.freedesktop.ScreenSaver`, caminho `/org/freedesktop/ScreenSaver`, lançado pelo `xstart`
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md), [dbus-daemon.c](dbus-daemon.c.md) (barramento), `userland/apps/logincommon.h` (`lc_verify_password`), libX11
**É dependência de:** nenhum (serviço folha)

## 📌 Responsabilidade
- Bloquear a tela por D-Bus (`Lock()`) e mostrar uma janela de desbloqueio por senha; `GetActive()` diz se a tela está bloqueada.

## ⚙️ Detalhes de Implementação
- **Métodos:** Lock() e GetActive() → `b`. Emite `ActiveChanged(true)` ao bloquear.
- **Janela:** fullscreen override-redirect (tela X 640×480) + grab de teclado e ponteiro com `owner_events=False` na própria janela de bloqueio (com `owner_events=True` na raiz as teclas iriam para o `st`). Caixa 440×200 centralizada (fundo `0x1E1E24`, borda `0x4488CC`) com o texto "Tela bloqueada / Digite a senha de root p/ desbloquear" e o campo de senha.
- **Desbloqueio SÓ digitando a senha na janela** (Enter confirma, BackSpace apaga; Esc não sai). A senha é a do usuário da sessão (item 23: o lockd lê `/tmp/.xlogin` na hora do Lock para saber de quem checar; sem `.xlogin`, cai para root, que era o comportamento do item 31) via `lc_verify_password` (mesma base do item 30: overlay de shadow, hash `$6$`). Senha errada mostra "Senha incorreta" e a tela continua bloqueada.

## 🔗 Interligações
- **Conexão com Userland:** fala com o `dbus-daemon`; verifica a senha com o `logincommon.h` do item 30.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** `Inhibit`/`UnInhibit`/`GetActiveTime` NÃO implementados — devolvem `UnknownMethod` (sem rastreio de ociosidade nem inibidores).
- **Lentidão conhecida:** a verificação usa crypt `$6$` (SHA-512, 5000 rounds), que é lenta em TCG — o desbloqueio leva segundos no QEMU (o harness espera até 60 s pelo log). Não é bug, é o custo do hash.
- **Quirk do X:** após o desbloqueio o X não repinta todo o papel de parede — partes da tela ficam pretas até algo redesenhar por cima (a caixa some e o `st` volta; ver o critério do harness em `tests/dbg-dbus.py`).
- **Validado no QEMU 2026-12-07** (`tests/dbg-dbus.py`, Boot A): Lock via `dbus-send` (pretos=168054, azul-caixa=758, log `LOCKD: tela bloqueada`), unlock digitando `orra` (caixa some, log `LOCKD: tela desbloqueada`), `GetActive=false` depois.
