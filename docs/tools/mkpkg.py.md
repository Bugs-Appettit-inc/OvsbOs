# mkpkg.py - Monta um pacote .orra a partir de um diretorio (Item 22)

**Caminho do Código:** `tools/mkpkg.py` (host, Python 3, sem dependências além da stdlib)
**Linguagem:** Python 3 (`tarfile`, formato USTAR)
**Depende de:** nada do ORRA (roda no host)
**É dependência de:** `tests/dbg-pkg.py` (harness: monta o `hello-1.0.orra` do item 22), [pkg.c](../userland/apps/pkg.c.md) (o instalador que lê o formato)

## 📌 Responsabilidade
- Montar um pacote `.orra` (tar ustar sem compressão) a partir de um diretório: primeira entrada `PKGINFO` (`name=`, `version=`, `desc=`), demais entradas com os caminhos relativos a `/home` (ex.: `bin/hello`, `share/hello.txt`), modos preservados.

## ⚙️ Detalhes de Implementação
- **Uso:** `mkpkg.py <dir> <nome> <versao> [descricao] -o <saida.orra>`. Imprime a linha do INDEX do repositório: `nome versao arquivo tamanho`.
- Entradas determinísticas: `mtime=0`, `uid=gid=0`, `uname=gname=""` — o mesmo diretório gera o mesmo `.orra` (o tamanho do INDEX é estável entre runs).
- O diretório não pode conter um `PKGINFO` próprio (o `mkpkg.py` gera o dele); binários precisam estar `+x` na origem (o `pkg` força 0755 p/ `bin/` e `sbin/` de qualquer jeito).

## 🔗 Interligações
- **Conexão com Userland:** é como o usuário monta os próprios pacotes no PC (ex.: `python3 tools/mkpkg.py pkg-hello hello 1.0 "Exemplo" -o repo/hello-1.0.orra`) e serve o diretório por HTTP para o `pkg install` buscar.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** não assina o pacote (o `pkg` só confere o tamanho contra o INDEX); não resolve dependências (o INDEX não as descreve).
- **Validado no host 2026-12-07**: monta o `hello-1.0.orra` (40.960 bytes, `PKGINFO` + `bin/hello` 0755 + `share/hello.txt`) usado pelo `tests/dbg-pkg.py`.
