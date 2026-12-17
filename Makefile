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
# JAVA_JEY=1: embute /bin/java (HotSpot do Jey, ~75 MB) no
# initramfs; padrao desligado, ISO/desktop intactos.
JAVA_JEY ?= 0

.PHONY: all kernel iso clean run userland dev usb grub-blobs stage3 installer-iso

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

# Blobs do GRUB p/ o instalador (docs/instalador-ovsb.md §2.6): o
# core.img (grub-mkimage, mesmos 15 modulos e prefix do
# scripts/build-usb-image.sh) e o boot.img (copia do grub i386-pc)
# vao p/ userland/build/ e entram no initramfs como
# /boot/grub-core.img e /boot/grub-boot.img (ISO limpa, fora de
# dev-tests). O grub do sistema (/usr/lib/grub/i386-pc) some no
# restart da VM junto com os pacotes apt — o espelho duravel em
# ~/workspace/grub-duravel serve de fallback (ver AGENTS.md).
ifeq ($(wildcard /usr/lib/grub/i386-pc/boot.img),)
GRUB_DIR := $(HOME)/workspace/grub-duravel/usr/lib/grub/i386-pc
GRUB_MKIMAGE := $(HOME)/workspace/grub-duravel/usr/bin/grub-mkimage
else
GRUB_DIR := /usr/lib/grub/i386-pc
GRUB_MKIMAGE := grub-mkimage
endif
GRUB_CORE_IMG := userland/build/grub-core.img
GRUB_BOOT_IMG := userland/build/grub-boot.img

# FORCE: o core.img da release v0.1.5 saiu com 0 bytes porque um
# arquivo vazio ja existia e a regra sem pre-requisitos nunca
# rodava de novo (o pendrive so bootou com grub-install do
# Gentoo). Regenerar sempre e conferir tamanho no stage3.
.PHONY: FORCE
FORCE:
$(GRUB_CORE_IMG): FORCE
	@mkdir -p userland/build
	$(GRUB_MKIMAGE) -O i386-pc -d $(GRUB_DIR) -o $@ -p '(hd0,msdos1)/boot/grub' \
		part_msdos fat ext2 biosdisk normal configfile multiboot2 boot vbe vga video_bochs video_cirrus gfxterm search echo
	@test -s $@ || { echo "ERRO: $@ vazio"; exit 1; }

$(GRUB_BOOT_IMG): $(GRUB_DIR)/boot.img
	@mkdir -p userland/build
	cp $(GRUB_DIR)/boot.img $@
	@test "$$(stat -c%s $@)" = "512" || { echo "ERRO: boot.img != 512 bytes"; exit 1; }

grub-blobs: $(GRUB_CORE_IMG) $(GRUB_BOOT_IMG)

# Userland (ELFs estaticos) antes do kernel: o initramfs os embute
# via include_bytes! (kernel/src/kernel/initramfs.rs, caminho resolvido
# por OVSB_OS_ROOT em kernel/build.rs). O alvo e phony e tem receita
# propria: `make -C userland` e incremental e recompila o que mudou
# (shell.elf depende de shell/main.c). Depende dos blobs do GRUB
# (acima): eles entram no initramfs junto com os ELFs.
userland: grub-blobs
	$(MAKE) -C userland

# Kernel: compilado no diretorio proprio — o .cargo/config.toml do
# kernel so e descoberto com o cwd em kernel/. Depende do alvo
# `userland` (phony): ele sempre roda `make -C userland` antes.
$(KERNEL): userland
	$(MAKE) -C kernel DEV_TESTS=$(DEV_TESTS) JAVA_JEY=$(JAVA_JEY)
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
		'set gfxmode=1024x768x32,800x600x32,640x480x32,auto' \
		'set gfxpayload=keep' \
		'terminal_output gfxterm' \
		'set timeout=5' \
		'menuentry "OvsbOS ORRA" {' \
		'    multiboot2 /boot/kernel.elf' \
		'    boot' \
		'}' > $(ISO_DIR)/boot/grub/grub.cfg
	grub-mkrescue -o $@ $(ISO_DIR)
	@XORRISO=$$(command -v xorriso || echo $(HOME)/workspace/grub-duravel/usr/bin/xorriso); \
	 LD_LIBRARY_PATH=$(HOME)/workspace/grub-duravel/usr/lib/x86_64-linux-gnu:$$LD_LIBRARY_PATH \
	 $$XORRISO -indev $@ -report_el_torito as_mkisofs 2>/dev/null | grep -qi eltorito \
	 || { echo "ERRO: ISO sem El Torito"; exit 1; }

# Stage3 (docs/instalador-ovsb.md §2.9, ideia da amiga do Mateus):
# o artefato de instalacao e um tarball estilo Gentoo, pequeno de
# baixar, em vez da imagem de disco de 7,5 GiB. Mesmo layout final
# do instalador da ISO live: boot/kernel.elf + boot/grub/grub.cfg
# (search --label OVSB-BOOT, timeout=5, 2 entradas, sem
# video_bochs/video_cirrus — so QEMU) + boot/grub/boot.img +
# boot/grub/core.img (os mesmos blobs do initramfs, §2.6) +
# esqueleto do /home (mateus/ convidado/ etc/ var/log/). Serve p/
# instalacao manual a partir do Gentoo (parted + partprobe +
# mkfs.ext2 -L + extrair + dd do GRUB) e como referencia do que o
# instalador coloca no pendrive. Saida em build/ (fora do git).
STAGE3 := $(BUILD_DIR)/ovsbos-orra-stage3.tar.xz
STAGE3_DIR := $(BUILD_DIR)/stage3
# Kernel que vai DENTRO do stage3 (o sistema instalado). Padrao: o
# build/kernel.elf da arvore. P/ entregar o sistema estavel
# validado: make stage3 STAGE3_KERNEL=~/workspace/iso-estavel/kernel-estavel.elf
STAGE3_KERNEL ?= $(KERNEL)

stage3: $(STAGE3)

$(STAGE3): $(STAGE3_KERNEL) $(GRUB_BOOT_IMG) $(GRUB_CORE_IMG)
	rm -rf $(STAGE3_DIR)
	mkdir -p $(STAGE3_DIR)/boot/grub $(STAGE3_DIR)/mateus \
		$(STAGE3_DIR)/convidado $(STAGE3_DIR)/etc $(STAGE3_DIR)/var/log
	cp $(STAGE3_KERNEL) $(STAGE3_DIR)/boot/kernel.elf
	# Manifesto de integridade: o instalador confere o kernel
	# extraido com sha256sum -c (o pipe unxz|tar pode perder o
	# rabo sob backpressure no OVSB; ver zzz-pad abaixo).
	cd $(STAGE3_DIR) && sha256sum boot/kernel.elf > boot/kernel.elf.sha256
	# zzz-pad: 1 MiB de zeros como ULTIMO membro do tar. Se o pipe
	# perder bytes no fim da extracao, perde pad, nao dado — e o
	# sha256 acima prova que o kernel chegou inteiro.
	dd if=/dev/zero of=$(STAGE3_DIR)/zzz-pad bs=1M count=1 status=none
	cp $(GRUB_BOOT_IMG) $(STAGE3_DIR)/boot/grub/boot.img
	cp $(GRUB_CORE_IMG) $(STAGE3_DIR)/boot/grub/core.img
	@test -s $(STAGE3_DIR)/boot/grub/core.img || { echo "ERRO: core.img do stage3 vazio"; exit 1; }
	printf '%s\n' \
		'insmod vbe' \
		'insmod vga' \
		'set gfxmode=1024x768x32,800x600x32,640x480x32,auto' \
		'set gfxpayload=keep' \
		'terminal_output gfxterm' \
		'set timeout=5' \
		'set default=0' \
		'' \
		'menuentry "OvsbOS ORRA (pendrive)" {' \
		'    search --no-floppy --label --set=root OVSB-BOOT' \
		'    multiboot2 /boot/kernel.elf' \
		'    boot' \
		'}' \
		'' \
		'menuentry "OvsbOS ORRA (modo texto / sem VBE)" {' \
		'    search --no-floppy --label --set=root OVSB-BOOT' \
		'    terminal_output console' \
		'    multiboot2 /boot/kernel.elf' \
		'    boot' \
		'}' > $(STAGE3_DIR)/boot/grub/grub.cfg
	tar --sort=name --owner=0 --group=0 --numeric-owner \
		-I 'xz --format=xz --lzma2=preset=9,dict=16MiB' -cf $@ \
		-C $(STAGE3_DIR) boot mateus convidado etc var zzz-pad
	@ls -la $@

# ISO do instalador (§2.9): live pequena com o stage3 embutido no
# initramfs (/boot/stage3.tar.xz, feature stage3-iso do kernel).
# Boota, o ovsb-install particiona o pendrive inteiro, partprobe,
# formata, extrai o stage3 (boot/ na P1, esqueleto na P2), grava
# o GRUB e o pendrive boota com /home persistente. O kernel vivo e
# o da arvore; o INSTALADO e o de dentro do stage3 (STAGE3_KERNEL).
INSTALLER_ISO := $(BUILD_DIR)/ovsbos-orra-instalador.iso
INSTALLER_KERNEL := $(BUILD_DIR)/kernel-instalador.elf

installer-iso: $(INSTALLER_ISO)

$(INSTALLER_ISO): userland stage3
	$(MAKE) -C kernel DEV_TESTS=$(DEV_TESTS) STAGE3_ISO=1
	mkdir -p $(BUILD_DIR) $(ISO_DIR)/boot/grub
	cp $(KERNEL_BIN) $(INSTALLER_KERNEL)
	cp $(INSTALLER_KERNEL) $(ISO_DIR)/boot/kernel.elf
	printf '%s\n' \
		'insmod vbe' \
		'insmod vga' \
		'insmod video_bochs' \
		'insmod video_cirrus' \
		'set gfxmode=1024x768x32,800x600x32,640x480x32,auto' \
		'set gfxpayload=keep' \
		'terminal_output gfxterm' \
		'set timeout=0' \
		'menuentry "OvsbOS ORRA (instalador)" {' \
		'    multiboot2 /boot/kernel.elf' \
		'    boot' \
		'}' > $(ISO_DIR)/boot/grub/grub.cfg
	grub-mkrescue -o $@ $(ISO_DIR)
	@XORRISO=$$(command -v xorriso || echo $(HOME)/workspace/grub-duravel/usr/bin/xorriso); \
	 LD_LIBRARY_PATH=$(HOME)/workspace/grub-duravel/usr/lib/x86_64-linux-gnu:$$LD_LIBRARY_PATH \
	 $$XORRISO -indev $@ -report_el_torito as_mkisofs 2>/dev/null | grep -qi eltorito \
	 || { echo "ERRO: ISO sem El Torito"; exit 1; }
	@ls -la $@

run: $(ISO)
	qemu-system-x86_64 -cdrom $(ISO) -serial stdio -m 1024

clean:
	rm -rf $(BUILD_DIR) kernel/target userland/build
