#!/bin/bash
# 01b-icu-data.sh — dados reais do ICU 74.2 na libicudata.a do sysroot.
# O icu-static do Alpine traz a libicudata.a como STUB (só o símbolo
# icudt74_dat, sem dados — 1260 bytes): sem o .dat, u_init() não acha
# nada e ucal_open("pt_BR") falha com U_MISSING_RESOURCE_ERROR (o
# wk-smoke marcava FAIL icu; o WebKitGTK usa ICU p/ datas, collation,
# Intl — sem dados ele não funciona de verdade).
# O Alpine divide os dados em icu-data-en (~1 MB) e icu-data-full
# (~12 MB, o icudt74l.dat completo, ~29 MB): aqui vai o FULL, que é
# o que um navegador precisa (collation/transliteração p/ todos os
# locales). O .dat vira objeto estático via genccode (tool do host,
# mesma versão 74.2) e SUBSTITUI o stub na libicudata.a — todo
# consumidor do icu-uc.pc puxa os dados automaticamente, sem arquivo
# em runtime e sem ICU_DATA. Custo: ~29 MB por binário que linka ICU.
# Otimização futura (se o ISO pesar demais): aparar o .dat com icupkg.
set -euo pipefail
. "$(dirname "$0")/env.sh"

ALPINE=https://dl-cdn.alpinelinux.org/alpine/v3.21/main/x86_64
IDX="$WK_DL/APKINDEX"

apk_ver() { # $1 = nome do pacote -> versão
  awk -v p="$1" '$0=="P:"p{f=1;next} f&&/^V:/{print substr($0,3);exit} f&&/^P:/{exit}' "$IDX"
}

if [ -f "$WK_BUILD/icudata-done" ]; then
  echo "== icu-data-full (já instalado — pulando)"
  echo OK-01b-icu-data
  exit 0
fi

p="icu-data-full"; v="$(apk_ver "$p")"
[ -n "$v" ] || { echo "ERRO: pacote $p nao esta no APKINDEX main"; exit 1; }
f="$p-$v.apk"
sz="$(awk -v p="$p" '$0=="P:"p{f=1;next} f&&/^S:/{print substr($0,3);exit} f&&/^P:/{exit}' "$IDX")"
if [ ! -f "$WK_DL/$f" ]; then
  echo "== baixando $f"
  curl -sfL -o "$WK_DL/$f" "$ALPINE/$f" || { echo "ERRO download $f"; exit 1; }
fi
got="$(stat -c%s "$WK_DL/$f")"
[ "$got" = "$sz" ] || { echo "ERRO tamanho $f (esperado $sz, obtido $got)"; exit 1; }
echo "$f ok ($sz bytes)"

stage="$WK_STAGE/$p"
rm -rf "$stage"; mkdir -p "$stage"
tar xzf "$WK_DL/$f" -C "$stage" 2>/dev/null  # ignora aviso APK-TOOLS.checksum.SHA1
DAT="$(find "$stage" -name 'icudt74l.dat' | head -1)"
[ -n "$DAT" ] || { echo "ERRO: icudt74l.dat nao encontrado em $f"; exit 1; }
echo "  dat: $DAT ($(stat -c%s "$DAT") bytes)"

# genccode -a gcc: assembly (montagem rápida; o .c com 29 MB de
# inicializador levaria minutos p/ compilar). -e icudt74: o símbolo
# tem que ser icudt74_dat (o mesmo do stub e do que o libicuuc espera).
mkdir -p "$WK_BUILD/icudata-gen"
rm -f "$WK_BUILD/icudata-gen/"*
genccode -q -a gcc -e icudt74 -d "$WK_BUILD/icudata-gen" "$DAT" \
  || { echo "ERRO genccode"; exit 1; }
ASM="$(ls "$WK_BUILD/icudata-gen/"*.S | head -1)"
[ -n "$ASM" ] || { echo "ERRO: genccode nao gerou .s"; exit 1; }
"$CC" -Os -c "$ASM" -o "$WK_BUILD/icudata-gen/icudt74_dat.o" \
  || { echo "ERRO assemble icudt74"; exit 1; }
# Substitui o stub: arquivo NOVO só com o objeto real (o `ar r`
# ADICIONARIA o membro ao lado do stub e o ld puxaria o stub primeiro).
rm -f "$SYSROOT/usr/lib/libicudata.a"
"$AR" rcs "$SYSROOT/usr/lib/libicudata.a" "$WK_BUILD/icudata-gen/icudt74_dat.o"
"$RANLIB" "$SYSROOT/usr/lib/libicudata.a"
"$NM" -S "$SYSROOT/usr/lib/libicudata.a" 2>/dev/null | grep -w 'icudt74_dat'
echo "icu-data-full $v OK (libicudata.a com dados reais)"
touch "$WK_BUILD/icudata-done"
echo OK-01b-icu-data
