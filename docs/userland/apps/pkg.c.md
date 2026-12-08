# pkg.c - Gerenciador de pacotes (Item 22)

**Caminho do Código:** `userland/apps/pkg.c`, binário `/bin/pkg` (base `0x35A00000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [http_get.h](http_get.h.md) (download do INDEX + .orra), `userland/apps/dns_resolve.h` (resolver real), ext2 gravável + `mount` (syscall 165), `chmod` ([syscalls.rs](../../../kernel/docs/compat/linux/syscalls.rs.md))
**É dependência de:** [pkgtest.c](pkgtest.c.md) (install/list/remove/reinstall), [curl.c](curl.c.md) (mesmo cliente HTTP)

## 📌 Responsabilidade
- Instalar, remover, listar e buscar pacotes `.orra` do repositório HTTP — o "instalar um pacote" que o usuário pediu. Formato `.orra`: tar ustar sem compressão, primeira entrada `PKGINFO` (`name=`, `version=`, `desc=`), demais entradas com caminhos relativos a `/home` (ex.: `bin/hello`, `share/hello.txt`).

## ⚙️ Detalhes de Implementação
- **Comandos:** `pkg install <nome|url|arquivo>`, `pkg remove <nome>`, `pkg list`, `pkg search <texto>`, `pkg files <nome>`, `pkg repo [url]`.
- **Onde instala:** `/home` (ext2 gravável no disco virtio-blk; o initramfs é só-leitura). O `pkg` monta `/dev/vda` em `/home` sozinho se ainda não estiver montado (EBUSY = já montado, ok). Binários vão para `/home/bin` — o PATH do desktop (`xstart`/`init`/`shell`) inclui `/home/bin`, então o programa instalado roda pelo nome. Cache de download em `/home/.pkg-cache/` (apagado após instalar).
- **Banco:** `/home/etc/pkgdb/<nome>` — `name=`/`version=` + um caminho instalado por linha; o `remove` apaga exatamente esses arquivos (e tenta `rmdir` nos pais vazios, melhor esforço). `sync()` após install/remove.
- **Repositório:** servidor HTTP simples com `INDEX` (uma linha por pacote: `nome versao arquivo tamanho`) + os `.orra`. URL padrão `http://10.0.2.2:18081/repo/` (o host do QEMU slirp, porta do harness); troca com `pkg repo <url>` (persiste em `/home/etc/pkg-repo`, fallback `/tmp/pkg-repo`) ou pela variável `ORRA_REPO`. O `install` por nome confere o tamanho baixado contra o INDEX antes de extrair.
- **Extrator tar próprio** (ustar, streaming em chunks de 8 KiB, sem depender do `tar` do BusyBox): rejeita caminhos absolutos e `..` (nunca escreve fora de `/home`); diretórios (`typeflag 5`) viram `mkdir`; outros tipos são pulados; o modo do tar é respeitado e o `chmod` aplicado — e arquivos em `bin/`/`sbin/` ganham 0755 mesmo que o tar venha com 0644.
- **Sem dependências transitivas**: o INDEX não as descreve — instalar um pacote instala só ele (limitação honesta, ver PROGRESS.md, item 22).

## 🔗 Interligações
- **Conexão com Kernel:** `mount(2)` (165) p/ `/home`, ext2 (`open`/`mkdir`/`chmod`/`unlink`/`rmdir`), rede TCP + DNS real.
- **Conexão com Userland:** o pacote de exemplo `hello` é montado no host com `tools/mkpkg.py`; o `pkgtest` exercita install/list/remove/reinstall.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só HTTP (sem TLS); sem dependências; sem assinatura/verificação além do tamanho do INDEX (sem SHA-256); sem `upgrade`; o `pkg list` lê o banco por `readdir` (se o banco sumir, o pacote some da lista sem aviso).
- **Validado no QEMU 2026-12-07** (`tests/dbg-pkg.py`, Boot A + Boot B): install por arquivo e por nome, list, remove, reinstall, persistência no disco entre reboots.
