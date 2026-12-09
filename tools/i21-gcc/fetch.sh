#!/bin/bash
# Item 21 (Xande): baixa fontes do GCC 13.3.0 + prereqs e verifica SHA256.
# Hashes conferidos contra FreeBSD ports / Homebrew / OpenWrt / OpenEmbedded.
# Uso: bash tools/i21-gcc/fetch.sh   (tarballs em build-i21/dl/)
set -e
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DL="$ROOT/build-i21/dl"
mkdir -p "$DL"; cd "$DL"
dl() { if [ ! -f "$2" ]; then curl -sSL --max-time 600 -o "$2" "$1"; fi; }
dl https://ftp.gnu.org/gnu/gcc/gcc-13.3.0/gcc-13.3.0.tar.xz gcc-13.3.0.tar.xz
dl https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz gmp-6.3.0.tar.xz
dl https://ftp.gnu.org/gnu/mpfr/mpfr-4.2.1.tar.xz mpfr-4.2.1.tar.xz
dl https://ftp.gnu.org/gnu/mpc/mpc-1.3.1.tar.gz mpc-1.3.1.tar.gz
cat > SHA256SUMS.verified <<'SUMS'
0845e9621c9543a13f484e94584a49ffc0129970e9914624235fc1d061a0c083  gcc-13.3.0.tar.xz
a3c2b80201b89e68616f4ad30bc66aee4927c3ce50e33929ca819d5c43538898  gmp-6.3.0.tar.xz
277807353a6726978996945af13e52829e3abd7a9a5b7fb2793894e18f1fcbb2  mpfr-4.2.1.tar.xz
ab642492f5cf882b74aa0cb730cd410a81edcdbec895183ce930e706c1c759b8  mpc-1.3.1.tar.gz
SUMS
sha256sum -c SHA256SUMS.verified
ls -la
