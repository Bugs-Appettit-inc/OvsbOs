# su.c - Troca de usuário (Item 30)

**Caminho do Código:** `userland/apps/su.c`, binário `/bin/su` (base `0x33800000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** `userland/apps/logincommon.h` (leitura de senha sem eco, verificação contra o shadow/overlay)
**É dependência de:** `tests/dbg-login.py` (Boot A: `su root` como mateus, `su mateus` como convidado; Boot B: senha nova após reboot)

## 📌 Responsabilidade
- Trocar de usuário: root troca sem senha; não-root precisa da senha do usuário-ALVO (1 tentativa por invocação); trocar para si mesmo não pede senha. Suporta `-c comando` ou shell de login interativo (`-sh`).

## ⚙️ Detalhes de Implementação
- **Uso:** `su [usuario] [-c comando]` (padrão: root).
- **Binário setuid root (04755):** o bit vem de `initramfs_file_mode` no kernel (`kernel/src/compat/linux/syscalls.rs`) — sem ele, um processo não-root não consegue `setuid()` para outro usuário (EPERM). O `sudo` usa o mesmo mecanismo.
- **O retorno de `setgid`/`setuid` é checado** (correção do item 30, 2026-12-08): se a troca falhar, o `su` aborta com erro claro (`su: nao consegui trocar de usuario p/ ...`) e registra no syslog — nunca executa o comando como o usuário errado em silêncio. Ordem: `setgid` antes do `setuid` (depois de largar o uid não dá mais para trocar o grupo).
- **Senha incorreta:** recusa com `su: senha incorreta` e registra `FAILED su to <alvo> by uid <n>` no syslog (LOG_AUTH).
- **Ambiente:** após a troca, `chdir` na home (fallback `/`) e `HOME`/`USER`/`LOGNAME`/`SHELL` ajustados para o alvo.

## 🔗 Interligações
- **Conexão com Kernel:** `setuid`/`setgid` reais (item 30: uid/gid no PCB, `setresuid` etc.); o bit setuid é aplicado pelo `execve` a partir do modo/dono do arquivo (`file_owner_ids`).
- **Conexão com Userland:** `login` e `passwd` usam o mesmo `logincommon.h`; o `sudo` é o outro binário setuid-root do sistema.

## 💡 Notas e Débitos Técnicos
- **Bug corrigido 2026-12-08 (achado pela regressão do item 22):** o `su` com senha NÃO trocava de usuário — `su root -c id` como mateus imprimia `uid=1000(mateus)`. Causa dupla: (a) o `/bin/su` era 0755 (só o `/bin/sudo` tinha 04755), então o `setuid()` de não-root falhava com EPERM; (b) o `su.c` ignorava o retorno do `setuid`/`setgid` e executava como o chamador, sem erro. Root → usuário funcionava (root pode `setuid` para qualquer uid), por isso os testes do item 30 passaram e o bug ficou escondido.
- **Validado no QEMU 2026-12-08** (`tests/dbg-login.py`, Boot A): `su root -c id` como mateus → `uid=0(root)`; `su mateus -c id` como convidado → `uid=1000(mateus)`; senha errada recusa (`su: senha incorreta`); `curl -o` para host inalcançável não deixa arquivo parcial.
