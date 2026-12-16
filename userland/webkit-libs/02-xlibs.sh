#!/bin/bash
# 02-xlibs.sh — libs autotools pequenas: libtasn1, libhyphen, libXi,
# libXrandr, libXcomposite, libXdamage. Todas --host=x86_64-linux-musl,
# --prefix=/usr, --disable-shared, DESTDIR=sysroot (padrão do xorg-build).
set -euo pipefail
. "$(dirname "$0")/env.sh"

dl() { # $1 url, $2 arquivo
  [ -f "$WK_DL/$2" ] || curl -sfL -o "$WK_DL/$2" "$1" || { echo "ERRO download $2"; exit 1; }
  echo "$2 ok"
}
untar() { # $1 arquivo -> dir extraído em $WK_SRC
  case "$1" in
    *.tar.xz) tar --no-same-owner -xf "$WK_DL/$1" -C "$WK_SRC" ;;
    *.tar.gz) tar --no-same-owner -xzf "$WK_DL/$1" -C "$WK_SRC" ;;
  esac
}
build_autotools() { # $1 dir-fonte, $2... args extras p/ configure
  local d="$1"; shift
  echo "== $d"
  cd "$WK_SRC/$d"
  # xorg_cv_malloc0_returns_null: o configure do X testa malloc(0)
  # RODANDO um programa (AC_RUN_IFELSE) — impossível cross-compiling.
  # musl: malloc(0) retorna ponteiro válido, não NULL.
  xorg_cv_malloc0_returns_null=no \
  ./configure --host=x86_64-linux-musl --prefix=/usr \
    --disable-shared --enable-static "$@" > "$WK_BUILD/$d-configure.log" 2>&1 \
    || { tail -20 "$WK_BUILD/$d-configure.log"; echo "ERRO configure $d"; exit 1; }
  make -j4 > "$WK_BUILD/$d-make.log" 2>&1 \
    || { tail -30 "$WK_BUILD/$d-make.log"; echo "ERRO make $d"; exit 1; }
  make install DESTDIR="$SYSROOT" > "$WK_BUILD/$d-install.log" 2>&1 \
    || { tail -20 "$WK_BUILD/$d-install.log"; echo "ERRO install $d"; exit 1; }
  echo "$d OK"
}

dl https://ftp.gnu.org/gnu/libtasn1/libtasn1-4.19.0.tar.gz libtasn1-4.19.0.tar.gz
dl http://deb.debian.org/debian/pool/main/h/hyphen/hyphen_2.8.8.orig.tar.gz hyphen-2.8.8.tar.gz
dl https://www.x.org/releases/individual/lib/libXi-1.8.1.tar.xz libXi-1.8.1.tar.xz
dl https://www.x.org/releases/individual/lib/libXcomposite-0.4.6.tar.xz libXcomposite-0.4.6.tar.xz
dl https://www.x.org/releases/individual/lib/libXdamage-1.1.6.tar.xz libXdamage-1.1.6.tar.xz
# libXrandr 1.5.4: tarball já existe em xorg-build/x11-stack/
cp "$LIA_ROOT/xorg-build/x11-stack/libXrandr-1.5.4.tar.gz" "$WK_DL/" 2>/dev/null || true

for t in libtasn1-4.19.0.tar.gz hyphen-2.8.8.tar.gz libXi-1.8.1.tar.xz \
         libXcomposite-0.4.6.tar.xz libXdamage-1.1.6.tar.xz libXrandr-1.5.4.tar.gz; do
  untar "$t"
done
# O tarball debian do hyphen extrai como hyphen-2.8.8/
ls -d "$WK_SRC"/hyphen-2.8.8 "$WK_SRC"/libtasn1-4.19.0 >/dev/null

build_autotools libtasn1-4.19.0 --disable-doc --disable-gtk-doc
build_autotools hyphen-2.8.8
build_autotools libXi-1.8.1 --disable-docs
build_autotools libXrandr-1.5.4 --disable-docs
build_autotools libXcomposite-0.4.6 --disable-docs
build_autotools libXdamage-1.1.6 --disable-docs

# .la não entra no sysroot (lição do fvwm: libtool quebra com .la inválido)
find "$SYSROOT/usr/lib" -name '*.la' -delete
ls "$SYSROOT/usr/lib/" | grep -iE 'tasn1|hyphen|libXi|libXrandr|libXcomposite|libXdamage'
ls "$SYSROOT/usr/lib/pkgconfig/" | grep -iE 'tasn1|hyphen|^xi|^xrandr|xcomposite|xdamage'
echo OK-02-xlibs
