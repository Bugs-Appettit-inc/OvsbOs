#!/bin/bash
# Item 21 (Xande): restaura o QEMU apos restart da VM (o /usr some, o
# /var/cache/apt/archives e o /home persistem). Uso: bash tools/i21-gcc/restore-qemu.sh
set -u
C=/var/cache/apt/archives
pick() { ls $C/$1 2>/dev/null | head -1; }
DEBS=""
for p in libfdt1_ libslirp0_ liburing2_ libaio1t64_ libfuse3-3_ libpmem1_ libibverbs1_ librdmacm1t64_ libndctl6_ libdaxctl1_ libnl-3-200_ libnl-route-3-200_ seabios_ ipxe-qemu_ ipxe-qemu-256k-compat-efi-roms_ qemu-system-data_ qemu-system-common_ qemu-system-x86_ qemu-system-modules-opengl_ qemu-system-modules-spice_ qemu-system-gui_ qemu-utils_ libburn4t64_ libisofs6t64_ libisoburn1t64_ libefivar1t64_ libefiboot1t64_ grub-common_ grub2-common_ grub-pc-bin_ xorriso_ mtools_; do
  d=$(pick "$p*.deb"); [ -n "$d" ] && DEBS="$DEBS $d"
done
sudo dpkg -i $DEBS 2>&1 | tail -2
sudo ln -sf ../seabios/bios-256k.bin /usr/share/qemu/bios-256k.bin 2>/dev/null
sudo ln -sf ../seabios/bios.bin /usr/share/qemu/bios.bin 2>/dev/null
qemu-system-x86_64 --version 2>&1 | head -1
