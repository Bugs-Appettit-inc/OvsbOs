# Makefile - Surf p/ o ORRA (WebKitGTK + GTK3, API 4.1).
# Uso: make [-C userland/surf] [SURF_GTK4=1]
# Saida: userland/build/surf (binario estatico musl, base 0x34E00000).
#
# Caminho padrao: GTK3 + webkit2gtk-4.1 — o caminho da Lia (WebKitGTK
# 2.42.x, GTK3, API 4.1; o 2.46.6 desta copia expoe a mesma API 4.1
# com USE_GTK4=OFF). SURF_GTK4=1 troca p/ GTK4 + webkitgtk-6.0.
#
# Chamado pelo userland/Makefile (condicional SURFAPP, so quando o
# .pc webkit2gtk-4.1 existe no sysroot). Sem as libs, o `make` falha
# com erro claro no alvo `check` — e o `make -C userland` pula o
# surf em silencio (mesmo padrao do egl-test/XCLIENTS).
#
# Mesmo molde dos outros apps X (gbx/web): g++ musl, -static -no-pie,
# -Ttext-segment, -u p/ os simbolos fracos de pthread do Mesa (o
# WebKit linka EGL/GLES; ver o comentario do egl-test no Makefile).
KIT_ROOT := $(abspath ../..)
SYSROOT := $(KIT_ROOT)/xorg-build/sysroot
SYSROOT_LIB := $(SYSROOT)/usr/lib
MUSL_CXX := /home/hatch/workspace/toolchains/x86_64-linux-musl-native/bin/g++
PKG_CONFIG := $(KIT_ROOT)/xorg-build/pkg-config-static
export PKG_CONFIG_LIBDIR := $(SYSROOT)/usr/lib/pkgconfig
# Re-enraizamento dos .pc: os .pc do sysroot tem prefix=/usr ou
# /usr/local (caminhos do HOST) — o pkg-config re-enraiza todos os
# -I/-L absolutos p/ $(SYSROOT). Sem isso o gtk/gtk.h nao e achado
# (o -I/usr/include/gtk-3.0 do .pc nao existe no host). Os .pc do
# WebKit mantem prefix=/usr/local de proposito (ver
# tools/webkit-build/install-sysroot.py) — nao reescrever p/ um
# caminho absoluto no sysroot, senao o re-enraizamento duplica.
export PKG_CONFIG_SYSROOT_DIR := $(SYSROOT)

OUT := ../build/surf
# Base 0x34E00000: a antiga (0x36400000) colidia com o xsession. Slot
# livre na grade de 2 MB (lockd 0x34C00000, FvwmPager 0x35000000), com
# 178 MB ate o teto do loader (0x40000000, ver
# kernel/src/compat/linux/elf.rs) p/ o binario estatico do WebKit
# (ordem de 100 MB+). Cada processo tem seu address space, entao a
# base so precisa caber no espaco do proprio processo.
BASE := 0x34E00000

ifeq ($(SURF_GTK4),1)
PKGS := webkitgtk-6.0 gtk4
DEFS :=
else
PKGS := webkit2gtk-4.1 gtk+-3.0
DEFS := -DSURF_GTK3
endif

CFLAGS := -Os -fno-stack-protector -fno-pie $(DEFS) \
	-I$(SYSROOT)/usr/include
LDFLAGS := -static -no-pie -Os -fno-stack-protector -fno-pie \
	-Wl,-Ttext-segment=$(BASE) -Wl,--build-id=sha1 \
	-Wl,--gc-sections -Wl,--allow-multiple-definition \
	-Wl,-u,pthread_mutexattr_init -Wl,-u,pthread_mutexattr_settype \
	-Wl,-u,pthread_mutexattr_destroy
# --gc-sections: igual ao link do MiniBrowser — sem ele, membros de
# .a puxados (ex.: UnifiedSource do PlatformMediaSessionManager)
# exigem simbolos da classe base PlatformMediaSession, cujo .cpp
# nao foi compilado neste build (VIDEO=OFF); com --gc-sections as
# secoes nao referenciadas sao descartadas e as refs somem junto.
# --allow-multiple-definition: o xdgmime do WebKit (_caches,
# _xdg_binary_or_text_fallback) colide com o da libgio-2.0.a
# (mesmo caso do linkfix4 do MiniBrowser).

.PHONY: all check clean
all: check $(OUT)

check:
	@$(PKG_CONFIG) --exists $(PKGS) || { \
		echo "surf: falta $(PKGS) no sysroot — WebKitGTK/GTK ainda nao foram portados (ver tools/webkit-build/integrate-libs.sh)"; \
		exit 1; }

$(OUT): surf.c
	@mkdir -p $(dir $@)
	$(MUSL_CXX) $(CFLAGS) $(LDFLAGS) -o $@ surf.c \
		$$($(PKG_CONFIG) --cflags $(PKGS)) \
		-Wl,--start-group \
		$$($(PKG_CONFIG) --libs $(PKGS)) \
		-Wl,--end-group -lm -lpthread

clean:
	rm -f $(OUT)
