# OvsbOS-ORRA no PC real via pendrive — plano de build e boot

> Investigação + plano. **NÃO é o build final**: nada aqui foi buildado,
> testado no hardware real nem commitado. Data: 2026-12-12.
> Repo investigado: `~/workspace/ovsbk-orra/`, branch `roadmap/fase1-addrspace`,
> HEAD `93eeb60`. ISO de referência: `~/workspace/ovsbk-orra-i22/build/ovsbos-orra.iso`
> (91.140.096 bytes, 2026-12-12 01:22, VERSION 0.1.4).
> Escopo: Fase 11 do roadmap (`docs/ROADMAP-NOVAS-FASES.md`) — hardware real
> via pendrive, revertendo a decisão de 2026-12-08 ("ORRA só no QEMU").
> O levantamento dos drivers que faltam (DRM/KMS, AHCI, USB etc.) é de um
> agente irmão; este documento cobre **build, boot e persistência**.

## 0. Resumo executivo

- **A ISO atual já é bootável por pendrive via `dd`, em BIOS legado.**
  O `grub-mkrescue` gera El Torito + MBR bootável (`grub2-mbr`,
  partição tipo `0xcd`, flag boot `0x80`, assinatura `55aa`). O PC
  gabicnt-2 boota em **BIOS (GRUB i386-pc)**, não UEFI — então o modo
  BIOS da ISO basta. A ISO local **não tem entrada EFI** (a ISO do CI
  é híbrida BIOS+UEFI; a local, não).
- **O sistema inteiro vive dentro do `kernel.elf`.** Não há initramfs
  separado nem módulo Multiboot: o initramfs é embutido no kernel em
  tempo de compilação (`include_bytes!`, 616 arquivos) e o GRUB carrega
  **só** o `kernel.elf`. Sem disco, o sistema sobe (live em RAM); com
  disco virtio-blk, monta `/home` ext2.
- **O que falta para o PC real é driver, não boot.** O GRUB boota o
  kernel em hardware real do mesmo jeito que no QEMU (Multiboot2 +
  VBE). Os bloqueios reais são: sem virtio-gpu (vídeo cai no fallback
  VBE), sem virtio-blk (sem `/home`), sem virtio-net/AC97, teclado/mouse
  dependem de PS/2 ou do xHCI (que já existe e já cita o PCH do i3-3220).
- **Persistência é um item a implementar, não algo que já existe.**
  Hoje o OVSB só é "persistente" no QEMU via disco virtio-blk
  (`/dev/vda` + ext2 em `/home`). No pendrive, o dispositivo equivalente
  (`/dev/usbblk`, BOT+SCSI via xHCI) **existe como bloco cru, mas não
  está ligado à camada de bloco nem ao ext2**, e o kernel **não sabe ler
  tabela de partições (MBR/GPT)**. Ver seção 5.
- **Regra de segurança do usuário (2026-12-12): persistência SÓ no
  pendrive.** Nada de ler nem escrever no SSD do Gentoo (`/dev/sda`)
  nem no HD de dados (`/dev/sdb`). Hoje isso é garantido por ausência de
  driver: **não existe driver AHCI/ATA/SATA no kernel**, então o OVSB
  nem enxerga os discos internos. Se um dia houver driver AHCI, será
  preciso um bloqueio explícito (só montar o pendrive).

## 1. Como a ISO atual é construída

### 1.1. Pipeline (`Makefile`, raiz do repo)

```
make -C userland          # ELFs estáticos do userland -> userland/build/*.elf
make -C kernel            # kernel Rust (target x86_64-unknown-none) -> kernel.elf
cp kernel.elf build/iso/boot/kernel.elf
printf ... > build/iso/boot/grub/grub.cfg
grub-mkrescue -o build/ovsbos-orra.iso build/iso
```

- `make` / `make iso` = ISO limpa (sem testes). `make dev`
  (`DEV_TESTS=1`) embute os programas de teste no initramfs.
- Dependências do host (Ubuntu): `nasm, qemu-system-x86, grub2-common,
  grub-pc-bin, xorriso, mtools` + Rust via rustup. **Sem `grub-pc-bin`
  o `grub-mkrescue` gera ISO sem boot El Torito** (já aconteceu em
  2026-12-03: SeaBIOS "Boot failed: Could not read from CDROM").
- CI (`.github/workflows/build-iso.yml`): mesmo `make`, smoke test de
  boot no QEMU, publica a ISO como artefato e, em tag `vX.Y.Z`, na
  Release. A ISO não é versionada no git.

### 1.2. O que vai dentro da ISO

| Item | Onde | Tamanho (i22) | Obs. |
|---|---|---|---|
| `boot/kernel.elf` | staging `build/iso/boot/` | 86.017.016 B (i22, dev, com testes) / 55.939.744 B (limpa, `ovsbk-orra/build/`) | kernel + **todo o userland embutido** |
| `boot/grub/grub.cfg` | staging | — | ver 1.3 |
| `boot/grub/i386-pc/eltorito.img` + módulos GRUB | gerado pelo `grub-mkrescue` | — | boot El Torito BIOS |
| MBR `grub2-mbr` | setor 0 | — | imagem híbrida, ver 1.4 |

- **Não há**: initramfs separado, disco virtual dentro da ISO, kernel
  separado, módulos Multiboot. O `disk/ovsbos-disk.img` (64 MiB, ext2)
  **não vai na ISO** — no QEMU ele é anexado à parte
  (`-drive file=...,if=virtio,format=raw`) e vira o `/home`.
- O initramfs é embutido no `kernel.elf` via
  `kernel/src/kernel/initramfs.rs` (`include_bytes!(concat!(env!("OVSB_OS_ROOT"),
  "/userland/build/*.elf"))`, caminho resolvido por `OVSB_OS_ROOT` em
  `kernel/build.rs`). São **616 arquivos** embutidos (shell, init, X,
  fvwm, st, WebKit/Surf, fontes, etc.). Por isso o `kernel.elf` tem
  56–86 MB e a ISO tem 61–91 MB.
- RAM: o QEMU roda com `-m 1024`. O PC tem 7,7 GB — RAM não é problema.

### 1.3. `grub.cfg` (conteúdo exato, gerado pelo Makefile)

```
insmod vbe
insmod vga
insmod video_bochs
insmod video_cirrus
set gfxmode=1024x768x32
set gfxpayload=keep
terminal_output gfxterm
set timeout=0
menuentry "OvsbOS ORRA" {
    multiboot2 /boot/kernel.elf
    boot
}
```

Pontos de atenção para o hardware real:

- `timeout=0`: **não há menu** — boota direto. Para o pendrive,
  recomenda-se `timeout=5` + uma segunda entrada (ex.: modo de
  diagnóstico/texto) para não ficar sem saída se o modo gráfico falhar.
- `gfxmode=1024x768x32`: o GRUB programa o modo VBE e entrega o
  framebuffer na tag Multiboot2. O header Multiboot2 do kernel
  (`kernel/src/boot/boot.asm`) pede exatamente 1024x768x32 na tag 6
  (framebuffer, flag "obrigatório"). 1280x800 **não** é modo VBE padrão
  e o GRUB entregaria fb de texto (já documentado no `boot.asm`).
- Os módulos `video_bochs`/`video_cirrus` são do QEMU; em hardware real
  são inócuos (o que vale é o `vbe` + a VBIOS da placa).

### 1.4. A ISO já é híbrida (verificado na i22)

Verificação com `xorriso -report_el_torito` + leitura do MBR:

- El Torito: `-b '/boot/grub/i386-pc/eltorito.img' -no-emul-boot
  -boot-load-size 4 -boot-info-table --grub2-boot-info`.
- MBR: assinatura `55aa`; partição 0: `boot=0x80 type=0xcd
  lba=1 sectors=119263` (a ISO inteira como partição); `--grub2-mbr
  --protective-msdos-label --mbr-force-bootable`.
- `file`: `ISO 9660 CD-ROM filesystem data (DOS/MBR boot sector)
  'ISOIMAGE' (bootable)`.

**Conclusão: `dd if=ovsbos-orra.iso of=/dev/sdX` já boota em BIOS.**
Não precisa de `isohybrid` (o `grub-mkrescue` já faz o equivalente).
O que **não** há na ISO local: entrada EFI (a ISO do CI é híbrida
BIOS+UEFI porque o `grub-mkrescue` do runner inclui EFI; a local não).
Como o gabicnt-2 é BIOS, isso não bloqueia nada — EFI é opcional/futuro.

## 2. Como o boot funciona

### 2.1. Sequência

```
BIOS -> MBR grub2-mbr -> core.img/El Torito -> GRUB (gfxterm, gfxmode 1024x768x32)
  -> multiboot2 /boot/kernel.elf
  -> boot.asm (_start, 32 bits): markers 'B'/'K' na serial COM1
  -> salva magic + ponteiro Multiboot2, long mode, GDT64, zera .bss
  -> kmain(magic, mb_info) em Rust (kernel/src/kernel/main.rs)
```

### 2.2. O que o kernel espera encontrar no boot

- **Magic Multiboot2 + info**: mapa de memória (usado por
  `addrspace::frame_init`), tag de framebuffer tipo 8 (usado por
  `vesa.rs`), endereço do fb. Sem a tag de fb, cai nos fallbacks (2.3).
- **Nada de disco**: o boot **não precisa** de disco. O initramfs está
  dentro do `kernel.elf`. O `/bin/init` (PID 1, userspace, vindo do
  initramfs) tenta montar `/home` e **segue sem ele se falhar**
  (best-effort, 10 tentativas de 200 ms — ver 2.4).
- **Serial COM1 (0x3F8, 38400 8N1, polling)**: todo o log de boot do
  kernel vai para a serial. No QEMU é `-serial stdio/file:`. **No PC
  real não há serial acessível** — os writes vão para o nada (inofensivos).
  Diagnóstico no hardware real = só a tela (e o padrão de teste do fb).

### 2.3. Vídeo no boot — cadeia de fallback (`drivers/vesa.rs::init`)

1. **virtio-gpu** (preferido): scanout em BSS, `TRANSFER_TO_HOST_2D`.
   **Não existe no PC real** — some da cadeia.
2. **VBE via Multiboot2**: GRUB programa 1024x768x32 e entrega o endereço
   físico do fb; o kernel mapeia com `map_2mb_range`. **Este é o caminho
   do hardware real** — depende da VBIOS da placa (Intel HD 2500 ou
   GT 610, a que for primária na BIOS) oferecer o modo VBE 1024x768x32.
   VBE é padrão em BIOS legado; deve funcionar nas duas placas.
3. **Bochs DISPI direto** (portas VGA do QEMU): **só QEMU**, não existe
   no PC real.
4. Falha (`-1`): `[VESA] no framebuffer` — só aparece na serial.

**Sem framebuffer não há console de texto de reserva**: o kernel não
tem driver de texto VGA (0xB8000). Sem fb, o X não sobe (`/dev/fb0`
sem mmap), o splash/greeter não desenham e o sistema fica "cego"
(rodando, mas sem nada na tela e sem serial). Esse é o ponto de falha
nº 1 no hardware real — ver seção 6.

### 2.4. Subida do sistema (`main.rs` + `userland/init.c`)

Ordem no `kmain`: `frame_init`/`physmap_init` → spawn `/bin/init`
(PID 1, panic se falhar) → thread `kpoll` (PID 2: scheduler, poll de
teclado/mouse/USB, flush do display a 10 Hz) → IDT/TSS/syscall →
teclado PS/2 → mouse PS/2 → `vesa::init` → `virtio_blk::init`
(opcional) → `virtio_net::init` (opcional) → `ac97::init` (opcional)
→ `xhci::init` (opcional) → `user_test` → `enter_userland`.

O `/bin/init` (userspace): splash → **mount de `/home`** → cria
`/home/mateus`, `/home/convidado`, `/home/etc`, `/home/var/log` →
sobe shell + `xstart` (X + greeter + fvwm). O mount hoje é:

```c
for (i = 0; i < 10 && mr != 0; i++) {
    mr = sys5(SYS_MOUNT, "/dev/vda", "/home", "ext2", 0, 0);
    if (mr != 0) sleep_ms(200);
}
```

Sem disco, o login usa a senha padrão do initramfs e o `wtmp` não
existe — o sistema segue. Ou seja: **o modo live atual já funciona sem
disco; a persistência é só o mount de `/home` dando certo no pendrive.**

### 2.5. Drivers no boot — o que é específico do QEMU

| Recurso | No QEMU | No PC real (gabicnt-2) | Arquivo |
|---|---|---|---|
| Vídeo | virtio-gpu (`-vga virtio` / `-device virtio-gpu-gl-pci`) | **falta**: VBE via GRUB é o fallback (deve funcionar); 3D/DRM i915 é trabalho do agente irmão | `drivers/virtio_gpu.rs`, `drivers/vesa.rs` |
| Disco `/home` | virtio-blk (`-drive if=virtio`) → `/dev/vda` | **falta**: sem virtio-blk; pendrive via xHCI+BOT existe como `/dev/usbblk` cru, mas **não** alimenta o ext2 (ver §5) | `drivers/virtio_blk.rs`, `kernel/block.rs`, `kernel/ext2.rs` |
| Rede | virtio-net (`-device virtio-net-pci`) | **falta**: e1000/rtl8139 é trabalho do agente irmão | `drivers/virtio_net.rs` |
| Som | AC97 (`-device AC97`) | **falta**: HDA é trabalho do agente irmão | `drivers/ac97.rs` |
| Teclado | PS/2 (portas 0x60/0x64) + USB HID via xHCI | PS/2 depende do 8042 da placa; **USB HID via xHCI já existe** e injeta scancode no mesmo caminho do PS/2 (`keyboard_inject_scancode`) | `kernel/keyboard.rs`, `drivers/xhci.rs` |
| Mouse | PS/2 + HID mouse via xHCI | idem teclado; xHCI já trata HID mouse (proto 2) | `drivers/ps2_mouse.rs`, `drivers/xhci.rs` |
| USB | `qemu-xhci` (PCI 1b36:000d) | **xHCI já mira hardware real**: o driver cita `Intel PCH 8086:1e31` — o PCH Panther Point do i3-3220 é justamente esse (a validar no aparelho) | `drivers/xhci.rs` (2470 linhas) |
| Disco interno | — (não existe no QEMU) | **não existe driver AHCI/ATA/SATA**: o OVSB nem enxerga SSD/HD (garantia de segurança atual, ver §0) | — (ausência verificada por grep) |
| Timer | PIT 1000 Hz + IRQ0 | PIT existe em PC real (legado) | `drivers/pit.rs`, `drivers/pic.rs` |
| Serial | COM1 → log de boot | sem serial no PC: log perdido | `kernel/main.rs` (COM1 0x3F8) |

Comandos QEMU de referência (testes): desktop usa
`qemu-system-x86_64 -m 1024 -vga virtio -display none -serial file:LOG
-cdrom build/ovsbos-orra.iso -boot d`; os testes de apps/ext2 somam
`-drive file=DISK,if=virtio,format=raw`, `-device qemu-xhci` +
`usb-kbd`/`usb-mouse` + pendrive `usb-storage` 16M, AC97, virtio-net.

## 3. Imagem de pendrive — desenho

### 3.1. Opção 0 (já funciona hoje): ISO híbrida pura via `dd`

```
dd if=ovsbos-orra.iso of=/dev/sdX bs=4M status=progress conv=fsync
```

Boota em BIOS, sistema live em RAM, **sem persistência** (tudo perdido
no reboot; `/home` não monta porque não há virtio-blk). Serve como
**primeiro teste de boot no hardware real** (valida GRUB + VBE + xHCI
antes de mexer em persistência).

### 3.2. Opção recomendada: imagem `.img` particionada, tudo no pendrive

Layout da imagem (tamanho fixo de build, **7 GiB** — o pendrive do
usuário tem **8 GB de mercado = 8.000.000.000 bytes ≈ 7,45 GiB
úteis**; uma imagem de 8 GiB, 8.589.934.592 bytes, **não caberia**
nele. 7 GiB = 7.516.192.768 bytes, cabe com ~480 MB de folga. A
partição de dados fica com ~6,8 GiB — folga de sobra pro Minecraft
1.7.10 + assets + saves, que é coisa de centenas de MB):

```
setor 0: MBR (GRUB i386-pc, grub2-mbr) + tabela de partições MBR
┌──────────────────────────────────────────────────────────────┐
│ P1  boot+sistema   ~200 MiB   FAT32 ou ext2                  │
│     /boot/grub (i386-pc), /boot/kernel.elf                   │
│     (o GRUB lê o kernel daqui; não é ISO9660, é partição)    │
├──────────────────────────────────────────────────────────────┤
│ P2  persistente    resto      ext2  (LABEL=OVSB-DATA)         │
│     montada em /home no boot; casas, configs, documentos      │
│     (o OVSB já usa ext2 — ver §5.2 sobre os poréns)           │
└──────────────────────────────────────────────────────────────┘
(EFI System Partition só se um dia quiser UEFI — hoje o PC é BIOS,
 não precisa. Não criar por enquanto: menos uma partição p/ errar.)
```

Por que não "ISO + partição de persistência anexada" (estilo Debian
live com `-append_partition`)? Porque o kernel hoje **não lê tabela de
partições** (§5.3): tanto faz o formato se o kernel não souber achar a
partição. O desenho acima assume que a leitura de MBR será implementada
(§5.3, passo 1) — e aí tanto a `.img` particionada quanto a ISO com
partição anexada funcionam; a `.img` é preferível porque o GRUB
instala o boot direto na MBR/partição e o layout é o de um disco
normal, mais fácil de diagnosticar no host (`fdisk -l`, `mount`).

### 3.3. Passos exatos para gerar a imagem (a partir do build atual)

Pré-requisitos no host: os mesmos do `make` + `grub-pc-bin`,
`xorriso`, `mtools`, `e2fsprogs` (`mke2fs`), `parted`/`sfdisk`,
`losetup`, `kpartx` (ou `partprobe`).

```bash
# 1. Build normal (gera build/kernel.elf; a ISO não é mais o artefato)
make            # ou: make dev   (só p/ imagem de testes)

# 2. Criar a imagem vazia e particionar (MBR, BIOS). 7 GiB, não 8:
#    o pendrive de 8 GB de mercado tem ~7,45 GiB úteis (ver §3.2).
truncate -s 7G build/ovsbos-orra-usb.img
parted -s build/ovsbos-orra-usb.img mklabel msdos
parted -s build/ovsbos-orra-usb.img mkpart primary fat32 1MiB 201MiB
parted -s build/ovsbos-orra-usb.img mkpart primary ext2 201MiB 100%
parted -s build/ovsbos-orra-usb.img set 1 boot on

# 3. Formatar P1 (FAT32 p/ o GRUB ler sem depender de ext2 no GRUB)
#    e P2 (ext2, o FS que o OVSB já sabe montar)
LOOP=$(sudo losetup -f --show -P build/ovsbos-orra-usb.img)
sudo mkfs.vfat -F 32 -n OVSB-BOOT ${LOOP}p1
sudo mke2fs -t ext2 -L OVSB-DATA ${LOOP}p2

# 4. Instalar o GRUB BIOS na MBR + arquivos em P1
sudo mount ${LOOP}p1 /mnt/usb-boot
sudo grub-install --target=i386-pc --boot-directory=/mnt/usb-boot/boot \
    --modules="part_msdos fat ext2 biosdisk" ${LOOP}
sudo cp build/kernel.elf /mnt/usb-boot/boot/kernel.elf
# grub.cfg: igual ao da ISO, mas com timeout=5 e entrada de fallback
# (ver §3.4) e root apontando p/ P1
sudo umount /mnt/usb-boot

# 5. Povoar P2 (opcional no build): criar /mateus, /convidado, /etc,
#    /var/log — ou deixar o /bin/init criar no primeiro boot (ele já
#    faz isso quando o /home monta; ver §2.4)
sudo mount ${LOOP}p2 /mnt/usb-data
sudo mkdir -p /mnt/usb-data/{mateus,convidado,etc,var/log}
sudo umount /mnt/usb-data
sudo losetup -d $LOOP

# 6. Verificar: fdisk -l, fsck, e boot de fumaça no QEMU com o .img
#    como disco USB (-drive file=...,if=none,id=stick + -device
#    usb-storage,drive=stick) ANTES de levar ao PC real.
```

Notas:

- `grub-install` no loop device instala o `core.img` no espaço entre
  o MBR e a P1 (por isso a P1 começa em 1 MiB) — é o layout padrão de
  disco BIOS, diferente da ISO (El Torito). **Não usar `grub-mkrescue`
  para a imagem com persistência**: ele gera ISO9660, não disco
  particionado.
- **Variante sem loop device (implementada em
  `scripts/build-usb-image.sh`, alvo `make usb`):** a VM de build não
  tem `/dev/loop` (sem módulo loop, `mknod` não permitido) nem
  `/tmp` grande (tmpfs de 512 MB) — então o script faz tudo em
  arquivos, sem montar nada e sem root: `parted` direto no arquivo,
  `mkfs.vfat -C`/`mke2fs` em arquivos-imagem, `mtools` p/ povoar a
  FAT32, e o GRUB via `grub-mkimage` (módulos como argumentos
  posicionais, não `--modules`) + `dd` do `boot.img` (440 bytes do
  MBR, tabela de partições intacta) e do `core.img` (setor 1) — o
  equivalente exato do `grub-install` do passo 4. O `mke2fs` espera
  o tamanho em blocos de 1 KiB (passar blocos-4K × 4, senão a P2 sai
  com 1/4 do tamanho). O staging fica ao lado da saída (disco de
  verdade), não no `/tmp`.
- O `kernel.elf` continua sendo o único arquivo de boot carregado
  (`multiboot2 /boot/kernel.elf`). Nada muda no `boot.asm`.
- O tamanho de 7 GiB é o do pendrive do usuário (8 GB de mercado,
  ~7,45 GiB úteis): o `kernel.elf` tem 56–86 MB e o initramfs já está
  dentro dele; P1 de 200 MB sobra. P2 com ~6,8 GiB. Pendrive
  recomendado: o dele, 8 GB, USB 3.0 de preferência (o xHCI do PC é
  USB 3.0; USB 2.0 funciona, mas o boot e o sync ficam mais lentos).
- **Crescimento da P2**: se a imagem for gravada num pendrive maior
  que 7 GiB, o resto fica sem uso até alguém expandir a partição
  (no host com `gparted`, ou no primeiro boot pelo próprio OVSB —
  decidir na implementação; ver §5.4). A P2 de ~6,8 GiB tem ~55
  grupos ext2 de 32768 blocos (4 KiB) — abaixo do teto de 64 grupos
  do mount do kernel, mas perto: não crescer a imagem sem conferir
  o teto (o agente de kernel está verificando o limite de 64 grupos).

### 3.4. `grub.cfg` proposto para o pendrive

```
insmod vbe
insmod vga
set gfxmode=1024x768x32
set gfxpayload=keep
terminal_output gfxterm
set timeout=5
set default=0

menuentry "OvsbOS ORRA (pendrive)" {
    search --no-floppy --fs-uuid --set=root <UUID-da-P1>
    multiboot2 /boot/kernel.elf
    boot
}

menuentry "OvsbOS ORRA (modo texto / sem VBE)" {
    search --no-floppy --fs-uuid --set=root <UUID-da-P1>
    # sem gfxmode: o GRUB entrega fb de texto; o kernel cai no
    # fallback e o diagnóstico vai p/ serial (só útil com serial;
    # no PC real serve p/ confirmar que o kernel ao menos bootou,
    # se houver algum sinal — ver §6, risco R1)
    multiboot2 /boot/kernel.elf
    boot
}
```

Mudanças em relação à ISO: `timeout=5` (dá tempo de escolher),
`search --fs-uuid` (acha a P1 mesmo que a ordem dos discos mude),
segunda entrada de fallback, sem `video_bochs`/`video_cirrus`
(inúteis fora do QEMU).

## 3.5. Performance: VESA agora, DRM i915 depois (alvo: Minecraft 1.7.10)

> **Expectativa certa:** o pendrive com VESA 2D é o primeiro passo —
> boot + desktop + persistência no hardware real. **Ele sozinho não
> faz o Minecraft rodar jogável.** O motivo do usuário querer a
> máxima performance do hardware é rodar o **Minecraft 1.7.10** no
> OVSB (Fase 12, `docs/minecraft-1.7.10-investigacao.md`), e o jogo
> jogável depende do driver 3D no hardware real — sem ele, não há
> OpenGL de desktop no PC real. Não prometer Minecraft junto com o
> pendrive: são dois degraus, e o pendrive é o primeiro.

**O que o boot por VESA deixa de aproveitar (hoje):**

- A GPU fica parada: o GRUB programa 1024x768x32 via VBIOS e o
  kernel só usa o framebuffer como `/dev/fb0` (2D, sem aceleração,
  sem mudança de resolução em tempo de execução, sem vsync de
  verdade). Não há EGL/GLES no hardware real — o build do Mesa do
  OVSB só tem o driver virgl, que precisa do virtio-gpu (só QEMU).
- Sem power management nem reclocking da GPU: a HD 2500 roda no
  modo que a VBIOS deixou; os clocks cheios e o gerenciamento de
  energia só existem com driver de verdade.
- Resolução fixa em 1024x768 (o que o GRUB programou); trocar
  exige regravar o `grub.cfg` e rebootar.

**O que o driver 3D vai destravar quando chegar (fora do MVP):**

- Driver **DRM/KMS i915** (port do Linux) + **Mesa crocus**
  (Gallium, Gen4–Gen7) na **HD 2500 integrada**: aceleração OpenGL
  de verdade, modesetting (resolução em tempo de execução), power
  management/reclocking funcionais no Mesa. É o caminho de
  performance máxima — ver §6 da investigação do Minecraft.
- Com ele, o Minecraft 1.7.10 vira plausível no hardware real: a
  estimativa da investigação é 30–60 FPS no Linux (i3-3220 + HD 2500,
  configurações baixas) e menos que isso no OVSB (kernel e Mesa
  jovens) — mas é a única configuração jogável. No QEMU a estimativa
  é 1–5 FPS (TCG + virgl + gl4es: só prova de conceito). Paliativo
  llvmpipe (software): 5–15 FPS em resolução baixa, e nem está no
  build do Mesa hoje.
- **GT 610 fora:** o nouveau em Fermi não tem reclocking (placa presa
  nos clocks de boot, ~270 MHz) e o driver 390 da NVIDIA é binário
  fechado, impossível no OvsbK. No OVSB, integrada é o caminho; a
  GT 610 com o 390 só vale no Linux (Gentoo), não no OVSB.

**O desenho do pendrive NÃO bloqueia o 3D depois (garantias):**

- O `grub.cfg` com VESA é uma **escolha de boot, não uma trava
  permanente**: o GRUB programa o modo e entrega o fb na tag
  Multiboot2; quando o DRM/KMS chegar, ele assume o display
  (modesetting próprio) como qualquer driver KMS faz ao tomar o
  lugar do fb de boot. Nada na imagem fixa o vídeo no VBE.
- Nada na imagem assume que "o fb é sempre o VBE": o splash, o X
  e o desktop usam `/dev/fb0` (abstração do kernel), e a cadeia de
  fallback do `vesa.rs` já é virtio-gpu → VBE → DISPI — um backend
  DRM entraria como mais um (preferido) nessa cadeia, sem tocar na
  imagem, no GRUB ou na persistência.
- O layout do disco (P1 FAT32 + P2 ext2) é só armazenamento; não
  tem nada a ver com vídeo e não muda quando o 3D chegar. O
  `kernel.elf` continua sendo o único arquivo de boot.
- **Trocas do MVP registradas:** nenhuma decisão do MVP reduz a
  performance futura. O que limita a performance hoje e NÃO foi
  introduzido pelo MVP: o alocador de frames do kernel só usa
  [1 MB, 2 GB) dos 7,7 GB do PC (ver gaps §5) — para o Minecraft
  (heap de ~1 GB) 2 GB bastam, mas usar a RAM toda é trabalho
  futuro, fora do MVP; e o boot por VESA é 1024x768 fixo até o KMS
  chegar. A segunda entrada do GRUB ("modo texto / sem VBE") existe
  só como fallback de diagnóstico, não como modo de uso.

## 4. O que o PC gabicnt-2 precisa (verificado)

- **Boot: BIOS legado, GRUB i386-pc.** Confirmado nas notas de
  2026-12-05/06: SSD (Gentoo) é `/dev/sda` (sda1 `/boot` 1G, sda2 swap
  4G, sda3 `/` 106,8G), HD é `/dev/sdb` (sdb1 Debian, sdb3 Haiku befs,
  sdb4 dados 136G — **não apagar**, sdb5 ntfs). Boot pelo SSD em 10 s.
  O menu de boot do PC é pela BIOS (tecla a confirmar na tela de POST;
  geralmente F12/F8/Esc/Del — **não registrado qual é neste PC**).
- **CPU**: i3-3220 (Ivy Bridge, 2 núcleos/4 threads, AVX) — 64 bits,
  Multiboot2 + long mode OK; sem dependência de AVX no kernel.
- **Vídeo**: Intel HD 2500 (integrada) + GT 610 (GF119, Fermi). Qual
  das duas é primária depende da BIOS. VBE deve funcionar nas duas;
  aceleração 3D é outro projeto (agente irmão). Nota de 2026-12-05: no
  Haiku a GT 610 só rodava em VESA genérico — mesmo cenário aqui.
- **USB**: PCH Panther Point — o driver xHCI já cita o ID
  `8086:1e31` (Intel PCH) como suportado. Teclado/mouse USB via xHCI
  são o caminho principal de entrada (PS/2 como fallback, se a placa
  tiver 8042 ativo).
- **RAM**: 7,7 GB — folga total (QEMU usa 1 GB).
- **Rede/som no PC real**: sem driver ainda (virtio-net/AC97 não
  existem fora do QEMU) — fora do escopo deste plano.

## 5. Persistência no pendrive — o que falta implementar

> **Estado atual: o OVSB hoje só roda live.** No QEMU, a persistência
> existe via disco virtio-blk (`/dev/vda`, ext2, `/home`). No pendrive,
> **nada disso existe ainda**: é um item a mais a implementar, listado
> abaixo em ordem de dependência. Não prometer persistência antes de
> cada passo estar validado no aparelho.

### 5.1. O que já existe (reaproveitar)

- **`/dev/usbblk`**: pendrive USB como bloco cru, leitura/escrita por
  setor via xHCI BOT+SCSI (`drivers/xhci.rs`: `usbblk_ready()`,
  `usbblk_capacity_sectors/bytes()`, `usbblk_read/write_user()`; VFS em
  `compat/linux/syscalls.rs`, FD `FD_USBBLK`). Validado no QEMU pelo
  `/bin/usbtest` (escreve padrão LCG nos setores 100..107 e relê).
  É o **dispositivo-fonte** da persistência.
- **ext2 gravável**: `kernel/ext2.rs` (mount, read/write, `sync()`,
  `flush_meta_l`), já provado no QEMU (o `imgview` salva
  `/home/wallpaper-edit.bmp`; persistência entre reboots validada pelo
  `ext2test verify`). O `mkfs.ext2` do próprio ORRA existe
  (`userland/mkfs.ext2.c`, usado nos testes `--mkfs` com disco zerado).
- **`/bin/init` já monta `/home` best-effort e cria a estrutura**
  (`/home/mateus`, `/home/convidado`, `/etc`, `/var/log`) quando o
  mount dá certo (§2.4). Se o mount passar a mirar o pendrive, o resto
  do fluxo não muda.
- **`reboot.rs` já dá `ext2::sync()` antes de reiniciar** (best-effort).
  O init também dá `sync()` ao desligar os serviços. Ou seja: o caminho
  de flush no desligamento limpo já existe.
- **Não há `fsck`/e2fsck no userland** (verificado por grep): não há
  como checar/reparar o ext2 de dentro do OVSB hoje.

### 5.2. O FS da partição de dados: ext2 serve?

**Sim, com ressalvas.** É o FS que o OVSB já implementa (read/write/
mount/sync), então é o único viável sem escrever outro FS. Ressalvas:

- **Sem journal**: desligamento brusco ou remoção do pendrive com o
  sistema rodando pode corromper metadados (bitmap, superbloco). O
  ext2 do OVSB não tem replay de journal porque não há journal.
  Mitigações: `sync()` frequente (o kernel já tem `ext2::sync()`),
  escrever pouco e em rajadas curtas, e **nunca tirar o pendrive com o
  sistema ligado** (ver §5.5).
- **Sem checagem no boot**: sem `fsck`, um FS sujo monta do mesmo jeito
  (o `mount()` lê superbloco + GDT + bitmaps e confia neles). Um
  superbloco corrompido = mount falha = boot live sem `/home` (o
  sistema segue, mas sem os dados — comportamento "silencioso", ver
  risco R5). Recomendado: implementar ao menos validação de superbloco
  + fallback (montar read-only? avisar na tela?) antes de declarar a
  persistência pronta.
- **Desgaste do flash**: ext2 não é log-structured nem faz wear
  leveling (isso é do controlador do pendrive). Para uso normal
  (documentos/configs) é aceitável; não usar o pendrive como swap nem
  como `/tmp` de build.
- **Tamanho**: sem limite prático no driver (o teto por fd é 4 GiB por
  causa do offset `u32` em `block.rs` — vale para arquivos individuais
  via fd, não para o tamanho do FS; o mount lê `blocks_count` do
  superbloco e suporta até 64 grupos de blocos).
- Alternativa futura (não agora): FAT32 na partição de dados facilitaria
  ler os arquivos no Windows/Linux, mas exigiria escrever um driver
  FAT no OVSB — fora de escopo. ext2 é a escolha certa para a v1.

### 5.3. O que precisa ser implementado (em ordem)

1. **Leitura de tabela de partições MBR** (novo, kernel): ler o setor 0
   do `/dev/usbblk`, parsear as 4 entradas, achar a partição de dados
   (por tipo `0x83` e/ou LABEL `OVSB-DATA`). Hoje **não existe nenhum
   código de partição no kernel** (grep por `partition|mbr|gpt` não acha
   nada). Sem isso, o mount leria o superbloco no offset errado (o
   ext2 espera o superbloco no byte 1024 **do FS**; numa partição, o FS
   começa no LBA inicial da partição, não no setor 0 do disco).
2. **Ligar o `/dev/usbblk` à camada de bloco** (novo, `kernel/block.rs`
   ou um `block_usb.rs`): hoje `block::read/write_sectors` chama **só**
   `virtio_blk` (`block.rs:71-140`), e `ext2::mount()` lê o superbloco
   via `block::read_sectors(2, 2, ...)` — ou seja, o ext2 **só monta do
   virtio-blk**. É preciso um backend selecionável (ex.: `block::set_backend(UsbBlk)`
   ou um `ext2::mount_at(device, offset)`), com o offset da partição
   somado a cada LBA. O staging de 64 KiB e o limite de 128 setores por
   requisição podem ser reutilizados; o BOT já tem buffer próprio de
   4 KiB (`xhci.rs:308`).
3. **Mount de `/home` a partir do pendrive** (mudança pequena,
   `userland/init.c` + `namespaces::mount_home`): tentar
   `/dev/usbblk` (partição de dados) quando não houver `/dev/vda`.
   Ordem sugerida: `vda` (QEMU, compat) → `usbblk` (pendrive) →
   seguir sem `/home`. O `mount_home()` atual não recebe dispositivo —
   o `ext2::mount()` é global e sem parâmetro; a escolha do dispositivo
   tem que entrar no passo 2 (ou o mount passa a aceitar o device).
4. **Primeiro boot / provisionamento** (decisão de produto — ver §5.4):
   imagem já particionada no build (§3.2) **ou** criação no primeiro
   boot (o OVSB acha espaço livre no pendrive e formata com o próprio
   `mkfs.ext2`). Recomendado: **imagem já particionada no build** —
   menos código no caminho crítico do boot e o usuário não precisa
   fazer nada na primeira vez.
5. **Robustez de escrita**: garantir `sync()` após writes importantes
   (o `ext2::write` já faz flush de metadados? — validar), e documentar
   o comportamento de remoção abrupta (o BOT retorna EIO; o ext2 pode
   devolver erro ou, pior, panico? — **a validar em teste**, ver §6 R6).
6. **Diagnóstico visível**: quando o mount do pendrive falhar, mostrar
   na tela (splash/greeter) e no log do init (`putlog("/home ...")`),
   não só na serial — no PC real não há serial (§2.2). Implementado
   na Fase 11 (userland): o init escreve `home loading` / `home ok` /
   `home fail` no `/tmp/splash.progress`, o splash ganhou o 6º passo
   `home` (mostra `[!!]` em vermelho no `fail`) e o init loga
   `INIT: /home montado (ext2) de /dev/...` ou `INIT: /home NAO
   montado (sem disco persistente; sistema live, nada sera salvo)
   got=<errno>`. **Ressalva:** o `/bin/splash` só existe na build
   dev (`#[cfg(feature = "dev-tests")]` em `initramfs.rs`) — na
   imagem limpa (`make usb`) não há splash e o estado do `/home` só
   aparece no log serial (`putlog`); a imagem de testes
   (`make usb DEV_TESTS=1`) tem o splash com o passo `home`. Isso é
   pré-existente (o splash sempre foi dev-only), não uma decisão do
   MVP — mas vale decidir antes do primeiro teste no PC real se a
   imagem do usuário vai ser dev (com splash) ou limpa (sem).

### 5.4. Primeira vez do usuário (com a imagem já particionada)

Nada a fazer além de gravar e bootar:

1. Grava a imagem no pendrive (§7).
2. Boota pelo pendrive. O GRUB carrega o kernel; o kernel acha o xHCI,
   vê o `/dev/usbblk`, lê o MBR, acha a P2 (`OVSB-DATA`), monta em
   `/home`; o init cria `/home/mateus` etc. na primeira vez (já faz
   isso hoje quando o disco nasce vazio).
3. A partir daí, tudo que for salvo em `/home` (documentos, configs
   do desktop, `~/.orra-settings`) persiste no pendrive e volta no
   próximo boot.

Se um dia for adotado o provisionamento no primeiro boot (alternativa
ao item 4 de §5.3), o passo 2 ganharia uma etapa visível ("criando
partição de dados…", com o `mkfs.ext2` do próprio OVSB) — a decidir na
implementação; o plano assume imagem pré-particionada.

### 5.5. Riscos específicos da persistência

| # | Risco | O que acontece | Mitigação |
|---|---|---|---|
| P1 | Tirar o pendrive com o sistema rodando | Writes em voo se perdem; BOT retorna EIO; ext2 pode corromper metadados (sem journal) | Nunca remover ligado; desligar pelo menu do OVSB (que dá `sync()`); se possível, `sync()` periódico no kernel |
| P2 | Desligamento brusco (queda de energia, reset) | FS sujo; sem `fsck`, o próximo mount confia nos bitmaps | `sync()` no reboot (já existe); validar superbloco no mount; implementar checagem mínima ou `fsck` no futuro |
| P3 | Mount falha silenciosamente | Boot live sem `/home`; usuário acha que salvou e perdeu tudo | Mostrar o estado do `/home` na tela (splash/greeter) + `putlog`; o init já loga "montado" — garantir o log do fracasso também |
| P4 | Pendrive lento / USB 2.0 | Boot e writes lentos; timeout de 2 s do mount pode estourar | Aumentar as tentativas do mount no init; pendrive USB 3.0 recomendado |
| P5 | Imagem gravada em pendrive menor que 7 GiB | `dd` falha ou imagem truncada (partição de dados cortada) | A imagem tem 7 GiB porque o pendrive do usuário é de 8 GB de mercado (~7,45 GiB úteis); conferir o tamanho do pendrive com `lsblk` antes do `dd` — se o pendrive for menor que 7,45 GiB, não gravar (pedir outro pendrive); o build pode gerar variantes menores (ex.: 4 GiB) se preciso |
| P6 | Expansão da P2 num pendrive maior | Espaço além dos 7 GiB fica sem uso | Expandir no host (`gparted`/`resize2fs`) ou implementar crescimento no primeiro boot (a decidir) — atenção ao teto de 64 grupos do mount do kernel: a P2 de ~6,8 GiB já tem ~55 grupos, então expandir muito exige rever o teto antes |
| P7 | Escrever no disco interno por engano | **Hoje impossível** (sem driver AHCI). Risco futuro se AHCI for adicionado | Regra: o OVSB só monta partições do pendrive de boot (identificado pelo MBR/LABEL `OVSB-DATA`); nunca montar `/dev/sda`/`/dev/sdb`; se AHCI chegar, manter blocklist explícita |
| P8 | Desgaste do flash | ext2 escreve metadados com frequência; pendrive barato morre cedo | Evitar writes contínuos; não usar como swap/tmp de build; pendrive de marca, ≥ 8 GB |

## 6. Riscos do boot no PC real (e como diagnosticar cada um)

| # | Ponto de falha | Sintoma na tela | Causa provável | Diagnóstico / saída |
|---|---|---|---|---|
| R1 | GRUB não aparece / "no bootable device" | Tela da BIOS, volta p/ Gentoo ou erro de boot | Imagem mal gravada; pendrive não é o 1º no boot; MBR/El Torito ausente | Regravar com `dd` + `conv=fsync`; conferir `fdisk -l` (partição bootável); trocar a porta USB; conferir a ordem de boot na BIOS |
| R2 | GRUB aparece, kernel não boota (tela preta após o menu) | Tela preta, sem nada | Header Multiboot2 rejeitado; modo VBE 1024x768x32 não oferecido pela VBIOS | Testar a 2ª entrada do GRUB (modo texto); se nem o GRUB desenhar, o problema é antes do kernel (VBE do GRUB) |
| R3 | Kernel boota mas sem framebuffer | Tela preta ou padrão congelado; nada muda | VBE não entregou fb (tag 8 ausente/zerada); `map_2mb_range` falhou; placa primária inesperada (HD 2500 vs GT 610) | Sem serial não há log — o diagnóstico depende de o kernel desenhar algo: implementar um "piscar"/padrão de teste no fb assim que o VBE subir, e um fallback de texto VGA (0xB8000) como último recurso |
| R4 | Sem teclado/mouse | Desktop sobe mas não responde | 8042 inativo + xHCI não achado (ID do PCH diferente de `8086:1e31`?) ou HID não enumerado | Testar teclado PS/2 (se houver porta) e USB em portas diferentes (USB 2.0 vs 3.0); o xHCI do QEMU é `1b36:000d`, o do PC é outro ID — confirmar por `lspci` no Gentoo antes |
| R5 | `/home` não monta (sem persistência) | Desktop sobe, mas arquivos somem no reboot; login só com senha padrão | MBR não lido / partição não achada / superbloco inválido / xHCI sem pendrive | Ver o log do init na tela; validar antes no QEMU com o `.img` como `usb-storage` (ver §3.3 passo 6) |
| R6 | Travamento / reboot no uso | Congela na Home e reinicia (como já aconteceu no iDroid por LMK — aqui seria outra causa) | Panic do kernel sem serial = sem mensagem; EIO do BOT; page fault no driver | Sem serial, o único registro é o que estiver na tela; considerar implementar um "panic screen" (desenhar a mensagem do panic no fb) antes do primeiro teste no PC real |
| R7 | Boot pelo pendrive mas o PC boota o Gentoo | Entra no Gentoo direto | Ordem de boot: SSD antes do USB; ou o pendrive não foi selecionado no menu de boot | Usar o menu de boot (F12/F8/Esc/Del — confirmar) e escolher o pendrive; não mudar a ordem permanente na BIOS (o Gentoo continua padrão) |
| R8 | Vídeo na placa errada | Imagem na saída da placa que não está ligada ao monitor | BIOS com primária = GT 610 mas o cabo está na HD 2500 (ou vice-versa) | Ligar o monitor na saída da placa primária da BIOS, ou trocar a primária na BIOS |
| T1 | CPU a 100% o tempo todo (sem idle) | Cooler sempre alto; temperatura alta com o desktop parado | O kernel não tem thread idle (a kpoll gira em loop, sem HLT) e não há P-states/C-states | Rodar o `temp` no PC real; o fix estrutural (idle com HLT) é follow-up — ver `docs/hardware-real-gaps.md` §9 |
| T2 | Carga sustentada: Minecraft 1.7.10 com 3D na HD 2500 (Fase 12) por horas | Temperatura sobe devagar até o aviso (85 °C) / crítico (95 °C); PROCHOT throttla e o jogo engasga; THERMTRIP desliga o PC no meio da partida | HotSpot + render 3D contínuo, CPU+GPU no mesmo die. O VESA 2D atual nem chega perto dessa carga (GPU parada) | Sensor do pacote (0x1B1) + limites 85/95 °C + `temp`; validar com sessão longa quando o 3D chegar; ventilar o PC. Nenhuma decisão térmica desta fase reduz performance (só avisos) |
| T3 | Driver travado em loop / hog / llvmpipe | Desktop responde, mas a temperatura sobe sem nada visível na tela | Loop infinito num driver, `hog` em userspace, ou llvmpipe (todos os núcleos a 100%) | Watchdog térmico (log de transições no serial + `level` no `/proc/thermal`); confirmar com o `temp` |

**Sobre a térmica (resumo):** o OVSB não lia temperatura nenhuma antes desta fase — a única proteção era a do próprio chip (PROCHOT em 105 °C, THERMTRIP ~125–130 °C). Agora há leitura do DTS (`/proc/thermal` + `/bin/temp`, limites 85/95 °C). No QEMU o sensor não existe (`SEM SENSOR`) — a leitura de MSR só é validável no PC real. Detalhes e auditoria completa em `docs/hardware-real-gaps.md` §9.

**O maior gap de diagnóstico é a falta de serial no PC real.**
Todo o log de boot do kernel (`Fase 3 - ...`, `[VESA] ...`, panics)
vai para a COM1 e se perde. Recomendações antes do primeiro teste no
hardware real: (a) um "panic screen" / log de boot desenhado no fb;
(b) se a placa-mãe tiver header serial interno, usar um adaptador
USB-serial no PC Gentoo para capturar a COM1 (a validar — não
confirmado se há header); (c) validar tudo que for validável no QEMU
com o `.img` como `usb-storage` antes.

## 7. Guia do usuário

> ⚠️ **A imagem já existe e passou no teste do QEMU** (boot pelo
> pendrive, `/home` montado do usbblk, desktop no ar, persistência
> provada pelas escritas do `init` + remontagem + `e2fsck` — ver
> `docs/ROADMAP-NOVAS-FASES.md` Fase 11). **O teste no PC real ainda
> não aconteceu:** o primeiro teste no PC real deve ser feito com o
> usuário presente e com o Gentoo intacto.

### 7.1. O que você precisa

- O pendrive de **8 GB** do usuário (USB 3.0 de preferência), vazio
  (tudo nele será apagado). A imagem tem **7 GiB** (7.516.192.768
  bytes) porque o pendrive de 8 GB de mercado tem ~7,45 GiB úteis —
  uma imagem de 8 GiB não caberia nele. Conferir com `lsblk` que o
  pendrive tem pelo menos 7,5 GB antes de gravar.
- A imagem `ovsbos-orra-usb.img` (7.516.192.768 bytes, SHA256
  `f6cde8a0486c1e52efe08f56277309fbb2beff1319a4c34319800c36b96b9591`,
  gerada em 2026-12-13).
- Um PC com Linux (o próprio Gentoo serve) **ou** Windows com Rufus.

### 7.2. Gravar a imagem (Linux, no Gentoo)

```bash
# 1. Descobrir qual é o pendrive — NUNCA adivinhar a letra
lsblk -o NAME,SIZE,MODEL,MOUNTPOINT
#    O pendrive é o /dev/sdX que aparece ao plugar (ex.: /dev/sdc).
#    O SSD do Gentoo é /dev/sda e o HD é /dev/sdb — NÃO TOCAR NELES.

# 2. Desmontar o pendrive, se estiver montado
sudo umount /dev/sdX* 2>/dev/null

# 3. Gravar (trocar sdX pelo certo!)
sudo dd if=ovsbos-orra-usb.img of=/dev/sdX bs=4M status=progress conv=fsync
sudo sync
```

### 7.3. Gravar a imagem (Windows, Rufus)

1. Abrir o Rufus, selecionar o pendrive (conferir a letra e o tamanho).
2. Selecionar a imagem `ovsbos-orra-usb.img`.
3. Escolher o modo **DD** (não ISO) quando o Rufus perguntar.
4. Iniciar e esperar terminar. **Não remover o pendrive no meio.**

### 7.4. Bootar no PC

1. Com o PC **desligado**, plugar o pendrive (de preferência numa porta
   USB traseira).
2. Ligar o PC e apertar a tecla do menu de boot assim que aparecer a
   tela da placa-mãe (geralmente **F12, F8, Esc ou Del** — confirmar na
   tela de POST; se entrar no Gentoo, reiniciar e tentar outra tecla).
3. No menu, escolher o pendrive (aparece como o modelo/marca dele, ou
   "USB-HDD").
4. No menu do OvsbOS, escolher **"OvsbOS ORRA (pendrive)"** (entra
   sozinho em 5 s se você não tocar em nada).

### 7.5. O que esperar na tela

1. Menu do GRUB (5 s) → tela de splash do OvsbOS.
2. Greeter de login (usuário `root`, senha padrão — a mesma do QEMU).
3. Desktop fvwm3 estilo Toca (papel de parede aurora). Teclado e
   mouse USB devem responder. **Ressalva (dez/2026):** o terminal e
   o painel nem sempre abrem (o X para de aceitar clientes novos
   depois de ~7 — bloqueador da Fase 10, fix do lado do X/kernel);
   se o terminal não abrir, o desktop ainda sobe e o `/home`
   persiste — o teste do pendrive no PC real vale mesmo assim.
4. Tudo que você salvar em `/home` (documentos, configs) fica no
   pendrive e volta no próximo boot.
5. **O que NÃO esperar ainda:** internet (falta o driver de rede
   real — ver §8) e Minecraft jogável (falta o driver 3D — ver
   §3.5). O pendrive é o primeiro passo: boot + desktop 2D +
   persistência. O 3D (HD 2500) e a rede vêm depois, sem precisar
   regravar o pendrive do zero — só trocar o `kernel.elf` na P1
   quando os drivers chegarem.

### 7.6. O que NÃO fazer (importante)

- **NÃO** gravar a imagem em `/dev/sda` (SSD do Gentoo) nem `/dev/sdb`
  (HD de dados). Conferir o `lsblk` duas vezes antes do `dd`. Um `dd`
  no disco errado **apaga o sistema**.
- **NÃO** tirar o pendrive com o OvsbOS rodando. Desligar pelo menu do
  OvsbOS e esperar o PC desligar (ou voltar à BIOS) antes de remover.
- **NÃO** instalar nada no SSD/HD nem formatar nenhuma partição do PC.
  O OvsbOS não toca nos discos internos — e você também não deve.
- **NÃO** mudar a ordem de boot permanente na BIOS: o Gentoo continua
  sendo o boot padrão; o pendrive só boota quando você escolhe ele no
  menu.
- Se algo der errado, **desligar, tirar o pendrive e bootar normal no
  Gentoo** — o PC volta ao normal, nada foi alterado nele.

## 8. Escopo da Fase 11 (hardware real via pendrive) — checklist

Ordem sugerida (cada item validado antes do próximo):

- [ ] **B1 — Boot de fumaça (sem persistência)**: gravar a ISO atual
  via `dd` e bootar no gabicnt-2. Valida: GRUB, VBE 1024x768x32,
  xHCI + teclado/mouse USB, desktop sem `/home`. Pré-requisito: item
  (a)/(c) da seção 6 (diagnóstico sem serial).
- [ ] **B2 — Leitura de MBR + backend USB na camada de bloco** (§5.3.1–2).
  Validar no QEMU com o `.img` como `usb-storage` antes do PC real.
- [ ] **B3 — Mount de `/home` no pendrive** (§5.3.3) + estado visível
  na tela (§5.3.6). Validar persistência entre 2 boots no QEMU.
- [ ] **B4 — Build da imagem `.img` particionada** (§3.2–3.3) + `grub.cfg`
  com timeout/fallback (§3.4). Novo alvo no Makefile (ex.: `make usb`).
- [ ] **B5 — Robustez**: sync, validação de superbloco no mount,
  comportamento com remoção abrupta (§5.5), teste de desligamento
  limpo vs. brusco.
- [ ] **B6 — Guia final do usuário** (§7 revisado) + primeiro boot no
  PC real com persistência, com o usuário presente.
- [ ] **B7 — Segurança térmica**: rodar o `temp` no PC real (idle e
  em carga) e confirmar a leitura do DTS (TjMax 105 °C) e o nível
  abaixo dos 85 °C do aviso. Registrar a temperatura em idle p/
  referência antes do 3D/Minecraft (ver §6, T1–T3 e
  `docs/hardware-real-gaps.md` §9).
- [ ] **Fora deste plano (agente irmão)**: DRM/KMS (i915/HD 2500),
  AHCI (só se um dia quiser ler o disco interno — **não** para a
  persistência, que é só pendrive), rede (e1000/rtl8139), HDA.
- [ ] **Transição p/ OVSB como sistema principal (ordem do usuário,
  2026-12-12 21:21, atualizada 21:32)**: rodar a internet do PC,
  tudo do PC, no OVSB. **A internet do PC é via tethering USB do
  celular** — então o caminho principal é o driver de rede **USB**
  (RNDIS/CDC-ECM + DHCP, usando o xHCI que já existe), e o driver
  da placa Ethernet do PC (NIC do gabicnt-2, a confirmar no `lspci`;
  provável Intel 82579V ou Realtek — ver gaps §4) vira
  secundário/fallback. DHCP e roteamento reaproveitam a pilha
  TCP/DNS/TLS que já existe. Wi-Fi, se usar, é follow-up separado.
  **Não é MVP do pendrive** (o boot + VESA 2D + persistência não
  precisam de rede), e nada na imagem bloqueia: a rede é
  independente do meio de boot, o `kernel.elf` já embute a pilha, e
  o driver de rede (quando chegar) sobe como qualquer outro driver
  no `kmain`, sem tocar na imagem, no GRUB ou na P2. Registrar aqui
  p/ não esquecer: sem rede, o OVSB no PC real fica sem internet —
  e a transição p/ sistema principal só acontece depois dela.

## 9. Referências (arquivos verificados)

- `Makefile` — pipeline da ISO, `grub.cfg`, `grub-mkrescue`.
- `.github/workflows/build-iso.yml` — build da ISO no CI.
- `kernel/src/boot/boot.asm` — header Multiboot2 (tag 6: 1024x768x32).
- `kernel/src/kernel/main.rs` — `kmain`, ordem de init dos drivers,
  serial COM1 0x3F8, thread `kpoll`.
- `kernel/src/drivers/vesa.rs::init` — fallback virtio-gpu → VBE → DISPI.
- `kernel/src/drivers/xhci.rs` — xHCI + HID teclado/mouse + BOT
  (`/dev/usbblk`, `usbblk_read/write_user`).
- `kernel/src/kernel/block.rs` — camada de bloco **só virtio-blk**.
- `kernel/src/kernel/ext2.rs::mount` — mount sem parâmetro de dispositivo,
  superbloco no setor 2 do device.
- `kernel/src/kernel/namespaces.rs::mount_home` — mount de `/home`.
- `kernel/src/kernel/reboot.rs` — `ext2::sync()` no reboot.
- `kernel/src/kernel/initramfs.rs` — 616 arquivos embutidos no kernel.
- `userland/init.c` — mount de `/dev/vda` (10×, 200 ms), criação das homes.
- `userland/usbtest.c` — validação do `/dev/usbblk` no QEMU.
- `userland/mkfs.ext2.c` — mkfs do próprio ORRA.
- `tests/dbg-desktop.py`, `tests/dbg-apps.py`, `tests/dbg-ext2.py` —
  linhas de comando QEMU de referência.
- `docs/ROADMAP-NOVAS-FASES.md` — Fase 11 (hardware real via pendrive).
- `ROADMAP.md` — item 19 (AHCI/SATA, e1000/rtl8139, HDA) removido em
  2026-12-08; a Fase 11 reverte essa decisão para o pendrive.
