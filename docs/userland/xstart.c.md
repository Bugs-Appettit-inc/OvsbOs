# xstart.c - Supervisor do desktop (Fase 6, Item 23)

**Caminho do Código:** `userland/xstart.c`, binário `/bin/xstart` (embutido no kernel via `include_bytes!`)
**Linguagem:** C (musl estático)
**Depende de:** [xlogin.c](apps/xlogin.c.md), [xsession.c](apps/xsession.c.md), [utmp.h](apps/utmp.h.md) (item 23)
**É dependência de:** `init.c` (serviço `desktop`)

## 📌 Responsabilidade
- Subir o Xfbdev, mostrar a tela de login, lançar a sessão do usuário logado e monitorar o X até ele morrer (aí limpa e sai 0 — o init respawna o desktop e o greeter volta).

## ⚙️ Detalhes de Implementação
- **Fluxo (item 23):** sessão-1 → Xfbdev (pidfile, sleep 5) → greeter `/bin/xlogin` (retenta até 10x se sair != 0) → lê `/tmp/.xlogin` (uid gid nome home) → garante a home (mkdir 0755 + chown) → forka o `/bin/xsession` como o usuário (o filho faz setgid/setuid antes do execve) → espera `/tmp/.xsession-up` (até 30 s) → forka o `lockd` como root → escreve `/tmp/.desktop-up` e imprime `desktop iniciado (X + fvwm + st, usuario=<nome>)` (o `desktop iniciado` só sai depois da sessão no ar — contrato de timing dos harnesses).
- **Reivindica o display** via ioctl `FB_CLAIM_DISPLAY` (0x4607) e o libera (0x4609) ao morrer o X.
- **utmp (implementação mínima própria, sem stdio):** atualiza o registro `:0` com o pid do xsession e marca DEAD + apenda no wtmp quando o X morre — o layout de 144 bytes é duplicado aqui; manter em sincronia com `utmp.h`.
- **Limpeza no início:** remove `/tmp/xserver.pid`, `/tmp/.desktop-up`, `/tmp/.xlogin`, `/tmp/.xsession-up`, `/tmp/.xsession-pid`, `/tmp/.X11-unix/X0`, `/tmp/.X0-lock`.
- **Xfbdev:** `-retro -nolisten tcp -xkbdir... -fp... -mouse evdev event1 -keybd evdev event0`.

## 🔗 Interligações
- **Conexão com Userland:** o `xsession` sobe os apps do desktop como o usuário; o `lockd` fica como root.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** sem logout/troca de usuário — uma sessão por boot; quando o X morre, a sessão inteira morre junto (o greeter só reaparece no respawn do xstart).
