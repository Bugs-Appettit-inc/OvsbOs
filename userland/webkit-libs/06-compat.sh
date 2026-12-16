#!/bin/bash
# 06-compat.sh — injeta o wrapper statx() no libgio-2.0.a do sysroot.
# Motivo: o musl do toolchain (pre-1.2.3) não tem statx(), mas o
# libgio-2.0.a do Alpine (glib 2.80.5) referencia statx() — sem isso,
# gdk-pixbuf/libsoup falham no link ("undefined reference to `statx'").
# O kernel ORRA já implementa o syscall statx (332, do_statx).
# A injeção é na CÓPIA do sysroot (userland/webkit-libs/compat/statx.c é a fonte).
set -euo pipefail
. "$(dirname "$0")/env.sh"

"$CC" -Os -c "$LIA_ROOT/userland/webkit-libs/compat/statx.c" \
  -o "$WK_BUILD/statx.o"
"$AR" r "$SYSROOT/usr/lib/libgio-2.0.a" "$WK_BUILD/statx.o"
"$RANLIB" "$SYSROOT/usr/lib/libgio-2.0.a"
"$NM" "$SYSROOT/usr/lib/libgio-2.0.a" 2>/dev/null | grep -w 'statx' | head -3

# std::__glibcxx_assert_fail no libicui18n.a (ver compat/glibcxx_assert_fail.cc).
"$CXX" -Os -c "$LIA_ROOT/userland/webkit-libs/compat/glibcxx_assert_fail.cc" \
  -o "$WK_BUILD/glibcxx_assert_fail.o"
"$AR" r "$SYSROOT/usr/lib/libicui18n.a" "$WK_BUILD/glibcxx_assert_fail.o"
"$RANLIB" "$SYSROOT/usr/lib/libicui18n.a"
"$NM" "$SYSROOT/usr/lib/libicui18n.a" 2>/dev/null | grep -w '__glibcxx_assert_fail' | head -3
echo OK-06-compat
