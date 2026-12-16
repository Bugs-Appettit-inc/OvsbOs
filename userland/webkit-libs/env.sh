# Lia / WebKitGTK libs — ambiente comum dos scripts de build.
# Uso: . "$(dirname "$0")/env.sh"
# Tudo aponta para ESTA cópia (ovsbk-orra-webkit-lia). Nunca para a árvore
# principal nem para /home/hatch/workspace/ovsbk-orra.
unset PYTHONNOUSERSITE
export PATH="$HOME/.local/bin:$HOME/workspace/toolchains/x86_64-linux-musl-native/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
export LIA_ROOT="$HOME/workspace/ovsbk-orra-webkit-lia"
export SYSROOT="$LIA_ROOT/xorg-build/sysroot"
export WK="$LIA_ROOT/xorg-build/webkit-libs"
export WK_DL="$WK/dl" WK_SRC="$WK/src" WK_BUILD="$WK/build" WK_STAGE="$WK/staging"
export MUSL="$HOME/workspace/toolchains/x86_64-linux-musl-native"
export CC="$MUSL/bin/gcc" CXX="$MUSL/bin/g++" AR="$MUSL/bin/ar" RANLIB="$MUSL/bin/ranlib"
export STRIP="$MUSL/bin/strip" NM="$MUSL/bin/nm" OBJCOPY="$MUSL/bin/objcopy"
export PKG_CONFIG="$LIA_ROOT/userland/webkit-libs/pkg-config-static"
export PKG_CONFIG_SYSROOT_DIR="$SYSROOT"
export PKG_CONFIG_PATH="$SYSROOT/usr/lib/pkgconfig"
export PKG_CONFIG_LIBDIR="$SYSROOT/usr/lib/pkgconfig"
export CFLAGS="-Os -fPIC -I$SYSROOT/usr/include"
export CPPFLAGS="-I$SYSROOT/usr/include"
export CXXFLAGS="-Os -fPIC -I$SYSROOT/usr/include"
export LDFLAGS="-L$SYSROOT/usr/lib"
export MESON_CROSS="$LIA_ROOT/userland/webkit-libs/webkit-cross.ini"
# Toolchain cmake p/ builds cmake (brotli, openjpeg, woff2): gerado a partir
# das vars acima, então funciona em qualquer cópia (sem caminho fixo).
mk_cmake_toolchain() {
  cat > "$WK/toolchain-musl.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER "$MUSL/bin/gcc")
set(CMAKE_CXX_COMPILER "$MUSL/bin/g++")
set(CMAKE_AR "$MUSL/bin/ar")
set(CMAKE_RANLIB "$MUSL/bin/ranlib")
set(CMAKE_FIND_ROOT_PATH "$SYSROOT")
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
set(CMAKE_C_FLAGS_INIT "-Os -fPIC")
set(CMAKE_CXX_FLAGS_INIT "-Os -fPIC")
set(CMAKE_BUILD_TYPE Release)
EOF
}
export MESA_BUILD="$LIA_ROOT/xorg-build/mesa-25.2.8/build-orra"
export MESA_INC="$LIA_ROOT/xorg-build/mesa-25.2.8/include"
