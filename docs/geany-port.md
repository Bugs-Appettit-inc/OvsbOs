# Geany no OvsbOS-ORRA

Editor grafico leve no desktop ("Editor de texto" do Kickoff/dock),
pedido pelo Mateus em 2026-12-13 ("Coloca o geanny nele tbm").

## Versao e dependencias

- **Geany 2.1.0** (6 jul 2025, estavel atual). Tarball oficial:
  `https://github.com/geany/geany/releases/download/2.1.0/geany-2.1.tar.gz`
  (9.449.500 bytes). Fonte fora do git em `~/workspace/geany-port/geany-2.1/`
  (mesmo padrao do xorg-build); build em `~/workspace/geany-port/build-geany.sh`.
- GTK3 3.24.43 + GLib 2.80.5 + Pango + ATK + cairo + gdk-pixbuf, tudo do
  sysroot do xorg-build (estatico). Scintilla embutida no fonte (nao e
  dependencia externa). **VTE desligado** (`--disable-vte`): nao ha
  `vte-2.91.pc` no sysroot e o terminal embutido do Geany nao faria
  falta — o `st` continua sendo o terminal do desktop. (O configure
  dizia "VTE: yes" por padrao, mas o `m4/geany-vte.m4` so define
  HAVE_VTE sem checar a lib; com o VTE ligado o Geany tentaria
  `dlopen` do libvte em runtime e o painel ficaria morto.)
- Configure: `--prefix=/usr --disable-nls --disable-plugins --disable-vte
  --disable-shared --enable-static --disable-html-docs --disable-pdf-docs
  --disable-api-docs`. NLS desligado: sem traducao, e o `msgfmt` some.

## Binario

- **Estatico musl, ET_EXEC, base 0x37000000** (livre: display-settings
  0x36E00000 e o ultimo; teto do loader 0x40000000), entrada 0x3700617d,
  sem INTERP, sem secao dinamica. **39.207.520 bytes stripped**
  (60 MB sem strip). Vai no initramfs (`/bin/geany`), diferente do
  surf (206 MB, vai no ext2).
- Molde: `userland/surf/Makefile` (g++ musl, `-static -no-pie`,
  `-Ttext-segment`, pkg-config estatico, `-u pthread_mutexattr_*`).

### Gotcha 1 — o libtool ignora o `-static` sozinho

O binario saiu dinamico (`libstdc++.so.6`, `libgcc_s.so.1`, `libc.so`)
mesmo com `-static` no LDFLAGS: o `libstdc++.la` do toolchain declara
`dlname='libstdc++.so.6'` e o libtool decide linkar tudo dinamico.
Fix: **`-all-static` no `make`** (flag do libtool, nao do gcc).
Ele NAO pode ir no LDFLAGS do configure — o gcc nao conhece a flag e
o teste do compilador falha ("C compiler cannot create executables").
O script passa `LDFLAGS_ALLSTATIC="-all-static $LDFLAGS"` so no
`make` e no `make install`, e forca o relink com `rm -f src/geany`.

### Gotcha 2 — `make install` falha sem o `geany.desktop`

O `.desktop` e gerado por `msgfmt --desktop` a partir do `.in`; com
`--disable-nls` o msgfmt vira no-op e o arquivo nao e criado, mas o
install tenta copia-lo. Fix: `cp geany.desktop.in geany.desktop`
antes do install (o `.in` ja e um `.desktop` valido; o ORRA nem usa
`.desktop`).

## Dados (initramfs)

- `/usr/share/geany/*` (168 arquivos, 3,7 MB): `geany.glade`
  (obrigatorio — a janela principal e GtkBuilder a partir dele),
  91 `filedefs/filetypes.*` (highlight), `colorschemes/`,
  `templates/`, `tags/`, `snippets.conf`, `filetype_extensions.conf`,
  `geany.css`, `ui_toolbar.xml`.
- `/usr/share/icons/*` (33 arquivos, 232 KB): hicolor (app +
  classviewer + acoes) e Tango (`geany-save-all`).
- Vendored no repo em `userland/geany-data/` (mesmo padrao do
  `userland/toca-assets/`); 202 entradas `InitFile` em
  `kernel/src/kernel/initramfs.rs` (geradas por
  `~/workspace/geany-port/gen-initramfs-entries.py`). `/bin/geany`
  entra na ISO limpa (app de sistema, sem `cfg(dev-tests)`).
- Sem tema de icones no sysroot (so `Default`/`Emacs`): a toolbar
  usa os icones proprios do Geany embutidos acima.

## Menu

`userland/fvwm3-config.txt`, 3 lugares (antes todos abriam o vi do
BusyBox num `st` com `/tmp/notas.txt`): `KickoffEditor`, celula do
dock "Editor de texto" e `MenuKickoff`. Agora: `Exec exec /bin/geany
/tmp/notas.txt`. O arquivo nao esta versionado no git (trabalho do
acabamento do desktop) — a mudanca fica no working tree ate o
desktop commitar o arquivo.

## Build no repo

`userland/Makefile` (condicional `GEANYAPP`, mesmo padrao do
SURFAPP: so recompila quando `../geany-port/geany-2.1/configure`
existe; sem ele o binario versionado continua sendo embutido) +
`userland/geany/Makefile` (dispara o `build-geany.sh`, que
sincroniza `userland/build/geany` e `userland/geany-data/`).

## Validacao

- Host (Xvfb :99): `geany --version` = `geany 2.1 (built on
  2026-12-13 with GTK 3.24.43, GLib 2.80.5)`; janela
  `smoke-test.txt - /tmp - Geany` 900x600 aberta e processo vivo.
  Avisos `GModule-CRITICAL` (dlopen estatico do musl) sao benignos;
  avisos de icone sao do tema Yaru do host (no ORRA os icones vao
  embutidos).
- QEMU: `tests/dbg-geany.py` (abre pelo dock, digita, Ctrl+S, prova
  com `cat /tmp/notas.txt` no terminal). Print em
  `build/geany-*-screen.png`.

## BLOQUEADOR — o kernel nao boota com o Geany no initramfs (2026-12-13)

**Estado (atualizado 2026-12-13 ~16:55 UTC): o fix do kernel foi
APLICADO e o kernel boota com o Geany — o triple fault sumiu.**
3 boots com a ISO do fix: 1 BKHello (sem loop), `Fase 6 - init
userspace: OK pid=1`, `HEAP-SELFTEST OK` (Box @ `0x11144020`, acima
de `0x10000000`), X no ar, greeter no ar, login root OK, `desktop
iniciado`, 0 segfault. O Geany LANCA (pid 51, mensagens
GModule/Gdk no serial) e abre uma janela — mas a janela e um
dialogo modal "Question" (ver abaixo) e o editor principal nunca
aparece. **Novo bloqueador: o dialogo de startup do Geany**
(nao e mais o kernel).

**Causa raiz (provada por teste A/B):** o binario (39 MB) + dados
(4 MB) levam o `kernel.elf` de 98 MB para 141 MB; a imagem passa de
0x08000000..0x0DDA8000 para 0x08000000..0x10686000 (`.bss`
0x10686000..0x1113f000, heap 0x1113f000..0x1713f000). Mas o
`is_kernel_pd_index` (`kernel/src/kernel/addrspace.rs:526`) so
copia os PDs 64..127 (0x08000000..0x10000000) para os espacos de
endereco novos — o comentario la diz "imagem do kernel
(0x08000000..0x10000000 — .text/.rodata com o initramfs de ~70 MB".
Com o Geany, `.data`/`.bss`/heap ficam TODOS acima de 0x10000000
(PD 128+) e NAO sao mapeados no CR3 do processo novo: o primeiro
acesso a eles dentro do `spawn_elf` (ex.: `frame_alloc` -> bitmap
`FRAMES` em `.bss`, ou `Vec` no heap) da #PF em ring 0 com a IDT
tambem fora do mapa -> triple fault -> reboot. Sem o Geany a
imagem termina em 0x0DDA8000 (PD 110) e o heap comeca em PD 110 —
a parte mapeada (PD 110..127, ~34 MB) basta p/ o boot, e o kernel
sobe normal (A/B: 1 boot, `Fase 6 OK pid=1`, greeter no ar, X no
ar, wallpaper instalado).

**Fix (escopo do kernel, APLICADO 2026-12-13, no working tree):**
1. `is_kernel_pd_index` (addrspace.rs:543): cobre ate o PD de
   `kernel_end()` (`__heap_end`, `kernel_end()` virou `pub(crate)`)
   em vez do fixo `64..128`, travado antes do PD 192 (arena de
   kstacks `0x18000000`).
2. `dyn_slot_alloc` (compat/linux/elf.rs): pula os slots ET_DYN
   sobrepostos a imagem+heap (slots 0..3 com o Geany; o mesmo
   padrao ja existe p/ o slot do interpretador e p/ a arena de
   kstacks).
3. `vaddr_ok` (elf.rs:165): estende a exclusao do kernel de
   `0x0800_0000..0x1000_0000` para `0x0800_0000..kernel_end`, senao
   um ET_DYN carregado no slot 0 mapeia por cima do heap.
Sem o fix, QUALQUER crescimento do kernel (~35 MB de folga hoje)
bate no mesmo muro — RNDIS/i915 vao chegar la.
**Alternativa sem mexer no kernel:** binario no ext2 (/home, mesmo
precedente do surf) e so os 4 MB de dados no initramfs (imagem
~232 MB, abaixo de 256 MB); o menu passaria a executar o caminho
do ext2. Decisao pendente do Mateus / frente do kernel.

**Validacao do fix (2026-12-13, ISO `~/workspace/geany-port/
ovsbos-orra-geany-fix.iso`, SHA `dedb18cd067bf2b53adf010dff03d33a
08d3d67012c109aefb8fe93afb8904cd`, 146.505.728 B, kernel.elf
141.383.592 B, El Torito confirmado):** `make dev` OK; 3 boots
no QEMU (driver `/tmp/dbg-geany-long3.py`, janelas longas —
greeter 900 s, dock ate 1200 s, janela do Geany ate 600 s —
porque o harness padrao `tests/dbg-geany.py` desiste no greeter
em 300 s e o boot ate o greeter leva ~6 min sob carga):
`greeter no ar: True`, `login greeter root: OK`, `desktop
iniciado: True`, dock mapeou (poll 4, dock=46.9), 0 segfault.
O boot sem Geany nao foi refeito com o fix (a ISO sem Geany
existente e pre-fix); por construcao o fix e no-op sem Geany —
sem ele o kernel termina em ~0x0DDA8000 (PD 110), dentro do
range fixo antigo (64..128) — e o A/B pre-fix ja provou que
sem Geany o boot passa.

**Novo bloqueador — dialogo "Question" na startup do Geany
(2026-12-13, nao e o kernel):** ao abrir pelo dock (`/bin/geany
/tmp/notas.txt`), o Geany (pid 51) abre um dialogo modal GTK
titulo "Question" (`dialogs_show_question_full`, `dialogs.c:1339`,
`gtk_dialog_run` — bloqueia a janela principal ate responder)
e nunca mostra o editor. O texto do dialogo renderiza como
caixas (tofu) — o fontconfig nao carrega o config padrao
("Cannot load default config file: No such file") e o GTK nao
acha fonte usavel — e o dialogo sai gigante (quase a tela toda;
avisos Gdk "Native Windows wider or taller than 32767 pixels
are not supported"). Ao dispensar o dialogo o Geany sai com
code 0 sem abrir o editor. Candidatos (libmain.c): o dialogo
"Geany needs to move your old configuration directory" (se
`$HOME/.geany` existe; HOME=/tmp no xstart.c) ou
"Configuration directory could not be created... Start Geany
anyway?" (se a criacao de `$HOME/.config/geany` falhar).
Proximo passo: descobrir qual dos dois e (rodar o Geany no
terminal e ler o serial / testar com HOME gravavel) e resolver
a config-dir + o fontconfig (fonte usavel p/ o GTK) antes de
re-rodar o `tests/dbg-geany.py` completo (abrir/digitar/Ctrl+S/
`cat /tmp/notas.txt`).

**Reproducao:** ISO com Geany pre-fix em
`~/workspace/geany-port/ovsbos-orra-geany.iso` (SHA `b273aa54…`,
kernel 141.361.416 B); ISO sem Geany (mesma arvore)
`~/workspace/geany-port/ovsbos-orra-nogeany.iso` (SHA `d8997a57…`,
kernel 98.471.488 B). Serial do loop em
`build/serial-geany.log` (3x `BKHello`); serial do A/B (1 boot,
desktop) no mesmo arquivo antes do restore — o log foi
sobrescrito pelo A/B; o loop foi visto em 2026-12-13 ~14:35-14:40.
ISO com o fix: `~/workspace/geany-port/ovsbos-orra-geany-fix.iso`
(SHA `dedb18cd…`, kernel 141.383.592 B); serial dos 3 boots do
fix em `build/serial-geany-long3.log` (boot 3, o que chegou no
dialogo). Harness: `tests/dbg-geany.py [--boot-only] [--iso ...]`
(driver de janelas longas em `/tmp/dbg-geany-long3.py`).

## Pendencias conhecidas

- Dialogo "Question" na startup (ver bloqueador acima): o editor
  principal nunca aparece ate o dialogo ser respondido; o texto
  sai em tofu (fontconfig sem config/fonte) e o dialogo sai
  gigante. Resolver config-dir + fontconfig antes do teste
  completo.
- Terminal embutido do Geany nao funciona (sem VTE) — por desenho.
- Nao testado com arquivos grandes nem com multiplos arquivos
  (so o fluxo basico abrir/digitar/salvar).
