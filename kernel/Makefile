# OvsbK — kernel em Rust puro.
#
# Compila o kernel (build/kernel.elf). A ISO bootavel completa
# (kernel + userland) e gerada pelo repositorio OvsbOs ("Build ISO").
#
# Dependencias do host (Ubuntu): nasm. Rust via rustup (target
# x86_64-unknown-none).

BUILD_DIR := build
TARGET_DIR := target/x86_64-unknown-none/release
KERNEL_BIN := $(TARGET_DIR)/ovsbos-orra
KERNEL := $(BUILD_DIR)/kernel.elf

RUST_SOURCES := $(shell find src -name '*.rs' 2>/dev/null) build.rs Cargo.toml
ASM_SOURCES := $(shell find src -name '*.asm' 2>/dev/null) src/boot/linker.ld

# Arquivos do userland embutidos no initramfs (via include_bytes! em
# initramfs.rs): se um deles mudar, o kernel precisa rebuildar — sem
# isso o `make iso` nao invoca o cargo e a ISO sai velha em silencio
# (bug 2026-12-05: mudar so o shell nao rebuildou o kernel e a ISO
# bootou o shell antigo; bug 2026-12-06: o Xfbdev nao tem extensao
# .elf e a lista `*.elf` nao o cobria — a ISO saiu com o Xfbdev velho).
# No OvsbK sozinho nao ha userland/ — a lista fica vazia e nada muda.
USERLAND_EMBEDDED := $(shell find ../userland/build -type f 2>/dev/null)

# `all` tem que ser o PRIMEIRO alvo: o make sem argumento compila o
# kernel (um alvo vazio como FORCE antes daqui faria o `make` nao
# fazer nada e a ISO sair com o kernel velho em silencio).
all: $(KERNEL)

.PHONY: all kernel check clean

# Build de dev (Fase 9 item 36): DEV_TESTS=1 embute os programas de
# teste no initramfs (feature `dev-tests` — ver Cargo.toml). Padrao:
# ISO limpa, sem testes. `make dev` na raiz do OvsbOs passa DEV_TESTS=1.
DEV_TESTS ?= 0
# STAGE3_ISO=1: ISO do instalador (docs/instalador-ovsb.md §2.9) —
# embute o tarball stage3 no initramfs (feature `stage3-iso`).
# A raiz gera o tarball antes (`make installer-iso`).
STAGE3_ISO ?= 0
# JAVA_JEY=1: /bin/java do Jey no initramfs (feature java-jey).
JAVA_JEY ?= 0
null :=
space := $(null) $(null)
comma := ,
FEATURES :=
ifeq ($(DEV_TESTS),1)
FEATURES += dev-tests
endif
ifeq ($(STAGE3_ISO),1)
FEATURES += stage3-iso
USERLAND_EMBEDDED += ../build/ovsbos-orra-stage3.tar.xz
endif
ifeq ($(JAVA_JEY),1)
FEATURES += java-jey
USERLAND_EMBEDDED += ../userland/build/java-jey.elf
endif
ifneq ($(FEATURES),)
CARGO_FEATURES := --features $(subst $(space),$(comma),$(FEATURES))
else
CARGO_FEATURES :=
endif

# A feature nao muda nenhum arquivo-fonte: sem um carimbo o make nao
# rebuildaria o kernel ao trocar entre clean e dev (o alvo ficaria
# "up to date" com a feature errada). O carimbo so muda de conteudo
# quando a feature muda, entao o rebuild so acontece nessa troca.
FEATURE_STAMP := $(BUILD_DIR)/.features
.PHONY: FORCE
FORCE:
$(FEATURE_STAMP): FORCE
	@mkdir -p $(BUILD_DIR)
	@if [ "$$(cat $(FEATURE_STAMP) 2>/dev/null)" != "$(CARGO_FEATURES)" ]; then echo '$(CARGO_FEATURES)' > $(FEATURE_STAMP); fi

kernel: $(KERNEL)

check:
	cargo check --release $(CARGO_FEATURES)

# Compila o Rust e move o ELF para build/kernel.elf (raiz nunca suja).
# Sem userland aqui, o initramfs fica vazio (modo stub, ver build.rs).
$(KERNEL): $(RUST_SOURCES) $(ASM_SOURCES) $(USERLAND_EMBEDDED) $(FEATURE_STAMP)
	cargo build --release $(CARGO_FEATURES)
	mkdir -p $(BUILD_DIR)
	cp $(KERNEL_BIN) $(KERNEL)

clean:
	rm -rf $(BUILD_DIR) target
