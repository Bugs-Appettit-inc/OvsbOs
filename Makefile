# OvsbOS ORRA - Makefile
# Raiz fica limpa: TUDO (kernel.elf, .iso, logs, iso staging) vai para build/.
#
# O kernel vive em kernel/ (repositorio proprio OvsbK, aninhado — ver
# README.md). O userland vive em userland/.
#
# Pacotes exigidos no host (Ubuntu): nasm, qemu-system-x86, grub2-common,
# grub-pc-bin (sem ele o grub-mkrescue gera ISO sem boot El Torito — ver
# docs/boot/boot.asm.md), xorriso, mtools. Rust via rustup (target
# x86_64-unknown-none) + nasm no PATH.

BUILD_DIR := build
ISO_DIR   := $(BUILD_DIR)/iso
KERNEL    := $(BUILD_DIR)/kernel.elf
ISO       := $(BUILD_DIR)/ovsbos-orra.iso
USB_IMG   := $(BUILD_DIR)/ovsbos-orra-usb.img
# Tamanho da imagem de pendrive (GiB). Padrao 7: o pendrive do
# usuario tem 8 GB de mercado (8.000.000.000 bytes ~= 7,45 GiB
# uteis) — uma imagem de 8 GiB NAO caberia nele. 7 GiB
# (7.516.192.768 bytes) cabe com folga; a P2 fica com ~6,8 GiB
# (~55 grupos ext2 de 32768 blocos, abaixo do teto de 64 grupos do
# mkfs.ext2 — o mount do kernel aceita ate 256). Ver
# docs/pendrive-boot-plano.md §3.2.
USB_IMG_SIZE_GB ?= 7
KERNEL_BIN := kernel/target/x86_64-unknown-none/release/ovsbos-orra

# Build de dev (Fase 9 item 36): `make dev` embute os programas de
# teste no initramfs (feature `dev-tests` do kernel). `make` / `make
# iso` (padrao e CI "Build ISO") geram a ISO limpa, sem testes.
# A suite de testes (tests/dbg-*.py) roda contra a ISO dev.
DEV_TESTS ?= 0

.PHONY: all kernel iso clean run userland dev usb

all: $(ISO)

dev: DEV_TESTS=1
dev: $(ISO)

kernel: $(KERNEL)

iso: $(ISO)

# Imagem de pendrive (Fase 11, docs/pendrive-boot-plano.md §3):
# MBR BIOS, P1 ~200 MiB FAT32 (GRUB + kernel.elf) + P2 resto ext2
# LABEL=OVSB-DATA (persistencia do /home). Nao usa grub-mkrescue
# (ele gera ISO9660, nao disco particionado) nem loop device (ver
# scripts/build-usb-image.sh). A imagem vai p/ build/ (fora do git,
# igual a ISO). Pre-requisitos alem dos do `make`: parted,
# dosfstools (mkfs.vfat), mtools, e2fsprogs, grub-pc-bin.
usb: $(KERNEL)
	USB_IMG_SIZE_GB=$(USB_IMG_SIZE_GB) ./scripts/build-usb-image.sh $(KERNEL) $(USB_IMG)

# Userland (ELFs estaticos) antes do kernel: o initramfs os embute
# via include_bytes! (kernel/src/kernel/initramfs.rs, caminho resolvido
# por OVSB_OS_ROOT em kernel/build.rs). O alvo e phony e tem receita
# propria: `make -C userland` e incremental e recompila o que mudou
# (shell.elf depende de shell/main.c).
userland:
	$(MAKE) -C userland

# Kernel: compilado no diretorio proprio — o .cargo/config.toml do
# kernel so e descoberto com o cwd em kernel/. Depende do alvo
# `userland` (phony): ele sempre roda `make -C userland` antes.
$(KERNEL): userland
	$(MAKE) -C kernel DEV_TESTS=$(DEV_TESTS)
	mkdir -p $(BUILD_DIR)
	cp $(KERNEL_BIN) $(KERNEL)

# ISO Multiboot2 via grub-mkrescue, staging e saida dentro de build/.
$(ISO): $(KERNEL)
	mkdir -p $(ISO_DIR)/boot/grub
	cp $(KERNEL) $(ISO_DIR)/boot/kernel.elf
# GRUB precisa de gfxterm + gfxmode para programar o modo VBE pedido
# no header Multiboot2 (tag 6, 1280x800x32): sem isso ele entrega
# a tag fb de texto (0xb8000, 80x25) e o vesa.rs nao tem fb grafico.
	printf '%s\n' \
		'insmod vbe' \
		'insmod vga' \
		'insmod video_bochs' \
		'insmod video_cirrus' \
		'set gfxmode=1024x768x32' \
		'set gfxpayload=keep' \
		'terminal_output gfxterm' \
		'set timeout=0' \
		'menuentry "OvsbOS ORRA" {' \
		'    multiboot2 /boot/kernel.elf' \
		'    boot' \
		'}' > $(ISO_DIR)/boot/grub/grub.cfg
	grub-mkrescue -o $@ $(ISO_DIR)

run: $(ISO)
	qemu-system-x86_64 -cdrom $(ISO) -serial stdio -m 1024

clean:
	rm -rf $(BUILD_DIR) kernel/target userland/build
