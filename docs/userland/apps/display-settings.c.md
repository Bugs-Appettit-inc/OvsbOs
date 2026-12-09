# display-settings.c - Janela de configuracoes do display (Item 39)

**Caminho do Código:** `userland/apps/display-settings.c`, binário `/bin/display-settings` (base `0x36E00000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** `xapp.h` (janela + fonte bitmap), `display-set` (aplicacao)
**É dependência de:** nenhum (app do menu Programs do fvwm)

## 📌 Responsabilidade
- Interface grafica do seletor de resolucao: lista os 7 modos do item 39 com o modo atual pre-selecionado, um clique escolhe, "Aplicar e reiniciar" grava e reinicia o desktop no novo modo, "Cancelar" so fecha.

## ⚙️ Detalhes de Implementação
- **Janela:** 480x430, fonte bitmap propria (`xapp.h`), radio por linha + botoes "Aplicar e reiniciar" (azul) e "Cancelar" (cinza). Eventos: Expose redesenha, ButtonPress escolhe a linha ou o botao, ClientMessage (WM_DELETE_WINDOW) sai.
- **Modo atual:** tamanho da tela do X (`DisplayWidth`/`DisplayHeight`) — o app nao abre `/dev/fb0` (0600 root; a janela roda como o usuario logado).
- **Aplicacao delegada:** "Aplicar" forka e executa `/bin/display-set <modo>` (D-Bus Set + copia de sistema + mata o xdm); o app dorme 2 s e sai — a janela some junto com a sessao.
- **Entrada no menu:** `Test (x display-settings) + "Resolucao do display"` no MenuPrograms do `fvwm-config.txt`.

## 🔗 Interligações
- **Conexão com Userland:** `display-set.c` (quem grava e reinicia); `xstart.c` (quem aplica o modo no proximo desktop).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** a janela so existe dentro de uma sessao logada; com o login pelo greeter XDM quebrado na base (item 23, regressao em curso), a validacao end-to-end da janela fica pendente — o que foi validado e build + fumaca no Xvfb do host (ver PROGRESS.md do item 39). Troca na hora sem reiniciar esta FORA do item 39.
- **Validado no QEMU 2026-12-08** (build + Xvfb): ver o PROGRESS.md do item 39.
