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

.PHONY: all kernel check clean

all: $(KERNEL)

kernel: $(KERNEL)

check:
	cargo check --release

# Compila o Rust e move o ELF para build/kernel.elf (raiz nunca suja).
# Sem userland aqui, o initramfs fica vazio (modo stub, ver build.rs).
$(KERNEL): $(RUST_SOURCES) $(ASM_SOURCES) $(USERLAND_EMBEDDED)
	cargo build --release
	mkdir -p $(BUILD_DIR)
	cp $(KERNEL_BIN) $(KERNEL)

clean:
	rm -rf $(BUILD_DIR) target
