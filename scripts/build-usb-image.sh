#!/bin/bash
# build-usb-image.sh — imagem .img p/ pendrive (Fase 11).
#
# Gera a imagem particionada do plano (docs/pendrive-boot-plano.md
# §3.2–3.4): MBR BIOS, P1 ~200 MiB FAT32 (GRUB i386-pc +
# kernel.elf) + P2 resto ext2 LABEL=OVSB-DATA (a P2 ja nasce com
# /mateus, /convidado, /etc e /var/log; o /bin/init cria o que
# faltar no primeiro boot, igual ao disco do QEMU).
#
# Uso: ./scripts/build-usb-image.sh [kernel.elf] [saida.img]
#   USB_IMG_SIZE_GB: tamanho da imagem (padrao 4; o pendrive tem
#   que ter >= o dobro, ver o guia §7 do plano).
#
# Sem loop device (esta VM nao tem /dev/loop nem modulo loop): tudo
# e feito em arquivos — parted no arquivo, mkfs.vfat/mke2fs em
# arquivos-imagem, mtools p/ povoar a FAT32, grub-mkimage + dd p/
# instalar o GRUB (o equivalente ao `grub-install` do plano §3.3:
# boot.img nos primeiros 440 bytes do MBR + core.img no setor 1).
# Nao usa grub-mkrescue aqui: ele gera ISO9660, nao disco
# particionado. Nao precisa de root.
#
# Saida: a imagem em build/ovsbos-orra-usb.img (fora do git, igual
# a ISO) + "USB IMG OK <caminho> <bytes>". Tamanho padrao: 7 GiB —
# o pendrive do usuario tem 8 GB de mercado (~7,45 GiB uteis); uma
# imagem de 8 GiB nao caberia nele (ver o comentario de SIZE_GB).

set -euo pipefail

KERNEL_ELF="${1:-build/kernel.elf}"
OUT="${2:-build/ovsbos-orra-usb.img}"
SIZE_GB="${USB_IMG_SIZE_GB:-7}"

P1_START_MIB=1
P1_END_MIB=201
P1_SIZE_MIB=$((P1_END_MIB - P1_START_MIB))

GRUB_DIR="/usr/lib/grub/i386-pc"
[ -f "$KERNEL_ELF" ] || { echo "kernel.elf nao achado: $KERNEL_ELF" >&2; exit 1; }
[ -f "$GRUB_DIR/boot.img" ] || { echo "grub i386-pc nao achado (falta grub-pc-bin?)" >&2; exit 1; }
for t in parted mkfs.vfat mke2fs mcopy mmd grub-mkimage blkid e2fsck; do
    command -v "$t" >/dev/null || { echo "falta o comando: $t" >&2; exit 1; }
done

if [ -n "${USB_WORKDIR:-}" ]; then
    # Trabalho fora do disco com cota (ex.: /dev/shm, tmpfs sem uso):
    # o WORK leva ~450 MB transientes (p1.img + p2.img) e a cota da VM
    # oscila perto de zero — com o WORK em build/ o build morria no
    # grub-mkimage ("Disk quota exceeded") depois do mke2fs.
    WORK="$USB_WORKDIR"
    mkdir -p "$WORK"
else
    WORK="$(mktemp -d "$(dirname "$OUT")/.usb-build.XXXXXX")"
fi
trap 'rm -rf "$WORK"' EXIT
# (WORK fica ao lado da saida por padrao, no disco de verdade — /tmp
# aqui e um tmpfs de 512 MB e nao cabe nem a P1.)

TOTAL_BYTES=$((SIZE_GB * 1024 * 1024 * 1024))
P2_START_BYTES=$((P1_END_MIB * 1024 * 1024))
P2_BLOCKS=$(( (TOTAL_BYTES - P2_START_BYTES) / 4096 ))
# O mke2fs espera o tamanho em blocos de 1 KiB (ele divide pelo
# tamanho do bloco): passar P2_BLOCKS*4, senao a P2 sai com 1/4 do
# tamanho pedido (visto na primeira geracao: 445888 blocos em vez
# de 1783552).
P2_SIZE_1K=$((P2_BLOCKS * 4))

echo "== imagem: $OUT (${SIZE_GB} GiB) a partir de $KERNEL_ELF"

# 1. Imagem vazia + MBR (plano §3.3 passo 2).
truncate -s "${SIZE_GB}G" "$OUT"
parted -s "$OUT" mklabel msdos
parted -s "$OUT" mkpart primary fat32 "${P1_START_MIB}MiB" "${P1_END_MIB}MiB"
parted -s "$OUT" mkpart primary ext2 "${P1_END_MIB}MiB" 100%
parted -s "$OUT" set 1 boot on

# 2. P1 FAT32 (plano §3.3 passo 3): arquivo-imagem, povoado com
# mtools (o GRUB le FAT32; o kernel.elf e o unico arquivo de boot).
mkfs.vfat -C "$WORK/p1.img" $((P1_SIZE_MIB * 1024)) >/dev/null
mkfs.vfat -F 32 -n OVSB-BOOT "$WORK/p1.img" >/dev/null
P1_UUID="$(blkid -s UUID -o value "$WORK/p1.img")"
[ -n "$P1_UUID" ] || { echo "nao deu p/ ler o UUID da P1" >&2; exit 1; }
mmd -i "$WORK/p1.img" ::/boot
mmd -i "$WORK/p1.img" ::/boot/grub
mcopy -i "$WORK/p1.img" "$KERNEL_ELF" ::/boot/kernel.elf

# grub.cfg do pendrive (plano §3.4): timeout=5, entrada fallback
# (modo texto / sem VBE) e search --fs-uuid p/ achar a P1 mesmo que
# a ordem dos discos mude. Sem video_bochs/video_cirrus (so QEMU).
cat > "$WORK/grub.cfg" <<EOF
insmod vbe
insmod vga
set gfxmode=1024x768x32,800x600x32,640x480x32,auto
set gfxpayload=keep
terminal_output gfxterm
set timeout=5
set default=0

menuentry "OvsbOS ORRA (pendrive)" {
    search --no-floppy --fs-uuid --set=root $P1_UUID
    multiboot2 /boot/kernel.elf
    boot
}

menuentry "OvsbOS ORRA (modo texto / sem VBE)" {
    search --no-floppy --fs-uuid --set=root $P1_UUID
    multiboot2 /boot/kernel.elf
    boot
}
EOF
mcopy -i "$WORK/p1.img" "$WORK/grub.cfg" ::/boot/grub/grub.cfg

# 3. P2 ext2 (plano §3.3 passos 3 e 5): LABEL=OVSB-DATA, ja povoada
# com a estrutura que o /bin/init criaria no primeiro boot.
mkdir -p "$WORK/p2root"/{mateus,convidado,etc,var/log}
mke2fs -t ext2 -L OVSB-DATA -d "$WORK/p2root" -F "$WORK/p2.img" "$P2_SIZE_1K" >/dev/null
e2fsck -n -f "$WORK/p2.img" >/dev/null

# 4. GRUB BIOS na MBR (equivale ao grub-install do plano §3.3
# passo 4): boot.img nos 440 bytes do MBR (a tabela de particoes
# fica intacta) + core.img no espaco entre o MBR e a P1.
grub-mkimage -O i386-pc -o "$WORK/core.img" -p '(hd0,msdos1)/boot/grub' \
    part_msdos fat ext2 biosdisk normal configfile multiboot2 boot vbe vga video_bochs video_cirrus gfxterm search echo
dd if="$GRUB_DIR/boot.img" of="$OUT" bs=440 count=1 conv=notrunc status=none
dd if="$WORK/core.img" of="$OUT" bs=512 seek=1 conv=notrunc status=none

# 5. Grava as particoes na imagem (offsets em MiB). conv=sparse: a P2
# e quase toda zeros (tabelas + diretorios vazios) — sem ele o dd
# materializa 7,3 GiB de zeros em blocos reais e a cota de disco da
# VM estoura no meio do build (visto 3x: "Disk quota exceeded" no
# grub-mkimage/dd). Com sparse a imagem continua com os mesmos bytes
# (buraco le zero) e o mesmo tamanho aparente, so ocupa ~450 MB de
# verdade; o `dd` p/ o pendrive e o QEMU leem os mesmos bytes.
dd if="$WORK/p1.img" of="$OUT" bs=1M seek="$P1_START_MIB" conv=notrunc,sparse status=none
dd if="$WORK/p2.img" of="$OUT" bs=1M seek="$P1_END_MIB" conv=notrunc,sparse status=none
sync

# 6. Verificacao: MBR + particoes + FS.
parted -s "$OUT" print
python3 - "$OUT" <<'PY'
import struct, sys
with open(sys.argv[1], 'rb') as f:
    mbr = f.read(512)
assert mbr[510:512] == b'\x55\xaa', 'assinatura MBR 55aa ausente'
p1 = mbr[446:462]
assert p1[4] == 0x0c, 'P1 nao e FAT32 (tipo 0x0c)'
assert p1[0] == 0x80, 'P1 sem flag boot'
p2 = mbr[462:478]
assert p2[4] == 0x83, 'P2 nao e Linux (tipo 0x83)'
print('MBR OK: P1 FAT32 bootavel + P2 Linux, assinatura 55aa')
PY

echo "USB IMG OK $OUT $(stat -c %s "$OUT") bytes (P1 UUID $P1_UUID, P2 OVSB-DATA ${P2_BLOCKS} blocos)"
