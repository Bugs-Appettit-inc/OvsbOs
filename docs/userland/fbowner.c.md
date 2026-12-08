# fbowner.c - Diagnóstico do dono do display (correção gb/gbx, 2026-12-08)

**Caminho do Código:** `userland/fbowner.c`, binário `/bin/fbowner` (embutido no kernel via `include_bytes!`, base 0x36A00000)
**Linguagem:** C (-nostdlib, syscalls Linux via `syscall`, molde do usbtest.c)
**Depende de:** [../kernel/src/drivers/vesa.rs](../../kernel/src/drivers/vesa.rs) (`FB_OWNER_QUERY`), [../kernel/src/compat/linux/syscalls.rs](../../kernel/src/compat/linux/syscalls.rs) (`ioctl_fb_linux`)
**É dependência de:** `tests/dbg-gbgx.py` (harness da correção gb/gbx)

## 📌 Responsabilidade
- Expor o ioctl `FB_OWNER_QUERY` (0x460A) pelo caminho Linux: abre `/dev/fb0` e imprime o pid do dono do display (`FBOWNER owner=<pid>`), ou `FBOWNER owner=0 livre` sem dono. É a mesma pergunta que o despacho `gb` do shell faz pelo caminho nativo — esta ferramenta prova o ioctl nos dois estados sem depender do despacho.

## ⚙️ Detalhes de Implementação
- `openat(AT_FDCWD, "/dev/fb0", 0)` + `ioctl(fd, 0x460A, 0)`; o pid vem no retorno do ioctl (0 = livre). Falha de open/ioctl imprime `FBOWNER FAIL <passo> got=<n>` e sai com 1.
- O `/dev/fb0` é 0600 root no VFS Linux — rodar como root (o harness loga como root no greeter do XDM).

## 🔗 Interligações
- **Conexão com Kernel:** o ioctl existe nos dois caminhos (`do_ioctl` nativo e `ioctl_fb_linux`); o open de `/dev/fb0` não é barrado pela reivindicação, então a pergunta funciona com o desktop no ar ou sem ele.

## 💡 Notas e Débitos Técnicos
- Não é um teste em si — é o instrumento do harness `dbg-gbgx.py`, que roda `fbowner` no st (desktop no ar, espera pid != 0) e no console (sem desktop, espera 0).
