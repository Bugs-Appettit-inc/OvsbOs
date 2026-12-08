# pkgtest.c - Teste de ponta a ponta do gerenciador de pacotes (Item 22)

**Caminho do Código:** `userland/apps/pkgtest.c`, binário `/bin/pkgtest` (base `0x35C00000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [curl.c](curl.c.md) (`/bin/curl`), [pkg.c](pkg.c.md) (`/bin/pkg`), `fork`/`execve`/`pipe` ([process.rs](../../../kernel/docs/kernel/process.rs.md))
**É dependência de:** `tests/dbg-pkg.py` (harness: roda o `pkgtest` no st e lê o `PKGTEST PASS 8/8`)

## 📌 Responsabilidade
- Provar o item 22 de ponta a ponta dentro do guest: baixa o pacote `hello` do repositório do harness, instala do arquivo local, roda o programa instalado, confere o arquivo de dados, lista, instala pelo nome (via INDEX), remove e reinstala (deixa instalado para o Boot B provar a persistência).

## ⚙️ Detalhes de Implementação
- **8 passos** (cada um imprime `PKGTEST <n>/8 <passo> OK`; no fim `PKGTEST PASS 8/8` ou `PKGTEST FAIL <passo> <detalhe>`): 1) `curl -o /tmp/hello.orra http://10.0.2.2:18081/repo/hello-1.0.orra` (exit 0 + tamanho ≥ 4096); 2) `pkg install /tmp/hello.orra`; 3) `/home/bin/hello` roda e imprime `Ola do pacote ORRA` (stdout capturado por pipe); 4) `/home/share/hello.txt` contém `pacote hello`; 5) `pkg list` contém `hello 1.0`; 6) `pkg install hello` (pelo nome, via INDEX); 7) `pkg remove hello` (binário e dados somem, `pkg list` não mostra mais); 8) `pkg install hello` de novo (deixa instalado para o Boot B).
- **`run_capture`/`run_plain`**: `fork()` + `execve()` com envp mínimo (`PATH=/bin:/usr/bin:/home/bin`) + `waitpid()`; a captura usa `pipe()` + `dup2()` p/ stdout.
- O repositório é o do harness (`http://10.0.2.2:18081/repo/`) — o mesmo que o `pkg` usa por padrão; o teste não depende de DNS (IP literal).

## 🔗 Interligações
- **Conexão com Kernel:** nenhuma direta além de fork/execve/pipe/waitpid.
- **Conexão com Userland:** exercita `/bin/curl` e `/bin/pkg` como um usuário faria; o pacote `hello` é montado no host por `tools/mkpkg.py` e servido pelo harness.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** o teste usa o repo do harness (IP literal 10.0.2.2); a instalação por nome com hostname real (DNS) é exercitada pelo `pkg` mas não por este teste — o DNS real já é provado pelo `dnstest`/`nettest` na mesma suite.
- **Validado no QEMU 2026-12-07** (`tests/dbg-pkg.py`, Boot A): `PKGTEST PASS 8/8`.
