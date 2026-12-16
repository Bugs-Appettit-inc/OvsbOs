#!/bin/bash
# 00-mesa-pc.sh — Mesa (EGL/GLES2) usável via pkg-config no sysroot.
# O Mesa vive fora do sysroot (xorg-build/mesa-25.2.8/build-orra, estático,
# mesa-static.patch) e não instala .pc. O libepoxy e o WebKitGTK pedem
# egl/glesv2 via pkg-config.
#
# ARMADILHA (verificada com projeto meson mínimo em /tmp/mesontest):
# o meson seta PKG_CONFIG_SYSROOT_DIR=sysroot e o pkg-config prefixa o
# sysroot em TODO caminho absoluto (-I, -L e até .a absolutos). Caminhos
# fora do sysroot (árvore do Mesa) são mangled (sysroot+path, inexistente)
# e caminhos relativos são ignorados. A única representação que sobrevive
# é sysroot-relativa (/usr/...). Por isso este script COPIA as libs e os
# headers do Mesa p/ dentro do sysroot (self-contained: o merge p/ a
# cópia do Kit é só copiar o sysroot) e os .pc usam só /usr/....
# Não há libgbm.a no build do Mesa (USE_GBM=OFF p/ o Kit) nem libGL.a
# (sem GLX) — por isso não há gbm.pc nem gl.pc.
set -euo pipefail
. "$(dirname "$0")/env.sh"

PCDIR="$SYSROOT/usr/lib/pkgconfig"
MB="$LIA_ROOT/xorg-build/mesa-25.2.8/build-orra"
MI="$LIA_ROOT/xorg-build/mesa-25.2.8/include"

# 1) Normalizar os .pc herdados: vários (freetype2, libdrm, pixman-1,
# fontenc, xdmcp, xfont2, xshmfence) trazem prefixo ABSOLUTO apontando
# p/ o sysroot da árvore PRINCIPAL (a cópia foi feita por rsync/cp).
# Com PKG_CONFIG_SYSROOT_DIR setado, o pkg-config prefixa o sysroot de
# novo em -I/-L absolutos -> caminho duplo inexistente. O padrão do
# resto do sysroot (Alpine) é prefix=/usr, que o sysroot resolve certo.
grep -rl 'ovsbk-orra' "$PCDIR"/*.pc 2>/dev/null | while read -r pc; do
  sed -i 's|/home/hatch/workspace/ovsbk-orra/xorg-build/sysroot/usr|/usr|g; s|/home/hatch/workspace/ovsbk-orra-webkit-lia/xorg-build/sysroot/usr|/usr|g' "$pc"
  echo "normalizado: $(basename "$pc")"
done || true
grep -r 'ovsbk-orra' "$PCDIR"/*.pc 2>/dev/null | grep -v 'webkit-lia' || echo "sem refs a arvore principal nos .pc"

# 2) Copiar headers do Mesa p/ o sysroot (EGL/GLES2/GLES3/KHR + GL).
#    GL: só headers (não há libGL.a); o dir GL do sysroot hoje só tem
#    headers de protocolo GLX (glxint.h etc.), sem conflito.
for h in EGL GLES2 GLES3 KHR GL; do
  cp -r "$MI/$h" "$SYSROOT/usr/include/"
done
echo "headers Mesa copiados: EGL GLES2 GLES3 KHR GL"

# 3) Copiar as libs do Mesa p/ o sysroot.
#    libgallium-25.2.8.so é um ARQUIVO .a com esse nome (name_suffix do
#    meson, 36 MB) — linkar com -l:libgallium-25.2.8.so.
#    libglapi.a é um THIN archive (referencia .o por caminho relativo);
#    copiar quebra as refs -> "engrossar": re-arquivar os .o de
#    libglapi.a.p/ numa .a normal (ar x não funciona em thin archive).
cp "$MB/src/egl/libEGL.a" "$MB/src/mapi/es2api/libGLESv2.a" \
   "$MB/src/gallium/targets/dri/libgallium-25.2.8.so" \
   "$SYSROOT/usr/lib/"
rm -rf /tmp/thicken-glapi && mkdir -p /tmp/thicken-glapi
cp "$MB/src/mapi/shared-glapi/libglapi.a.p/"*.o /tmp/thicken-glapi/
( cd /tmp/thicken-glapi && "$AR" rcs "$SYSROOT/usr/lib/libglapi.a" *.o )
rm -rf /tmp/thicken-glapi
file "$SYSROOT/usr/lib/libglapi.a"
ls -la "$SYSROOT/usr/lib/" | grep -E 'libEGL|libGLESv2|libglapi|libgallium'

# 4) .pc egl/glesv2 com o fecho estático do Mesa (mesma ordem do
#    MESA_LIBS do egl-test) + os -u do pthread_mutexattr (o Mesa
#    referencia esses símbolos como FRACOS; sem -u o link estático
#    não puxa os objetos do libc.a e o call vai p/ 0x0 — ver Makefile).
MESA_PRIVATE="-lGLESv2 -lEGL -lglapi -l:libgallium-25.2.8.so -ldrm -lexpat -lz -lxcb -lXau -lXdmcp -lxcb-randr -lxcb-render -lxcb-dri3 -lxcb-present -lxcb-xfixes -lxcb-shape -lxcb-sync -lxcb-shm -lxcb-dri2 -lX11 -lX11-xcb \${libdir}/libxshmfence.a -lm -lstdc++ -lpthread -Wl,-u,pthread_mutexattr_init -Wl,-u,pthread_mutexattr_settype -Wl,-u,pthread_mutexattr_destroy"
# -lstdc++: o Gallium é C++ (precisa de __cxxabiv1 etc.); o consumidor
# pode ser C (ex.: libepoxy) e o driver gcc não puxa libstdc++ sozinho.

cat > "$PCDIR/egl.pc" <<EOF
prefix=/usr
exec_prefix=\${prefix}
libdir=\${prefix}/lib
includedir=\${prefix}/include
Name: egl
Description: Mesa EGL (static, virgl) for ORRA
Version: 25.2.8
Requires.private: libdrm x11 xcb xcb-dri3 xcb-present xcb-xfixes xcb-shm xcb-sync xcb-randr xcb-render xcb-dri2 xcb-shape
Libs: -L\${libdir} -lEGL
Libs.private: $MESA_PRIVATE
Cflags: -I\${includedir}
EOF

cat > "$PCDIR/glesv2.pc" <<EOF
prefix=/usr
exec_prefix=\${prefix}
libdir=\${prefix}/lib
includedir=\${prefix}/include
Name: glesv2
Description: Mesa OpenGL ES 2.0 (static, virgl) for ORRA
Version: 25.2.8
Requires.private: libdrm x11 xcb xcb-dri3
Libs: -L\${libdir} -lGLESv2
Libs.private: $MESA_PRIVATE
Cflags: -I\${includedir}
EOF

export PKG_CONFIG_PATH="$PCDIR"
pkg-config --modversion egl glesv2
# Verificação: todo -I/-L/arquivo da saída --static tem que existir.
for d in $(pkg-config --cflags egl glesv2 | tr ' ' '\n' | grep '^-I' | sed 's/^-I//'); do
  [ -d "$d" ] || { echo "FALTA DIR: $d"; exit 1; }
done
for f in $(pkg-config --libs --static egl | tr ' ' '\n' | grep '^/'); do
  [ -e "$f" ] || { echo "FALTA ARQ: $f"; exit 1; }
done
echo OK-00-mesa-pc
