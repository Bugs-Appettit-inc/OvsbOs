#!/bin/bash
# 05-extra.sh — opcionais ON por padrão no WebKitGTK 2.42:
# openjpeg (JPEG2000), woff2 (fontes WOFF2, precisa brotli) e
# enchant (spellcheck; sem provider — o Kit pode desligar com
# -DENABLE_SPELLCHECK=OFF se o provider fizer falta).
# openjpeg e woff2 usam cmake com toolchain file do musl.
set -euo pipefail
. "$(dirname "$0")/env.sh"
mk_cmake_toolchain   # $WK/toolchain-musl.cmake (gera a partir das vars do env.sh)

dl() { [ -f "$WK_DL/$2" ] || curl -sfL -o "$WK_DL/$2" "$1" || { echo "ERRO download $2"; exit 1; }; echo "$2 ok"; }

dl https://github.com/uclouvain/openjpeg/archive/refs/tags/v2.5.2.tar.gz openjpeg-2.5.2.tar.gz
dl https://github.com/google/woff2/archive/refs/tags/v1.0.2.tar.gz woff2-1.0.2.tar.gz
dl https://github.com/AbiWord/enchant/releases/download/v2.8.2/enchant-2.8.2.tar.gz enchant-2.8.2.tar.gz

tar --no-same-owner -xzf "$WK_DL/openjpeg-2.5.2.tar.gz" -C "$WK_SRC"
tar --no-same-owner -xzf "$WK_DL/woff2-1.0.2.tar.gz" -C "$WK_SRC"
tar --no-same-owner -xzf "$WK_DL/enchant-2.8.2.tar.gz" -C "$WK_SRC"

echo "== openjpeg-2.5.2"
cmake -S "$WK_SRC/openjpeg-2.5.2" -B "$WK_BUILD/openjpeg-build" \
  -DCMAKE_TOOLCHAIN_FILE="$WK/toolchain-musl.cmake" \
  -DCMAKE_INSTALL_PREFIX=/usr -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
  -DBUILD_CODEC=OFF -DBUILD_MJ2=OFF -DBUILD_JP2=ON -DBUILD_JPT=OFF \
  -DBUILD_JPWL=OFF -DBUILD_JP3D=OFF -DBUILD_TESTING=OFF -DBUILD_DOC=OFF \
  > "$WK_BUILD/openjpeg-setup.log" 2>&1 \
  || { tail -20 "$WK_BUILD/openjpeg-setup.log"; echo "ERRO setup openjpeg"; exit 1; }
cmake --build "$WK_BUILD/openjpeg-build" -j4 > "$WK_BUILD/openjpeg-build.log" 2>&1 \
  || { tail -20 "$WK_BUILD/openjpeg-build.log"; echo "ERRO build openjpeg"; exit 1; }
DESTDIR="$SYSROOT" cmake --install "$WK_BUILD/openjpeg-build" > "$WK_BUILD/openjpeg-install.log" 2>&1 \
  || { tail -10 "$WK_BUILD/openjpeg-install.log"; echo "ERRO install openjpeg"; exit 1; }
echo "openjpeg OK"

echo "== woff2-1.0.2"
# Patch: dec/enc precisam de libbrotlicommon no link estático (ver patch).
PATCHDIR="$LIA_ROOT/userland/webkit-libs/patches"
cd "$WK_SRC/woff2-1.0.2"
if ! grep -q 'ORRA: link estatico' cmake/FindBrotliDec.cmake; then
  patch -p1 < "$PATCHDIR/woff2-1.0.2-brotli-common.patch" \
    || { echo "ERRO patch woff2"; exit 1; }
  echo "patch woff2 aplicado"
fi
cd "$OLDPWD"
cmake -S "$WK_SRC/woff2-1.0.2" -B "$WK_BUILD/woff2-build" \
  -DCMAKE_TOOLCHAIN_FILE="$WK/toolchain-musl.cmake" \
  -DCMAKE_INSTALL_PREFIX=/usr -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_SHARED_LIBS=OFF \
  > "$WK_BUILD/woff2-setup.log" 2>&1 \
  || { tail -20 "$WK_BUILD/woff2-setup.log"; echo "ERRO setup woff2"; exit 1; }
cmake --build "$WK_BUILD/woff2-build" -j4 > "$WK_BUILD/woff2-build.log" 2>&1 \
  || { tail -20 "$WK_BUILD/woff2-build.log"; echo "ERRO build woff2"; exit 1; }
DESTDIR="$SYSROOT" cmake --install "$WK_BUILD/woff2-build" > "$WK_BUILD/woff2-install.log" 2>&1 \
  || { tail -10 "$WK_BUILD/woff2-install.log"; echo "ERRO install woff2"; exit 1; }
echo "woff2 OK"

echo "== enchant-2.8.2"
# enchant 2.8.2 é AUTOTOOLS (não tem meson.build). Sem providers: o
# WebKitGTK usa o enchant só p/ spellcheck; sem dicionário nenhum o
# spellcheck fica inerte — o Kit pode desligar com -DENABLE_SPELLCHECK=OFF.
cd "$WK_SRC/enchant-2.8.2"
./configure --host=x86_64-linux-musl --prefix=/usr --libdir=/usr/lib \
  --disable-shared --enable-static \
  --without-hunspell --without-nuspell --without-aspell --without-hspell \
  --disable-doc --disable-tests \
  > "$WK_BUILD/enchant-configure.log" 2>&1 \
  || { tail -20 "$WK_BUILD/enchant-configure.log"; echo "ERRO configure enchant"; exit 1; }
make -j2 > "$WK_BUILD/enchant-build.log" 2>&1 \
  || { tail -20 "$WK_BUILD/enchant-build.log"; echo "ERRO build enchant"; exit 1; }
make DESTDIR="$SYSROOT" install > "$WK_BUILD/enchant-install.log" 2>&1 \
  || { tail -20 "$WK_BUILD/enchant-install.log"; echo "ERRO install enchant"; exit 1; }
cd "$OLDPWD"
echo "enchant OK"

find "$SYSROOT/usr/lib" -name '*.la' -delete
ls "$SYSROOT/usr/lib/" | grep -iE 'openjp|woff2|enchant'
ls "$SYSROOT/usr/lib/pkgconfig/" | grep -iE 'openjp|woff2|enchant'
echo OK-05-extra
