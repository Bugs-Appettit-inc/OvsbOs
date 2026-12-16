#!/bin/bash
# 03-meson-libs.sh — libs meson: libepoxy, atk, gdk-pixbuf,
# glib-networking (TLS p/ libsoup, backend OpenSSL — já temos libssl.a
# 3.3.7 no sysroot, evita GnuTLS inteiro) e libsoup3.
# Tudo estático, sem introspection/gtk-doc/testes.
set -euo pipefail
. "$(dirname "$0")/env.sh"

dl() { # $1 url, $2 arquivo
  [ -f "$WK_DL/$2" ] || curl -sfL -o "$WK_DL/$2" "$1" || { echo "ERRO download $2"; exit 1; }
  echo "$2 ok"
}
build_meson() { # $1 dir-fonte $2 dir-build $3 marcador-no-sysroot $4... opções meson
  local src="$1" bdir="$2" marker="$3"; shift 3
  if [ -n "$marker" ] && [ -e "$SYSROOT/$marker" ]; then
    echo "== $src (já instalado: $marker — pulando)"
    return 0
  fi
  echo "== $src"
  rm -rf "$WK_BUILD/$bdir"
  meson setup "$WK_BUILD/$bdir" "$WK_SRC/$src" \
    --cross-file="$MESON_CROSS" --prefix=/usr --libdir=lib \
    --default-library=static --buildtype=release "$@" \
    > "$WK_BUILD/$bdir-setup.log" 2>&1 \
    || { tail -30 "$WK_BUILD/$bdir-setup.log"; echo "ERRO setup $src"; exit 1; }
  ninja -C "$WK_BUILD/$bdir" > "$WK_BUILD/$bdir-build.log" 2>&1 \
    || { tail -30 "$WK_BUILD/$bdir-build.log"; echo "ERRO build $src"; exit 1; }
  DESTDIR="$SYSROOT" ninja -C "$WK_BUILD/$bdir" install > "$WK_BUILD/$bdir-install.log" 2>&1 \
    || { tail -20 "$WK_BUILD/$bdir-install.log"; echo "ERRO install $src"; exit 1; }
  echo "$src OK"
}

dl https://codeload.github.com/anholt/libepoxy/tar.gz/refs/tags/1.5.10 libepoxy-1.5.10.tar.gz
dl https://download.gnome.org/sources/atk/2.38/atk-2.38.0.tar.xz atk-2.38.0.tar.xz
dl https://download.gnome.org/sources/gdk-pixbuf/2.42/gdk-pixbuf-2.42.12.tar.xz gdk-pixbuf-2.42.12.tar.xz
dl https://download.gnome.org/sources/glib-networking/2.80/glib-networking-2.80.0.tar.xz glib-networking-2.80.0.tar.xz
dl https://download.gnome.org/sources/libsoup/3.4/libsoup-3.4.4.tar.xz libsoup-3.4.4.tar.xz

tar --no-same-owner -xzf "$WK_DL/libepoxy-1.5.10.tar.gz" -C "$WK_SRC"
for t in atk-2.38.0.tar.xz gdk-pixbuf-2.42.12.tar.xz \
         glib-networking-2.80.0.tar.xz libsoup-3.4.4.tar.xz; do
  tar --no-same-owner -xf "$WK_DL/$t" -C "$WK_SRC"
done

# Patch gdk-pixbuf: com builtin_loaders, os objetos io-png/io-jpeg
# entram na lib, mas gdkpixbuf_dep não propagava loaders_deps
# (png/jpeg) — as ferramentas csource/pixdata falhavam no link.
# (Patch idempotente: só aplica se ainda não aplicado.)
PATCHDIR="$LIA_ROOT/userland/webkit-libs/patches"
cd "$WK_SRC/gdk-pixbuf-2.42.12"
if ! grep -q 'gdk_pixbuf_deps + loaders_deps' gdk-pixbuf/meson.build; then
  patch -p1 < "$PATCHDIR/gdk-pixbuf-2.42.12-builtin-tools-deps.patch" \
    || { echo "ERRO patch gdk-pixbuf"; exit 1; }
  echo "patch gdk-pixbuf aplicado"
fi
cd "$OLDPWD"

# Patch libepoxy (Kit, 2026-12-10, item 20): num binario estatico musl
# o dlopen() SEMPRE falha ("Dynamic loading not supported") e o
# epoxy dava abort() ao tentar abrir libEGL.so.1 / libGLESv2.so.2
# (visto no MiniBrowser no host). O patch faz os loaders EGL/GLES
# tentarem o eglGetProcAddress() REAL da libEGL.a (ja linkada
# estaticamente) antes do caminho dlopen. Sem contexto EGL corrente
# o Mesa devolve NULL e cai no caminho original.
# (Patch idempotente: so aplica se ainda nao aplicado. O diretorio
# de patches e relativo a este script, nao ao LIA_ROOT — a copia do
# Kit tem o proprio patches/.)
cd "$WK_SRC/libepoxy-1.5.10"
if ! grep -q 'epoxy_static_egl_proc_address' src/dispatch_common.c; then
  patch -p1 < "$(dirname "$0")/patches/libepoxy-1.5.10-static-egl.patch" \
    || { echo "ERRO patch libepoxy"; exit 1; }
  echo "patch libepoxy aplicado"
fi

build_meson libepoxy-1.5.10 epoxy-build usr/lib/libepoxy.a -Degl=yes -Dglx=yes -Dx11=true -Dtests=false
# -Dglx=yes: o gdkglcontext-x11.h do GTK inclui <epoxy/glx.h> SEM
# condição — com glx=no o header não é instalado e o GTK não compila.
# (Em runtime o epoxy faz dlopen de libGL.so.1 p/ GLX; no ORRA não há
# libGL — GtkGLArea não vai funcionar, o que é aceitável: o WebKitGTK
# roda com USE_OPENGL_OR_ES=OFF.)
build_meson atk-2.38.0 atk-build usr/lib/libatk-1.0.a -Dintrospection=false
build_meson gdk-pixbuf-2.42.12 gdk-pixbuf-build usr/lib/libgdk_pixbuf-2.0.a \
  -Dbuiltin_loaders=png,jpeg -Dpng=enabled -Djpeg=enabled -Dtiff=disabled -Dgif=disabled \
  -Dintrospection=disabled -Dgtk_doc=false -Dman=false -Dtests=false -Dinstalled_tests=false \
  -Dgio_sniffing=false
# -Dgio_sniffing=false: sem shared-mime-info no sysroot (e sem
# /usr/share/mime no initramfs); o sniffing interno do gdk-pixbuf
# (magic bytes) cobre PNG/JPEG do mesmo jeito.
# gio-querymodules / glib-compile-schemas: o gio-2.0.pc declara esses
# tools em ${bindir}, mas o Alpine glib-dev não os instala no sysroot
# — o meson exige que o caminho exista (glib-networking) e o GTK usa o
# glib-compile-schemas no post-install. Symlink p/ os tools do host
# (mesma série 2.80): no install eles rodam sobre dirs que só têm .a
# estática (nada a cachear/compilar de fato).
ln -sf /usr/bin/gio-querymodules "$SYSROOT/usr/bin/gio-querymodules"
ln -sf /usr/bin/glib-compile-schemas "$SYSROOT/usr/bin/glib-compile-schemas"
# Mesma classe de problema, p/ tools que RODAM no build (meson os resolve
# via variáveis do gio/gobject .pc, com o sysroot prefixado): os binários
# musl do Alpine não executam no host (interpreter musl ausente).
# Symlink p/ os tools do host (mesma série 2.80); eles só geram código C
# (resources, marshallers, enums) — o output é o mesmo.
for t in glib-compile-resources glib-genmarshal glib-mkenums gdbus-codegen \
         gobject-query gresource gtester gtester-report; do
  [ -e "/usr/bin/$t" ] && ln -sf "/usr/bin/$t" "$SYSROOT/usr/bin/$t"
done

build_glib_networking() {
  if [ -e "$SYSROOT/usr/lib/gio/modules/libgioopenssl.a" ]; then
    echo "== glib-networking-2.80.0 (já instalado — pulando)"
    return 0
  fi
  # glib-networking SÓ nos interessa pela lib ESTÁTICA (libgioopenssl.a);
  # o módulo COMPARTILHADO (libgioopenssl.so) não linka aqui: as .a do
  # Alpine (ex.: libblkid.a) não são -fPIC e o link .so falha com
  # TEXTREL ("relocation R_X86_64_PC32 ... can not be used when making
  # a shared object"). O .so nunca é instalado (install: build_shared
  # = false com default_library=static) nem usado em runtime estático,
  # então: setup normal, build SÓ do alvo estático (o ninja não linka
  # o .so p/ arquivar a .a) e install manual (.a + .pc escrito à mão).
  echo "== glib-networking-2.80.0 (só lib estática)"
  rm -rf "$WK_BUILD/glib-networking-build"
  meson setup "$WK_BUILD/glib-networking-build" "$WK_SRC/glib-networking-2.80.0" \
    --cross-file="$MESON_CROSS" --prefix=/usr --libdir=lib \
    --default-library=static --buildtype=release \
    -Dgnutls=disabled -Dopenssl=enabled -Dlibproxy=disabled -Dgnome_proxy=disabled \
    > "$WK_BUILD/glib-networking-build-setup.log" 2>&1 \
    || { tail -30 "$WK_BUILD/glib-networking-build-setup.log"; echo "ERRO setup glib-networking"; exit 1; }
  ninja -C "$WK_BUILD/glib-networking-build" tls/openssl/libgioopenssl.a \
    > "$WK_BUILD/glib-networking-build-build.log" 2>&1 \
    || { tail -30 "$WK_BUILD/glib-networking-build-build.log"; echo "ERRO build glib-networking"; exit 1; }
  mkdir -p "$SYSROOT/usr/lib/gio/modules"
  cp "$WK_BUILD/glib-networking-build/tls/openssl/libgioopenssl.a" \
     "$SYSROOT/usr/lib/gio/modules/"
  cat > "$SYSROOT/usr/lib/pkgconfig/gioopenssl.pc" <<EOF
prefix=/usr
exec_prefix=\${prefix}
libdir=\${prefix}/lib
includedir=\${prefix}/include
Name: gioopenssl
Description: GIO TLS backend (OpenSSL) for ORRA — static only
Version: 2.80.0
Requires: gio-2.0 gobject-2.0
Requires.private: libssl libcrypto
Libs: -L\${libdir}/gio/modules -lgioopenssl
Libs.private: -lssl -lcrypto
Cflags: -I\${includedir}
EOF
  echo "glib-networking-2.80.0 OK (estática)"
}
build_glib_networking
build_libpsl() {
  # libpsl da fonte, SEM -flto: a .a do Alpine (0.21.5) tem membros LTO
  # (mesma causa do brotli — ld do toolchain sem plugin) e o link do
  # libsoup falhava com psl_registrable_domain/psl_is_public_suffix2
  # indefinidos. builtin=true (padrão) embute a lista PSL na lib —
  # sem arquivo /usr/share/publicsuffix no initramfs.
  if [ -f "$WK_BUILD/libpsl-done" ]; then
    echo "== libpsl-0.21.5 (já instalado da fonte — pulando)"
    return 0
  fi
  echo "== libpsl-0.21.5 (fonte, sem LTO)"
  [ -d "$WK_SRC/libpsl-0.21.5" ] || {
    dl https://github.com/rockdaboot/libpsl/releases/download/0.21.5/libpsl-0.21.5.tar.gz libpsl-0.21.5.tar.gz
    tar --no-same-owner -xzf "$WK_DL/libpsl-0.21.5.tar.gz" -C "$WK_SRC"
  }
  rm -rf "$WK_BUILD/libpsl-build"
  meson setup "$WK_BUILD/libpsl-build" "$WK_SRC/libpsl-0.21.5" \
    --cross-file="$MESON_CROSS" --prefix=/usr --libdir=lib \
    --default-library=static --buildtype=release \
    -Druntime=libidn2 -Dbuiltin=true -Dtests=false -Ddocs=false \
    > "$WK_BUILD/libpsl-build-setup.log" 2>&1 \
    || { tail -20 "$WK_BUILD/libpsl-build-setup.log"; echo "ERRO setup libpsl"; exit 1; }
  ninja -C "$WK_BUILD/libpsl-build" > "$WK_BUILD/libpsl-build-build.log" 2>&1 \
    || { tail -20 "$WK_BUILD/libpsl-build-build.log"; echo "ERRO build libpsl"; exit 1; }
  DESTDIR="$SYSROOT" ninja -C "$WK_BUILD/libpsl-build" install > "$WK_BUILD/libpsl-build-install.log" 2>&1 \
    || { tail -20 "$WK_BUILD/libpsl-build-install.log"; echo "ERRO install libpsl"; exit 1; }
  touch "$WK_BUILD/libpsl-done"
  echo "libpsl-0.21.5 OK"
}
build_libpsl
build_brotli() {
  # Brotli da fonte, SEM -flto: as .a do Alpine (1.1.0) são objetos LTO
  # e o ld do toolchain musl foi compilado sem suporte a plugin
  # ("Dynamic loading not supported") — qualquer link que precise de
  # um membro LTO falha com "plugin needed to handle lto object".
  # Substitui as .a do Alpine no sysroot (mesma versão 1.1.0).
  if [ -f "$WK_BUILD/brotli-done" ]; then
    echo "== brotli-1.1.0 (já instalado da fonte — pulando)"
    return 0
  fi
  echo "== brotli-1.1.0 (fonte, sem LTO)"
  [ -d "$WK_SRC/brotli-1.1.0" ] || {
    dl https://github.com/google/brotli/archive/refs/tags/v1.1.0.tar.gz brotli-1.1.0.tar.gz
    tar --no-same-owner -xzf "$WK_DL/brotli-1.1.0.tar.gz" -C "$WK_SRC"
  }
  mk_cmake_toolchain
  rm -rf "$WK_BUILD/brotli-build"
  cmake -S "$WK_SRC/brotli-1.1.0" -B "$WK_BUILD/brotli-build" \
    -DCMAKE_TOOLCHAIN_FILE="$WK/toolchain-musl.cmake" \
    -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_SHARED_LIBS=OFF \
    -DBROTLI_BUILD_TOOLS=OFF -DBROTLI_BUILD_TESTS=OFF \
    > "$WK_BUILD/brotli-build.log" 2>&1 \
    || { tail -20 "$WK_BUILD/brotli-build.log"; echo "ERRO cmake brotli"; exit 1; }
  cmake --build "$WK_BUILD/brotli-build" -j2 >> "$WK_BUILD/brotli-build.log" 2>&1 \
    || { tail -20 "$WK_BUILD/brotli-build.log"; echo "ERRO build brotli"; exit 1; }
  DESTDIR="$SYSROOT" cmake --install "$WK_BUILD/brotli-build" >> "$WK_BUILD/brotli-build.log" 2>&1 \
    || { tail -20 "$WK_BUILD/brotli-build.log"; echo "ERRO install brotli"; exit 1; }
  touch "$WK_BUILD/brotli-done"
  echo "brotli-1.1.0 OK"
}
build_brotli
build_meson libsoup-3.4.4 libsoup-build usr/lib/libsoup-3.0.a \
  -Dintrospection=disabled -Ddocs=disabled -Dtests=false -Dtls_check=false \
  -Dgssapi=disabled -Dntlm=disabled -Dsysprof=disabled -Dvapi=disabled \
  -Dbrotli=enabled -Dautobahn=disabled -Dpkcs11_tests=disabled

find "$SYSROOT/usr/lib" -name '*.la' -delete
ls "$SYSROOT/usr/lib/" | grep -iE 'epoxy|^libatk|gdk_pixbuf|gioopenssl|soup-3'
ls "$SYSROOT/usr/lib/pkgconfig/" | grep -iE 'epoxy|atk|gdk-pixbuf|soup-3'
echo OK-03-meson-libs
