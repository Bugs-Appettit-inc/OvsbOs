# gameboy/gb.c — Emulador Game Boy em tela cheia (Peanut-GB sobre /dev/fb0)

## O que é

Frontend do core Peanut-GB (MIT, single-header, DMG) que desenha o LCD
160×144 escalado 5× (800×720) no centro do framebuffer 1280×800, paleta
DMG verde, teclado PS/2 set 1 em `/dev/input/event0` (setas, Z=A, X=B,
Enter=Start, Shift=Select, Esc=sair), cart RAM 128 KiB, pacing por
busy-loop (sem relógio real: `clock_gettime`/`nanosleep` retornam 0).

É o TESTE da §8 (compatibilidade Linux): carregador ELF, open/read de
arquivo (a ROM), mmap + ioctl de `/dev/fb0`, read de
`/dev/input/event0`, brk/mmap anônimo do musl.

## Build

ELF Linux x86-64 estático (musl), compilado fora do Makefile (sem regra
no `userland/Makefile`, como o Xfbdev/BusyBox):

```
$MUSL_CC -static-pie -O2 -o userland/build/gb userland/gameboy/gb.c
strip userland/build/gb
```

`$MUSL_CC` = `~/workspace/toolchains/x86_64-linux-musl-native/bin/gcc`.
O binário é static-PIE (`ELF 64-bit LSB pie executable, static-pie
linked, stripped`) e o `userland/build/*.elf` é git-ignored — o binário
não é commitado, só o fonte. A entrada no initramfs é `/bin/gb`
(`kernel/src/kernel/initramfs.rs`).

## Uso

```
gb /roms/dmg-acid2.gb        (teste de PPU, imagem estática)
gb /roms/tobu.gb            (jogo, quando a ROM existir)
```

Sem argumento usa `/roms/dmg-acid2.gb`. O segundo argumento é o
`delay` (iterações de spin por frame, padrão 2000000).

## Despacho gb/gbx (correção gb/gbx, 2026-12-08)

O `gb` digitado no ash (o shell do console e do `st`) executa o
`/bin/gb` direto — o despacho do shell ovsb (`userland/shell/main.c`)
nunca roda, porque o shell ovsb não é mais o shell do console (item
30: console é `getty -> /bin/login -> /bin/sh`). Por isso o despacho
vive **aqui**, no próprio `gb`, e não só no shell:

1. Antes de carregar a ROM, abre `/dev/fb0` e pergunta ao kernel quem
   é o dono do display com o ioctl ORRA-privado `FB_OWNER_QUERY`
   (`0x460A`, ver `docs/drivers/vesa.rs.md` e
   `docs/kernel/syscall.rs.md`): o retorno é o pid do dono (0 = livre).
2. Dono `> 0`: vira o `/bin/gbx` (janela X) com a mesma ROM
   (`execve("/bin/gbx", ["/bin/gbx", rom_path], envp)`). O envp é o
   env atual sem `DISPLAY` + `DISPLAY=:0` (o ash do console não tem
   `DISPLAY`; sem ele o `XOpenDisplay(NULL)` do gbx morre). Se o
   `execve` falhar, imprime e segue no fb.
3. Dono `0` ou falha do ioctl (kernel antigo, sem `0x460A`): segue
   no fb (o comportamento antigo) — o `mmap` de `/dev/fb0` é barrado
   pelo kernel (EBUSY) se o display estiver reivindicado, então o
   caso que importa é o dono `> 0` virar o gbx antes do mmap.

O segundo argumento (`delay`) não é repassado ao gbx (o gbx tem o
próprio pacing). Como não-root (`/dev/fb0` é 0600 root), o `open`
falha, o despacho cai no fb e o fb falha com `gb: nao abriu
/dev/fb0` (comportamento pré-existente, não é regressão).

## Limitações conhecidas (2026-12-04)

- Sem áudio: o ORRA não tem dispositivo de som; o core roda mudo.
- Sem relógio real: `clock_gettime`/`nanosleep` retornam 0; o pacing é
  um busy-loop calibrado à mão.
- O flush do display é feito por ioctl `FBIOPAN_DISPLAY` (0x4606) e
  pelo flush periódico do kernel — sem ele o screendump não atualiza.

## ROMs de teste (homebrew livre, nunca comercial)

- `dmg-acid2.gb` (MIT, Matt Currie): teste de PPU, desenha um rosto.
- Tobu Tobu Girl (MIT/CC BY 4.0, Tangram Games): jogo DMG.
- O Pokémon Red do usuário fica em `/home/pokemon-red.gb` (ROM
  comercial, NÃO está no repo — nunca copiar para lugar nenhum).
