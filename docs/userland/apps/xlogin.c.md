# xlogin.c - Tela de login grafica (Item 23)

**Caminho do Código:** `userland/apps/xlogin.c`, binário `/bin/xlogin` (base `0x36200000`), lançado pelo `xstart` depois do X subir
**Linguagem:** C (compilado como C++ pelo `g++` musl, libX11 estática)
**Depende de:** [logincommon.h](logincommon.h.md) (`lc_verify_password`, parse do passwd), [utmp.h](utmp.h.md) (registro da sessão), [xapp.h](xapp.h.md) + `font16.h` (desenho)
**É dependência de:** `xstart` (lê `/tmp/.xlogin`)

## 📌 Responsabilidade
- A tela de login do desktop: lista os usuários do `/etc/passwd` (seleção padrão: mateus), pede a senha e, se correta, escreve `/tmp/.xlogin` (`uid gid nome home`) e registra a sessão `:0` no utmp/wtmp.

## ⚙️ Detalhes de Implementação
- **Janela:** fullscreen override-redirect (sem WM ainda) + grab de teclado e ponteiro, como o `lockd.c`. Título `OvsbOS ORRA`, lista de usuários (linha selecionada com fundo `0x4488CC`), campo de senha com asteriscos.
- **Teclas:** Up/Down mudam o usuário, Enter verifica a senha via `lc_verify_password` (overlay do shadow, hash `$6$`, como o login de console). BackSpace apaga; Esc não sai.
- **Mouse:** clicar numa linha da lista seleciona o usuário.
- **Senha errada:** mostra `Senha incorreta`, limpa o campo, imprime `XLOGIN: senha incorreta` no serial e continua na tela (sem sair — o xstart só retenta o greeter se ele sair com erro).
- **Sucesso:** escreve `/tmp/.xlogin`, chama `utmp_write(nome, ":0", 0)` (pid 0 — o supervisor atualiza com o pid do xsession), imprime `XLOGIN: login ok usuario=<nome> uid=<n>` e sai 0.
- **Marcador do harness:** `XLOGIN: tela de login no ar` após mapear a janela.
- **Roda como root** (lê o overlay do shadow). Sem usuários com shell em `/etc/passwd` ou sem DISPLAY: sai 1.

## 🔗 Interligações
- **Conexão com Userland:** o `xstart` o executa (sessão-1) e retenta até 10x se crashar; o `xsession` lê o `/tmp/.xlogin`.

## 💡 Notas e Débitos Técnicos
- **Sem logout/troca de usuário neste item:** uma sessão por boot; o greeter só aparece no boot e no respawn do X (quando ele morre, o init respawna o xstart e o greeter volta).
- **Limites honestos:** a senha é verificada com crypt `$6$` (lento em TCG — o login leva segundos no QEMU, como o desbloqueio do lockd).
