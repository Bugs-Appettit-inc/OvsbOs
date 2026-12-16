# OvsbOS ORRA - Makefile do userland (Fase 5-6).
#
# Cada programa e um ELF64 estatico, -nostdlib, -no-pie, com entry
# `_start` e base propria (-Ttext), para o carregador ELF do kernel
# (src/compat/linux/elf.rs) carregar os segmentos PT_LOAD no p_vaddr.
# A saida vai para userland/build/ e o kernel os embute no initramfs
# (src/kernel/initramfs.rs, via include_bytes!).
#
# O servidor X e o WM/terminal (Fase 6) sao compilados aqui tambem.

BUILD_DIR := build
CC := gcc
CFLAGS := -nostdlib -static -no-pie -Os -fno-stack-protector \
          -fno-pie -mno-red-zone -fno-builtin -Wall -Wextra -Wno-unused-parameter \
          -Wl,--build-id=none
LDFLAGS := -T link.ld

# (binario, fonte, base)
PROGS := shell.elf hello.elf linux-hello.elf linux-tls-test.elf epoll-test.elf drm-test.elf addrtest.elf printargv.elf forktest.elf exectest.elf stattest.elf segvtest.elf hog.elf memstress.elf jobctl.elf blktest.elf ext2test.elf mkfs.ext2.elf ovsb-install.elf partprobe.elf tmpfstest.elf nettest.elf dnstest.elf sndtest.elf usbtest.elf dup2test.elf init.elf xstart.elf xdm-server.elf inittest.elf killtest.elf proctest.elf man.elf toolstest.elf cleanisotest.elf splash.elf splashtest.elf fbowner.elf temp.elf javatest.elf i915test.elf

# egl-test no `all`: ele nao estava em nenhum alvo padrao — so era
# compilado sob pedido explicito. Com isso, uma edicao no egl-test.c
# nao chegava na ISO e o binario ficava velho em silencio (mesma
# classe de bug do Xfbdev no item 5). Visto no item 7: o egl-test de
# 2026-12-05 rodou com o kernel novo (mmap com base de pagina) e o
# triangulo saiu deslocado 154 px, porque o binario velho nao somava
# o offset do smem_start.
# Mas o egl-test só entra no `all` quando a árvore xorg-build (Mesa +
# sysroot, 2,1 GB, fora do git) existe no checkout. Sem ela (checkout
# limpo / CI), o `make` quebrava em `xf86drm.h: No such file or
# directory` — foi o que matou a build da v0.1.4. O binário velho,
# versionado em build/egl-test, continua sendo embutido no initramfs;
# com a árvore presente (dev local), o egl-test é recompilado fresco.
ifneq ($(wildcard ../xorg-build/sysroot/usr/include/xf86drm.h),)
EGL_TEST := $(BUILD_DIR)/egl-test
else
EGL_TEST :=
$(info Aviso: xorg-build ausente — egl-test nao sera recompilado)
endif
ifneq ($(wildcard ../xorg-build/sysroot/usr/lib/libX11.a),)
XCLIENTS := $(BUILD_DIR)/gbx $(BUILD_DIR)/fm $(BUILD_DIR)/imgview $(BUILD_DIR)/web $(BUILD_DIR)/vidplay $(BUILD_DIR)/display-settings
# Servicos D-Bus com X (Fase 8 item 31): notifyd e lockd sao clientes
# X (libX11) — mesmo condicional. Bases 0x34A00000 e 0x34C00000.
DBUSXAPPS := $(BUILD_DIR)/notifyd $(BUILD_DIR)/lockd
# Tela de login grafica (Fase 8 item 23): cliente X (libX11) como o
# lockd. Base 0x36200000 (0x36000000 e o egl-test).
LOGIN23APPS := $(BUILD_DIR)/xlogin
else
XCLIENTS :=
DBUSXAPPS :=
LOGIN23APPS :=
$(info Aviso: xorg-build ausente — gbx nao sera recompilado)
endif
# Surf (navegador grafico, item 20/WebKitGTK): so entra no `all`
# quando o WebKitGTK (API 4.1, GTK3) estiver no sysroot — i.e. depois
# do merge das libs da Lia (ver tools/webkit-build/integrate-libs.sh).
# Mesmo padrao do egl-test/XCLIENTS: sem as libs (checkout limpo /
# CI) o `all` nao quebra, o surf so nao e recompilado — e o menu do
# fvwm esconde a entrada via `Test (x surf)`. Base 0x34E00000: livre
# (lockd 0x34C00000, FvwmPager 0x35000000), com 178 MB ate o teto do
# loader (0x40000000, ver kernel/src/compat/linux/elf.rs) p/ o
# binario estatico do WebKit (ordem de 100 MB+). A base antiga
# (0x36400000) colidia com o xsession.
# NOTA: o binario do surf (~161 MB) NAO vai p/ o initramfs — o
# GitHub rejeita arquivo acima de 100 MB no push. Ele e os dois
# processos WebKit vao no disco ext2 (/home); ver
# kernel/src/kernel/initramfs.rs e tests/dbg-wk-surf.py.
ifneq ($(wildcard ../xorg-build/sysroot/usr/lib/pkgconfig/webkit2gtk-4.1.pc),)
SURFAPP := $(BUILD_DIR)/surf
else
SURFAPP :=
$(info Aviso: WebKitGTK ausente — surf nao sera recompilado)
endif
# Geany (editor grafico leve, GTK3 + Scintilla embutido, item "Editor
# de texto" do Kickoff/dock): so entra no `all` quando a arvore de
# fontes existe em ../geany-port/geany-2.1 (fora do git, como o
# xorg-build — ver userland/geany/Makefile). Sem ela (checkout limpo
# / CI) o `all` nao quebra: o binario versionado em build/geany e os
# dados em geany-data/ continuam sendo embutidos no initramfs.
# Base 0x37000000 (livre: display-settings 0x36E00000 e o ultimo),
# com 144 MB ate o teto do loader (0x40000000). Binario estatico
# musl, ~39 MB stripped — cabe no initramfs (diferente do surf).
ifneq ($(wildcard ../geany-port/geany-2.1/configure),)
GEANYAPP := $(BUILD_DIR)/geany
else
GEANYAPP :=
$(info Aviso: geany-port ausente — geany nao sera recompilado)
endif
# Apps musl sem X (wavplay, appstest): so entram no `all` quando o
# toolchain musl existe (mesmo padrao do XCLIENTS/egl-test — sem ele,
# checkout limpo/CI, os binarios velhos versionados em build/
# continuam sendo embutidos no initramfs).
ifneq ($(wildcard /home/hatch/workspace/toolchains/x86_64-linux-musl-native/bin/g++),)
MUSLAPPS := $(BUILD_DIR)/wavplay $(BUILD_DIR)/appstest
# Teste de dlopen de .so de plugin (MATE Etapa 1, docs/mate-no-ovsb.md
# §6): dltest (loader PIE dinamico) + libdlplug.so (plugin). Mesmo
# condicional musl — sem o toolchain, os binarios velhos versionados
# em build/ continuam sendo embutidos. Dinamicos (PIE/.so): o loader
# os coloca nos slots de ET_DYN, sem base fixa (-Ttext-segment).
DLAPPS := $(BUILD_DIR)/dltest $(BUILD_DIR)/libdlplug.so
# Apps de login/senha/sudo (Fase 8 item 30): mesmo condicional —
# sem o toolchain musl, os binarios velhos versionados em build/
# continuam sendo embutidos. Bases 0x33400000-0x34000000.
LOGAPPS := $(BUILD_DIR)/login $(BUILD_DIR)/getty $(BUILD_DIR)/su \
	$(BUILD_DIR)/sudo $(BUILD_DIR)/passwd $(BUILD_DIR)/logintest
# Apps do D-Bus (Fase 8 item 31): daemon do barramento + teste
# headless. Mesmo condicional musl. Bases 0x34200000-0x34400000
# (0x34000000 e o logintest; 0x35000000 e o FvwmPager).
DBUSAPPS := $(BUILD_DIR)/dbus-daemon $(BUILD_DIR)/dbustest \
	$(BUILD_DIR)/dbus-send $(BUILD_DIR)/settingsd \
	$(BUILD_DIR)/display-set $(BUILD_DIR)/displaytest
# Apps de audio (Fase 8 item 33): daemon mixer + CLI + teste.
# Mesmo condicional musl (a biblioteca audio-lite e musl). Bases
# 0x35200000-0x35600000 (0x35000000 e o FvwmPager; 0x36000000 e o
# egl-test). O wavplay (MUSLAPPS) tambem usa a audio-lite.
AUDIOAPPS := $(BUILD_DIR)/audiod $(BUILD_DIR)/mixer $(BUILD_DIR)/audiotest
# Apps do gerenciador de pacotes (Fase 8 item 22): curl (download
# HTTP) + pkg (instalar/remover/listar) + pkgtest (teste de ponta a
# ponta). Compartilham o cliente HTTP (apps/http_get.h) + o resolver
# real (apps/dns_resolve.h). Bases 0x35800000-0x35C00000 (0x35E00000
# e o ola-pkg, 0x36000000 e o egl-test).
PKGAPPS := $(BUILD_DIR)/curl $(BUILD_DIR)/pkg $(BUILD_DIR)/pkgtest
# Apps multiusuario (Fase 8 item 23): xsession (sessao grafica do
# usuario) + multitest (teste do item) + who (quem esta logado).
# Mesmo condicional musl. Bases 0x36400000-0x36800000 (0x36200000 e
# o xlogin, no condicional do libX11; 0x36000000 e o egl-test).
SESSAPPS := $(BUILD_DIR)/xsession $(BUILD_DIR)/multitest $(BUILD_DIR)/who
# Teste de seguranca (Fase 8 item 34): sectest (capabilities,
# namespaces, seccomp). Mesmo condicional musl. Base 0x36A00000
# (livre: who 0x36800000).
SECAPPS := $(BUILD_DIR)/sectest
# ola-pkg: programa de exemplo do pacote `ola` — payload do
# .orra, NAO vai p/ o initramfs (nao e /bin); o harness o empacota
# com tools/mkpkg.py. Base 0x35E00000.
PKGSAMPLE := $(BUILD_DIR)/ola-pkg
else
MUSLAPPS :=
LOGAPPS :=
DBUSAPPS :=
AUDIOAPPS :=
PKGAPPS :=
SESSAPPS :=
SECAPPS :=
PKGSAMPLE :=
DLAPPS :=
$(info Aviso: toolchain musl ausente — wavplay/appstest nao serao recompilados)
endif
all: $(PROGS:%=$(BUILD_DIR)/%) $(BUILD_DIR)/busybox x11 $(EGL_TEST) $(XCLIENTS) $(MUSLAPPS) $(LOGAPPS) $(DBUSAPPS) $(DBUSXAPPS) $(AUDIOAPPS) $(PKGAPPS) $(PKGSAMPLE) $(LOGIN23APPS) $(SESSAPPS) $(SECAPPS) $(SURFAPP) $(GEANYAPP) $(DLAPPS)

# gbx (Fase 6 do roadmap, item 35): emulador Game Boy como cliente X
# (janela 640x576, XPutImage) — o /bin/gb em tela cheia no fb0 virou
# fallback/teste sem X. Cliente X com libX11 estatica, como o xinfo.
# Base 0x32800000 — livre (xkeypty 0x32600000, egl-test 0x36000000).
# So entra no `all` quando o sysroot do xorg-build existe (mesma
# condicao do egl-test): sem ele (checkout limpo / CI) o binario
# velho, versionado em build/gbx, continua sendo embutido.
$(BUILD_DIR)/gbx: gameboy/gbx.c gameboy/peanut_gb.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x32800000 -Wl,--build-id=sha1 \
		-o $@ gameboy/gbx.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# Surf (navegador grafico, item 20/WebKitGTK): delega p/ o Makefile
# proprio (userland/surf/Makefile, modo GTK3/API 4.1 — o caminho da
# Lia; GTK4 so com SURF_GTK4=1). A regra so vale quando o .pc 4.1
# existe (condicional SURFAPP acima) — sem ele o `all` nem pede o
# alvo. O `check` do Makefile do surf falha com erro claro se as libs
# sumirem no meio do caminho. Base 0x34E00000 (ver SURFAPP acima).
$(BUILD_DIR)/surf: surf/surf.c surf/Makefile
	$(MAKE) -C surf

# Geany (editor grafico leve, GTK3): delega p/ o Makefile proprio
# (userland/geany/Makefile), que roda o build autotools com o
# toolchain musl e deixa o binario em build/geany + os dados em
# geany-data/. A regra so vale quando a arvore de fontes existe
# (condicional GEANYAPP acima). Base 0x37000000 (ver GEANYAPP acima).
$(BUILD_DIR)/geany: geany/Makefile
	$(MAKE) -C geany

# Apps do item 20 (Fase 7): clientes X musl+libX11, mesmo molde do
# gbx (texto com a fonte bitmap propria em apps/font16.h, via
# apps/xapp.h). Bases livres na faixa 0x32000000-0x32F00000.
$(BUILD_DIR)/fm: apps/fm.c apps/xapp.h apps/font16.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x32200000 -Wl,--build-id=sha1 \
		-o $@ apps/fm.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

$(BUILD_DIR)/imgview: apps/imgview.c apps/xapp.h apps/font16.h wallpaper/stb_image.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I. -I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x32400000 -Wl,--build-id=sha1 \
		-o $@ apps/imgview.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

$(BUILD_DIR)/web: apps/web.c apps/xapp.h apps/font16.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x32A00000 -Wl,--build-id=sha1 \
		-o $@ apps/web.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

$(BUILD_DIR)/vidplay: apps/vidplay.c apps/xapp.h apps/font16.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x32C00000 -Wl,--build-id=sha1 \
		-o $@ apps/vidplay.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# display-settings (janela de configuracoes do display, Fase 9 item
# 39): cliente X musl+libX11, mesmo molde do vidplay (xapp.h). Delega
# a aplicacao ao display-set. Base 0x36E00000 (livre).
$(BUILD_DIR)/display-settings: apps/display-settings.c apps/xapp.h apps/font16.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x36E00000 -Wl,--build-id=sha1 \
		-o $@ apps/display-settings.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# wavplay (player WAV) e appstest (teste headless dos apps): musl
# estaticos sem X, mesmo molde do musljob. Bases 0x33200000 e
# 0x32E00000 (livres). O wavplay toca via audiod (audio-lite) com
# fallback p/ o /dev/dsp direto sem o daemon (item 33).
$(BUILD_DIR)/wavplay: apps/wavplay.c audio/audio-lite.c audio/audio-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x33200000 -Wl,--build-id=sha1 \
		-o $@ apps/wavplay.c audio/audio-lite.c

$(BUILD_DIR)/appstest: apps/appstest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x32E00000 -Wl,--build-id=sha1 \
		-o $@ apps/appstest.c

# dlopen de plugin (MATE Etapa 1): loader + .so, dinamicos musl (PIE
# + shared, sem -static). O dltest precisa do ld-musl em runtime
# (/lib/ld-musl-x86_64.so.1, ja no initramfs) e a .so vai p/ /lib.
$(BUILD_DIR)/dltest: dltest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -pie -Os -fno-stack-protector \
		-Wl,--build-id=sha1 -o $@ dltest.c -ldl

$(BUILD_DIR)/libdlplug.so: dlplug.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -fPIC -shared -Os -fno-stack-protector \
		-Wl,--build-id=sha1 -o $@ dlplug.c

# Apps de login/senha/sudo (Fase 8 item 30): musl estaticos sem X,
# mesmo molde do wavplay/appstest. logincommon.h e o header
# compartilhado (parse de passwd/shadow, overlay, sudoers, crypt).
# Bases: login 0x33400000, getty 0x33600000, su 0x33800000,
# sudo 0x33A00000, passwd 0x33C00000, logintest 0x34000000.
$(BUILD_DIR)/login: apps/login.c apps/logincommon.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x33400000 -Wl,--build-id=sha1 \
		-o $@ apps/login.c

$(BUILD_DIR)/getty: apps/getty.c apps/logincommon.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x33600000 -Wl,--build-id=sha1 \
		-o $@ apps/getty.c

$(BUILD_DIR)/su: apps/su.c apps/logincommon.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x33800000 -Wl,--build-id=sha1 \
		-o $@ apps/su.c

$(BUILD_DIR)/sudo: apps/sudo.c apps/logincommon.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x33A00000 -Wl,--build-id=sha1 \
		-o $@ apps/sudo.c

$(BUILD_DIR)/passwd: apps/passwd.c apps/logincommon.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x33C00000 -Wl,--build-id=sha1 \
		-o $@ apps/passwd.c

$(BUILD_DIR)/logintest: apps/logintest.c apps/logincommon.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x34000000 -Wl,--build-id=sha1 \
		-o $@ apps/logintest.c

# Apps do D-Bus (Fase 8 item 31): daemon do barramento de sessao +
# teste headless. Compartilham a biblioteca dbus-lite (dbus/).
# Bases: dbus-daemon 0x34200000, dbustest 0x34400000.
$(BUILD_DIR)/dbus-daemon: apps/dbus-daemon.c dbus/dbus-lite.c dbus/dbus-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x34200000 -Wl,--build-id=sha1 \
		-o $@ apps/dbus-daemon.c dbus/dbus-lite.c

$(BUILD_DIR)/dbustest: apps/dbustest.c dbus/dbus-lite.c dbus/dbus-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x34400000 -Wl,--build-id=sha1 \
		-o $@ apps/dbustest.c dbus/dbus-lite.c

# dbus-send (cliente de linha de comando) e settingsd (servico de
# configuracoes, sem X). Bases 0x34600000 e 0x34800000.
$(BUILD_DIR)/dbus-send: apps/dbus-send.c dbus/dbus-lite.c dbus/dbus-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x34600000 -Wl,--build-id=sha1 \
		-o $@ apps/dbus-send.c dbus/dbus-lite.c

$(BUILD_DIR)/settingsd: apps/settingsd.c dbus/dbus-lite.c dbus/dbus-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x34800000 -Wl,--build-id=sha1 \
		-o $@ apps/settingsd.c dbus/dbus-lite.c

# display-set (CLI do seletor de resolucao, Fase 9 item 39) e
# displaytest (teste headless do item): musl + dbus-lite, como o
# dbus-send/settingsd. Bases 0x36A00000 e 0x36C00000 (livres:
# 0x36800000 e o who; 0x36E00000 e o display-settings).
$(BUILD_DIR)/display-set: apps/display-set.c dbus/dbus-lite.c dbus/dbus-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x36A00000 -Wl,--build-id=sha1 \
		-o $@ apps/display-set.c dbus/dbus-lite.c

$(BUILD_DIR)/displaytest: apps/displaytest.c dbus/dbus-lite.c dbus/dbus-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x36C00000 -Wl,--build-id=sha1 \
		-o $@ apps/displaytest.c dbus/dbus-lite.c

# notifyd (servico de notificacoes, cliente X) e lockd (bloqueador
# de tela, cliente X): mesmo molde dos apps X do item 20 (libX11
# estatica + fonte bitmap propria). Bases 0x34A00000 e 0x34C00000.
$(BUILD_DIR)/notifyd: apps/notifyd.c apps/xapp.h apps/font16.h dbus/dbus-lite.c dbus/dbus-lite.h wallpaper/stb_image.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x34A00000 -Wl,--build-id=sha1 \
		-o $@ apps/notifyd.c dbus/dbus-lite.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

$(BUILD_DIR)/lockd: apps/lockd.c apps/xapp.h apps/font16.h apps/logincommon.h dbus/dbus-lite.c dbus/dbus-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x34C00000 -Wl,--build-id=sha1 \
		-o $@ apps/lockd.c dbus/dbus-lite.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# xlogin (tela de login grafica, Fase 8 item 23): cliente X como o
# lockd (libX11 estatica + fonte bitmap propria) + logincommon.h
# (senha) + utmp.h (registro da sessao). Base 0x36200000.
$(BUILD_DIR)/xlogin: apps/xlogin.c apps/xapp.h apps/font16.h apps/logincommon.h apps/utmp.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x36200000 -Wl,--build-id=sha1 \
		-o $@ apps/xlogin.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# Apps de audio (Fase 8 item 33): daemon mixer + CLI + teste.
# Compartilham a biblioteca audio-lite (audio/). Bases: audiod
# 0x35200000, mixer 0x35400000, audiotest 0x35600000.
$(BUILD_DIR)/audiod: apps/audiod.c audio/audio-lite.c audio/audio-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x35200000 -Wl,--build-id=sha1 \
		-o $@ apps/audiod.c audio/audio-lite.c

$(BUILD_DIR)/mixer: apps/mixer.c audio/audio-lite.c audio/audio-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x35400000 -Wl,--build-id=sha1 \
		-o $@ apps/mixer.c audio/audio-lite.c

$(BUILD_DIR)/audiotest: apps/audiotest.c audio/audio-lite.c audio/audio-lite.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x35600000 -Wl,--build-id=sha1 \
		-o $@ apps/audiotest.c audio/audio-lite.c

# Apps do gerenciador de pacotes (Fase 8 item 22): curl (download
# HTTP estilo curl) + pkg (instalar/remover/listar/buscar) + pkgtest
# (teste de ponta a ponta contra o repo do harness). Compartilham o
# cliente HTTP em streaming (apps/http_get.h) + o resolver real
# (apps/dns_resolve.h). Bases: curl 0x35800000, pkg 0x35A00000,
# pkgtest 0x35C00000.
$(BUILD_DIR)/curl: apps/curl.c apps/http_get.h apps/dns_resolve.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x35800000 -Wl,--build-id=sha1 \
		-o $@ apps/curl.c

$(BUILD_DIR)/pkg: apps/pkg.c apps/http_get.h apps/dns_resolve.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x35A00000 -Wl,--build-id=sha1 \
		-o $@ apps/pkg.c

$(BUILD_DIR)/pkgtest: apps/pkgtest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x35C00000 -Wl,--build-id=sha1 \
		-o $@ apps/pkgtest.c

# ola-pkg: programa de exemplo do pacote `ola` — payload do
# .orra (vai p/ /home/bin/ola via `pkg install ola`), NAO e um
# programa do /bin. Base 0x35E00000.
$(BUILD_DIR)/ola-pkg: pkg/ola.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x35E00000 -Wl,--build-id=sha1 \
		-o $@ pkg/ola.c

# Apps multiusuario (Fase 8 item 23): xsession (sessao grafica do
# usuario, musl sem X) + multitest (teste do item, com utmp.h) +
# who (le o utmp). Bases: xsession 0x36400000, multitest
# 0x36600000, who 0x36800000.
$(BUILD_DIR)/xsession: apps/xsession.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x36400000 -Wl,--build-id=sha1 \
		-o $@ apps/xsession.c

$(BUILD_DIR)/multitest: apps/multitest.c apps/utmp.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x36600000 -Wl,--build-id=sha1 \
		-o $@ apps/multitest.c

$(BUILD_DIR)/who: apps/who.c apps/utmp.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x36800000 -Wl,--build-id=sha1 \
		-o $@ apps/who.c

# Teste de seguranca (Fase 8 item 34): sectest (capabilities,
# namespaces UTS/mount, seccomp). Base 0x36A00000. O mesmo binario
# vai p/ o initramfs tambem como /bin/sectest-suid (04755, ver
# initramfs_file_mode) — p/ o teste no_new_privs x setuid.
$(BUILD_DIR)/sectest: apps/sectest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x36A00000 -Wl,--build-id=sha1 \
		-o $@ apps/sectest.c

# BusyBox: binario estatico musl baixado (userland/busybox/busybox,
# ver docs/userland/busybox.md) — copiado para build/ e embutido no
# initramfs como /bin/busybox. Nao e compilado aqui.
$(BUILD_DIR)/busybox: busybox/busybox
	@mkdir -p $(BUILD_DIR)
	cp busybox/busybox $@
	chmod +x $@

$(BUILD_DIR)/shell.elf: shell/main.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03000000 $(LDFLAGS) -o $@ shell/main.c

$(BUILD_DIR)/hello.elf: hello.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02100000 $(LDFLAGS) -o $@ hello.c

$(BUILD_DIR)/linux-hello.elf: linux-hello.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02500000 $(LDFLAGS) -o $@ linux-hello.c

$(BUILD_DIR)/linux-tls-test.elf: linux-tls-test.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02600000 $(LDFLAGS) -o $@ linux-tls-test.c

$(BUILD_DIR)/epoll-test.elf: epoll-test.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02700000 $(LDFLAGS) -o $@ epoll-test.c

$(BUILD_DIR)/drm-test.elf: drm-test.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02800000 $(LDFLAGS) -o $@ drm-test.c

# addrtest (Fase 1 do roadmap): isolamento de espacos de endereco
# (fork com escrita no mesmo VA + NULL-deref do filho). Base
# 0x02900000 — livre (drm-test usa 0x02800000, shell 0x03000000).
$(BUILD_DIR)/addrtest.elf: addrtest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02900000 $(LDFLAGS) -o $@ addrtest.c

# printargv (Fase 1 do roadmap): diagnostico do argv do execve.
# Base 0x02a00000 — livre.
$(BUILD_DIR)/printargv.elf: printargv.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02a00000 $(LDFLAGS) -o $@ printargv.c

# forktest (Fase 1 do roadmap): diagnostico do fork+execve (popen do
# Xfbdev/xkbcomp). Base 0x02b00000 — livre.
$(BUILD_DIR)/forktest.elf: forktest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02b00000 $(LDFLAGS) -o $@ forktest.c

# exectest (Fase 1 do roadmap): diagnostico do execve do egl-test
# (o ash diz "not found" sem chamar execve/execveat). Base 0x02c00000.
$(BUILD_DIR)/exectest.elf: exectest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02c00000 $(LDFLAGS) -o $@ exectest.c

# stattest (Fase 1 do roadmap, item 1b): diagnostico do "not found"
# do ash — isola stat/newfstatat/access/faccessat/openat/getdents64
# em /bin/egl-test e /bin/drm-test. Base 0x02d00000 — livre.
$(BUILD_DIR)/stattest.elf: stattest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02d00000 $(LDFLAGS) -o $@ stattest.c

# cleanisotest (Fase 9 do roadmap, item 36): verifica se a ISO tem
# (dev) ou nao tem (limpa) os programas de teste em /bin. A lista
# DEV_ONLY aqui tem que ser igual a de kernel/src/kernel/initramfs.rs.
# Base 0x36A00000 — livre (0x36400000 xsession, 0x36600000 multitest,
# 0x36800000 who).
$(BUILD_DIR)/cleanisotest.elf: cleanisotest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x36A00000 $(LDFLAGS) -o $@ cleanisotest.c

# segvtest (Fase 1 do roadmap, item 2): testa a entrega de SIGSEGV —
# instala um handler que imprime e sai com 42, depois da NULL-deref.
# Base 0x02e00000 — livre.
$(BUILD_DIR)/segvtest.elf: segvtest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02e00000 $(LDFLAGS) -o $@ segvtest.c

# hog (Fase 1 do roadmap, item 3): CPU hog p/ validar o escalonador
# preemptivo — loop apertado em Ring 3 (modo puro) ou loop de getpid()
# (modo "sys"). Base 0x02f00000 — livre (segvtest 0x02e00000, shell
# 0x03000000).
$(BUILD_DIR)/hog.elf: hog.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02f00000 $(LDFLAGS) -o $@ hog.c

# memstress (Fase 1 do roadmap, item 4): estresse de memoria — N
# filhos que crescem o brk, fazem mmap, desfazem e saem; valida o
# reaper e o fix do do_brk. Base 0x03100000 — livre (shell 0x03000000,
# egl-test 0x36000000).
$(BUILD_DIR)/memstress.elf: memstress.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03100000 $(LDFLAGS) -o $@ memstress.c

# dup2test (Fase 1 do roadmap, item 6): valida o dup2 (fd alto e
# alvos 0/1/2) e o EBADF p/ fd invalido. Base 0x03200000 — livre.
$(BUILD_DIR)/dup2test.elf: dup2test.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03200000 $(LDFLAGS) -o $@ dup2test.c

# init (Fase 6 do roadmap, item 28): PID 1 em userspace — sobe os
# servicos (shell + xstart), reinicia o que morre (trava de crash),
# reapa os orfaos (subreaper) e desliga/reinicia limpo. Base
# 0x03D00000 — livre.
$(BUILD_DIR)/init.elf: init.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03D00000 $(LDFLAGS) -o $@ init.c

# xstart (Fase 6 do roadmap, item 28): supervisor do desktop — sobe
# X + fvwm + st e fica vivo enquanto o X viver. Base 0x03E00000 — livre.
$(BUILD_DIR)/xstart.elf: xstart.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03E00000 $(LDFLAGS) -o $@ xstart.c

# xdm-server (Fase 8 item 23, porte do XDM): wrapper do servidor X —
# forka o Xfbdev com os args do Xservers (+ -auth do xdm),
# reivindica o display p/ o X (ioctl FB_CLAIM_DISPLAY) e espera o
# X morrer. Base 0x03C00000 — livre.
$(BUILD_DIR)/xdm-server.elf: xdm-server.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03C00000 $(LDFLAGS) -o $@ xdm-server.c

# fonttest (Fase 8 item 23, porte do XDM): diagnostico das fontes
# core do X — abre o display, imprime o font path (XGetFontPath),
# lista as fontes (XListFonts) e testa XLoadQueryFont p/ varios
# nomes (fixed, aliases 9x15/10x20, XLFDs). O greeter XDM nao
# conseguia carregar nenhuma fonte core (nem XLFD nem alias) e a
# caixa de login ficava invisivel; este programa diz o que o X
# realmente resolve. Base 0x36400000 — livre.
$(BUILD_DIR)/fonttest: fonttest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x36400000 -Wl,--build-id=sha1 \
		-o $@ fonttest.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# inittest (Fase 6 do roadmap, item 28): teste do init — PID 1
# existe + danca do orfao (re-parent p/ o init). Base 0x03F00000 — livre.
$(BUILD_DIR)/inittest.elf: inittest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03F00000 $(LDFLAGS) -o $@ inittest.c

# splash (Fase 9 do roadmap, item 37): tela de boot — logo OvsbOS,
# modulos carregando (via /tmp/splash.progress, escrito pelo init),
# barra de progresso; sai sozinho quando o desktop sobe. Base
# 0x36A00000 — livre (0x36800000 e o ultimo usado, xlogin e 0x36200000).
$(BUILD_DIR)/splash.elf: splash.c shell/font8x8.h link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x36A00000 $(LDFLAGS) -o $@ splash.c

# splashtest (Fase 9 do roadmap, item 37): teste da tela de boot —
# confere o que o splash deixou (/tmp/splash.progress com 5/5 ok,
# /tmp/splash.done ok, /tmp/.desktop-up) e escreve o resultado em
# /home/splashtest-result.txt. Base 0x36C00000 — livre.
$(BUILD_DIR)/splashtest.elf: splashtest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x36C00000 $(LDFLAGS) -o $@ splashtest.c

# killtest (Fase 6 do roadmap, item 28): diagnostico da entrega de
# sinal ao PID 1 — kill(1, 15) direto e imprime o retorno. Base
# 0x03600000 — livre (0x04000000 e a stack de usuario, nao pode).
$(BUILD_DIR)/killtest.elf: killtest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03600000 $(LDFLAGS) -o $@ killtest.c

# jobctl (Fase 2 do roadmap, item 10): diagnostico do controle de
# job do terminal — a sequencia do ash (tcgetpgrp/tcsetpgrp/setpgid)
# no console serial. Base 0x03300000 — livre.
$(BUILD_DIR)/jobctl.elf: jobctl.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03300000 $(LDFLAGS) -o $@ jobctl.c

# blktest (Fase 3 do roadmap, item 11): teste do disco virtio-blk
# (/dev/vda) — escrita/leitura de padrao por setor, pread/pwrite e
# casos de erro. Base 0x03500000 — livre (musljob 0x03400000,
# egl-test 0x36000000).
$(BUILD_DIR)/blktest.elf: blktest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03500000 $(LDFLAGS) -o $@ blktest.c

# ext2test (Fase 3 do roadmap, item 12): teste do ext2 gravavel +
# mount em /home — mkdir/rename/link/truncate/getdents, chdir e
# dirfd relativo, fsync/sync, umount/remount e persistencia entre
# reboots (modo "verify"). Base 0x03700000 — livre.
$(BUILD_DIR)/ext2test.elf: ext2test.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03700000 $(LDFLAGS) -o $@ ext2test.c

# mkfs.ext2 (Fase 3 do roadmap, item 12; Fase 11: multi-grupo ate
# 8 GiB + dispositivo/rotulo por argumento). Base 0x03800000 — livre.
$(BUILD_DIR)/mkfs.ext2.elf: mkfs.ext2.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03800000 $(LDFLAGS) -o $@ mkfs.ext2.c

# ovsb-install (instalador do OVSB no pendrive, docs/instalador-ovsb.md
# §3): MBR + core.img + mkfs.ext2 nas 2 particoes + copia do kernel +
# grub.cfg + verificacao. Vai na ISO limpa (fora de dev-tests, como o
# mkfs.ext2). Base 0x30300000 — livre.
$(BUILD_DIR)/ovsb-install.elf: install.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x30300000 $(LDFLAGS) -o $@ install.c

# partprobe (reler a tabela de particoes sem reboot, ioctl
# BLKRRPART — docs/instalador-ovsb.md §2.8): o passo do instalador
# depois de escrever o MBR + lista as particoes enxergadas. Vai na
# ISO limpa (fora de dev-tests). Base 0x30400000 — livre.
$(BUILD_DIR)/partprobe.elf: partprobe.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x30400000 $(LDFLAGS) -o $@ partprobe.c

# tmpfstest (Fase 3 do roadmap, item 13): teste do tmpfs completo
# (arquivos e diretorios em /tmp). Base 0x03900000 — livre.
$(BUILD_DIR)/tmpfstest.elf: tmpfstest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03900000 $(LDFLAGS) -o $@ tmpfstest.c

# musljob (Fase 2 do roadmap, item 10): mesmo diagnostico do jobctl,
# mas com a libc musl (getpgrp/tcgetpgrp/tcsetpgrp da libc). Binario
# musl estatico (molde do phdr-test). Base 0x03400000 — livre.
$(BUILD_DIR)/musljob: musljob.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x03400000 -Wl,--build-id=sha1 \
		-o $@ musljob.c

# egl-test (Fase 7): cliente EGL/GLES2 minimo p/ validar o Mesa virgl.
# Binario musl estatico (o loader ET_DYN/PIE nao funciona; ver
# PROGRESS.md). Usa -Ttext-segment (o -Ttext sozinho NAO move o 1o
# LOAD). Base 0x36000000 — longe do shell (0x30000000), da arena anon
# (0x05000000-0x07000000) e do openbox/st (0x10000000/0x20000000).
# O Mesa foi compilado estatico (xorg-build/mesa-static.patch):
# libgallium-25.2.8.so e um ARQUIVO .a com esse nome (name_suffix do
# meson) contendo todo o stack Gallium (832 objetos, 36 MB).
MESA_BUILD := ../xorg-build/mesa-25.2.8/build-orra
MESA_INC := ../xorg-build/mesa-25.2.8/include
MUSL_CC := /home/hatch/workspace/toolchains/x86_64-linux-musl-native/bin/g++
# (g++ e nao gcc: o compilador GLSL do Mesa e C++ e precisa do libstdc++.)
SYSROOT_LIB := ../xorg-build/sysroot/usr/lib
MESA_LIBS := -Wl,--start-group \
	$(MESA_BUILD)/src/mapi/es2api/libGLESv2.a \
	$(MESA_BUILD)/src/egl/libEGL.a \
	$(MESA_BUILD)/src/mapi/shared-glapi/libglapi.a \
	$(MESA_BUILD)/src/gallium/targets/dri/libgallium-25.2.8.so \
	$(SYSROOT_LIB)/libdrm.a $(SYSROOT_LIB)/libexpat.a \
	../xorg-build/sysroot/lib/libz.a \
	$(SYSROOT_LIB)/libxcb.a $(SYSROOT_LIB)/libXau.a \
	$(SYSROOT_LIB)/libXdmcp.a $(SYSROOT_LIB)/libxcb-randr.a \
	$(SYSROOT_LIB)/libxcb-render.a $(SYSROOT_LIB)/libxcb-dri3.a \
	$(SYSROOT_LIB)/libxcb-present.a $(SYSROOT_LIB)/libxcb-xfixes.a \
	$(SYSROOT_LIB)/libxcb-shape.a $(SYSROOT_LIB)/libxcb-sync.a \
	$(SYSROOT_LIB)/libxcb-shm.a $(SYSROOT_LIB)/libxcb-dri2.a \
	$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libX11-xcb.a \
	$(SYSROOT_LIB)/libxshmfence.a \
	-Wl,--end-group -lm -lpthread
# O Mesa referencia pthread_mutexattr_* como simbolos FRACOS (ver
# `nm threads_posix.c.o`: 'w'): o link estatico nao puxa esses objetos
# do libc.a e o linker resolve o call p/ 0 — o mtx_init recursivo
# (usado pelo _mesa_init_shared_handles) pulava p/ 0x0 (EXC vec=14
# rip=0x1). Os -u forcam o pull dos objetos do musl.
$(BUILD_DIR)/egl-test: egl-test.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I$(MESA_INC) -I../xorg-build/sysroot/usr/include \
		-I../xorg-build/sysroot/usr/include/libdrm \
		-Wl,-Ttext-segment=0x36000000 -Wl,--build-id=sha1 \
		-Wl,-u,pthread_mutexattr_init -Wl,-u,pthread_mutexattr_settype \
		-Wl,-u,pthread_mutexattr_destroy \
		-o $@ egl-test.c $(MESA_LIBS)

# phdr-test (Fase 7): diagnostico do dladdr/dl_iterate_phdr no ORRA.
# Binario musl estatico com libc (printf/dladdr/dl_iterate_phdr).
$(BUILD_DIR)/phdr-test: phdr-test.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x02800000 -Wl,--build-id=sha1 \
		-o $@ phdr-test.c

# xinfo: diagnostico X11 (arvore de janelas + WM check). Cliente X
# minimo com libX11 estatica do sysroot; base 0x31000000 (livre:
# egl-test 0x30000000, openbox 0x10000000, st 0x20000000).
$(BUILD_DIR)/xinfo: xinfo.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x31000000 -Wl,--build-id=sha1 \
		-o $@ xinfo.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# socktest: sonda crua do socket do X (sem libX11): connect no caminho
# de arquivo e no abstrato + write/poll/read. Base 0x31800000.
$(BUILD_DIR)/socktest: socktest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x31800000 -Wl,--build-id=sha1 \
		-o $@ socktest.c

# ptytest: diagnostico do openpty() do st (posix_openpt, grantpt,
# unlockpt, ptsname, open do slave, openpty completo). Base 0x31200000.
$(BUILD_DIR)/ptytest: ptytest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-Wl,-Ttext-segment=0x31200000 -Wl,--build-id=sha1 \
		-o $@ ptytest.c

# ptyio: teste do caminho de dados do pty (master -> slave -> cat ->
# master). Base 0x31E00000.
$(BUILD_DIR)/ptyio: ptyio.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x31E00000 -Wl,--build-id=sha1 \
		-o $@ ptyio.c

# ximtest: diagnostico do XIM (XOpenIM/XCreateIC). Cliente X; base
# 0x31600000. Ferramenta de teste — NAO vai no xstart normal.
$(BUILD_DIR)/ximtest: ximtest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x31600000 -Wl,--build-id=sha1 \
		-o $@ ximtest.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# xkeypty: cliente X minimo p/ isolar a digitacao no st (KeyPress ->
# pty master -> ash -> eco). Base 0x32600000 (livre, alinhada a 2 MB).
$(BUILD_DIR)/xkeypty: xkeypty.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x32600000 -Wl,--build-id=sha1 \
		-o $@ xkeypty.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# xevtest: diagnostico do teclado X (grab + imprime keycodes). Cliente
# X; base 0x31C00000. Ferramenta de teste — NAO vai no xstart normal.
$(BUILD_DIR)/xevtest: xevtest.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x31C00000 -Wl,--build-id=sha1 \
		-o $@ xevtest.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# xptr: registra a posicao do ponteiro do X (XQueryPointer na raiz)
# a cada 100 ms em /home/xptr.log — diagnostico do bug da "parede
# invisivel" do mouse (2026-12-10). Cliente X; base 0x30200000.
# Ferramenta de teste — NAO vai no xstart normal.
$(BUILD_DIR)/xptr: xptr.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x30200000 -Wl,--build-id=sha1 \
		-o $@ xptr.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# xfocus: foco inicial do desktop (warp do ponteiro p/ o centro da
# maior janela + XSetInputFocus). Cliente X; base 0x31400000.
$(BUILD_DIR)/xfocus: xfocus.c
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x31400000 -Wl,--build-id=sha1 \
		-o $@ xfocus.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# xwallpaper: wallpaper PNG como fundo da raiz do X (XSetWindow-
# BackgroundPixmap). Cliente X com libX11 + stb_image; base 0x31A00000.
$(BUILD_DIR)/xwallpaper: xwallpaper.c wallpaper/stb_image.h
	@mkdir -p $(BUILD_DIR)
	$(MUSL_CC) -static -no-pie -Os -fno-stack-protector -fno-pie \
		-I../xorg-build/sysroot/usr/include \
		-Wl,-Ttext-segment=0x31A00000 -Wl,--build-id=sha1 \
		-o $@ xwallpaper.c \
		$(SYSROOT_LIB)/libX11.a $(SYSROOT_LIB)/libxcb.a \
		$(SYSROOT_LIB)/libXau.a $(SYSROOT_LIB)/libXdmcp.a

# Alvos da Fase 6 (servidor X, WM, terminal) — adicionados depois.
x11: $(BUILD_DIR)/x11.elf $(BUILD_DIR)/wm.elf $(BUILD_DIR)/term.elf

$(BUILD_DIR)/x11.elf: x11/server.c x11/libx11.c x11/libx11.h link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02200000 $(LDFLAGS) -o $@ x11/server.c x11/libx11.c

$(BUILD_DIR)/wm.elf: x11/wm.c x11/libx11.c x11/libx11.h link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02300000 $(LDFLAGS) -o $@ x11/wm.c x11/libx11.c

$(BUILD_DIR)/term.elf: x11/term.c x11/libx11.c x11/libx11.h link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02400000 $(LDFLAGS) -o $@ x11/term.c x11/libx11.c

clean:
	rm -rf $(BUILD_DIR)

.PHONY: all clean x11


# nettest (Fase 4 do roadmap, item 15): teste da rede virtio-net +
# pilha TCP/IP — DHCP, ping ICMP, DNS, UDP echo, TCP HTTP e
# listen/accept. Base 0x03A00000 — livre (tmpfstest 0x03900000).
$(BUILD_DIR)/nettest.elf: nettest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03A00000 $(LDFLAGS) -o $@ nettest.c

# dnstest (correcao do teste manual, pre-requisito do item 22):
# sonda dos caminhos de DNS real — UDP/TCP p/ o DNS do DHCP
# (opcao 6, via getsockopt SO_ORRA_DNS) e p/ 8.8.8.8, + HTTP real.
# Base 0x30000000 — livre (os testes -nostdlib vao ate 0x03F00000;
# 0x04000000..0x08000000 sao as arenas de stack/mmap e o vaddr_ok
# rejeita ELF la — ver kernel/src/compat/linux/elf.rs).
$(BUILD_DIR)/dnstest.elf: dnstest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x30000000 $(LDFLAGS) -o $@ dnstest.c

# sndtest (Fase 4 do roadmap, item 16): teste do som AC97 — tom de
# 440 Hz (2 s) + 880 Hz (1 s), 48 kHz S16 stereo, via /dev/dsp, com
# SYNC entre os tons (exercita o restart do canal). Base 0x03B00000
# — livre (nettest 0x03A00000).
$(BUILD_DIR)/sndtest.elf: sndtest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03B00000 $(LDFLAGS) -o $@ sndtest.c

# usbtest (Fase 5 do roadmap, item 17): teste do USB xHCI — lista
# os dispositivos por ioctl e espera uma tecla no teclado HID
# (interrupt IN via /dev/usbhid). Base 0x03C00000 — livre
# (sndtest 0x03B00000).
$(BUILD_DIR)/usbtest.elf: usbtest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03C00000 $(LDFLAGS) -o $@ usbtest.c

# proctest (Fase 6 do roadmap, item 29): teste do /proc, /sys e
# /dev dinamico. Base 0x02000000 — livre (a mais baixa, abaixo de
# 0x02100000 do hello).
$(BUILD_DIR)/proctest.elf: proctest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x02000000 $(LDFLAGS) -o $@ proctest.c

# man (Fase 7 do roadmap, item 32): paginas de manual em texto
# pre-formatado (/usr/share/man/man1). Base 0x03400000 — livre.
$(BUILD_DIR)/man.elf: man.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03400000 $(LDFLAGS) -o $@ man.c

# toolstest (Fase 7 do roadmap, item 32): teste das ferramentas de
# terminal (coreutils, bash, nano, git, tmux, man, symlink, utimensat,
# statfs). Base 0x03a00000 — livre.
$(BUILD_DIR)/toolstest.elf: toolstest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x03a00000 $(LDFLAGS) -o $@ toolstest.c

# fbowner (correcao gb/gbx, 2026-12-08): diagnostico do dono do
# temp (Fase 11 — segurança térmica): lê /proc/thermal e imprime a
# temperatura da CPU (núcleo + pacote) com aviso/crítico. Base
# 0x36C00000 — igual à do splashtest (bases podem ser compartilhadas:
# cada processo tem seu espaço de endereço). NÃO usar 0x04000000:
# é o início da arena de mmap e o loader rejeita ([LOAD] vaddr fail).
$(BUILD_DIR)/temp.elf: temp.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x36C00000 $(LDFLAGS) -o $@ temp.c

# display — abre /dev/fb0 e imprime o pid do dono via ioctl
# FB_OWNER_QUERY (0x460A), ou 0 se livre. Base 0x36A00000 — livre
# (0x36800000 e o who, 0x36C00000+ livre).
$(BUILD_DIR)/fbowner.elf: fbowner.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x36A00000 $(LDFLAGS) -o $@ fbowner.c

# javatest (Fase 12, Minecraft 1.7.10): teste dos bloqueadores 4 e 5
# do HotSpot no OvsbK — FPU/SSE por processo (pai e filho com padroes
# XMM diferentes, 200 yields + preempcao por timer) e munmap parcial
# (meio, cabeca, cauda, bloco inteiro), + sonda da arena de 48 MB
# (mmap de 256 MB, esperado ENOMEM ate o fix da arena). Roda como PID 1
# no teste (substituindo o init.elf) e imprime no serial. Base
# 0x30100000 — livre (dnstest 0x30000000; os testes -nostdlib vao ate
# 0x03F00000 e 0x04000000 e a stack de usuario).
$(BUILD_DIR)/javatest.elf: javatest.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x30100000 $(LDFLAGS) -o $@ javatest.c

# i915test (Fase 12, driver i915 passos 1-4): teste do GEM minimo da
# HD 2500 — open -> VERSION "i915" -> GETPARAM CHIPSET_ID == 0x0152
# -> GET_APERTURE -> GEM_CREATE 1 MB -> GEM_MMAP_OFFSET -> mmap ->
# padrao escrito e lido de volta -> GEM_CLOSE. Saida 0 = OK, 1 =
# falha, 3 = sem i915 (esperado no QEMU). Base 0x30200000 — livre
# (javatest 0x30100000; os testes -nostdlib vao ate 0x03F00000).
$(BUILD_DIR)/i915test.elf: i915test.c link.ld
	@mkdir -p $(BUILD_DIR)
	$(CC) $(CFLAGS) -Ttext=0x30200000 $(LDFLAGS) -o $@ i915test.c
