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

## XDM 1.1.15 (Fase 8 item 23) — `xdm-1.1.15-orra.patch`

O fonte do xdm vive em `xorg-build/src/xdm-1.1.15/` (NÃO versionado)
e os binários finais versionados são `userland/build/xdm` e
`userland/build/xrdb` (ET_EXEC estáticos, musl, `-no-pie`,
stripados; no initramfs como `/bin/xdm` e `/bin/xrdb`). O patch
cobre: shadow overlay (`greeter/verify.c`), utmp/wtmp no formato
ORRA (`xdm/session.c`), marcadores p/ o harness (`greeter/greet.c`)
e — o ponto que mais dá trabalho — o greeter linkado estaticamente
(`xdm/session.c`, sem dlopen). Também cobre o fallback de script em
`StartClient` (`xdm/session.c`): o execve do ORRA não trata `#!` e
devolve ENOENT para script (o Linux devolveria ENOEXEC), então o
fallback original (`if (err != ENOENT)`) nunca rodava e nenhum
script do XDM (`Xsetup_0`/`Xstartup`/`Xreset`) executava — o patch
força o fallback e distingue "arquivo inexistente" (retorna) de
"script" (executa via o interpretador, com `fopen`).
Clique foca o campo (`greeter/Login.c`, 2026-12-10): o upstream não
tem nenhum binding de botão no widget Login — só Tab/Return mudavam
de campo — então não dava p/ clicar na caixa de senha. O patch
acrescenta a ação `select-prompt` (clique na caixa ou no rótulo move
o `activePrompt` p/ aquele campo, cursor no fim do texto) + o
binding `<Btn1Down>` nas traduções default. O feedback da senha
(`*` por tecla) NÃO é código: é o recurso `xlogin*echoPasswd: true`
em `userland/xdm-config/Xresources` (o default do upstream é false —
o campo não desenhava nada nem movia o cursor).

Por que sem dlopen: o `ManageSession` do xdm upstream SEMPRE faz
`dlopen(greeterLib)` (`/usr/lib/X11/xdm/libXdmGreet.so`) e morre
(`UNMANAGE_DISPLAY`) se falhar — e o musl estático não carrega
`.so` ("Dynamic loading not supported"). O patch troca o dlopen por
`greet_user_proc = GreetUser` direto e o link inclui o arquivo
estático do greeter (`greeter/.libs/libXdmGreet.a`, Login+greet+
verify). O link precisa das libs do toolkit DEPOIS do `.a` (ordem
do ld estático) — por isso o `LIBS=` no make.

Build reproduzível (na raiz do OvsbOs; o sysroot é
`xorg-build/sysroot/`, com libXmu/libXaw/libXpm instaladas):
```
cd xorg-build/src/xdm-1.1.15
patch -p1 --forward < ../../../userland/xorg-patches/xdm-1.1.15-orra.patch
./configure --prefix=/usr --host=x86_64-linux-musl --disable-shared --enable-static \
  CC=$MUSL/gcc AR=$MUSL/ar RANLIB=$MUSL/ranlib 'CFLAGS=-O2 -no-pie' \
  'LDFLAGS=-static -no-pie' --with-pam=no --with-systemd-daemon=no \
  --without-systemdsystemunitdir --with-xdmconfigdir=/etc/X11/xdm \
  --with-authdir=/tmp/xdm-auth --with-utmp-file=/var/run/utmp \
  --with-wtmp-file=/var/log/wtmp --with-default-vt=none \
  --with-xft=no --with-xinerama=no
make LDFLAGS="-all-static -static -no-pie" -j4
make LDFLAGS="-all-static -static -no-pie" \
  LIBS="../greeter/.libs/libXdmGreet.a -lXaw7 -lXpm -lXt -lXmu -lX11 -lSM -lICE -lXext -lxcb -lXau -lXdmcp -lpthread -luuid" \
  -C xdm xdm
$MUSL/strip xdm/xdm && cp xdm/xdm ../../../userland/build/xdm
```
(`$MUSL` = `~/workspace/toolchains/x86_64-linux-musl-native/bin`,
`PKG_CONFIG_PATH=$SYSROOT/usr/lib/pkgconfig`,
`PKG_CONFIG=<repo>/xorg-build/pkg-config-static` — o wrapper que
injeta `--static`; o libtool consome o `-static` do LDFLAGS, por
isso o `-all-static` no make. O xrdb 1.2.2 (`xorg-build/src/
xrdb-1.2.2/`, mesmo configure menos o `--with-*` do xdm) compila
com `LDFLAGS="-static -no-pie"` — o `-all-static` quebra o gcc
direto dele. Depois: `make iso` na raiz.)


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
