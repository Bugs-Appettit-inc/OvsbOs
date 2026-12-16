#!/bin/bash
# integrate-libs.sh - Cola do build de integracao WebKitGTK/Surf (Kit).
# Checa se as libs da Lia ja estao no sysroot desta copia e diz se o
# build-webkit.sh (modo gtk3, API 4.1) pode rodar.
#
# Uso: tools/webkit-build/integrate-libs.sh [--strict]
#   sem arg:  relata cada lib (OK/FALTA + versao encontrada).
#             exit 0 = tudo que o configure gtk3 exige esta presente;
#             exit 1 = faltam libs (lista no final).
#   --strict: alem das .pc, exige o diretorio userland/webkit-libs/
#             (a entrega da Lia: scripts 00-06 + libs) presente.
#
# O que e checado: os .pc no sysroot desta copia (PKG_CONFIG_LIBDIR
# do env.sh — nunca os do host). As versoes minimas sao as do
# Source/cmake/OptionsGTK.cmake do WebKitGTK 2.46.6; as versoes
# "Lia" sao as que ela declarou entregar (GTK+ 3.24.43, libsoup
# 3.4.4, ICU 74.2, libjpeg-turbo, libwebp, sqlite3, libgcrypt,
# libtasn1, libepoxy, atk, gdk-pixbuf, glib-networking e demais).
# A lista nao inventa o que a Lia entrega: o que nao esta na lista
# dela e marcado com a versao minima do cmake, nao com a dela.
#
# Rodar DEPOIS do merge das libs da Lia nesta copia. Antes disso o
# script sai 1 com a tabela de gaps — esse e o resultado esperado
# ate o merge (nao e erro do script).
set -e
KIT_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
. "$KIT_ROOT/tools/webkit-build/env.sh"

PKG_CONFIG_BIN="$PKG_CONFIG"
STRICT=0
[ "${1:-}" = "--strict" ] && STRICT=1

MISSING=0
check_pc() {
  # check_pc <pc> <versao-minima (vazia = qualquer)> <nota>
  _pc="$1"; _min="$2"; _note="$3"
  _ver="$("$PKG_CONFIG_BIN" --modversion "$_pc" 2>/dev/null || true)"
  if [ -n "$_min" ]; then
    if "$PKG_CONFIG_BIN" --atleast-version="$_min" "$_pc" 2>/dev/null; then
      printf '[OK]    %-18s %s (>= %s)%s\n' "$_pc" "$_ver" "$_min" "${_note:+ -- $_note}"
      return 0
    fi
    if [ -n "$_ver" ]; then
      printf '[VELHA] %-18s %s (precisa >= %s)%s\n' "$_pc" "$_ver" "$_min" "${_note:+ -- $_note}"
    else
      printf '[FALTA] %-18s (precisa >= %s)%s\n' "$_pc" "$_min" "${_note:+ -- $_note}"
    fi
    MISSING=1
    return 0
  fi
  if [ -n "$_ver" ]; then
    printf '[OK]    %-18s %s%s\n' "$_pc" "$_ver" "${_note:+ -- $_note}"
  else
    printf '[FALTA] %-18s (sem versao minima)%s\n' "$_pc" "${_note:+ -- $_note}"
    MISSING=1
  fi
}

echo "== WebKitGTK 2.46.6 modo gtk3 (API 4.1) — libs no sysroot desta copia =="
echo "-- entrega da Lia (GTK3 + rede + dados) --"
check_pc gtk+-3.0 3.22.0 "Lia: 3.24.43"
check_pc libsoup-3.0 3.0.0 "Lia: 3.4.4"
check_pc icu-uc 61.2 "Lia: 74.2"
check_pc icu-i18n 61.2 "Lia: 74.2"
check_pc libjpeg "" "Lia: libjpeg-turbo"
check_pc libwebpdemux "" "Lia: libwebp (demux)"
check_pc sqlite3 "" "Lia: sqlite3"
check_pc libgcrypt 1.7.0 "Lia: libgcrypt"
check_pc libtasn1 "" "Lia: libtasn1"
check_pc epoxy 1.5.4 "Lia: libepoxy"
check_pc atk "" "Lia: atk (USE_ATK=1 sem GTK4)"
check_pc atspi-2 2.5.3 "Lia: AT-SPI2 (sem ele o link quebra)"
check_pc gdk-pixbuf-2.0 "" "Lia: gdk-pixbuf"
echo "-- base ja presente (validada na leva anterior) --"
check_pc glib-2.0 2.56.4 "presente: 2.80.5"
check_pc cairo "" "presente: 1.18.4"
check_pc pango "" "presente: 1.52.2"
check_pc harfbuzz "" "presente: 8.5.0"
check_pc libxml-2.0 "" "presente: 2.12.10"
check_pc libpng "" "presente: 1.6.57"
check_pc freetype2 "" "presente: 2.13.2 (o .pc reporta 26.1.20, versao libtool)"
check_pc fontconfig "" "presente: 2.15.0"
check_pc libdrm "" "presente: 2.4.120"
check_pc egl "" "presente: Mesa 25.2.8"
check_pc glesv2 "" "presente: Mesa 25.2.8"

echo "-- entrega da Lia (diretorio) --"
if [ -d "$KIT_ROOT/userland/webkit-libs" ]; then
  echo "[OK]    userland/webkit-libs/ presente:"
  ls "$KIT_ROOT/userland/webkit-libs" | sed 's/^/        /'
else
  echo "[FALTA] userland/webkit-libs/ (ainda nao mergeado nesta copia)"
  [ "$STRICT" = "1" ] && MISSING=1
fi

echo "== resultado =="
if [ "$MISSING" = "0" ]; then
  echo "OK: todas as libs do configure gtk3 estao no sysroot."
  echo "Proximo passo: tools/webkit-build/build-webkit.sh configure"
else
  echo "FALTAM libs: o configure gtk3 vai falhar no primeiro FATAL."
  echo "Proximo passo: coordenador faz o merge das libs da Lia nesta copia e roda este script de novo."
  exit 1
fi
