#!/bin/bash
# 03b-atspi.sh — at-spi2-core (fonte, meson, estático) + dbus (fonte).
# O GTK 3.24.43 EXIGE atk-bridge-2.0 no backend X11 (meson.build:568,
# sem required:false) — não dá p/ desligar. Em runtime o bridge só
# conecta no barramento AT-SPI via D-Bus; sem daemon AT-SPI no ORRA
# ele falha de forma graciosa e o GTK funciona normal.
# NOTA: o at-spi2-core 2.52.0 JÁ inclui o ATK (merge upstream) e o
# atk-bridge — o pacote separado at-spi2-atk 2.38.0 NÃO é mais preciso
# (a build dele é pulada: libatk-bridge-2.0.a já existe). O atk do
# sysroot passa a ser o 2.52.0 (antes 2.38.0 do script 03) e o dbus
# passa a ser o 1.14.10 da fonte (o do Alpine era 100% LTO, ver abaixo).
# Deps: expat (já no sysroot), libXtst (Alpine, script 01) e atk (03).
set -euo pipefail
. "$(dirname "$0")/env.sh"

dl() { # $1 url, $2 arquivo
  [ -f "$WK_DL/$2" ] || curl -sfL -o "$WK_DL/$2" "$1" || { echo "ERRO download $2"; exit 1; }
  echo "$2 ok"
}
build_meson() { # $1 dir-fonte $2 dir-build $3 marcador $4... opções meson
  local src="$1" bdir="$2" marker="$3"; shift 3
  if [ -n "$marker" ] && [ -e "$SYSROOT/$marker" ]; then
    echo "== $src (já instalado: $marker — pulando)"
    return 0
  fi
  echo "== $src"
  rm -rf "$WK_BUILD/$bdir"
  meson setup "$WK_BUILD/$bdir" "$WK_SRC/$src" \
    --cross-file="$MESON_CROSS" --prefix=/usr --libdir=lib \
    --default-library=static --buildtype=release "$@" \
    > "$WK_BUILD/$bdir-setup.log" 2>&1 \
    || { tail -30 "$WK_BUILD/$bdir-setup.log"; echo "ERRO setup $src"; exit 1; }
  ninja -C "$WK_BUILD/$bdir" > "$WK_BUILD/$bdir-build.log" 2>&1 \
    || { tail -30 "$WK_BUILD/$bdir-build.log"; echo "ERRO build $src"; exit 1; }
  DESTDIR="$SYSROOT" ninja -C "$WK_BUILD/$bdir" install > "$WK_BUILD/$bdir-install.log" 2>&1 \
    || { tail -20 "$WK_BUILD/$bdir-install.log"; echo "ERRO install $src"; exit 1; }
  echo "$src OK"
}

build_dbus() {
  # dbus da fonte (autotools), SEM -flto: a libdbus-1.a do Alpine
  # (1.14.10) é 100% LTO (47/47 membros) e o ld do toolchain musl não
  # tem plugin p/ LTO — qualquer link que puxe dbus (ex.: libatspi,
  # atk-bridge, GTK) falhava com símbolos indefinidos. O dbus aqui é
  # só a LIB (o daemon at-spi-bus-launcher vem do at-spi2-core); sem
  # systemd/selinux/X11-autolaunch, sem testes/docs.
  if [ -f "$WK_BUILD/dbus-done" ]; then
    echo "== dbus-1.14.10 (já instalado da fonte — pulando)"
    return 0
  fi
  echo "== dbus-1.14.10 (fonte, sem LTO)"
  [ -d "$WK_SRC/dbus-1.14.10" ] || {
    dl https://dbus.freedesktop.org/releases/dbus/dbus-1.14.10.tar.xz dbus-1.14.10.tar.xz
    tar --no-same-owner -xf "$WK_DL/dbus-1.14.10.tar.xz" -C "$WK_SRC"
  }
  cd "$WK_SRC/dbus-1.14.10"
  ./configure --host=x86_64-linux-musl --prefix=/usr --libdir=/usr/lib \
    --disable-shared --enable-static \
    --disable-systemd --disable-selinux --disable-x11-autolaunch \
    --disable-tests --disable-embedded-tests --disable-modular-tests \
    --disable-installed-tests --disable-doxygen-docs --disable-xml-docs \
    --enable-epoll --enable-inotify --with-xml=expat \
    > "$WK_BUILD/dbus-configure.log" 2>&1 \
    || { tail -20 "$WK_BUILD/dbus-configure.log"; echo "ERRO configure dbus"; exit 1; }
  make -j2 > "$WK_BUILD/dbus-build.log" 2>&1 \
    || { tail -20 "$WK_BUILD/dbus-build.log"; echo "ERRO build dbus"; exit 1; }
  make DESTDIR="$SYSROOT" install > "$WK_BUILD/dbus-install.log" 2>&1 \
    || { tail -20 "$WK_BUILD/dbus-install.log"; echo "ERRO install dbus"; exit 1; }
  cd "$OLDPWD"
  touch "$WK_BUILD/dbus-done"
  echo "dbus-1.14.10 OK"
}
build_dbus

dl https://download.gnome.org/sources/at-spi2-core/2.52/at-spi2-core-2.52.0.tar.xz at-spi2-core-2.52.0.tar.xz
dl https://download.gnome.org/sources/at-spi2-atk/2.38/at-spi2-atk-2.38.0.tar.xz at-spi2-atk-2.38.0.tar.xz

tar --no-same-owner -xf "$WK_DL/at-spi2-core-2.52.0.tar.xz" -C "$WK_SRC"
tar --no-same-owner -xf "$WK_DL/at-spi2-atk-2.38.0.tar.xz" -C "$WK_SRC"

build_meson at-spi2-core-2.52.0 atspi2-core-build usr/lib/libatspi.a \
  -Dintrospection=disabled -Ddocs=false -Dx11=enabled \
  -Duse_systemd=false -Dgtk2_atk_adaptor=false
# O atspi-2.pc gerado traz Cflags com -DG_LOG_DOMAIN="dbind": o meson
# quebra as aspas ao parsear o .pc (shlex) e o gcc recebe
# -DG_LOG_DOMAIN=dbind (identificador, não string) — o build do GTK
# (im-ipa) falha com "'dbind' undeclared". O define só serve p/ o log
# interno do at-spi; consumidores não precisam dele — remove do .pc.
sed -i 's/ -DG_LOG_DOMAIN="dbind"//' "$SYSROOT/usr/lib/pkgconfig/atspi-2.pc"
build_meson at-spi2-atk-2.38.0 atspi2-atk-build usr/lib/libatk-bridge-2.0.a \
  -Dtests=false

find "$SYSROOT/usr/lib" -name '*.la' -delete
ls "$SYSROOT/usr/lib/" | grep -iE 'atspi|atk-bridge'
ls "$SYSROOT/usr/lib/pkgconfig/" | grep -iE 'atspi|atk-bridge'
echo OK-03b-atspi
