# ola.c - Programa de exemplo do pacote `ola` (Item 22)

**Caminho do Código:** `userland/pkg/ola.c`, binário `userland/build/ola-pkg` (base `0x35E00000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** nada (só a libc musl)
**É dependência de:** [pkg.c](../apps/pkg.c.md) (o `pkg install ola` o deixa em `/home/bin/ola`), [pkgtest.c](../apps/pkgtest.c.md) (passo 3: roda o binário instalado)

## 📌 Responsabilidade
- Ser o payload do pacote de exemplo `ola-1.0.orra`: imprime a saudação e o conteúdo do arquivo de dados do pacote (`/home/share/ola.txt`), para o `pkgtest` provar que binário + dados foram instalados. NÃO é um programa do `/bin` — não vai para o initramfs.

## ⚙️ Detalhes de Implementação
- `main` imprime `Ola do pacote ORRA! (ola 1.0, argv0=...)` e lê `/home/share/ola.txt` (uma linha, `fgets`). Se o arquivo não existir, imprime `share: sem /home/share/ola.txt` e sai 0 mesmo assim (o `pkgtest` é quem verifica o arquivo separadamente).
- O pacote é montado no host com `tools/mkpkg.py` (`bin/ola` + `share/ola.txt` + `PKGINFO`) e servido pelo harness em `http://10.0.2.2:18081/repo/ola-1.0.orra`.

## 🔗 Interligações
- **Conexão com Kernel:** nenhuma direta (só `open`/`read` do arquivo de dados).
- **Conexão com Userland:** é o programa que o usuário vê rodar depois de `pkg install ola`.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** é só um exemplo — um pacote real (ex.: um jogo ou uma ferramenta) segue o mesmo formato, com mais arquivos.
- **Validado no QEMU 2026-12-07** (`tests/dbg-pkg.py`, Boot A): `/home/bin/ola` roda após o install e imprime a saudação + o conteúdo de `share/ola.txt`.
