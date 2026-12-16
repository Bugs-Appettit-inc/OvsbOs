#!/bin/sh
# env.sh - Ambiente de build do WebKitGTK/Surf p/ o ORRA (Kit).
# Uso: . tools/webkit-build/env.sh   (a partir da raiz do repo)
# Nao depende do PATH do usuario: expoe toolchain musl, ninja, meson e
# o pkg-config estatico restrito ao sysroot desta copia.
_ENV_SH="${BASH_SOURCE[0]:-$0}"
KIT_ROOT="$(cd "$(dirname "$_ENV_SH")/../.." && pwd)"
unset _ENV_SH
SYSROOT="$KIT_ROOT/xorg-build/sysroot"
MUSL_TC="/home/hatch/workspace/toolchains/x86_64-linux-musl-native"

export KIT_ROOT SYSROOT
export PATH="$MUSL_TC/bin:$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
# O python do sistema tem PYTHONNOUSERSITE=1: sem isto o meson (pip --user)
# nao acha o modulo mesonbuild.
export PYTHONPATH="$HOME/.local/lib/python3.12/site-packages${PYTHONPATH:+:$PYTHONPATH}"
# pkg-config: so os .pc do sysroot desta copia (nunca os do host).
export PKG_CONFIG_LIBDIR="$SYSROOT/usr/lib/pkgconfig"
export PKG_CONFIG="$KIT_ROOT/xorg-build/pkg-config-static"
export PKG_CONFIG_SYSROOT_DIR="$SYSROOT"
