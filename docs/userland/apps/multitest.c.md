# multitest.c - Teste do item 23 (Item 23)

**Caminho do Código:** `userland/apps/multitest.c`, binário `/bin/multitest` (base `0x36600000`)
**Linguagem:** C (musl estático)
**Depende de:** [utmp.h](utmp.h.md) (checa utmp/wtmp), `/bin/hello` (ELF pequeno copiado para o teste de exec)
**É dependência de:** `tests/dbg-multiuser.py` (Boot A fase 1)

## 📌 Responsabilidade
- Testar de ponta a ponta o multiusuário: kill EPERM por uid, permissões da VFS (ext2/tmpfs), O_APPEND, exec com/sem bit X, utmp/wtmp, `/var/log/messages`, `/etc/shadow` 0600. Roda como root no st; usa a dança de `setresuid` (como o `logintest.c`) para os checks como usuário.

## ⚙️ Detalhes de Implementação
- **Checks (16):** `kill-eperm` (mateus não mata pid root, mata a si), `kill-root`, `ext2-read-shadow` (mateus não lê `/home/etc/shadow-probe` 0600), `ext2-create-etc` (não cria em `/home/etc`), `ext2-create-home` (cria em `/home/mateus`), `chmod-own` (0600 no próprio arquivo), `chmod-root` (EPERM), `convidado-read` (não lê o probe 0600 do mateus), `exec-nox` (0644 = EACCES), `exec-ok` (chmod 0755 + exec roda o hello), `oappend-ext2` e `oappend-tmpfs` (4 appends = 4 linhas — o quirk do item 33), `utmp` (a sessão do `/tmp/.xlogin` está em `:0`), `wtmp`, `messages` (`/var/log/messages` não vazio), `utmp-readable` (mateus lê o utmp), `shadow-0600` (mateus não abre `/etc/shadow`, modo 0600).
- **Cada check como usuário** roda num filho que vira aquele uid por inteiro (`setresuid(uid,uid,uid)`) e sai com 1 (PASS) ou 0 (FAIL) — o filho não volta para root.
- **Setup (root):** cria `/home/etc/shadow-probe` (0600, root) e copia `/bin/hello` para `/home/mateus/probe-exec` (0644, dono mateus, para o chmod do próprio usuário).
- **Saída:** imprime `MULTITEST PASS n/n` (ou FAIL com a lista) e escreve `/home/multitest-result.txt` e `/tmp/multitest-result.txt` (o harness lê o do disco via debugfs).

## 🔗 Interligações
- **Conexão com Kernel:** exercita `perm_ok`, o sticky bit, o `FD_APPEND` e o check X do execve (item 23, passo 2).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** o check de `messages` só exige o arquivo não vazio (o probe de syslog pode não ter descarregado — o buffer do syslogd só descarrega com SIGHUP ou ~4 KB); o harness faz o grep do probe separadamente.
