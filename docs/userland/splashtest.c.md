# splashtest.c - Teste da tela de boot (Fase 9, Item 37)

**Caminho do Código:** `userland/splashtest.c`, binário `/bin/splashtest` (base `0x36C00000`, embutido no kernel via `include_bytes!`)
**Linguagem:** C (estático, -nostdlib)
**Depende de:** [splash.c](splash.c.md) (`/bin/splash` deixa o estado final em `/tmp`), [init.c](init.c.md) (`/bin/init` escreve o progresso)
**É dependência de:** `tests/dbg-splash.py` (harness: roda o `splashtest` no st e lê `/home/splashtest-result.txt` no host via debugfs)

## 📌 Responsabilidade
- Provar o item 37 de dentro do sistema, depois do boot com o desktop no ar: confere o que o `/bin/splash` deixou para trás, sem desenhar nada (o fb já é do X; mapear o fb0 aqui daria EBUSY).

## ⚙️ Detalhes de Implementação
- **4 passos** (cada um imprime `SPLASHTEST: ok <passo>` ou `SPLASHTEST: FAIL <passo>`; no fim `SPLASHTEST: PASS 4/4` ou `SPLASHTEST: FAIL n/4`, exit 0/1): 1) `/bin/splash` existe; 2) `/tmp/splash.progress` tem os 5 passos com o último estado `ok`; 3) `/tmp/splash.done` existe com `ok` (o splash saiu limpo quando o X subiu, não por timeout); 4) `/tmp/xserver.pid` existe (o X subiu — o handoff que o splash espera). O `/tmp/.desktop-up` (greeter, item 23) vai p/ o resultado só como informação (`SPLASHTEST: info desktop-up=sim|nao`), não como check.
- **Espera o splash terminar:** o harness roda o teste pelo console antes do X subir, então o teste espera o `/tmp/splash.done` aparecer (até 180 s) antes de conferir — sem isso ele julgaria um estado intermediário.
- **Resultado em arquivo:** o mesmo texto vai p/ `/home/splashtest-result.txt` (o harness lê no host via debugfs — a saída do st não vai p/ o serial) e o programa chama `sync()` antes de sair, p/ o arquivo chegar no disco ext2 antes do QMP quit.
- Arquivos pelo ABI Linux (`openat` — o open nativo não resolve o tmpfs nem o ext2 montado).

## 🔗 Interligações
- **Conexão com Kernel:** nenhuma direta além de openat/read/write/sync.
- **Conexão com Userland:** lê o estado deixado pelo splash e pelo init; não roda o splash (o desenho é provado pelo harness, via screendump).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** o teste confere o estado final, não os pixels — a prova visual (título, barra crescendo, handoff) é do harness, por screendump.
- **Validado no QEMU** (`tests/dbg-splash.py`, TCG): ver PROGRESS.md, item 37.
