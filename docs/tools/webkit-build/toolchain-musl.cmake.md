# toolchain-musl.cmake - Toolchain CMake p/ compilar o WebKitGTK no ORRA

**Caminho do Código:** `tools/webkit-build/toolchain-musl.cmake` (host, CMake)
**Linguagem:** CMake
**Depende de:** toolchain musl (`~/workspace/toolchains/x86_64-linux-musl-native`, gcc 11.2.1), sysroot desta copia (`xorg-build/sysroot`), `xorg-build/pkg-config-static`
**É dependência de:** [build-webkit.sh](build-webkit.sh.md) (passado como `-DCMAKE_TOOLCHAIN_FILE=`)

## 📌 Responsabilidade
- Dizer ao CMake como compilar p/ o ORRA: compiladores musl, busca de libs/headers/packages so dentro do sysroot desta copia, link estatico, pkg-config estatico restrito aos `.pc` do sysroot.

## ⚙️ Detalhes de Implementação
- **SEM `--sysroot` (deliberado):** os headers do musl vivem no prefixo do toolchain, nao no sysroot — com `--sysroot` o gcc nao acharia `stdio.h`. Mesmo padrao do `userland/Makefile` e do xorg-build: `-I/-L` explicitos p/ o sysroot.
- **`CMAKE_FIND_ROOT_PATH_MODE_*=ONLY`:** o CMake nunca pega libs/headers do host. O pkg-config usa o wrapper estatico + `PKG_CONFIG_SYSROOT_DIR` (os `.pc` do sysroot usam `prefix=/usr` e dependem dessa reescrita — sem ela o build puxaria headers do host em silencio).
- **Link estatico:** `CMAKE_EXE_LINKER_FLAGS_INIT` inclui `-static` — o loader do ORRA hoje so roda ET_EXEC estatico.

## 💡 Notas e Débitos Técnicos
- **Validado 2026-12-08:** o configure do WebKitGTK detecta o musl-gcc 11.2.1 e acha o Cairo 1.18.4 no sysroot desta copia (prova de que o toolchain + pkg-config estao certos).
- **Caminhos absolutos:** o arquivo aponta p/ esta copia (`ovsbk-orra-webkit-kit`) — nao reutilizar em outra copia sem trocar o `KIT_ROOT`.
