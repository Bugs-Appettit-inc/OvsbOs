#!/bin/bash
# Rebuild do Xfbdev 1.19.6 (musl estatico, ET_EXEC -no-pie) com os patches
# de userland/xorg-patches/ aplicados.
#
# Uso (na raiz do OvsbOs):
#   bash userland/xorg-patches/rebuild-xfbdev.sh
#
# O que faz:
#   1. Garante o toolchain musl em /tmp/musl-cc (o configure do
#      xorg-server foi feito com CC=/tmp/musl-cc/.../gcc; o /tmp some
#      a cada reboot da VM e o toolchain de verdade vive em
#      ~/workspace/toolchains/x86_64-linux-musl-native).
#   2. Aplica os patches em xorg-build/xorg-server-1.19.6/ (idempotente:
#      `patch --forward` pula o que ja esta aplicado).
#   3. `make` em xorg-build/build-xserver (incremental; o link final do
#      Xfbdev pelo libtool FALHA por falta de -lz — esperado, ignorado).
#   4. Relink manual com -static -no-pie -lz (o libtool descarta o
#      -static; ver PROGRESS.md, build do Xfbdev).
#   5. Strip e copia para userland/build/Xfbdev (versionado; o initramfs
#      o embute como /bin/Xfbdev).
# Depois: `make iso` na raiz (o kernel/Makefile cobre todos os arquivos
# de userland/build/ como pre-requisito — o Xfbdev sem extensao .elf
# nao era detectado ate o fix de 2026-12-06).
set -e
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
XORG="$ROOT/xorg-build"
MUSL="$HOME/workspace/toolchains/x86_64-linux-musl-native"
GCC=/tmp/musl-cc/x86_64-linux-musl-native/bin/gcc

# 1. Toolchain
rm -rf /tmp/musl-cc
mkdir -p /tmp/musl-cc
ln -sfn "$MUSL" /tmp/musl-cc/x86_64-linux-musl-native
"$GCC" --version | head -1

# 2. Patches (idempotente)
cd "$XORG/xorg-server-1.19.6"
for p in "$ROOT"/userland/xorg-patches/*.patch; do
    [ -f "$p" ] || continue
    echo "== aplicando $(basename "$p")"
    patch -p1 --forward < "$p" || true
done

# 3. Build incremental (o link do Xfbdev falha sem -lz; esperado)
cd "$XORG/build-xserver"
make -j4 || true

# 4. Relink manual
cd hw/kdrive/fbdev
"$GCC" -g -O2 -static -no-pie -o Xfbdev.nopie fbinit.o -pthread \
    -Wl,--export-dynamic \
    -L"$XORG/sysroot/usr/lib" -L"$XORG/sysroot/lib" \
    ./.libs/libfbdev.a \
    ../../../dix/.libs/libmain.a ../../../dix/.libs/libdix.a \
    ../../../hw/kdrive/src/.libs/libkdrive.a \
    ../../../fb/.libs/libfb.a ../../../mi/.libs/libmi.a \
    ../../../xfixes/.libs/libxfixes.a ../../../Xext/.libs/libXext.a \
    ../../../dbe/.libs/libdbe.a ../../../record/.libs/librecord.a \
    ../../../randr/.libs/librandr.a ../../../render/.libs/librender.a \
    ../../../damageext/.libs/libdamageext.a \
    ../../../present/.libs/libpresent.a \
    ../../../miext/sync/.libs/libsync.a \
    ../../../miext/damage/.libs/libdamage.a \
    ../../../miext/shadow/.libs/libshadow.a \
    ../../../Xi/.libs/libXi.a ../../../xkb/.libs/libxkb.a \
    ../../../xkb/.libs/libxkbstubs.a \
    ../../../composite/.libs/libcomposite.a ../../../os/.libs/libos.a \
    -lcrypto ../../../hw/kdrive/linux/.libs/liblinux.a \
    -lpixman-1 -lXfont2 -lXau -lXdmcp -lm -pthread -lz
file Xfbdev.nopie

# 5. Strip + copia (o binario e versionado em userland/build/)
/tmp/musl-cc/x86_64-linux-musl-native/bin/strip Xfbdev.nopie \
    -o "$ROOT/userland/build/Xfbdev"
ls -la "$ROOT/userland/build/Xfbdev"
file "$ROOT/userland/build/Xfbdev"
echo "OK — rode 'make iso' na raiz do OvsbOs."
