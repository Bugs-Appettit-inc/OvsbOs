#!/bin/bash
# 04-gtk.sh — GTK+ 3.24.43 (meson). X11 apenas (sem wayland/broadway),
# sem introspection/docs/demos/testes, print só file+lpr (sem CUPS),
# sem colord/cloudproviders/tracker.
set -euo pipefail
. "$(dirname "$0")/env.sh"

dl() { # $1 url, $2 arquivo
  [ -f "$WK_DL/$2" ] || curl -sfL -o "$WK_DL/$2" "$1" || { echo "ERRO download $2"; exit 1; }
  echo "$2 ok"
}
dl https://download.gnome.org/sources/gtk+/3.24/gtk+-3.24.43.tar.xz gtk+-3.24.43.tar.xz || exit 1
tar --no-same-owner -xf "$WK_DL/gtk+-3.24.43.tar.xz" -C "$WK_SRC"

# Patch: pular os módulos .so no build estático (ver o patch).
PATCHDIR="$LIA_ROOT/userland/webkit-libs/patches"
cd "$WK_SRC/gtk+-3.24.43"
if ! grep -q 'ORRA: build estatico' modules/input/meson.build; then
  patch -p1 < "$PATCHDIR/gtk+-3.24.43-static-skip-modules.patch" \
    || { echo "ERRO patch gtk"; exit 1; }
  echo "patch gtk aplicado"
fi
cd "$OLDPWD"

if [ -e "$SYSROOT/usr/lib/libgtk-3.a" ]; then
  echo "== gtk+-3.24.43 (já instalado — pulando)"
  echo OK-04-gtk
  exit 0
fi

echo "== gtk+-3.24.43"
rm -rf "$WK_BUILD/gtk-build"
meson setup "$WK_BUILD/gtk-build" "$WK_SRC/gtk+-3.24.43" \
  --cross-file="$MESON_CROSS" --prefix=/usr --libdir=lib \
  --default-library=static --buildtype=release \
  -Dx11_backend=true -Dwayland_backend=false -Dbroadway_backend=false \
  -Dwin32_backend=false -Dquartz_backend=false \
  -Dintrospection=false -Dgtk_doc=false -Dman=false \
  -Ddemos=false -Dexamples=false -Dtests=false -Dinstalled_tests=false \
  -Dprint_backends=file,lpr -Dcolord=no -Dcloudproviders=false \
  -Dtracker3=false -Dxinerama=yes \
  > "$WK_BUILD/gtk-build-setup.log" 2>&1 \
  || { tail -30 "$WK_BUILD/gtk-build-setup.log"; echo "ERRO setup gtk"; exit 1; }
ninja -C "$WK_BUILD/gtk-build" > "$WK_BUILD/gtk-build-build.log" 2>&1 \
  || { tail -30 "$WK_BUILD/gtk-build-build.log"; echo "ERRO build gtk"; exit 1; }
DESTDIR="$SYSROOT" ninja -C "$WK_BUILD/gtk-build" install > "$WK_BUILD/gtk-build-install.log" 2>&1 \
  || { tail -20 "$WK_BUILD/gtk-build-install.log"; echo "ERRO install gtk"; exit 1; }
find "$SYSROOT/usr/lib" -name '*.la' -delete
ls "$SYSROOT/usr/lib/" | grep -iE 'libgtk-3|libgdk-3'
ls "$SYSROOT/usr/lib/pkgconfig/" | grep -iE 'gtk|gdk-3'
echo OK-04-gtk
