#!/bin/bash
# Item 21 (Xande): GMP/MPFR/MPC compilados PARA o host musl (x86_64-linux-musl)
# com o musl-gcc 11.2.1 da toolchain. O GCC 13 precisa deles como libs
# do HOST (o compilador que vai rodar dentro do ORRA); nao existem na
# toolchain, entao sao construidos aqui antes do GCC.
# Uso: bash tools/i21-gcc/build-prereq.sh   (log em build-i21/prereq.log)
set -e
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TC="$HOME/workspace/toolchains/x86_64-linux-musl-native"
DL="$ROOT/build-i21/dl"
SRC="$ROOT/build-i21/src"
PRE="$ROOT/build-i21/prereq"
LOG="$ROOT/build-i21/prereq.log"
mkdir -p "$SRC" "$PRE"
export CC="$TC/bin/x86_64-linux-musl-gcc" CXX="$TC/bin/x86_64-linux-musl-g++"
export CC_FOR_BUILD=/usr/bin/gcc CXX_FOR_BUILD=/usr/bin/g++  # NUNCA o gcc da toolchain: ele gera binarios musl cujo ld-musl nao existe no host
export AR="$TC/bin/ar" RANLIB="$TC/bin/ranlib"  # absolutos; PATH fica LIMPO p/ o gcc do sistema nao pegar o ld musl
export CFLAGS="-O2 -g0"
: > "$LOG"
echo "== i21 prereq: $(date -Is) ==" | tee -a "$LOG"
for t in gmp-6.3.0.tar.xz mpfr-4.2.1.tar.xz mpc-1.3.1.tar.gz; do
  d="${t%.tar.*}"; d="${d%.tar.gz}"
  [ -d "$SRC/$d" ] || tar --no-same-owner -xf "$DL/$t" -C "$SRC"
done
build_one() { # dir, configure-args...
  local dir="$1"; shift
  echo "== $dir: configure $(date -Is) ==" | tee -a "$LOG"
  mkdir -p "$SRC/build-$dir"
  ( cd "$SRC/build-$dir" && "$SRC/$dir/configure" --host=x86_64-linux-musl \
      --prefix="$PRE" --disable-shared --enable-static "$@" >>"$LOG" 2>&1 \
    && make -j3 >>"$LOG" 2>&1 && make install >>"$LOG" 2>&1 ) \
    && echo "== $dir: OK $(date -Is) ==" | tee -a "$LOG"
}
build_one gmp-6.3.0 --disable-cxx
build_one mpfr-4.2.1 --with-gmp="$PRE"
build_one mpc-1.3.1 --with-gmp="$PRE" --with-mpfr="$PRE"
echo "== i21 prereq: TODOS OK $(date -Is) ==" | tee -a "$LOG"
ls "$PRE/lib" | tee -a "$LOG"
