# login.c - Login no console (Item 30, Item 23)

**Caminho do Código:** `userland/apps/login.c`, binário `/bin/login` (base `0x33400000`), lançado pelo `getty`
**Linguagem:** C (musl estático)
**Depende de:** [logincommon.h](logincommon.h.md) (`lc_verify_password`, overlay de shadow), [utmp.h](utmp.h.md) (item 23)
**É dependência de:** `getty.c` (executa `/bin/login <usuario>`)

## 📌 Responsabilidade
- Autenticar o usuário no console: 3 tentativas de senha, depois abrir a sessão (setsid, TIOCSCTTY no fd 0, setgid/setuid, chdir para a home, env, shell como `-sh`).
- **TIOCSCTTY (bug 2026-12-10, item 38):** o filho faz `setsid()` E `ioctl(0, TIOCSCTTY, 0)` antes do exec do shell — sem o TIOCSCTTY o shell nasce sem tty controlador, o grupo em primeiro plano continua sendo o do `login` pai e o setjobctl do ash se para com SIGTTIN antes do primeiro prompt (login aceita a senha, banner sai, shell nunca lê a entrada; provado com instrumentação DIAG no serial: `TIOCGPGRP fg=<pid do login>` + `STOP stop_sigs=21`).

## ⚙️ Detalhes de Implementação
- Só roda como root (o filho do getty já é root). Senha via `lc_read_password` + `lc_verify_password` (overlay `/home/etc/shadow`, hash `$6$`).
- **Item 23:** garante a home antes do fork (mkdir 0755 + chown uid:gid como root — o disco nasce sem `/home/mateus`); escreve o utmp (linha `console`, pid do filho) após o fork e marca DEAD ao fechar a sessão (waitpid). Syslog `session opened/closed for <user> (uid <n>)`.

## 🔗 Interligações
- **Conexão com Userland:** o `getty` lê o nome do usuário e executa o login; o shell da sessão é `/bin/sh` (BusyBox).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** a sessão completa no console não foi observada de ponta a ponta (Boot C do `dbg-login.py` INCONCLUSIVO — corrida de teclado sob TCG: o X respawna e agarra o teclado em ~2–3 s). O código de senha/sessão é o mesmo validado no st.
