# utmp.h - Registro de sessões (utmp/wtmp) do ORRA (Item 23)

**Caminho do Código:** `userland/apps/utmp.h` (header compartilhado, musl)
**Linguagem:** C
**Depende de:** nada (stdio/unistd/fcntl da musl)
**É dependência de:** [login.c](login.c.md), [xlogin.c](xlogin.c.md), [who.c](who.c.md), [multitest.c](multitest.c.md)

## 📌 Responsabilidade
- O formato e os helpers de escrita/leitura do registro de sessões do ORRA: quem está logado (utmp) e o histórico (wtmp).

## ⚙️ Detalhes de Implementação
- **Formato PRÓPRIO do ORRA (não é o utmp do Linux):** registros binários de tamanho fixo, 144 bytes:
  `int ut_type` (7 = USER_PROCESS, 8 = DEAD_PROCESS), `int ut_pid`, `char ut_user[32]`, `char ut_line[32]` (`console` ou `:0`), `char ut_host[64]` (sempre vazio, local), `long ut_time`.
- **Caminhos:** `/var/run/utmp` (tmpfs — estado de runtime, some no reboot; o `/var` vive no tmpfs como `var/...`) e `/home/var/log/wtmp` (ext2, persistente — segue a convenção do projeto de estado persistente sob `/home`, como `/home/etc/shadow`).
- **Helpers:** `utmp_write(user, line, pid)` (atualiza o registro da linha no lugar, ou apenda; apenda o mesmo registro no wtmp), `utmp_mark_dead(line)` (marca DEAD no utmp e apenda no wtmp), `wtmp_append(rec)`, `utmp_ensure_dirs()` (cria `/var/run` e `/home/var/log`, best-effort).
- **Escritores (todos root):** `login.c` (console), `xlogin.c` (gráfica, pid 0 — o supervisor atualiza com o pid do xsession), `xstart.c` (marca DEAD quando o X morre — implementação mínima própria sem stdio, com o layout duplicado; manter em sincronia com este header).

## 🔗 Interligações
- **Conexão com Kernel:** o `/var` é mapeado para o tmpfs no kernel (item 23, passo 2); sem isso o utmp não existiria.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** sem `utmpx`/`lastlog`, sem host remoto, sem trava de escrita concorrente (um só escritor por linha por vez na prática).
