#!/bin/bash
# 01c-icu-data-small.sh — variante APARADA dos dados ICU 74.2, só p/
# o smoke test (wk-smoke-small).
# O .dat FULL tem 30 MB (4083 itens); o wk-smoke com ele tem 48 MB
# stripado e NÃO cabe no initramfs junto com o resto (o kernel tem
# teto de 128 MB de imagem, 0x08000000..0x10000000 — ver
# docs/webkit-libs.md #22). A variante aparada tem 1,5 MB e o
# wk-smoke-small fica com 18,7 MB. (2026-12-09: o teto real é menor
# que 128 MB de span — a ISO com o small de 21,9 MB (span 119 MB)
# entrou em loop de reset no spawn do /bin/init; com 18,7 MB
# (span ~116 MB) boota. Ver docs #23.)
# O que fica: root/en/en_US/en_001/pt/pt_BR + supplementalData,
# likelySubtags, keyTypeData, numberingSystems, plurals/pluralRanges,
# ordinals, dayPeriods, metaZones, primaryTimeZone, timezoneTypes,
# windowsZones, zoneinfo64, cnvalias.icu e os .cnv? NÃO:
# os .cnv saem todos, SÓ o cnvalias.icu fica — sem ele o u_init()
# dá U_FILE_ACCESS_ERROR (o ucnv_init precisa da tabela de aliases).
# zone/* (nomes de fuso por locale, 512 itens, 4,7 MB) TAMBÉM sai:
# o u_init() e o ucal_open(pt_BR/en_US) passam sem ele (provado no
# host com TZ=UTC, 9/9). ATENÇÃO: a cópia de trabalho em
# ~/workspace/wk-icu-trim/out/icudt74l.dat é VELHA (sem o
# cnvalias.icu) — NÃO usar como base; a fonte é o DAT_SRC do 01b.
# Fora: coll/*, rbnf/*, brkitr/*, translit/*, curr/*, region/*,
# lang/*, unit/*, zone/*, demais locales .res, *.cnv, confusables.cfu.
# O ucal_open(pt_BR/en_US) passa (com U_USING_FALLBACK_WARNING, que
# é sucesso p/ o CHECK do wk-smoke). A lib do sysroot CONTINUA com
# os dados FULL (01b) — o Kit linka o full; o small é só p/ o teste.
# Saída: $WK_BUILD/icudt74trim_dat.o (objeto, p/ linkar antes das
# libs do pkg-config — o .o explícito satisfaz o icudt74_dat e o
# -licudata FULL nem é puxado). Regra no Makefile: wk-smoke-small.
set -euo pipefail
. "$(dirname "$0")/env.sh"

DAT_SRC="$WK_STAGE/icu-data-full/usr/share/icu/74.2/icudt74l.dat"
[ -f "$DAT_SRC" ] || { echo "ERRO: rode o 01b-icu-data.sh antes ($DAT_SRC ausente)"; exit 1; }
command -v icupkg >/dev/null || { echo "ERRO: icupkg (icu-devtools do host) ausente"; exit 1; }
command -v genccode >/dev/null || { echo "ERRO: genccode (icu-devtools do host) ausente"; exit 1; }

if [ -f "$WK_BUILD/icudt74trim_dat.o" ]; then
  echo "== icu-data-small (já gerado — pulando)"
  echo OK-01c-icu-data-small
  exit 0
fi

WORK="$WK_BUILD/icu-trim"
mkdir -p "$WORK/out"
cp "$DAT_SRC" "$WORK/icudt74l.dat"
cd "$WORK"
icupkg -l icudt74l.dat > items.txt
python3 - <<'EOF'
keep = {"root.res","en.res","en_US.res","en_001.res","pt.res","pt_BR.res",
        "supplementalData.res","likelySubtags.res","keyTypeData.res",
        "numberingSystems.res","plurals.res","pluralRanges.res","ordinals.res",
        "dayPeriods.res","metaZones.res","primaryTimeZone.res","timezoneTypes.res",
        "windowsZones.res","zoneinfo64.res"}
items = open("items.txt").read().split()
rem = []
for it in items:
    if "/" in it:
        tree = it.split("/")[0]
        if tree in ("coll","rbnf","brkitr","translit","curr","region","lang","unit","zone"):
            rem.append(it)
    elif it.endswith(".res"):
        if it not in keep:
            rem.append(it)
    elif it.endswith(".cnv") or it in ("confusables.cfu",):
        rem.append(it)
    # cnvalias.icu FICA (sem ele o u_init falha com U_FILE_ACCESS_ERROR).
open("remove.txt","w").write("\n".join(rem)+"\n")
print("remover:", len(rem), "itens; manter:", len(items)-len(rem))
EOF
# O arquivo de saída TEM que se chamar icudt74l.dat (o ToC prefix do
# icupkg vem do basename; com outro nome o u_init falha).
icupkg --ignore-deps icudt74l.dat out/icudt74l.dat -r remove.txt \
  || { echo "ERRO icupkg"; exit 1; }
echo "  dat aparado: $(stat -c%s out/icudt74l.dat) bytes (full: $(stat -c%s icudt74l.dat))"
mkdir -p gen
genccode -q -a gcc -e icudt74 -d gen out/icudt74l.dat \
  || { echo "ERRO genccode"; exit 1; }
"$CC" -Os -c gen/*.S -o "$WK_BUILD/icudt74trim_dat.o" \
  || { echo "ERRO assemble icudt74trim"; exit 1; }
"$NM" -S "$WK_BUILD/icudt74trim_dat.o" 2>/dev/null | grep -w 'icudt74_dat'
echo "icu-data-small OK ($WK_BUILD/icudt74trim_dat.o)"
echo OK-01c-icu-data-small
