# build-webkit.sh - Driver de configure/build do WebKitGTK p/ o ORRA

**Caminho do Código:** `tools/webkit-build/build-webkit.sh` (host, bash — o env.sh usa `${BASH_SOURCE[0]}`)
**Linguagem:** shell (cmake + ninja)
**Depende de:** [env.sh](env.sh.md), [toolchain-musl.cmake](toolchain-musl.cmake.md), [integrate-libs.sh](integrate-libs.sh.md) (checa as libs antes), fonte em `xorg-build/webkit/webkitgtk-2.46.6` (tarball verificado, fora do git), host tools: cmake 3.28, ninja 1.13, python3, perl, ruby, bison, gperf, unifdef
**É dependência de:** nada ainda — o WebKitGTK nao compila sem as libs da Lia (ver gaps no rascunho do PROGRESS.md)

## 📌 Responsabilidade
- Configurar (e, quando as deps existirem, compilar) o WebKitGTK 2.46.6 contra o sysroot musl desta copia, com o conjunto minimo de features do primeiro build ORRA. O log de cada configure fica em `xorg-build/webkit/configure.log`.

## ⚙️ Detalhes de Implementação
- **Uso:** `tools/webkit-build/build-webkit.sh [configure|build|clean] [gtk3|gtk4]` (a partir da raiz do repo; os dois args aceitam qualquer ordem). `configure` so roda o cmake; `build` roda cmake + ninja `-j2`.
- **Modos:** padrao `gtk3` — o caminho da Lia: `USE_GTK4=OFF` + `USE_SOUP2=OFF`, que no 2.46.6 produz a API `webkit2gtk-4.1` (libsoup 3); `gtk4` usa `USE_GTK4=ON` (API 6.0). Provado 2026-12-08: o `CMakeCache.txt` registra `USE_GTK4=OFF` no padrao e `USE_GTK4=ON` com `gtk4` (os dois param no mesmo FATAL `LibGcrypt` — as libs ainda nao estao no sysroot).
- **Flags ORRA (primeiro build):** `PORT=GTK`, `USE_SKIA=OFF` (caminho cairo, provado no sysroot), `ENABLE_VIDEO=OFF`, `ENABLE_WEB_AUDIO=OFF`, `ENABLE_MEDIA_SOURCE=OFF`, `ENABLE_XSLT=OFF`, `ENABLE_GAMEPAD=OFF`, `ENABLE_SPELLCHECK=OFF`, `ENABLE_BUBBLEWRAP_SANDBOX=OFF`, `ENABLE_DOCUMENTATION=OFF`, `ENABLE_INTROSPECTION=OFF`, `ENABLE_JOURNALD_LOG=OFF`, `ENABLE_WEBDRIVER=OFF`, `USE_GBM=OFF` (Mesa sem gbm), `USE_LIBHYPHEN=OFF`, `USE_LIBSECRET=OFF`, `USE_AVIF=OFF`, `USE_LCMS=OFF`, `USE_JPEGXL=OFF`, `USE_WOFF2=OFF`, `USE_SYSTEM_SYSPROF_CAPTURE=OFF`, `USE_SYSPROF_CAPTURE=OFF`, `USE_LIBBACKTRACE=OFF`, `ENABLE_MINIBROWSER=ON`, `JavaScriptCore_LIBRARY_TYPE=STATIC`, `WebKit_LIBRARY_TYPE=STATIC` (o loader do ORRA hoje so roda ET_EXEC estatico).
- **Decisoes:** WebKitGTK 2.46.6 (SHA256 `f2b31de693220ba9bab76ce6ddfe5b0bfab2515cb2b0a70f3c54d4050766c32b`, 42.914.744 bytes) — ultima da linha 2.46, aceita GCC >= 11.2.0 (o musl tem 11.2.1) e ainda oferece a API GTK3 (`USE_GTK4=OFF` + `webkit2gtk-4.1`) que a Lia mira no 2.42.x. Upstream em 2026-12 ja esta no 2.54.x; ficar no 2.46.6 e escolha deliberada (estavel, documentado, GCC 11 aceito).

## 💡 Notas e Débitos Técnicos
- **Configure provado 2026-12-08 (modo gtk3):** o cmake detecta o musl-gcc 11.2.1, acha o Cairo 1.18.4 no sysroot desta copia e para no primeiro FATAL real (`LibGcrypt` ausente). A mecanica do toolchain esta certa; faltam as libs. O `FindLibGcrypt` roda antes do `find_package(GTK)` no `OptionsGTK.cmake` — por isso o log nao mostra o GTK ainda; a API 4.1 so aparece no cache depois que o GTK3 existir.
- **Custo do build completo:** o WebKit e o maior build do projeto — varias horas nesta VM (1.5 CPU compartilhada) e link com varios GB de RAM. Nao tentar o build completo antes das libs + antes de medir a RAM livre.
