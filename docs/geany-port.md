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

**Diagnostico (frente de integracao, 2026-12-13 17:00-18:00 UTC):**
o dialogo e "Question" (titulo), texto em tofu (caixas) e janela
gigante (avisos Gdk >32767 px; botoes fora da tela, inalcançaveis).
Print `build/geany-long3-1b-open-screen.png`: o dialogo cobre a
metade esquerda da tela, texto todo em caixas, sem botao visivel.
A janela principal ("Untitled") ABRE antes do dialogo (print
`build/geany-long3-1-open-screen.png`) — o dialogo e modal por
cima dela. Dos dois candidatos, o #1 (mover `~/.geany`) esta
descartado no 1o boot (nao existe `/.geany` no initramfs e nada
o cria antes); fica o **#2: `/.config/geany` nao pode ser criado**
— root tem HOME=/ (passwd.txt) e a raiz do initramfs e so-leitura
(o overlay gravavel do shadow existe justamente porque a base e
so-leitura), entao o `utils_mkdir` falha e o `setup_config_dir`
mostra a pergunta; responder Nao/Esc sai com code 0 sem abrir o
editor. Fontconfig: nao existe `/etc/fonts/fonts.conf` no
initramfs e o fontconfig 2.15 do sysroot (sysconfdir=/etc) cai no
fallback embutido (so o dir `/usr/share/fonts`, SEM aliases) —
o "Sans" padrao do GTK/Pango nao casa com fonte nenhuma (tofu) e
o Pango mede o texto sem fonte (dialogo gigante). As TTFs ja
estavam no initramfs (DejaVu Sans/Bold, Noto Sans Regular/Bold).

**Fix aplicado (frente de integracao, nao validado no QEMU ainda):**
1. `userland/apps/xsession.c`: HOME com fallback — depois de ler
   o `.xlogin`, testa a escrita em `$HOME` (cria/apaga
   `$HOME/.orra-hometest`); se falhar, usa `/tmp/home-<nome>`
   (tmpfs) como HOME da sessao e avisa no serial ("XSESSION:
   HOME %s sem escrita, usando %s"). No pendrive o /home e
   montado (ext2) e o $HOME normal e gravavel — o fallback so
   vale no live (ISO sem disco). Mesmo padrao do login.c do
   console (mkdir + chown da home). Compila (so warnings
   pre-existentes); `strings` confirma o fallback no binario.
2. `userland/fonts/fonts.conf` (novo) + entrada
   `/etc/fonts/fonts.conf` no initramfs: aliases Sans/serif ->
   DejaVu Sans, monospace -> DejaVu Sans Mono; cache em
   `/tmp/fontconfig` (tmpfs gravavel). Validado no host com o
   fontconfig: `fc-match Sans` -> DejaVu Sans, `monospace` ->
   DejaVu Sans Mono, `serif` -> DejaVu Sans.
3. `userland/fonts/truetype/DejaVuSansMono.ttf` (novo, copia do
   host) + entrada no initramfs — o editor (Scintilla/Pango)
   pede "monospace" e nao havia fonte mono no initramfs.
**Build fix2:** `make dev` OK (so warnings pre-existentes);
ISO 146.872.320 B, SHA `efed00dc87b47146…`, kernel.elf
141.748.848 B, El Torito OK; `strings` confirma fonts.conf,
DejaVuSansMono e `orra-hometest` no kernel. ISO + kernel em
`~/workspace/geany-port/ovsbos-orra-geany-fix2.iso` e
`kernel-geany-fix2.elf`. Driver de validacao (janelas longas):
`~/workspace/geany-port/dbg-geany-long4.py` (greeter 900 s,
desktop 1200 s); sonda diagnostica: `dbg-geany-probe.py`.

**Validacao BLOQUEADA (2026-12-13 ~17:40 UTC) — dois problemas,
nenhum no codigo desta frente:**
(a) O boot da ISO fix2 TRAVA em "SPLASH: no ar 1280x800": 14+
min sem uma linha no serial, QMP sem resposta (screendump nao
volta em 5 min) e o QEMU queimando CPU — nunca chega no greeter.
A ISO fix anterior boota passando do splash nas mesmas condicoes.
Unica diferenca de kernel entre as duas ISOs e o fix do
escalonador da frente MLFQ A/B (`kernel/src/kernel/process.rs`,
nao commitado, em edicao ativa durante este trabalho — o diff
mudou no meio dele), que poe kernel threads abaixo de qualquer
user (suspeita: thread de kernel que nunca rodou, com
`last_run_ms == 0`, nunca ganha o boost de fome de 100 ms e
morre de fome). Nao e codigo desta frente (xsession e fontes so
rodam depois do greeter). A frente do A/B e dona do veredito.
(b) Regressao do desktop INTERMITENTE: 2/2 boots de sonda com a
ISO fix antiga deram so papel de parede (`_NET_CLIENT_LIST n=0`,
sem janela do st, sem modulos; sonda 1 teve `loaded` + FvwmIconMan
sem janelas, sonda 2 nem `loaded`) — a mesma ISO bootou com
desktop 3x p/ a frente anterior. Sem terminal nao deu p/ rodar a
sonda de HOME/gravabilidade no guest: o fix do xsession esta
implementado por inferencia forte + teste de compilacao no host,
pendente de prova no guest.
**Proximo passo:** rebuild + `tests/dbg-geany.py` completo quando
o escalonador assentar (frente A/B) e o desktop bootar de forma
confiavel; o dialogo, com a fonte arrumada, tera texto legivel —
se ele ainda aparecer, o texto exato diz qual dos dois e.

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
