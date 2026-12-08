# who.c - Quem está logado (Item 23)

**Caminho do Código:** `userland/apps/who.c`, binário `/bin/who` (base `0x36800000`)
**Linguagem:** C (musl estático)
**Depende de:** [utmp.h](utmp.h.md) (`/var/run/utmp`, formato do ORRA)
**É dependência de:** nenhum

## 📌 Responsabilidade
- Mostrar quem está logado, lendo `/var/run/utmp`: uma linha por sessão ativa (`UT_USER_PROCESS`):
  `mateus   :0         14:32 (pid 123)`.

## ⚙️ Detalhes de Implementação
- Sem utmp: erro e sai 1. Sem sessão ativa: sai 1 (como o `who` do Linux, que não imprime nada).
- A hora é a local (`localtime` — sem TZ no ORRA, cai para UTC).
- Substitui o link do coreutils em `LINKS` (removido de `kernel/src/kernel/initramfs.rs` — o `who` do coreutils lia o utmp do Linux e não via ninguém).

## 🔗 Interligações
- **Conexão com Userland:** os escritores do utmp são `login.c` (console) e `xlogin.c`/`xstart.c` (gráfica).
