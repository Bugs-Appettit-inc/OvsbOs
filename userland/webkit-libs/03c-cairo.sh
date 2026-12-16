#!/bin/bash
# 03c-cairo.sh — REBUILD do cairo 1.18.4 da base, com suporte a GObject.
# O cairo da base foi configurado com a feature `glib` DESLIGADA
# (meson-log: "feature glib disabled") — o cairo-features.h instalado
# não define CAIRO_HAS_GOBJECT_FUNCTIONS e o cairo-gobject.h dá #error,
# então o GTK 3.24.43 não compila (gdkrectangle.c). Rebuild idêntico
# (mesmas features: xlib/xcb/png/svg/pdf/ps/script/tee) + -Dglib=enabled,
# que liga libcairo-gobject.a de verdade (sem LTO — é build da fonte).
# Não remove nada do cairo antigo: só ADICIONA o suporte a GObject.
set -euo pipefail
. "$(dirname "$0")/env.sh"

if grep -q 'CAIRO_HAS_GOBJECT_FUNCTIONS' "$SYSROOT/usr/include/cairo/cairo-features.h" 2>/dev/null; then
  echo "== cairo-1.18.4 (já com GObject — pulando)"
  echo OK-03c-cairo
  exit 0
fi

# Fonte já existe na árvore (base): xorg-build/src/cairo-1.18.4
SRC="$LIA_ROOT/xorg-build/src/cairo-1.18.4"
[ -d "$SRC" ] || { echo "ERRO: fonte do cairo não encontrada em $SRC"; exit 1; }

echo "== cairo-1.18.4 (+glib/gobject)"
rm -rf "$WK_BUILD/cairo-build"
meson setup "$WK_BUILD/cairo-build" "$SRC" \
  --cross-file="$MESON_CROSS" --prefix=/usr --libdir=lib \
  --default-library=static --buildtype=release \
  -Dglib=enabled -Dxlib-xcb=enabled -Dtests=disabled -Dgtk_doc=false \
  > "$WK_BUILD/cairo-build-setup.log" 2>&1 \
  || { tail -30 "$WK_BUILD/cairo-build-setup.log"; echo "ERRO setup cairo"; exit 1; }
ninja -C "$WK_BUILD/cairo-build" > "$WK_BUILD/cairo-build-build.log" 2>&1 \
  || { tail -30 "$WK_BUILD/cairo-build-build.log"; echo "ERRO build cairo"; exit 1; }
DESTDIR="$SYSROOT" ninja -C "$WK_BUILD/cairo-build" install > "$WK_BUILD/cairo-build-install.log" 2>&1 \
  || { tail -20 "$WK_BUILD/cairo-build-install.log"; echo "ERRO install cairo"; exit 1; }
find "$SYSROOT/usr/lib" -name '*.la' -delete
grep -q 'CAIRO_HAS_GOBJECT_FUNCTIONS' "$SYSROOT/usr/include/cairo/cairo-features.h" \
  && echo "CAIRO_HAS_GOBJECT_FUNCTIONS OK" || { echo "ERRO: GObject não ativado"; exit 1; }
ls "$SYSROOT/usr/lib/" | grep -iE '^libcairo'
echo OK-03c-cairo
