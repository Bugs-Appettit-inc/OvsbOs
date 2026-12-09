#!/bin/bash
# Item 21 (Xande): GCC 13.3.0 Canadian cross.
#   build  = x86_64-pc-linux-gnu (Ubuntu da VM: aqui roda o configure/make)
#   host   = x86_64-linux-musl  (onde o gcc/cc1 vao RODAR: dentro do ORRA)
#   target = x86_64-linux-musl  (o que o gcc gera por padrao: binarios musl p/ o ORRA)
# Compilador de bootstrap: musl-gcc 11.2.1 da toolchain. Binutils
# reutilizado da toolchain (as/ld 2.37, estaticos musl). Executaveis do
# compilador estaticos (LDFLAGS=-static). So linguagem C (C++ fica p/ depois).
# Prefix dentro do ORRA: /home/gcc (sysroot embutido = /home/gcc; no build
# usa --with-build-sysroot apontando p/ a toolchain).
# Uso: bash tools/i21-gcc/build-gcc.sh   (log em build-i21/gcc.log)
set -e
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TC="$HOME/workspace/toolchains/x86_64-linux-musl-native"
DL="$ROOT/build-i21/dl"
SRC="$ROOT/build-i21/src"
PRE="$ROOT/build-i21/prereq"
STAGE="$ROOT/build-i21/stage"
LOG="$ROOT/build-i21/gcc.log"
mkdir -p "$SRC" "$STAGE"
export CC="$TC/bin/x86_64-linux-musl-gcc" CXX="$TC/bin/x86_64-linux-musl-g++"
export CC_FOR_BUILD=/usr/bin/gcc CXX_FOR_BUILD=/usr/bin/g++  # NUNCA o gcc da toolchain: ele gera binarios musl cujo ld-musl nao existe no host
export AR="$TC/bin/ar" RANLIB="$TC/bin/ranlib" NM="$TC/bin/nm" OBJCOPY="$TC/bin/objcopy" OBJDUMP="$TC/bin/objdump" STRIP="$TC/bin/strip"  # absolutos; PATH limpo (ver prereq)
# O build Canadian cross precisa de `x86_64-linux-musl-gcc` (e as/ld/ar/...
# com o triplo) no PATH: a regra `specs` e o build da libgcc usam
# GCC_FOR_TARGET="x86_64-linux-musl-gcc". Mas $TC/bin NAO pode ir p/ o
# PATH: os nomes nus `as`/`ld` de la quebram o gcc do sistema (o ld musl
# nao carrega o plugin LTO glibc). Solucao: diretorio proprio so com
# links de nomes COM O TRIPLO — nada nu, nada que sombreie o sistema.
HOSTBIN="$ROOT/build-i21/hostbin"
mkdir -p "$HOSTBIN"
for t in "$TC"/bin/x86_64-linux-musl-*; do
  ln -sf "$t" "$HOSTBIN/$(basename "$t")"
done
# Idem p/ as/ld/ar/nm/... (nomes nus na toolchain): a libgcc invoca
# `x86_64-linux-musl-nm` (NM_FOR_TARGET) direto — sem o link ela falha
# silenciosa e os .vis saem vazios.
for t in as ld ar ranlib nm objcopy objdump strip readelf addr2line size strings; do
  ln -sf "$TC/bin/$t" "$HOSTBIN/x86_64-linux-musl-$t"
done
export PATH="$HOSTBIN:$PATH"
# O install do GCC copia headers com `tar xpf -` (preserva dono) e o
# sandbox nao permite chown (nao somos root): o tar falha e o install
# morre em install-headers-tar. Wrapper: --no-same-owner no FIM (depois
# do -p da regra) neutraliza a preservacao de dono; inofensivo p/ o resto.
# Caminho ABSOLUTO e fixo: `command -v tar` com o hostbin no PATH devolveria
# o proprio wrapper (ele ja existe do run anterior) -> recursao infinita
# (foi o que travou o install em 19:01 — o wrapper se chamava sem fim).
printf '#!/bin/sh\nexec /usr/bin/tar "$@" --no-same-owner\n' > "$HOSTBIN/tar"
chmod +x "$HOSTBIN/tar"
# A libgcc do GCC 13 NAO compila com o gcc 11.2.1 da toolchain
# (GCC_FOR_TARGET padrao): unwind-dw2.c usa o builtin
# __LIBGCC_DWARF_CIE_DATA_ALIGNMENT__, que so existe a partir do GCC 12/13.
# Solucao: compilar a libgcc com o xgcc recem-construido (GCC 13.3.0,
# estatico — roda no host glibc). O xgcc so existe depois do all-gcc,
# mas o all-gcc ja terminou; o make retoma so na libgcc.
XGCC="$SRC/build-gcc/gcc/xgcc -B$SRC/build-gcc/gcc/"
export CFLAGS="-O2 -g0" CXXFLAGS="-O2 -g0"
export LDFLAGS="-static"
: > "$LOG"
echo "== i21 gcc 13.3.0: inicio $(date -Is) ==" | tee -a "$LOG"
[ -d "$SRC/gcc-13.3.0" ] || tar --no-same-owner -xf "$DL/gcc-13.3.0.tar.xz" -C "$SRC"
mkdir -p "$SRC/build-gcc"
cd "$SRC/build-gcc"
if [ ! -f Makefile ]; then
  "$SRC/gcc-13.3.0/configure" \
    --build=x86_64-pc-linux-gnu \
    --host=x86_64-linux-musl --target=x86_64-linux-musl \
    --prefix=/home/gcc \
    --with-sysroot=/home/gcc --with-build-sysroot="$TC" \
    --with-native-system-header-dir=/include \
    --with-as="$TC/bin/as" --with-ld="$TC/bin/ld" \
    --with-gmp="$PRE" --with-mpfr="$PRE" --with-mpc="$PRE" \
    --enable-languages=c \
    --disable-bootstrap --disable-shared --disable-multilib \
    --disable-nls --disable-libssp --disable-libgomp \
    --disable-libquadmath --disable-libvtv \
    --without-isl >>"$LOG" 2>&1
  echo "== i21 gcc: configure OK $(date -Is) ==" | tee -a "$LOG"
fi
make -j3 all-gcc all-target-libgcc GCC_FOR_TARGET="$XGCC" CC_FOR_TARGET="$XGCC" >>"$LOG" 2>&1
echo "== i21 gcc: build OK $(date -Is) ==" | tee -a "$LOG"
make DESTDIR="$STAGE" install-gcc install-target-libgcc >>"$LOG" 2>&1
echo "== i21 gcc: install OK $(date -Is) ==" | tee -a "$LOG"
# --- sysroot musl dentro do stage (/home/gcc): headers + crt/libc da toolchain ---
mkdir -p "$STAGE/home/gcc/include" "$STAGE/home/gcc/lib"
cp -r --no-preserve=ownership "$TC/include/." "$STAGE/home/gcc/include/"
for f in crt1.o crti.o crtn.o Scrt1.o rcrt1.o libc.a libm.a libdl.a libpthread.a \
         librt.a libcrypt.a libutil.a libresolv.a ld-musl-x86_64.so.1 libc.so libm.so; do
  [ -e "$TC/lib/$f" ] && cp --no-preserve=ownership "$TC/lib/$f" "$STAGE/home/gcc/lib/"
done
# --- binutils da toolchain p/ /home/gcc/bin (driver procura ${target}-as/ld e as/ld) ---
for t in as ld ar ranlib nm objcopy objdump strip readelf addr2line size strings; do
  [ -e "$TC/bin/$t" ] && cp --no-preserve=ownership "$TC/bin/$t" "$STAGE/home/gcc/bin/x86_64-linux-musl-$t" \
    && cp --no-preserve=ownership "$TC/bin/$t" "$STAGE/home/gcc/bin/$t"
done
# Repath (item 21): o --with-as/--with-ld do configure embutiu os caminhos
# ABSOLUTOS DO HOST ($TC/bin/as, $TC/bin/ld) no driver (DEFAULT_ASSEMBLER /
# DEFAULT_LINKER) e no collect2 — no guest esses caminhos nao existem e o
# gcc morre com "cannot execute 'as'". O driver NAO procura o `as` no
# tooldir/bin nem no PATH (provado com um `as` falso no tooldir: ignorado).
# A troca e byte-exata: o caminho novo e menor e completado com NULs ate o
# mesmo tamanho, e so casa a ocorrencia terminada por NUL (a linha do
# configure, que tambem contem os caminhos, fica intacta). Equivale a ter
# configurado com --with-as=/home/gcc/bin/as (que exigiria rebuild total;
# o libgcc precisaria do xgcc salvo — ver rascunho).
python3 - "$STAGE" "$TC" <<'PYEOF'
import glob, os, sys
stage, tc = sys.argv[1], sys.argv[2]
subs = [(os.path.join(tc, "bin", "as").encode(), b"/home/gcc/bin/as"),
        (os.path.join(tc, "bin", "ld").encode(), b"/home/gcc/bin/ld")]
n = 0
for f in glob.glob(stage + "/home/gcc/bin/*") + glob.glob(stage + "/home/gcc/libexec/gcc/x86_64-linux-musl/13.3.0/*"):
    if not os.path.isfile(f) or os.path.islink(f):
        continue
    data = open(f, "rb").read()
    orig = data
    for old, new in subs:
        # so a string C completa (terminada por NUL): nao toca a linha do configure
        pat = old + b"\x00"
        rep = new + b"\x00" * (len(old) - len(new) + 1)
        assert len(pat) == len(rep)
        data = data.replace(pat, rep)
    if data != orig:
        open(f, "wb").write(data)
        n += 1
        print("repath:", f)
print("repath: %d arquivos" % n)
PYEOF
# Strip: os binarios saem com debug_info; o cc1 cai de ~36 MiB p/ ~32 MiB
# (o VFS_EXEC_MAX de 48 MiB cobre os dois, mas menor e melhor p/ o disco).
# So bin + libexec (executaveis); .a e headers ficam como estao. O `|| true`
# e p/ arquivos nao-ELF (ex.: .la, scripts) que o strip rejeita.
for d in "$STAGE/home/gcc/bin" "$STAGE/home/gcc/libexec"; do
  find "$d" -type f -exec "$TC/bin/strip" {} + 2>/dev/null || true
done
echo "== i21 gcc: stage montado $(date -Is) ==" | tee -a "$LOG"
du -sh "$STAGE/home/gcc" | tee -a "$LOG"
find "$STAGE/home/gcc/bin" "$STAGE/home/gcc/libexec" -type f 2>/dev/null | sort | tee -a "$LOG"
ls -la "$STAGE/home/gcc/libexec/gcc/x86_64-linux-musl/13.3.0/" 2>/dev/null | tee -a "$LOG"
echo "== i21 gcc: FIM OK $(date -Is) ==" | tee -a "$LOG"
