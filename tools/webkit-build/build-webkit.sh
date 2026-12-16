#!/bin/bash
# build-webkit.sh - Configura (+ build, quando as deps existirem) o WebKitGTK
# 2.46.6 p/ o ORRA, nesta copia (webkit-kit).
# (bash, nao sh: o env.sh usa ${BASH_SOURCE[0]}.)
# Uso:
#   tools/webkit-build/build-webkit.sh [configure|build|clean] [gtk3|gtk4]
#   tools/webkit-build/build-webkit.sh configure        # gtk3 (padrao)
#   tools/webkit-build/build-webkit.sh build gtk4       # GTK4/API 6.0
#
# Modo padrao: gtk3 — o caminho da Lia (WebKitGTK 2.42.x, GTK3, API
# 4.1): USE_GTK4=OFF + USE_SOUP2=OFF, que no 2.46.6 produz a API
# webkit2gtk-4.1 (ver Source/cmake/OptionsGTK.cmake: GTK4=OFF e
# SOUP2=OFF => WEBKITGTK_API_VERSION "4.1", libsoup 3). O modo gtk4
# (USE_GTK4=ON, API 6.0) continua disponivel como opt-in.
#
# Flags ORRA (primeiro build, minimo viavel):
# - Sem video/audio (GStreamer fora), sem gamepad, sem spellcheck, sem
#   sandbox bubblewrap, sem docs/introspeccao, sem journald, sem GBM
#   (o Mesa foi compilado sem gbm), sem hyphen/libsecret/avif/lcms/
#   jpegxl/woff2/sysprof/libbacktrace.
# - USE_SKIA=OFF: usa o caminho cairo (provado no sysroot) em vez do
#   Skia embutido (build maior, nao provado c/ musl).
# - USE_SYSTEM_MALLOC=ON (2026-12-09, integracao): o Gigacage do
#   bmalloc reserva 64 GB de VA — o espaco de usuario do ORRA vai ate
#   1 GB e a arena por processo tem 48 MB; sem esse flag o JSC nem
#   reserva o heap. Desliga o bmalloc/Gigacage (o JSCOnly ja usa ON
#   por padrao). O pool de JIT e limitado a 16 MB via
#   FIXED_EXECUTABLE_MEMORY_POOL_SIZE_IN_MB no toolchain-musl.cmake
#   (o padrao e 1 GB, que tambem nao cabe na arena).
# - Patch FindGLIB (webkit-findglib-static.patch, aplicado abaixo):
#   o FindGLIB.cmake do WebKit acha o glib com find_library e descarta
#   as Requires.private (pcre2-8, ffi, intl, mount, blkid) — no link
#   estatico o ld falha com undefined reference (visto no
#   LLIntSettingsExtractor, [700/6416], e no bin/jsc, [825/5399]).
#   O patch lista as libs privadas no GLIB_*_LIBRARIES.
# - Patch ordem do ICU (webkit-icu-static-order.patch, aplicado abaixo):
#   `find_package(ICU ... COMPONENTS data i18n uc)` vira ICU_LIBRARIES
#   com o dado primeiro — no link estatico o ld falha com `undefined
#   reference to icudt74_dat` (visto no bin/jsc, [825/5399]). O patch
#   reordena p/ `i18n uc data` (dado por ultimo).
# - JavaScriptCore/WebKit como STATIC: o loader do ORRA hoje so roda
#   ET_EXEC estatico (WebKit aceita *_LIBRARY_TYPE STATIC no CMake).
# - ENABLE_VIDEO=OFF (sem GStreamer) e ENABLE_WEB_CODECS=OFF: o
#   WEB_CODECS=1 padrao do GTK e incompatível com VIDEO=0 no 2.46.6 —
#   o modulo webcodecs assume a classe VideoFrame (toda guardada por
#   ENABLE(VIDEO)) e quebra em varios headers (GraphicsContextGL.h:1655
#   `VideoFrame was not declared`, WebCodecsVideoFrameData.h:39,
#   WebCodecsVideoFrame.h:97 `VideoColorSpaceInit was not declared`).
#   Sem stack de video no ORRA o WebCodecs nao funcionaria mesmo; o
#   patch webkit-videoframe-fwddecl.patch continua no repo (documenta o
#   bug e protege um futuro re-enable com video).
# - ENABLE_MINIBROWSER=ON: o MiniBrowser e o primeiro binario de teste
#   do motor (antes do Surf).
#
# Antes de rodar: tools/webkit-build/integrate-libs.sh diz se as libs
# da Lia ja estao no sysroot (e o que falta). Sem elas o configure
# falha — e o log de cada falha e a lista de gaps definitiva.
# Bloqueadores conhecidos (ver o rascunho do PROGRESS.md): GTK3,
# libsoup3, sqlite3, libjpeg, libwebp, libxslt, ICU, libgcrypt,
# libtasn1, epoxy, AT-SPI2, mprotect de verdade (Miro).
set -e
KIT_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
. "$KIT_ROOT/tools/webkit-build/env.sh"

SRC="$KIT_ROOT/xorg-build/webkit/webkitgtk-2.46.6"
BUILD="$KIT_ROOT/xorg-build/webkit/build"
NPROC="${NPROC:-2}"
MODE="gtk3"
CMD="configure"
for arg in "$@"; do
  case "$arg" in
    gtk3) MODE="gtk3" ;;
    gtk4) MODE="gtk4" ;;
    configure|build|clean) CMD="$arg" ;;
    *)
      echo "uso: $0 [configure|build|clean] [gtk3|gtk4]" >&2
      exit 1
      ;;
  esac
done

case "$CMD" in
  clean)
    rm -rf "$BUILD"
    echo "build dir removido: $BUILD"
    exit 0
    ;;
  configure|build)
    ;;
esac

[ -d "$SRC" ] || { echo "fonte nao encontrado: $SRC" >&2; exit 1; }

# Patch FindGLIB (link estatico musl — ver cabecalho): idempotente.
# O teste e o `blkid` (ultimo hunk do patch): um fonte com o patch
# antigo (sem blkid) tambem precisa ser atualizado.
if ! grep -q "mount blkid intl" "$SRC/Source/cmake/FindGLIB.cmake"; then
  echo "build-webkit: aplicando webkit-findglib-static.patch"
  # --forward: pula os hunks ja aplicados (fonte com o patch antigo,
  # sem blkid) e aplica o resto; o grep acima garante que ha algo a fazer.
  (cd "$SRC" && patch -p1 --forward < "$KIT_ROOT/tools/webkit-build/webkit-findglib-static.patch") || { echo "falha ao aplicar o patch FindGLIB" >&2; exit 1; }
fi

# Patch ordem do ICU (link estatico musl — ver cabecalho): idempotente.
if ! grep -q "webkit-icu-static-order.patch" "$SRC/Source/WTF/wtf/CMakeLists.txt"; then
  echo "build-webkit: aplicando webkit-icu-static-order.patch"
  (cd "$SRC" && patch -p1 < "$KIT_ROOT/tools/webkit-build/webkit-icu-static-order.patch") || { echo "falha ao aplicar o patch icu-static-order" >&2; exit 1; }
fi

# Patch VideoFrame fwd-decl (bug upstream VIDEO=0 + WEB_CODECS=1): idempotente.
if ! grep -q "webkit-videoframe-fwddecl.patch" "$SRC/Source/WebCore/platform/graphics/GraphicsContextGL.h"; then
  echo "build-webkit: aplicando webkit-videoframe-fwddecl.patch"
  (cd "$SRC" && patch -p1 < "$KIT_ROOT/tools/webkit-build/webkit-videoframe-fwddecl.patch") || { echo "falha ao aplicar o patch videoframe-fwddecl" >&2; exit 1; }
fi

# Patch libs STATIC (ver cabecalho): idempotente.
if ! grep -q "webkit-static-libs.patch" "$SRC/Source/cmake/OptionsGTK.cmake"; then
  echo "build-webkit: aplicando webkit-static-libs.patch"
  (cd "$SRC" && patch -p1 < "$KIT_ROOT/tools/webkit-build/webkit-static-libs.patch") || { echo "falha ao aplicar o patch static-libs" >&2; exit 1; }
fi

# Patch objetos estaticos (link dos executaveis — ver o patch):
# WTF/WebCore sao OBJECT libs e o alias WebKit:: nao propaga os .o;
# sem isso WebProcess/NetworkProcess/MiniBrowser falham no link com
# centenas de undefined references. Idempotente. ATENCAO: estes 3
# patches (static-objects, findlibsoup-static, icu-webcore-order)
# foram escritos a partir do link manual provado no build.ninja
# (linkfix3/4) e NAO foram validados num build limpo ainda — se o
# reconfigure/rebuild limpo falhar no link, iterar neles antes de
# voltar ao build.ninja.
if ! grep -q 'TARGET_OBJECTS:WTF' "$SRC/Source/WebKit/CMakeLists.txt"; then
  echo "build-webkit: aplicando webkit-static-objects.patch"
  (cd "$SRC" && patch -p1 < "$KIT_ROOT/tools/webkit-build/webkit-static-objects.patch") || { echo "falha ao aplicar o patch static-objects" >&2; exit 1; }
fi

# Patch FindLibSoup (link estatico musl — ver o patch): o modulo so
# encontra o libsoup; as Requires do .pc (nghttp2, brotli, psl,
# idn2, unistring) precisam estar na linha de link. Idempotente.
if ! grep -q '_soup_dep' "$SRC/Source/cmake/FindLibSoup.cmake"; then
  echo "build-webkit: aplicando webkit-findlibsoup-static.patch"
  (cd "$SRC" && patch -p1 < "$KIT_ROOT/tools/webkit-build/webkit-findlibsoup-static.patch") || { echo "falha ao aplicar o patch findlibsoup-static" >&2; exit 1; }
fi

# Patch ordem do ICU no WebCore (link estatico musl — ver o patch):
# ICU::data logo apos ICU::uc em WebCore_LIBRARIES. Idempotente.
if ! grep -q 'ICU::data' "$SRC/Source/WebCore/CMakeLists.txt"; then
  echo "build-webkit: aplicando webkit-icu-webcore-order.patch"
  (cd "$SRC" && patch -p1 < "$KIT_ROOT/tools/webkit-build/webkit-icu-webcore-order.patch") || { echo "falha ao aplicar o patch icu-webcore-order" >&2; exit 1; }
fi

if [ "$MODE" = "gtk3" ]; then
  GTK4_FLAG=OFF
  SOUP2_FLAG=OFF
  API="4.1 (webkit2gtk-4.1, libsoup3)"
else
  GTK4_FLAG=ON
  SOUP2_FLAG=OFF
  API="6.0 (webkitgtk-6.0, libsoup3)"
fi
echo "build-webkit: modo $MODE — API $API"

mkdir -p "$BUILD"
cd "$BUILD"

cmake -G Ninja \
  -DCMAKE_TOOLCHAIN_FILE="$KIT_ROOT/tools/webkit-build/toolchain-musl.cmake" \
  -DCMAKE_BUILD_TYPE=Release \
  -DPORT=GTK \
  -DUSE_GTK4=$GTK4_FLAG \
  -DUSE_SOUP2=$SOUP2_FLAG \
  -DUSE_SKIA=OFF \
  -DUSE_SYSTEM_MALLOC=ON \
  -DENABLE_VIDEO=OFF \
  -DENABLE_WEB_CODECS=OFF \
  -DENABLE_WEB_AUDIO=OFF \
  -DENABLE_MEDIA_SOURCE=OFF \
  -DENABLE_XSLT=OFF \
  -DENABLE_GAMEPAD=OFF \
  -DENABLE_SPELLCHECK=OFF \
  -DENABLE_BUBBLEWRAP_SANDBOX=OFF \
  -DENABLE_DOCUMENTATION=OFF \
  -DENABLE_INTROSPECTION=OFF \
  -DENABLE_JOURNALD_LOG=OFF \
  -DENABLE_MINIBROWSER=ON \
  -DENABLE_WEBDRIVER=OFF \
  -DENABLE_API_TESTS=OFF \
  -DENABLE_LAYOUT_TESTS=OFF \
  -DUSE_GBM=OFF \
  -DUSE_LIBHYPHEN=OFF \
  -DUSE_LIBSECRET=OFF \
  -DUSE_AVIF=OFF \
  -DUSE_LCMS=OFF \
  -DUSE_JPEGXL=OFF \
  -DUSE_WOFF2=OFF \
  -DUSE_SYSTEM_SYSPROF_CAPTURE=OFF \
  -DUSE_SYSPROF_CAPTURE=OFF \
  -DUSE_LIBBACKTRACE=OFF \
  -DJavaScriptCore_LIBRARY_TYPE=STATIC \
  -DWebKit_LIBRARY_TYPE=STATIC \
  "$SRC" 2>&1 | tee "$KIT_ROOT/xorg-build/webkit/configure.log"

if [ "$CMD" = "build" ]; then
  ninja -j"$NPROC" 2>&1 | tee "$KIT_ROOT/xorg-build/webkit/build.log"
fi
