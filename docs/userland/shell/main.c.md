# shell/main.c - Ovsb Shell (Fase 5)

**Caminho do Código:** `userland/shell/main.c`, binário `/bin/shell` (embutido no kernel via `include_bytes!`, base 0x03000000)
**Linguagem:** C (-nostdlib, syscalls nativas via `int 0x80`)
**Depende de:** [../kernel/src/drivers/vesa.rs](../../kernel/src/drivers/vesa.rs) (`/dev/fb0`, `FB_INFO`/`FB_FLUSH`/`FB_OWNER_QUERY`), [../kernel/src/kernel/syscall.rs](../../kernel/src/kernel/syscall.rs) (syscalls nativas)
**É dependência de:** `init.c` (serviço `shell`, PID 4, console)

## 📌 Responsabilidade
- Console do sistema (prompt `ovsb#`): lê a linha em modo raw, ecoa no framebuffer e despacha os comandos embutidos (`gb`, `wallpaper`, `xstart`, `st`, `tmux`, `man`, `toolstest`, ...) ou repassa p/ o `/bin/busybox`.
- Semântica de VT: com o desktop no ar o console de fb fica suspenso (não desenha por cima do X) até o X morrer e liberar o grab do teclado.

## ⚙️ Detalhes de Implementação
- **Framebuffer:** abre `/dev/fb0` no `_start`, lê `FB_INFO` e faz `mmap`; se o mmap falhar com `-EBUSY` (display reivindicado, Fase 6 item 35) o shell renascido não mapeia o fb (só vale `m > 0`).
- **Estacionamento VT:** no boot espera o flag `/tmp/.desktop-up` aparecer (até 200× 5000 yields) e estaciona; no loop, se `desktop_up()` volta a ver o flag, suspende de novo. O flag continua sendo a fonte p/ o estacionamento do console e p/ o comando `xstart` (não subir outro desktop).
- **Despacho `gb` (correção gb/gbx, 2026-12-08):** `display_claimed()` pergunta ao kernel quem é o dono do display via ioctl `FB_OWNER_QUERY` (0x460A) em `/dev/fb0` — pid do X != 0 roda `/bin/gbx` (janela X), 0 roda `/bin/gb` (framebuffer). Antes o despacho lia o flag `/tmp/.desktop-up`, que tem corrida no restart do X: o X já reivindicou e o flag ainda não existe (o `gb` rodava o `/bin/gb` e o kernel barrava o mmap com EBUSY — o caso do usuário com o Pokémon Red), ou o flag ainda existe e o X já morreu (o `gb` rodava o `gbx` sem X). Em falha do ioctl (kernel antigo sem o ioctl), cai de volta p/ o flag. O `gbx` é lançado com `x_envp` (DISPLAY=:0) — com o `default_envp` ele morria com "sem DISPLAY", porque o `XOpenDisplay(NULL)` lê o env.
- **Despacho `wallpaper`:** ainda usa o flag `/tmp/.desktop-up` (`/bin/xwallpaper` com desktop, `/bin/wallpaper` sem) — mesma classe de corrida, fora do escopo desta correção.

## 🔗 Interligações
- **Conexão com Kernel:** o ioctl `FB_OWNER_QUERY` existe nos dois caminhos (nativo `do_ioctl` e Linux `ioctl_fb_linux`); o open de `/dev/fb0` não é barrado pela reivindicação, então a pergunta funciona nos dois estados.

## 💡 Notas e Débitos Técnicos
- O `gb` digitado dentro do `st` (ash) NÃO passa por este despacho — o ash executa o `/bin/gb` direto. O despacho só vale p/ o console `ovsb#`. **E o console `ovsb#` não existe mais no boot (item 30: console é `getty -> /bin/login -> /bin/sh`)** — por isso o despacho que vale de verdade vive no próprio `/bin/gb` (`docs/userland/gameboy/gb.c.md`): o `gb.c` pergunta ao kernel (o mesmo ioctl) e vira o `/bin/gbx` quando o display está reivindicado. Este despacho do shell fica como defesa em profundidade p/ quem rodar o `/bin/shell` à mão.
