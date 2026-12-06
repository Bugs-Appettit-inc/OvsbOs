# Patches do xorg-server 1.19.6 (Xfbdev)

O fonte do xorg-server vive em `xorg-build/xorg-server-1.19.6/` (NÃO
versionado, 1,5 GB) e o binário final versionado é `userland/build/Xfbdev`
(ET_EXEC estático, musl, `-no-pie`, stripado, no initramfs como
`/bin/Xfbdev`). Para o build ser reproduzível a partir de um checkout
limpo, toda modificação no fonte do xorg-server tem que estar aqui como
patch — nunca só no `xorg-build/`.

## Arquivos

- `rebuild-xfbdev.sh` — rebuild completo. Uso (na raiz do OvsbOs):
  `bash userland/xorg-patches/rebuild-xfbdev.sh`
  1. Recria `/tmp/musl-cc` (o `/tmp` some a cada reboot da VM; o
     toolchain de verdade vive em `~/workspace/toolchains/`).
  2. Aplica os `*.patch` deste diretório em
     `xorg-build/xorg-server-1.19.6/` (`patch -p1 --forward`, idempotente).
  3. `make -j4` em `xorg-build/build-xserver` (o link final do Xfbdev
     pelo libtool FALHA por falta de `-lz` — esperado, ignorado).
  4. Relink manual com `-static -no-pie -lz` (o libtool descarta o
     `-static`; o comando completo está no script).
  5. Strip (strip do musl) e cópia para `userland/build/Xfbdev`.
  Depois: `make iso` na raiz (o `kernel/Makefile` cobre todos os
  arquivos de `userland/build/` como pré-requisito — o Xfbdev sem
  extensão `.elf` não era detectado até o fix de 2026-12-06).
- `linux-musl.patch` — única modificação no fonte do xorg-server:
  `hw/kdrive/linux/linux.c`, `__uid_t`/`__gid_t` → `uid_t`/`gid_t`
  (`LinuxCheckChown`). Sem ele o build com musl falha (a musl não
  define os tipos com `__`). Gerado com `diff -u` contra o tarball
  `xorg-server-1.19.6.tar.bz2` em `xorg-build/`.

## Histórico

- Item 5 do roadmap (2026-12-06): a causa raiz do overrun do
  framebuffer NÃO era o blit — era a base do fb deslocada 616 bytes
  (o `vesa::mmap` do kernel devolvia o endereço exato e o driver fbdev
  somava `smem_start % pagesize`). O fix foi no kernel
  (`kernel/src/compat/linux/syscalls.rs`: `smem_start` alinhado a
  página), não no X — por isso não há patch de clip aqui. A
  instrumentação temporária usada na investigação (tripwires em
  `fb/`, no pixman e a sentinela da redzone no kernel) foi removida;
  o fonte do xorg-server e do pixman voltaram ao estado original.
  A redzone de 1 MB no kernel fica como defesa em profundidade.
