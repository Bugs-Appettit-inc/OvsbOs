# Instalador do OVSB — desenho (MVP)

> Status: desenho aprovado a partir dos levantamentos de 2026-12-13
> (host/ISO/GRUB + capacidades dentro do OVSB). Implementação por
> etapas, cada uma testada no QEMU antes da próxima.
> Relatório dos levantamentos: `~/workspace/levantamento-instalador-usb.md`
> (host) + levantamento in-OVSB (acesso a disco, FAT, ext2, syscalls).

## 0. O problema

Hoje a instalação é uma imagem de disco crua (7,5 GiB) gravada com
`dd`, já com as partições prontas (MBR + P1 FAT32 200 MiB de boot com
o kernel + P2 ext2 ~6,8 GiB de dados com `/home`). O Mateus quer uma
ISO normal: boota o sistema live, o instalador detecta o pendrive,
cria as partições, copia o kernel e os arquivos, instala o
bootloader, e o pendrive boota o OVSB com `/home` persistente.

## 1. O que já existe (reaproveitar)

| Peça | Onde | Estado |
|---|---|---|
| Escrita de setor cru no pendrive | `open("/dev/usbblk", O_RDWR)` + `pwrite64`, 512-alinhado, ≤ 4096 B/chamada | ✅ funciona hoje (`userland/usbtest.c`) |
| Disco interno invisível | sem driver AHCI/SATA/NVMe/IDE | ✅ segurança por ausência |
| Driver ext2 gravável | `kernel/src/kernel/ext2.rs` (read/write/create/mkdir/unlink/sync) | ✅ |
| `/bin/mkfs.ext2` | `userland/mkfs.ext2.c` (396 linhas, C nostdlib) | ✅ na ISO limpa — mas sem offset de partição (§3.2) |
| Leitura de MBR + mount `/home` do pendrive | `kernel/src/kernel/mbr.rs`, `kernel/src/kernel/block.rs` (backend USB), `userland/init.c:442-520` | ✅ (Fase 11, provado 9/9 no QEMU) |
| `/bin/dd` | coreutils no initramfs | ✅ (não validado em disco cru) |
| GRUB i386-pc | `grub-mkimage` + `boot.img` no host (`~/workspace/grub-duravel/`) | ✅ receita em `scripts/build-usb-image.sh` |
| Live ISO | `grub-mkrescue`, `kernel.elf` 141,7 MB, ISO 146,9 MB | ✅ boota no QEMU e no PC (BIOS) |

Receita do host (`scripts/build-usb-image.sh`, alvo `make usb`):
MBR msdos, P1 FAT32 1–201 MiB bootável (OVSB-BOOT, `/boot/kernel.elf`
+ `/boot/grub/grub.cfg`), P2 ext2 resto (OVSB-DATA, `/mateus
/convidado /etc /var/log`), GRUB `core.img` 167.136 B (15 módulos:
`part_msdos fat ext2 biosdisk normal configfile multiboot2 boot vbe
vga video_bochs video_cirrus gfxterm search echo`, prefix
`(hd0,msdos1)/boot/grub`) + `boot.img` nos 440 bytes do MBR +
`core.img` no setor 1.

## 2. Decisões de desenho

### 2.1. P1 é ext2, não FAT32 (desvio deliberado do `build-usb-image.sh`)

**Não existe driver FAT em lugar nenhum dentro do OVSB** (nem no
kernel, nem no userland; o GRUB lê FAT, o kernel não). Escrever um
driver FAT32 (formatar + criar arquivos) só pra P1 é o maior custo
do projeto e não agrega nada ao sistema depois.

O `core.img` do GRUB **já inclui o módulo `ext2`**. O GRUB lê
`/boot/kernel.elf` e `/boot/grub/grub.cfg` de uma P1 ext2 sem mudar
nada no `grub-mkimage`. O kernel nunca lê a P1 (só o GRUB lê), então
nada no boot muda. O instalador formata a P1 com o `mkfs.ext2`
existente e a popula pelo driver ext2 do kernel (mount como `/home`,
cópia por arquivos normais).

Fallback documentado: se o GRUB recusar a P1 ext2 no teste (não
esperado), o plano B é implementar escrita FAT32 mínima no userland
— não é o caminho principal.

### 2.2. De onde vem o `kernel.elf` — exportação da própria imagem

O kernel em execução não existe como arquivo no próprio initramfs
(não dá pra embutir nele mesmo) e não há driver ISO9660/ATAPI pra
reler o kernel do CD. Sem resolver isso, o instalador não tem de onde
tirar o kernel.

**Solução: o kernel exporta a própria imagem.** Novo dispositivo
`/dev/kernel` (só root, `0600`): ler dele devolve um ELF sintetizado
— cabeçalho ELF64 + program headers (um por segmento PT_LOAD,
definido pelos símbolos do linker script) + os bytes dos segmentos
copiados da memória (`.text`/`.rodata`/`.data` carregados;
`.rodata` contém o initramfs embutido; `.bss` é NOBITS,
`filesz=0, memsz>0`). O GRUB (multiboot2) só precisa do cabeçalho
ELF válido + segmentos + o magic multiboot2 dentro dos primeiros
32 KiB da imagem carregada — tudo presente na imagem sintetizada.

O instalador copia com `cp /dev/kernel /home/boot/kernel.elf` (ou
`dd`) depois de montar a P1. Nada é embutido duas vezes: a ISO não
cresce.

**Ressalva (`.data` mutado):** a `.data` em memória já foi mutada
pela sessão live (globais inicializados, flags, contadores). Copiar
a `.data` viva faria o kernel instalado bootar com estado sujo.
Mitigação preferida: no início do `kmain`, antes de qualquer init,
o kernel copia a `.data` pra um buffer de backup (medir o tamanho —
esperado poucos MB) e o `/dev/kernel` serve o backup nesse range.
Fallback, se o backup não for viável: a ISO carrega o `kernel.elf`
também como módulo Multiboot2 (o `grub.cfg` da ISO passa o arquivo
como módulo; o kernel lê os bytes pristinos do módulo pelo
`multiboot2` info) — custa o dobro do tamanho da ISO e +142 MB de
RAM no QEMU, então é plano B, não o principal.

### 2.3. Particionador é código do instalador, não `fdisk`

O BusyBox no initramfs tem applets `fdisk`/`mkfs.vfat`/`mkfs.ext2`
(confirmado por `strings`), mas nunca foram testados contra
`/dev/usbblk` e o `fdisk` provavelmente precisa do ioctl
`BLKGETSIZE64`, que o kernel não tem. O instalador escreve o MBR
direto (setor 0: `boot.img` + tabela de 2 entradas + `55aa`) com
`pwrite` — ~100 linhas, sem depender de ioctl nem de ferramenta
externa.

### 2.4. `mkfs.ext2` ganha offset de partição

O `mkfs.ext2` atual é partition-unaware: escreve o superbloco no
byte 1024 absoluto e zera o bloco 0. Rodar ele no `/dev/usbblk`
destruiria o MBR + P1. Novo argumento de offset (ex.:
`mkfs.ext2 /dev/usbblk@<lba> <rótulo>` ou `-o <lba>`): com offset,
não zera o bloco 0 do disco, só os blocos do FS, e soma o offset a
toda escrita. O instalador o chama por `fork`+`exec` pra P1 e P2.

### 2.5. Teto de 4 GiB por fd — fix no kernel

`FdEntry.off` é `u32`; `pread`/`pwrite` passam pelo mesmo teto. O
`mkfs.ext2` da P2 (~6,8 GiB) precisa escrever além de 4 GiB. Fix:
alargar o offset do fd pra `u64` no caminho de I/O (`block.rs` +
syscalls `lseek`/`pread`/`pwrite`). Sem isso, formatar a P2 grande
falha. (Montar/usar a P2 grande já funciona: o ext2 do kernel lê por
`block::read_sectors`, sem passar por fd.)

### 2.6. GRUB: blobs pré-gerados no host, embutidos no initramfs

`boot.img` (512 B) + `core.img` (167 KiB, mesmos 15 módulos e prefix
do `build-usb-image.sh`) são gerados no host no build da ISO
(`grub-mkimage`, passo novo no `Makefile`) e entram no initramfs
como `/boot/grub-boot.img` e `/boot/grub-core.img` (**fora** de
`#[cfg(feature = "dev-tests")]`, como o `mkfs.ext2` — vão na ISO
limpa). O instalador os grava com `dd`/`pwrite` (MBR 440 bytes +
`core.img` no setor 1). Extra no initramfs: ~168 KiB.

O `grub.cfg` vai como string embutida no instalador (template): usa
`search --no-floppy --label --set=root OVSB-BOOT` (rótulo, não UUID —
o `mkfs.ext2` já aceita rótulo), `timeout=5`, 2 entradas (normal +
modo texto), sem `video_bochs`/`video_cirrus`.

### 2.7. Layout do disco instalado (igual ao da imagem `dd`)

```
setor 0: MBR (boot.img + tabela + 55aa)
setor 1..: core.img do GRUB
P1: 1 MiB .. 1 MiB + P1_SIZE — ext2, LABEL=OVSB-BOOT, boot
    /boot/kernel.elf + /boot/grub/grub.cfg
P2: resto — ext2, LABEL=OVSB-DATA, /mateus /convidado /etc /var/log
```

P1 é dimensionada: `P1_SIZE = arredonda(kernel + 64 MiB, 1 MiB)`,
mínimo 200 MiB. P2 = resto do disco. Disco mínimo aceito: 1 GiB
(P1 + 512 MiB de P2). O instalador recusa kernel maior que a P1
com erro claro (não instala pela metade).

### 2.8. `partprobe` — reler a tabela de partições sem reboot

(Requisito do Mateus, 2026-12-13: depois de criar as partições, o
sistema tem que reler a tabela e enxergar as partições novas antes
de formatar e copiar — o equivalente ao `partprobe` dentro do OVSB.)

Hoje o `mbr.rs` só lê o MBR no mount do `/home` (acha a partição
`OVSB-DATA`) e **não existem nós de partição** (`/dev/usbblk1` não
existe; `USBBLK_SLOT` é único). O instalador precisa de mais:

- **Cache de partições no kernel** pra `/dev/usbblk` (e `/dev/vda`
  por simetria), populado na primeira leitura.
- **Ioctl de reler a tabela** (equivalente ao `BLKRRPART` do Linux)
  em `/dev/usbblk`: força a releitura do MBR e atualiza o cache.
  É o passo "partprobe" do instalador, logo depois de escrever o
  MBR — as partições novas passam a ser enxergadas sem reboot.
- **Nós de partição** `/dev/usbblk1`, `/dev/usbblk2` no devtmpfs,
  criados/removidos conforme o cache; leitura/escrita crua neles já
  vem com o offset da partição (o `mkfs.ext2` formata o nó direto,
  sem precisar do argumento de offset — que continua existindo como
  fallback).
- **Mount de partição escolhida**: a syscall de mount passa a
  aceitar `/dev/usbblk1`/`/dev/usbblk2` como origem (montar a P1 pra
  copiar o kernel, depois a P2 pra criar as homes — um FS por vez
  continua valendo, que é o que o fluxo do instalador usa).
- **`/bin/partprobe`** no userland: programa pequeno que chama o
  ioctl e lista as partições enxergadas (o instalador chama o ioctl
  direto ou faz `fork`+`exec` dele).

Prova no QEMU junto com o resto: instala, as partições novas são
enxergadas sem reboot (nós `/dev/usbblk1`/`usbblk2` aparecem depois
do partprobe), formata, copia, e o disco resultante boota.

### 2.9. Stage3 — o artefato de instalação é um tarball (ideia da amiga do Mateus)

Em vez de gravar a imagem de disco de 7,5 GiB, o sistema vai como um
**tarball stage3** (estilo Gentoo): pequeno de baixar, o instalador
extrai depois de particionar e reler a tabela (partprobe).

**Conteúdo do stage3** (`ovsbos-orra-stage3.tar.xz`, alvo novo
`make stage3` no host):

```
boot/kernel.elf          (o kernel com o initramfs embutido)
boot/grub/grub.cfg       (search --label OVSB-BOOT, timeout=5)
boot/grub/boot.img       (512 B)
boot/grub/core.img       (167 KiB, mesmos módulos/prefix do §2.6)
mateus/ convidado/ etc/ var/log/   (esqueleto do /home)
```

**Dois caminhos de instalação, mesmo artefato, mesmo layout final**
(P1 ext2 `OVSB-BOOT` com `boot/kernel.elf` + `boot/grub/grub.cfg`,
P2 ext2 `OVSB-DATA` com o esqueleto, GRUB no MBR + setor 1):

- **Manual a partir do Gentoo** (o caminho Gentoo de verdade, sem
  bootar ISO live nem `dd` de 7,5 GiB): `parted` cria MBR + P1 ext2
  200 MiB boot + P2 ext2 resto; `partprobe` (o do host) relê a
  tabela; `mkfs.ext2 -L OVSB-BOOT` na P1 e `-L OVSB-DATA` na P2;
  monta a P1 e extrai `boot/` do tarball; monta a P2 e extrai o
  esqueleto; instala o GRUB (`dd` do `boot.img` 440 bytes +
  `core.img` no setor 1, ou `grub-install`); desmonta; boota o
  pendrive.
- **Instalador da ISO live** (o que estamos construindo): particiona,
  partprobe, formata, coloca os arquivos, instala o bootloader — o
  mesmo resultado de extrair o stage3, mas com os arquivos vindos do
  sistema em execução (`/dev/kernel` + blobs do GRUB embutidos +
  esqueleto criado por `mkdir`), pra ISO não embutir o tarball duas
  vezes. Futuro opcional: o instalador aceitar um stage3 externo
  (extrair com o `tar` do BusyBox) pra instalar uma versão diferente
  da ISO live — não é MVP.

Verificação do stage3 no QEMU (lado host): imagem em branco,
particiona/formata/extrai/grava o GRUB a partir do host (simulando o
caminho manual do Gentoo), boota como `usb-storage`, prova desktop +
`/home` persistente.

**Procedimento manual exato (Gentoo, pendrive em `/dev/sdX` — confira
o dispositivo com `lsblk` antes; tudo no pendrive é apagado):**

```sh
# 1. Particiona: MBR + P1 ext2 200 MiB (boot) + P2 ext2 (resto)
parted /dev/sdX mklabel msdos
parted /dev/sdX mkpart primary ext2 1MiB 201MiB
parted /dev/sdX set 1 boot on
parted /dev/sdX mkpart primary ext2 201MiB 100%

# 2. Relê a tabela (os nós /dev/sdX1 e /dev/sdX2 aparecem)
partprobe /dev/sdX

# 3. Formata com os rótulos que o GRUB e o kernel procuram
mkfs.ext2 -L OVSB-BOOT /dev/sdX1
mkfs.ext2 -L OVSB-DATA /dev/sdX2

# 4. Extrai o boot/ do stage3 na P1
mount /dev/sdX1 /mnt/gentoo
tar -xJf ovsbos-orra-stage3.tar.xz -C /mnt/gentoo boot
umount /mnt/gentoo

# 5. Extrai o esqueleto do /home na P2
mount /dev/sdX2 /mnt/gentoo
tar -xJf ovsbos-orra-stage3.tar.xz -C /mnt/gentoo mateus convidado etc var
umount /mnt/gentoo

# 6. Instala o GRUB (boot.img nos 440 bytes do MBR, sem tocar na
#    tabela; core.img a partir do setor 1)
tar -xJf ovsbos-orra-stage3.tar.xz boot/grub/boot.img boot/grub/core.img
dd if=boot/grub/boot.img of=/dev/sdX bs=440 count=1 conv=notrunc
dd if=boot/grub/core.img of=/dev/sdX bs=512 seek=1 conv=notrunc
sync
```

Depois é só bootar pelo pendrive (BIOS, modo legacy). O `grub.cfg`
acha a P1 pelo rótulo `OVSB-BOOT` (`search --label`), então a ordem
dos discos não importa.

## 3. Fluxo do instalador (`/bin/ovsb-install`, CLI)

```
1. Detecta: /dev/usbblk presente? (readdir /dev; /proc/partitions 8:16)
   Se não houver pendrive: erro claro, sai.
2. Segurança: alvo é SEMPRE /dev/usbblk e nada mais. Recusa /dev/vda
   e qualquer outro caminho. Confere que é USB (nome + classe 8/6 se
   disponível). Disco interno nem aparece (sem AHCI) — defesa em
   profundidade, não dependência.
3. Mostra o disco (tamanho via lseek SEEK_END, modelo se disponível)
   e pede confirmação explícita (digitar o nome do dispositivo).
   Sem confirmação, não escreve nada.
4. Desmonta /home se estiver montado (umount2) — o instalador vai
   usar /home como ponto de montagem temporário das partições.
5. Escreve o MBR (boot.img + tabela + 55aa) e o core.img (setor 1).
6. **Partprobe**: ioctl de reler a tabela de partições em
   `/dev/usbblk` — `/dev/usbblk1` e `/dev/usbblk2` passam a existir
   sem reboot (§2.8). Confere que os dois nós apareceram.
7. `mkfs.ext2 /dev/usbblk1` (LABEL=OVSB-BOOT) e
   `mkfs.ext2 /dev/usbblk2` (LABEL=OVSB-DATA) por fork+exec.
8. Monta `/dev/usbblk1` como `/home`; cria `/boot`, `/boot/grub`;
   copia `/dev/kernel` -> `/boot/kernel.elf`; escreve
   `/boot/grub/grub.cfg`; sync; desmonta.
9. Monta `/dev/usbblk2` como `/home`; cria `/mateus`, `/convidado`,
   `/etc`, `/var/log`; sync; desmonta.
10. Verifica: relê o MBR (55aa + tipos 0x83 + flag boot na P1),
    remonta a P1 e confere `/boot/kernel.elf` (tamanho + magic ELF +
    magic multiboot2) e grub.cfg; remonta a P2 e confere o superbloco
    (e2fsck no host depois, no teste QEMU).
11. Imprime "instalado — reinicie e boote pelo pendrive" e sai.
```

Se qualquer passo falhar, o instalador para, diz o que falhou e não
deixa o disco "meio instalado" sem avisar (o MBR já escrito sem P1
válida é detectável na verificação — o instalador avisa pra rodar
de novo).

## 4. Onde cada parte vive

| Parte | Onde | Linguagem |
|---|---|---|
| `/dev/kernel` (exporta a própria imagem) | kernel, novo device + read handler + síntese ELF | Rust |
| Offset de fd `u64` | kernel, `block.rs` + syscalls | Rust |
| Partprobe: cache de partições + ioctl BLKRRPART + nós `/dev/usbblkN` + mount de partição (§2.8) | kernel, `mbr.rs`/`block.rs`/`syscall.rs`/devtmpfs | Rust |
| `mkfs.ext2` com offset | `userland/mkfs.ext2.c` (+ entrada já existente no initramfs) | C nostdlib |
| `/bin/ovsb-install` + `/bin/partprobe` | `userland/install.c` + `userland/partprobe.c` (novos; molde nostdlib + syscalls Linux crus) + regras no `userland/Makefile` + entradas em `initramfs.rs` fora de dev-tests | C |
| `grub-core.img` + `grub-boot.img` | gerados no host no build da ISO (`Makefile`, passo novo) → `userland/build/` → initramfs `/boot/grub-*.img` | build |
| Stage3 tarball (§2.9) | `make stage3` no host: `kernel.elf` + `grub.cfg` + blobs do GRUB + esqueleto do `/home` → `ovsbos-orra-stage3.tar.xz` | build |
| Lançamento | terminal no live (`ovsb-install`); menu do desktop depois (não no MVP) | — |
| Docs | `docs/instalador-ovsb.md` (este arquivo) | — |

Atenção: `include_bytes!` não dispara rebuild quando só o arquivo
embutido muda — `touch kernel/src/kernel/initramfs.rs` antes do
`make iso` depois de mexer no initramfs.

## 5. Segurança (obrigatório)

- Alvo único e fixo: `/dev/usbblk`. Qualquer outro caminho é
  recusado, sem exceção.
- Sem driver AHCI/SATA/NVMe/IDE no kernel — **não criar um** pra
  este projeto. O instalador nunca enxerga o disco interno.
- Confirmação explícita antes de qualquer escrita destrutiva.
- O instalador não monta nada fora de `/home` e não executa nada do
  disco-alvo (o loader só lê initramfs).
- Sem rede, sem download, sem conta: tudo local, na ISO live.

## 6. Testes (QEMU, um build + um boot por teste)

Harness de referência: `tests/dbg-usbhome.py` (boota a ISO **sem**
disco virtio, imagem-alvo 8 GiB como `usb-storage`, 2 boots com
`system_reset` via QMP, confere persistência no host com `e2fsck` +
`debugfs`). QEMU durável em `~/workspace/qemu-x86/` (env em
`~/AGENTS.md`; display próprio por agente — nunca `pkill` amplo).

1. **`/dev/kernel`**: boota a ISO live, lê `/dev/kernel`, confere
   ELF válido + magic multiboot2 + tamanho ≈ `kernel.elf`; compara
   os segmentos com o `kernel.elf` do host.
2. **`mkfs.ext2` com offset**: formata uma região de partição num
   disco USB virtual, confere com `e2fsck` no host + mount no OVSB.
3. **Instalador completo**: boota a ISO live com disco USB virtual
   em branco (8 GiB, `truncate`), roda o instalador, `system_reset`
   via QMP, boota do USB instalado (sem CD), prova desktop + `/home`
   persistente (escreve marcador, reboota, confere). No host:
   `e2fsck -n` na P2 extraída (`dd skip=201`) e `mdebugfs`/`mdir`
   na P1.
4. **Segurança**: roda o instalador sem pendrive (recusa), com
   `/dev/vda` presente (não toca nele), e com confirmação negada
   (não escreve nada — disco em branco intacto).

Comando base (ISO live + alvo USB em branco):

```bash
export PATH="$HOME/workspace/qemu-x86/usr/bin:$HOME/.cargo/bin:$PATH"
export LD_LIBRARY_PATH="$HOME/workspace/qemu-x86/usr/lib/x86_64-linux-gnu:$HOME/workspace/qemu-x86/lib/x86_64-linux-gnu:$LD_LIBRARY_PATH"
export QEMU_MODULE_DIR="$HOME/workspace/qemu-x86/usr/lib/x86_64-linux-gnu/qemu"
export __EGL_VENDOR_LIBRARY_DIRS="$HOME/workspace/qemu-x86/usr/share/glvnd/egl_vendor.d"
Xvfb :96 -screen 0 1280x800x24 &
truncate -s 8G /tmp/alvo-usb.img
qemu-system-x86_64 -m 1024 -L ~/workspace/qemu-x86/usr/share/qemu \
  -display gtk -device virtio-gpu-pci \
  -device qemu-xhci,id=xhci -device usb-kbd,bus=xhci.0 -device usb-mouse,bus=xhci.0 \
  -drive file=/tmp/alvo-usb.img,if=none,id=usbstick,format=raw \
  -device usb-storage,bus=xhci.0,drive=usbstick \
  -serial file:build/serial-instalador.log -cdrom build/ovsbos-orra.iso -boot d \
  -qmp unix:/tmp/qmp-instalador.sock,server,nowait
```

Não anexar disco virtio (com `/dev/vda` o `init` monta ele primeiro
e o alvo não vira `/home`).

## 7. O que NÃO entra no MVP

- Driver FAT (P1 é ext2 — §2.1).
- Driver AHCI/SATA (segurança — §5).
- GUI/TUI do instalador (CLI no terminal; menu do desktop depois).
- Redimensionar P2 num pendrive maior (fora do MVP; documentado
  como follow-up no plano do pendrive §5.5 P6).
- EFI/UEFI (o PC é BIOS; a ISO live local não tem EFI).
- Instalação pela rede.
