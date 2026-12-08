# xsession.c - Sessão gráfica do usuário (Item 23)

**Caminho do Código:** `userland/apps/xsession.c`, binário `/bin/xsession` (base `0x36400000`), lançado pelo `xstart` (sessão-1) como o usuário logado
**Linguagem:** C (musl estático, sem X)
**Depende de:** `/tmp/.xlogin` (escrito pelo `xlogin`)
**É dependência de:** nenhum (sobe os apps do desktop e sai)

## 📌 Responsabilidade
- Subir os aplicativos do desktop COMO O USUÁRIO LOGADO (não como root): dbus-daemon, audiod, fvwm, xwallpaper, settingsd, notifyd, st, xfocus — com os mesmos intervalos da antiga sessão do `xstart`.

## ⚙️ Detalhes de Implementação
- **Como roda como usuário:** o filho da sessão-1 que o executa faz `setgid(gid)` + `setuid(uid)` antes do `execve` (o xsession em si não muda de ids).
- **Env da sessão:** `PATH=/bin:/usr/bin:/home/bin`, `HOME=<home do usuário>`, `USER`, `LOGNAME`, `SHELL=/bin/sh`, `TERM=linux`, `DISPLAY=:0`, `DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/dbus-session` — montado a partir do `/tmp/.xlogin`.
- **Ordem:** D-Bus primeiro (os serviços pedem o nome no boot), depois audiod, fvwm, xwallpaper, settingsd, notifyd, st, xfocus. Sem o X (já está no ar) e sem o lockd (o supervisor o sobe como root depois da sessão).
- **Ao terminar de forkar tudo:** escreve `/tmp/.xsession-up` (o supervisor espera por ele antes de imprimir `desktop iniciado`), imprime `XSESSION: sessao de <usuario> no ar` e sai 0 — os apps ficam órfãos para o init (subreaper).
- **Registro dos pids:** cada app forkado tem o pid anexado em `/tmp/.xsession-pids` — quando o X morre, o supervisor (xstart) mata os apps da sessão por essa lista (ver `xstart.c`).
- **Sem `/tmp/.xlogin` ou inválido:** imprime o erro e sai 1 (a sessão-1 desiste e o init respawna o xstart).

## 🔗 Interligações
- **Conexão com Userland:** executado pelo `xstart`; os apps que ele sobe leem o env da sessão (o `settingsd`, por exemplo, usa `$HOME` para o arquivo por usuário).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** sem logout — quando o X morre, a sessão inteira morre junto (os apps são órfãos do init, não filhos do xsession).
