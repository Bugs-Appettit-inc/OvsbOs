#!/bin/bash
# 01-apk-libs.sh — libs WebKitGTK via pacotes -static/-dev do Alpine 3.21.
# Mesmo padrão do resto do sysroot (ver xorg-build/apkdl/): o Alpine já
# compila essas libs p/ musl estático, com as mesmas versões do stack
# existente (glib 2.80.5, cairo 1.18.4, harfbuzz 8.5.0, pango 1.52.2).
# Só entram .a + headers + .pc no sysroot; .so/.la são descartados.
# Libs aqui: icu, lcms2, libgcrypt, libgpg-error, libjpeg-turbo, libpsl,
# libsecret, libwebp, libxkbcommon, libxslt, sqlite3 + libidn2/libunistring
# (deps privadas do libpsl: Requires.private libidn2, Libs.private -lunistring)
# + nghttp2 (o libsoup 3.4.4 exige libnghttp2, sem opção de desligar)
# + libxtst/dbus-dev (base do at-spi2 — o GTK 3.24.43 exige
# atk-bridge-2.0 no backend X11, sem opção de desligar).
set -euo pipefail
. "$(dirname "$0")/env.sh"

ALPINE=https://dl-cdn.alpinelinux.org/alpine/v3.21/main/x86_64
IDX="$WK_DL/APKINDEX"   # índice main (já baixado)
MANIFEST="$LIA_ROOT/userland/webkit-libs/MANIFEST-apk.md"

apk_ver() { # $1 = nome do pacote -> versão (ex.: 74.2-r1)
  awk -v p="$1" '$0=="P:"p{f=1;next} f&&/^V:/{print substr($0,3);exit} f&&/^P:/{exit}' "$IDX"
}
apk_sha1() {
  awk -v p="$1" '$0=="P:"p{f=1;next} f&&/^C:/{print substr($0,3);exit} f&&/^P:/{exit}' "$IDX"
}

dl_apk() { # $1 = pacote
  local p="$1" v sha f
  v="$(apk_ver "$p")" || true
  [ -n "$v" ] || { echo "ERRO: pacote $p nao esta no APKINDEX main"; exit 1; }
  f="$p-$v.apk"
  # Verificação: tamanho (campo S: do índice) + integridade do tar na
  # extração. (O campo C: é o SHA1 do tar interno, não do arquivo .apk.)
  sz="$(awk -v p="$1" '$0=="P:"p{f=1;next} f&&/^S:/{print substr($0,3);exit} f&&/^P:/{exit}' "$IDX")"
  if [ ! -f "$WK_DL/$f" ]; then
    echo "== baixando $f"
    curl -sfL -o "$WK_DL/$f" "$ALPINE/$f" || { echo "ERRO download $f"; exit 1; }
  fi
  got="$(stat -c%s "$WK_DL/$f")"
  [ "$got" = "$sz" ] || { echo "ERRO tamanho $f (esperado $sz, obtido $got)"; exit 1; }
  echo "$f ok ($sz bytes)"
}

extract_apk() { # $1 = pacote -> extrai .a/headers/.pc p/ o sysroot
  local p="$1" v f stage
  v="$(apk_ver "$p")"; f="$p-$v.apk"
  stage="$WK_STAGE/$p"
  rm -rf "$stage"; mkdir -p "$stage"
  tar xzf "$WK_DL/$f" -C "$stage" 2>/dev/null  # ignora aviso APK-TOOLS.checksum.SHA1
  # .a
  if [ -d "$stage/usr/lib" ]; then
    find "$stage/usr/lib" -maxdepth 1 -name '*.a' -exec cp -v {} "$SYSROOT/usr/lib/" \;
    find "$stage/usr/lib" -maxdepth 1 -name '*.la' -delete 2>/dev/null || true
    # .pc
    if [ -d "$stage/usr/lib/pkgconfig" ]; then
      cp -v "$stage/usr/lib/pkgconfig/"*.pc "$SYSROOT/usr/lib/pkgconfig/" 2>/dev/null || true
    fi
    # includes arquiteturais sob usr/lib/<pkg>/include (ex.: dbus-1.0):
    # o .pc aponta p/ lá (dbus-1.pc: includedir + /dbus-1.0/include).
    for d in "$stage"/usr/lib/*/include; do
      [ -d "$d" ] || continue
      dest="$SYSROOT/usr/lib/$(basename "$(dirname "$d")")/include"
      mkdir -p "$dest"; cp -r "$d/"* "$dest/"
      echo "  lib-include: $(basename "$(dirname "$d")")"
    done
  fi
  # headers
  if [ -d "$stage/usr/include" ]; then
    cp -r "$stage/usr/include/"* "$SYSROOT/usr/include/"
    echo "  headers: $(find "$stage/usr/include" -type f | wc -l) arquivos"
  fi
  # .so NÃO entra no sysroot estático (gcc -l preferiria o .so ao .a)
  echo "$p $v" >> "$MANIFEST"
}

: > "$MANIFEST"
echo "# Libs WebKitGTK via Alpine 3.21 .apk (-static/-dev)" >> "$MANIFEST"
echo "" >> "$MANIFEST"

# Lista explícita (base-dev p/ headers+.pc, base-static p/ .a):
PKGS="icu-dev icu-static lcms2-dev lcms2-static libgcrypt-dev libgcrypt-static
libgpg-error-dev libgpg-error-static libjpeg-turbo-dev libjpeg-turbo-static
libpsl-dev libpsl-static libsecret-dev libsecret-static libwebp-dev libwebp-static
libxkbcommon-dev libxkbcommon-static libxslt-dev libxslt-static
sqlite-dev sqlite-static libidn2-dev libidn2-static libunistring-dev libunistring-static
nghttp2-dev nghttp2-static libxtst-dev libxtst-static dbus-dev"

for p in $PKGS; do dl_apk "$p"; done
for p in $PKGS; do echo "== extraindo $p"; extract_apk "$p"; done

# Limpeza: nenhum .la/.so novo no sysroot
find "$SYSROOT/usr/lib" -name '*.la' -delete
echo "== .pc novos:"
ls "$SYSROOT/usr/lib/pkgconfig/" | grep -iE 'icu|lcms|gcrypt|gpg-error|jpeg|psl|secret|webp|xkbcommon|xslt|sqlite'
echo "== .a novos:"
ls "$SYSROOT/usr/lib/" | grep -iE 'icu|lcms|gcrypt|gpg|jpeg|psl|secret|webp|xkbcommon|xslt|sqlite'
echo OK-01-apk-libs
