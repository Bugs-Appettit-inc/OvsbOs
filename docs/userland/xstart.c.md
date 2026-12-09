# xstart.c - Supervisor do desktop (Fase 6, Item 23)

**Caminho do Código:** `userland/xstart.c`, binário `/bin/xstart` (embutido no kernel via `include_bytes!`)
**Linguagem:** C (musl estático, `-nostdlib`, syscalls Linux via `syscall`)
**Depende de:** [xdm-server.c](xdm-server.c.md) (wrapper do servidor X), [xsession.c](apps/xsession.c.md), [utmp.h](apps/utmp.h.md) (item 23)
**É dependência de:** `init.c` (serviço `desktop`)

## 📌 Responsabilidade

- Desde o item 23 (porte do XDM): o display manager é o XDM (`/bin/xdm -nodaemon`, foreground), que gerencia o X, o greeter e a sessão sozinho e reinicia o servidor quando ele morre. O supervisor só forka o xdm, espera o X aparecer (pidfile escrito pelo wrapper `/bin/xdm-server`) e monitora o xdm: se o xdm morrer, limpa o resto da sessão e sai (exit 0) — o init reinicia o serviço (e o greeter aparece de novo). O supervisor NÃO sai quando o X morre: o xdm reinicia o X sozinho.
- Saída no serial (fd 1) — o harness lê os marcadores `XDM: ...` (greeter no ar, login ok) e `desktop iniciado`.

## ⚙️ Detalhes de Implementação
- **Fluxo (item 23):** limpa restos da rodada anterior (`/tmp/xserver.pid`, `/tmp/.desktop-up`, `/tmp/.xlogin`, `/tmp/.xsession-up`, `/tmp/.xsession-pid(s)`, `/tmp/.lockd-pid`, socket e lock do X anterior — sem limpar, o X novo falha com "Cannot establish any listening sockets" e entra em loop de crash com o init respawnando) → forka o xdm em foreground → espera o X aparecer (lê `/tmp/xserver.pid`, até 60 s) → monitora o xdm em loop (sleep 1 s, `wait4` com `WNOHANG`, reapa zumbis próprios, detecta o X renascido com outro pid).
- **O que o XDM faz no lugar do xstart antigo:** X via `/bin/xdm-server` (wrapper forka o Xfbdev com os args do `Xservers` + `-auth <arquivo>` e reivindica o display com `FB_CLAIM_DISPLAY` enquanto o X viver — por isso o supervisor não reivindica mais o display); greeter é o widget Login do XDM (tematizado via `Xresources`) — o greeter antigo (`/bin/xlogin`) redesenhava a tela cheia (`XPutImage` de 1280x800x32, 4 MB) A CADA TECLA, e era a causa do "travado na digitação" no login; login/sessão: `Xstartup` (root, após o login OK) sobe o lockd, `Xsession` (como o usuário) escreve `/tmp/.xlogin` e executa `/bin/xsession`, `Xreset` (root, após a sessão) mata os apps da sessão e o lockd; o patch ORRA do XDM escreve o utmp/wtmp (o `sessreg` do Linux não existe no ORRA).
- **Coordenação com o shell (console):** `/tmp/.desktop-up` é criado pelo `Xsetup_0` (quando o X sobe) e removido pelo `Xreset` (quando a sessão termina) — o shell consulta esse arquivo p/ saber se estaciona o console de fb (VT) ou mostra o prompt. O supervisor também o remove na saída.
- **Morte do xdm (cinto de segurança):** `kill_session` mata os apps da sessão quando o xdm morre (o `Xreset` do XDM já faz isso no fim de cada sessão; isto aqui é p/ o caso do próprio xdm morrer). Os clientes X morrem sozinhos com o X, mas os que não são clientes X (dbus-daemon, audiod, settingsd) e o lockd SOBREVIVEM como órfãos e seguram o barramento D-Bus, o socket de áudio e os nomes — sem isso a sessão seguinte nasceria sem settingsd, audiod e lockd (`res=3` / `errno=98`). Os pids estão em `/tmp/.xsession-pids` (escrito pela xsession) e o do lockd em `/tmp/.lockd-pid` (escrito pelo `Xstartup`). SIGTERM, 1 s, SIGKILL em quem sobreviver.
- **Resolucao do display (Fase 9 item 39):** antes de forkar o xdm, le a copia de sistema `/home/etc/orra-settings` (fallback `/tmp/orra-settings`) e aplica `display.resolution=WxH` via ioctl `FB_SET_RESOLUTION` (0x460B) — so modos da lista do item 39 (640x480..1920x1080); sem configuracao ou com valor invalido, o modo fica o do host (log `XSTART: resolucao WxH (configurada)` ou aviso). Escreve tambem `/tmp/xdm.pid` (o `display-set` mata o xdm p/ reiniciar o desktop no modo novo) e o remove na saida. As linhas de resolucao sao montadas num buffer e escritas com UM `write` (bufnum/bufstr) — em varias chamadas outra saida do serial intercalava no meio da linha sob TCG e quebrava o substring do harness.

## 🔗 Interligações

- **Conexão com Userland:** o `xdm` gerencia X + greeter + sessão; o `Xsession` executa o `/bin/xsession` como o usuário; o `Xstartup` sobe o lockd.
- **Conexão com Kernel:** o pidfile `/tmp/xserver.pid` é escrito pelo wrapper `/bin/xdm-server` (que forka o Xfbdev e reivindica o display).

## 💡 Notas e Débitos Técnicos

- O supervisor não reivindica mais o display: quem reivindica é o wrapper `/bin/xdm-server` enquanto o X viver.
- O `desktop iniciado` é impresso pelo `Xsession` (não pelo xstart) — contrato de timing dos harnesses.
- **Limites honestos:** sem logout/troca de usuário — uma sessão por boot; quando o X morre, o xdm reinicia o servidor e o greeter reaparece (o xstart só sai quando o próprio xdm morre).
