# toolchain-musl.cmake - CMake toolchain p/ compilar o WebKitGTK contra o
# sysroot musl desta copia (ORRA). Mesmo padrao do userland/Makefile e do
# xorg-build: SEM --sysroot (os headers do musl vivem no prefixo do
# toolchain, nao no sysroot); -I/-L explicitos p/ o sysroot.
# Uso: cmake -DCMAKE_TOOLCHAIN_FILE=tools/webkit-build/toolchain-musl.cmake ...

set(KIT_ROOT "/home/hatch/workspace/ovsbk-orra-webkit-kit" CACHE PATH "Raiz da copia webkit-kit")
set(SYSROOT "${KIT_ROOT}/xorg-build/sysroot" CACHE PATH "Sysroot musl desta copia")
set(MUSL_TOOLCHAIN "/home/hatch/workspace/toolchains/x86_64-linux-musl-native" CACHE PATH "Toolchain musl")

set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR x86_64)

set(CMAKE_C_COMPILER "${MUSL_TOOLCHAIN}/bin/gcc")
set(CMAKE_CXX_COMPILER "${MUSL_TOOLCHAIN}/bin/g++")
set(CMAKE_AR "${MUSL_TOOLCHAIN}/bin/ar")
set(CMAKE_RANLIB "${MUSL_TOOLCHAIN}/bin/ranlib")
set(CMAKE_LINKER "${MUSL_TOOLCHAIN}/bin/ld")

# Busca de libs/headers/packages: so dentro do sysroot desta copia.
set(CMAKE_FIND_ROOT_PATH "${SYSROOT}")
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)

# Flags base: headers do sysroot; link estatico (o loader do ORRA hoje so
# roda ET_EXEC estatico - ver PROGRESS.md, item 22 pacote 3).
# FIXED_EXECUTABLE_MEMORY_POOL_SIZE_IN_MB=16 (2026-12-09, integracao):
# o pool de JIT padrao do JSC e 1 GB — nao cabe na arena de 48 MB do
# ORRA; com 16 MB o JSC tem JIT em vez de cair p/ o interprete LLInt
# (ver ExecutableAllocator.cpp:112).
set(CMAKE_C_FLAGS_INIT "-I${SYSROOT}/usr/include -Os -DFIXED_EXECUTABLE_MEMORY_POOL_SIZE_IN_MB=16")
set(CMAKE_CXX_FLAGS_INIT "-I${SYSROOT}/usr/include -Os -DFIXED_EXECUTABLE_MEMORY_POOL_SIZE_IN_MB=16")
set(CMAKE_EXE_LINKER_FLAGS_INIT "-L${SYSROOT}/usr/lib -static")
set(CMAKE_SHARED_LINKER_FLAGS_INIT "-L${SYSROOT}/usr/lib -static")
set(CMAKE_STATIC_LINKER_FLAGS_INIT "")

# pkg-config: wrapper estatico (xorg-build/pkg-config-static) restrito aos
# .pc do sysroot desta copia. O CMake honra PKG_CONFIG_EXECUTABLE e o env
# PKG_CONFIG_LIBDIR (ver tools/webkit-build/env.sh).
set(PKG_CONFIG_EXECUTABLE "${KIT_ROOT}/xorg-build/pkg-config-static" CACHE FILEPATH "pkg-config estatico do sysroot")
set(ENV{PKG_CONFIG_LIBDIR} "${SYSROOT}/usr/lib/pkgconfig")
set(ENV{PKG_CONFIG_SYSROOT_DIR} "${SYSROOT}")
