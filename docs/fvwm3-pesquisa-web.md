# Pesquisa web — funções do Toca Desktop no fvwm3 (OvsbOS-ORRA)

- **Data:** 2026-12-12
- **Escopo:** pesquisa apenas — nada foi alterado em código, nada commitado, nada buildado.
- **Regra do usuário:** pode reaproveitar projeto pronto, mas o resultado final — visual E comportamento — tem que ficar **IGUAL ao Toca**. Projeto genérico que funciona mas fica diferente **não serve**; nesse caso o caminho é fazer do zero (ou adaptar outro).
- **Referências visuais:** `~/workspace/toca-desktop/docs/capturas/` (`desktop.png`, `menu.png`, `central.png`, `executar.png`, `monitor.png`, `desligar.png`) e a SPEC `~/workspace/ovsbk-orra/userland/toca-assets/SPEC.md` (paleta Azul Toca `#5AA7F0` / `#2B74D6` / `#1D4F96`, painel 40 px, menu Kickoff 352×463 com faixa lateral, balão escuro com borda de destaque, botões redondos, fontes Noto Sans 13/11, título negrito 20).
- **Método:** `browser.search` + leitura de README/manpages/páginas de pacotes dos projetos; scripts do fvwm3 lidos no fonte local (`xorg-build/src/fvwm3-1.1.1/default-config/`); checagem do que já existe no sysroot local (`xorg-build/sysroot`, `apkdl`).

## Restrições duras do OVSB (usadas para avaliar cada projeto)

Kernel próprio OvsbK (Rust), userland C com musl estático (ET_EXEC, base fixa), sem systemd, sem glibc, sem GTK/Qt na imagem. X11 real: Xfbdev 1.19.6, sem compositor, sem GL no servidor (Mesa existe p/ EGL/GLES, o X é fbdev). Initramfs pequeno — binário tem que ser leve e de preferência estaticamente linkável.

## O que já existe no sysroot local (muda a viabilidade)

Verificado em `xorg-build/` em 2026-12-12:

- **glib 2.80.5 estático** (`apkdl/glib-dev-2.80.5-r0.apk`, `glib-static-2.80.5-r0.apk`) e `sysroot` com `glib-2.0`, `gio`, `dbus-1.0` (pkg-config) — ou seja, a pilha glib/dbus para build estático **já existe** no ambiente.
- **cairo 1.18.4, pango 1.52.2, harfbuzz 8.5.0, pixman 0.43.2, freetype 2.13.2** com dirs de build (`cairo-build`, `pango-build`, `hb-build`) — pilha de texto já portada para o WebKit.
- **libXcomposite.a, libXdamage.a, libXft.a, libXinerama.a, libX11-xcb.a** no sysroot — libs X de compositor já presentes.
- **`COMPOSITE 1` definido** em `build-xserver/include/xorg-server.h` — o servidor foi compilado com a extensão Composite habilitada no código. **Mas isso NÃO prova que o Xfbdev a anuncia em runtime** (o kdrive historicamente não inicializa Composite). **Verificação pendente:** rodar `xdpyinfo` no Xfbdev do OVSB e procurar `Composite` na lista de extensões. Se não estiver lá, nenhum compositor funciona (item 11).
- **notifyd (433 linhas) e settingsd (381 linhas)** já existem em `userland/apps/`; `userland/compositor/main.c` é um compositor **Wayland** (Redondo Fase 5), não serve para o Xfbdev.

## Escala de fidelidade ao Toca (usada em cada item)

- **● Chega lá** — com tema/config (ou patch pequeno) fica visualmente igual ao Toca.
- **◐ Parcial** — funciona, mas algum traço do Toca não dá para reproduzir (dito qual).
- **○ Não serve** — funciona, mas o visual/comportamento não tem como ficar igual ao Toca; caminho é fazer do zero.

---

## 1. Config/tema de fvwm3 estilo KDE 3/4

**O que o Toca tem:** barra de título 26 px em degradê `#5AA7F0 → #2B74D6`, texto branco com sombra, botões redondos (fechar vermelho, min/max brancos), borda 4 px `#1D4F96`, cantos raio 7, sombra 14 px só na janela com foco; painel 40 px escuro `#10141C–#1E2636` com linha superior de destaque; menu Kickoff 352×463.

**Projetos avaliados:**

| Projeto | URL | Licença | Estado |
|---|---|---|---|
| fvwm-themes | http://fvwm-themes.sf.net | (não verificado; projeto SourceForge antigo) | **Morto** — última versão 0.7.0, era do fvwm 2.5.x, framework em Perl + `fvwm-themes-config`, 9 temas + 15 extras, nenhum com cara de KDE 3/4 |
| fvwm-crystal | (citado no site do fvwm-themes) | — | Morto, era fvwm 2.5, setup pesado e transparente |
| kevingnet/fvwm_themed | https://github.com/kevingnet/fvwm_themed (citado na issue fvwmorg/fvwm3#27) | — | Pacote de config + ferramentas p/ temas GTK/KDE/GNOME no fvwm; issue fechada em 2020, sem manutenção visível |
| dotfiles (noskla) | https://github.com/noskla/dotfiles | não declarada | Config fvwm3 moderna, usa dunst + stalonetray + tema Bluecurve; útil como **referência de trechos**, não como tema |
| xenolith/fvwm | https://git.lainlounge.org/mykola/xenolith/src/branch/master/fvwm | não declarada | Config fvwm3 moderna e bem documentada: painel `FvwmButtons` 32 px + `FvwmIconMan`, 6 desks, menu raiz — útil como **referência de trechos** |

**Veredito: ○ NADA PRONTO SERVE — fazer a config do zero.** Não existe tema pronto de fvwm3 com cara de KDE 3/4. O fvwm-themes é da era fvwm2, morto, e traria um framework inteiro em Perl para dentro do initramfs sem entregar o visual do Toca. Temas de KDE (ex.: Baghira) não funcionam no fvwm — são do KWin, não do X.

**Fidelidade:** só a config escrita à mão chega lá (●, por construção). O fvwm3 já tem tudo que o visual precisa: `TitleStyle`/`Colorset` com degradê, `ButtonStyle` com os PNGs de `toca-assets/icons/` (fechar/min/max), `FvwmButtons` para o painel 40 px, `FvwmPager` 36×26, `FvwmIconMan` para as tarefas.

**O que reaproveitar (trechos, não o pacote):** o `default-config/config` do próprio fvwm3 (estrutura: funções, estilos, colorsets, menus, bindings, decor, módulos; o `RightPanel` mostra o padrão de `Swallow FvwmPager/FvwmIconMan/FvwmScript-DateTime`); o padrão de painel do xenolith (painel fino + IconMan filtrado por desk); o padrão de menu raiz do noskla. Tudo guiado pela SPEC (cores e geometria já extraídas do fonte do Toca).

---

## 2. Daemon de notificação com balão + histórico

**O que o Toca tem:** balão translúcido escuro (vidro igual ao painel), borda esquerda de destaque azul, ícone do Pytin, título em negrito + texto, botão X, some sozinho; sino no painel com emblema de contagem `#2B74D6`; histórico consultável no sino; outros programas notificam via `toca-notifica "Título" "Texto"`.

**O que já existe no OVSB:** notifyd (serviço D-Bus `org.freedesktop.Notifications` que desenha balões, **sem histórico**). Falta só o histórico + o sino.

**Projeto recomendado (com ressalva): dunst**

- **URL:** https://github.com/dunst-project/dunst — **Licença:** BSD-3-Clause
- **Versão consultada:** 1.13.2. **Tamanho:** binário instalado ~254 KiB (Arch); tarball ~4,7 MB.
- **Deps (X11):** glib-2.0, gio-2.0, dbus, cairo/pangocairo, gdk-pixbuf-2.0, libX11, libXinerama, libXext, libXrandr, libXScrnSaver; `libnotify` só para o `dunstify`; Wayland é opcional (desligar). Sem systemd obrigatório.
- **Histórico:** sim, nativo — `dunstctl history` exporta o histórico como JSON, `history-pop` reexibe, `history-clear`/`history-rm`, `count displayed/history/waiting`; tamanho por `history_length`, em memória (não persiste entre reinícios).
- **Build estático musl:** viável em tese — glib estático, dbus e cairo/pango já existem no sysroot local; o ponto de atenção é o dbus-daemon (o OVSB tem `dbus-daemon.c`/`dbus-lite` próprios; dunst precisa de um barramento D-Bus de sessão funcional) e o gdk-pixbuf (para ícones; pode ser cortado se os ícones forem desenhados de outro jeito, mas o dunst o lista como dependência base).

**Fidelidade: ◐ Parcial — e é aqui que ele perde.** O dunst é muito temável (`dunstrc`: cores de fundo/texto, `frame_width`/`frame_color`, raio de canto, largura, posição, ícone, timeout), então dá para aproximar o balão escuro com cantos arredondados. Mas **não dá para reproduzir exatamente o balão do Toca**: o dunst não tem borda de destaque só à esquerda (o frame é uniforme nos 4 lados), não tem o layout exato ícone-à-esquerda + título + texto + X no mesmo desenho, e — decisivo — **o dunst não tem central de notificações/sino**: o histórico só existe via `dunstctl history` (JSON no terminal). O sino com emblema e lista clicável teria que ser feito do zero de qualquer jeito. Além disso, adotar o dunst significaria **aposentar o notifyd**, que já desenha o balão no estilo exato do Toca.

**Recomendação: manter o notifyd e acrescentar o histórico nele (fazer do zero, pequeno).** O notifyd já fala D-Bus, já desenha o balão certo e já é musl estático; falta guardar as últimas N notificações (lista em memória + arquivo, como o `dunstctl history` faz) e um mini-viewer para o sino (ler o histórico via D-Bus ou arquivo). Isso é menos trabalho e mais fiel que portar o dunst. **Dunst fica como plano B** se o notifyd precisar ser substituído por algum motivo — nesse caso, aceitar que o balão fica "parecido, não igual" e o sino continua sendo do zero.

**Descartados:** xfce4-notifyd (GTK/Xfce, puxa a pilha GTK — não cabe); notify-osd (morto, Ubuntu, sem histórico); twmn (morto desde ~2013); mako (só Wayland).

---

## 3. Central de configurações

**O que o Toca tem:** janela com barra lateral (Aparência / Áreas de trabalho / Notificações / Sistema), item selecionado em degradê azul; conteúdo com toggles (mostrar balões, relógio com segundos, abrir terminal ao iniciar), seletor de cor de destaque (5 temas: Azul Toca, Cenoura, Menta, Lavanda, Grafite), papel de parede, número de áreas, info do sistema, botão "Enviar notificação de teste", Pytin no canto. Tudo lendo/escrevendo as chaves do settingsd.

**Projetos avaliados:**

| Projeto | URL | Licença | Por que não serve |
|---|---|---|---|
| lxappearance 0.6.4 | https://github.com/lxde/lxappearance | GPL-2.0 | É só um trocador de tema **GTK** (widget, ícones, fontes, cursor). Não configura cor de destaque do WM, papel de parede, áreas, notificações, relógio ou info do sistema. Precisa de GTK3 inteiro (fora da imagem) e a janela dele é uma janela GTK comum — **não tem como ficar igual à Central do Toca** |
| obconf | (Openbox) | GPL | Só configura o Openbox; irrelevante para fvwm3 |
| FvwmScript-Colorset / FvwmScript-BaseConfig / FvwmScript-ScreenSetup | vêm no fvwm3 (`modules/FvwmScript/Scripts/`) | GPL (parte do fvwm3) | São diálogos avulsos e feios (editar colorset, config base, tela). Resolvem *partes* (cor, resolução) sem a janela unificada do Toca |
| lxqt-config-appearance, cinnamon-settings etc. | — | — | Dependem do DE inteiro; fora de questão |

**Veredito: ○ NADA PRONTO SERVE — fazer do zero.** Não existe central de configurações pronta para um desktop X11 mínimo sem DE que cubra aparência + áreas + notificações + relógio + sistema numa janela só.

**Fidelidade:** só do zero chega lá (●, por construção). E o caminho mais barato é **FvwmScript**: zero dependências novas (o módulo já está no fvwm3), widgets nativos (PushButton, RadioButton, CheckBox, List, TextField), lê/escreve no settingsd via `SendToModule`/D-Bus ou via arquivos, e os colorsets do fvwm dão o degradê azul e o fundo claro `#F4F6FA → #E4E9F0` da SPEC. Alternativa equivalente: um programinha Xlib puro em C (mesma pilha do notifyd/settingsd), se o FvwmScript ficar limitado para os toggles e o seletor de cores. O `display-settings` (item 39) já existe e pode ser embutido como a aba de resolução/áreas.

**O que adaptar:** nada de terceiros — desenhar a janela seguindo `central.png` + SPEC (barra lateral 30 px de faixa não; aqui é sidebar com itens 46 px, Pytin 48 px no cartão de cabeçalho, toggles azuis).

---

## 4. Monitor do sistema

**O que o Toca tem:** janela "Monitor do sistema" / "Meu computador": cabeçalho com ícone e "kernel OvsbK · ABI Linux 6.6.0-orra · x86_64", barra de memória (56 de 256 MiB em uso), uptime ("Ligado há 00h00min 28s"), lista de janelas abertas (nome + área) e lista de programas (pid, comando, tempo). É uma **janela de aplicativo**, não um overlay no desktop.

**Projeto avaliado: conky**

- **URL:** https://github.com/brndnmtthws/conky — **Licença:** GPL-3.0
- **Versão consultada:** 1.25.1/1.27.x. **Tamanho:** tarball ~2,3 MB; binário na casa de 1–2 MB com os módulos.
- **Deps (mínimo X11):** libX11, libXdamage, libXext, libXfixes, libXft, cairo, imlib2, lua 5.3/5.4, ncurses, libxml2 e curl (opcionais, dá para desligar). Build com CMake.
- **Build estático musl:** difícil — C++ grande, lua embutida, imlib2 (que não existe no OVSB e puxa libpng/jpeg), e o backend de estatísticas é por-SO (Linux via `/proc` — o OVSB tem `proctest.c` e `busybox top/ps/free`, mas `/proc` precisa ser confirmado; se não houver, o conky só mostraria o que vier de `${exec}`).

**Fidelidade: ○ Não serve para o Monitor do Toca.** O conky desenha texto/gráficos **no desktop** (overlay na janela raiz ou janela própria sem decoração) — é um widget de mesa, não uma janela de aplicativo com cabeçalho, barra de memória e listas. Ele não lista janelas abertas nem processos com pid/tempo no formato do Toca, não tem interação (clique, fechar) e o visual dele (texto mono sobre o wallpaper) é o oposto da janela clara do Toca. **Conky no desktop seria o mais próximo do Toca? Não** — o Toca nem tem overlay de monitor no desktop; o monitor dele é uma janela que se abre pelo menu.

**Recomendação: fazer do zero (janela pequena, Xlib/FvwmScript ou C puro).** Os dados já existem: `/proc` ou `busybox top/ps/free` para memória/processos, e o fvwm3 (via `FvwmCommand`/XQueryTree) para a lista de janelas. O conky só valeria como **extra opcional** depois (overlay no desktop com CPU/RAM em texto, temável para as cores do Toca) — e mesmo assim o custo do porte (imlib2 + lua + C++) não compensa agora.

**Descartados:** gkrellm (GTK2, morto, tema próprio impossível de igualar); btop/htop (TUI de terminal — rodam dentro do `st`, não são janela gráfica; htop é C+ncurses e pequeno, mas o visual é de terminal, não do Toca); xfce4-systemload (plugin de painel Xfce, GTK).

---

## 5. Diálogo Executar (Alt+F2)

**O que o Toca tem:** diálogo escuro centralizado, arredondado, com campo de texto e botão laranja (play), lista filtrada enquanto digita: cada item tem ícone 32 px + **nome em negrito + descrição em cinza** ("Monitor do sistema — Memória, janelas e processos"), e por último a linha "Executar \"mon\"" (rodar o texto como comando). É um KRunner, não um menu de texto.

**Projeto avaliado (principal): dmenu 5.4**

- **URL:** https://tools.suckless.org/dmenu/ — **Licença:** MIT/X Consortium
- **Tamanho:** tarball ~16 KiB; binário ~30–50 KiB. O menor de todos os candidatos.
- **Deps:** só libX11, libXft, fontconfig e libXinerama (opcional). Sem glib, sem cairo, sem pango.
- **Build estático musl:** **o melhor de todos** — C puro, Makefile simples, já nasce para musl; o próprio `default-config/config` do fvwm3 já traz `InfoStoreAdd runcmd "dmenu_run"`. O `dmenu_run` lista o PATH e roda o escolhido via shell.

**Fidelidade: ◐ Parcial, tendendo a ○.** O dmenu é uma barra horizontal de **uma linha no topo da tela**, sem ícones, sem descrições, sem janela centralizada arredondada. Existem patches da comunidade (ícones, linha vertical, cores), mas mesmo com patches ele continua sendo uma lista de texto de uma linha — **não reproduz o item nome+descrição nem o diálogo escuro do Toca**. Usar o dmenu puro seria aceitar um Executar visualmente diferente do Toca.

**Outros avaliados:**

| Projeto | URL | Licença | Deps | Fidelidade |
|---|---|---|---|---|
| rofi 2.1.2 | https://github.com/davatorium/rofi | MIT | glib, cairo, pango, gdk-pixbuf, libxcb + xcb-util-*, libxkbcommon, startup-notification; meson | ◐ — tem modo `drun` (apps de `.desktop`) e `run` (comandos), ícones, e `drun-display-format` para escolher o que mostrar por item; tema `.rasi` controla cores, cantos, posição e tamanho, então dá para aproximar o diálogo escuro centralizado. Mas é uma **lista plana de uma janela**, sem o cartão de item nome+descrição lado a lado do Toca e sem a linha "Executar ..." — e o custo é a pilha glib+cairo+pango+gdk-pixbuf+xcb inteira (parte já existe no sysroot, mas é o porte mais pesado desta lista) |
| bemenu 0.6.23 | https://github.com/Cloudef/bemenu | GPL-3 (cliente) / LGPL-3 (lib) | backend X11: libX11, libXinerama, cairo, pango | ◐ — mesma limitação visual do dmenu (lista de texto), com deps maiores |
| gmrun, albert, ulauncher, kupfer | — | — | GTK/Qt/Python | ○ — todos puxam GTK/Qt/Python; fora da imagem |

**Recomendação: fazer do zero um lançador pequeno em Xlib puro (espelho do dmenu em tamanho, com o visual do Toca).** O Toca Executar tem só 7 entradas fixas (Terminal, Editor, Monitor, Info do X, Central, Executar…, Sobre) + comando livre — ou seja, a lista pode ser fixa em código ou num arquivinho, com nome + descrição + ícone (PNGs já existem em `toca-assets/icons/`). Um programa em C com só libX11/libXft, no tamanho do dmenu, reproduz exatamente `executar.png`. **dmenu fica como plano B** se o prazo apertar — funciona, mas com visual diferente do Toca (e isso o usuário já vetou).

---

## 6. Ícones na mesa

**O que o Toca tem:** coluna única à esquerda, célula 92×92 a partir de (14,14), ícone 48×48 + rótulo branco com sombra preta (até 2 linhas): Meu computador, Terminal, Editor de texto, Configurações, Sobre o TipOS. Ícone selecionado com fundo branco translúcido + contorno.

**Projeto recomendado: idesk 0.7.5 (fork neagix)**

- **URL:** https://github.com/neagix/idesk (fork mantido do original SourceForge) — **Licença: a confirmar no repo antes de usar** (o original era GPL; não confirmei o arquivo LICENSE nas fontes consultadas).
- **Tamanho:** pacote ~90 KiB, instalado ~300 KiB. Binário pequeno.
- **Deps:** libX11, libXft, imlib2, libstdc++ (é C++); startup-notification e SVG/librsvg são opcionais (desligar os dois). Sem GTK, sem DE, sem systemd.
- **Build estático musl:** moderado — o ponto de atenção é o **imlib2** (não existe no OVSB; puxa libpng/jpeg) e o libstdc++ estático. Alternativa: portar o carregamento de PNG para o que o OVSB já tem (o `xwallpaper.c`/stb-like local) ou buildar o imlib2 mínimo só com PNG.
- **Comportamento:** lê `.ideskrc` + arquivos `.lnk` (um por ícone: ícone, posição, comando, ações por botão do mouse), suporta PNG/JPG/GIF/XPM, transparência/pseudo-transparência, fontes Xft com sombra, snap-to-grid, arrastar e lembrar posições, tooltip, "mostrar legenda só no hover".

**Fidelidade: ● Chega lá — o melhor encaixe desta pesquisa.** O idesk faz exatamente o que o Toca faz na mesa, com o mesmo vocabulário visual (ícone PNG + rótulo com sombra, seleção translúcida, pseudo-transparência). 

**O que adaptar para ficar igual ao Toca:** apontar os 5 `.lnk` para os PNGs de `toca-assets/icons/` (48 px), fonte Noto Sans 13, rótulo branco com sombra, grade 92×92 a partir de (14,14), coluna única à esquerda, fundo de seleção branco 33%→19% com contorno branco 56% (cores da SPEC), e desligar o arrastar livre se o Toca não quiser ícones fora da grade (o idesk lembra posições — travar a grade resolve). O "Meu computador" abre o Monitor do sistema, como no Toca.

**Descartados:** xfdesktop (Xfce/GTK), pcmanfm `--desktop` (GTK, gerenciador de arquivos inteiro), rox-desktop (morto), nautilus (GNOME inteiro).

---

## 7. Tela de boot com progresso

**O que o Toca tem:** Pytin + marca "TipOS / Toca Desktop 0.1.0" + barra de progresso, desenhados enquanto o X sobe (no TipOS, pelo `tipsh`).

**O que já existe no OVSB:** `splash.c` — tela de boot com "desktop loading" e barra de progresso, já no init.

**Projetos avaliados:**

| Projeto | URL | Licença | Por que não serve |
|---|---|---|---|
| plymouth | https://www.freedesktop.org/wiki/Software/Plymouth | GPL-2 | Exige **KMS/DRM** (o OVSB não tem — o vídeo é fbdev via `/dev/fb0` e o X é Xfbdev) e espera udev/systemd ao redor; sem KMS ele cai para modo texto com barra simples. **Não cabe** |
| fbsplash (Gentoo splashutils) | https://wiki.gentoo.org/wiki/Fbsplash | GPL | Exige patch de kernel `fbcondecor` (decorações de console no framebuffer) — o OvsbK não tem; morto/legado |
| BusyBox `fbsplash` (applet) | https://browse.dgit.debian.org/busybox.git/tree/miscutils/fbsplash.c (fonte) | GPL-2 | **Viável e minúsculo (~26 KiB):** desenha imagem PPM + barra de progresso em `/dev/fb0`, controlado por FIFO (`"NN"` = porcentagem, `"exit"`). O busybox 1.35.0 já está na árvore — bastaria ligar `CONFIG_FBSPLASH`. Mas só desenha PPM estático + barra: sem texto/marca desenhados e sem o Pytin com a mesma fidelidade do `splash.c` |

**Veredito: ● O splash.c atual já basta — nenhum projeto novo.** O `splash.c` já faz exatamente o que o Toca faz (marca + barra de progresso no boot, dentro do init, sem depender de nada). Se faltar progresso por etapas (porcentagem vinda do init), o modelo do BusyBox `fbsplash` (FIFO com `"NN"`) é o desenho a copiar **dentro** do `splash.c` — não um motivo para adotar o applet. Plymouth e fbsplash-Gentoo estão descartados pelos motivos acima.

---

## 8. Relógio no painel

**O que o Toca tem:** no painel 40 px, à direita: hora em negrito branco (y=18) + data pequena `#DFE6F0` (y=32), centralizados; clique alterna segundos; sem RTC mostra "desde o boot".

**Verificação feita no fonte local** (`xorg-build/src/fvwm3-1.1.1/default-config/FvwmScript-DateTime`):

```
WindowTitle {DateTime}
WindowSize  120 35
Init:  Set $Time = (GetOutput {exec date "+%H:%M"} 1 -1)
       Set $Date = (GetOutput {exec date "+%a %b %d"} 1 -1)
PeriodicTasks: a cada 15 s (RemainderOfDiv (GetTime) 15)==0 → roda date de novo
Widget 1: hora, 120x20, xft Sans Bold 11 — Widget 2: data, 120x15, Bold 8
```

**Veredito: ● SIM, resolve com adaptação pequena.** O script usa `/bin/date` (existe no OVSB) e atualiza a cada 15 s, como descrito na tarefa. É um módulo do próprio fvwm3 — zero dependências novas, zero binário novo.

**O que adaptar para ficar igual ao Toca:**
- Formato da data: o padrão é inglês (`"%a %b %d"` → "Sat Dec 12"); trocar para o formato do Toca (data curta pt-BR, ex. `date "+%d/%m"` ou `"%a %d %b"` conforme o locale que o OVSB tiver — se não houver locale pt-BR, fixar o formato numérico).
- Geometria: 120×35 é do RightPanel vertical; no painel 40 px horizontal do Toca, usar uma célula de ~90×40 com hora em cima e data embaixo (ou lado a lado), fontes Noto Sans Bold 13/11 da SPEC.
- Cores: colorset do painel (fundo escuro `#10141C`, texto branco / data `#DFE6F0`).
- Clique alterna segundos: o `SingleClic` dos widgets hoje é vazio — implementar a troca `"%H:%M"` ↔ `"%H:%M:%S"` (e o "desde o boot" quando não há RTC, se o `date` do OVSB não tiver relógio real).
- Engolir no painel com `Swallow` no `FvwmButtons`, como o `RightPanel` do default-config já faz.

**Alternativa pior:** `xclock` engolido no painel (só hora, sem data, visual de relógio analógico/digital genérico) — não chega perto.

---

## 9. Diálogo de desligar ("Até logo!")

**O que o Toca tem:** diálogo escuro arredondado, Pytin à esquerda, título "Até logo!" + "O que você quer fazer?", três botões grandes com ícone (Desligar / Reiniciar / Recarregar o Toca) + Cancelar. Desligar e Reiniciar são de verdade (`reboot(2)`); Recarregar reinicia o desktop sem fechar o X.

**Verificação feita no fonte local** (`xorg-build/src/fvwm3-1.1.1/default-config/FvwmScript-ConfirmQuit`):

```
WindowTitle {ConfirmQuit} — WindowSize 300 80
Widget 1: texto "Do you really want to quit Fvwm?" (200x30)
Widget 2: PushButton "Quit" (60x28) → Do {Quit}
Widget 3: PushButton "Cancel" (60x28) → Quit (fecha o script)
```

**Veredito: ◐ Resolve com adaptação média — copiar e reescrever o script.** O ConfirmQuit prova o mecanismo (FvwmScript modal com botões que executam ações do fvwm), mas **não é** o diálogo do Toca: é só "sair do fvwm? sim/não", 300×80, sem ícones, sem as três ações. A adaptação é reescrever os widgets: janela ~520×260 escura e arredondada (colorset + `WindowSize`), Pytin como imagem, três PushButtons grandes com os ícones (desligar/reiniciar/Pytin) e ações `Exec exec /bin/poweroff`, `Exec exec /bin/reboot` e `Restart` (o fvwm3 já tem `Restart` nativo — é o "Recarregar"), mais Cancelar. Tudo dentro do FvwmScript, zero dependências novas. O `FvwmScript-Quit` (em `modules/FvwmScript/Scripts/`) é outro ponto de partida possível.

**Descartado: oblogout** — https://github.com/trizen/oblogout-py3, GPL-3: Python 3 + GTK3 + Cairo + Pillow + dbus-python. Não existe Python nem GTK na imagem, e o visual dele (grade de botões com ícones do tema) não é o diálogo do Toca. O mesmo vale para `lxsession-logout` (GTK/LXDE).

---

## 10. Menu com descrições (estilo Kickoff)

**O que o Toca tem:** menu 352×463, faixa lateral azul 30 px com "TipOS" e "Toca 0.1.0" verticais + Pytin 22 px, cartão de cabeçalho branco ("Olá, user!" + "TipOS · kernel OvsbK · Toca Desktop"), 7 itens de 46 px (ícone 32 + **nome em `#222A38` + descrição em `#6A7486`**), hover em degradê `#5AA7F0 → #2B74D6` com texto branco, rodapé "Desligar…" (no menu da captura, "Reiniciar o Toca").

**Projetos avaliados:**

| Projeto | URL | Licença | Fidelidade |
|---|---|---|---|
| rofi modo `drun` | https://github.com/davatorium/rofi (MIT) | MIT | ◐ — lê `.desktop`, mostra ícone + nome, `drun-display-format` escolhe os campos exibidos e o tema `.rasi` aproxima cores/cantos. Mas é uma **lista plana** de janela única: **não tem faixa lateral, cartão de cabeçalho nem rodapé**, e o item é de uma linha (nome + talvez genérico), não o cartão nome+descrição do Toca. Além do custo da pilha glib/cairo/pango/xcb (item 5). Serve como lançador, **não serve como menu Kickoff** |
| dmenu com comentários `.desktop` | https://tools.suckless.org/dmenu/ (MIT) | MIT | ○ — uma linha de texto, sem ícones nem descrições; pior que o rofi para este fim |
| Menu nativo do fvwm3 | parte do fvwm3 (GPL) | GPL | ● — ver abaixo |

**Veredito: ● O menu nativo do fvwm3 é o melhor caminho — com um complemento.** O menu do fvwm3 já suporta ícones por item (`MenuStyle` + `*Menu: Icon`), cores/gradiente por colorset, títulos, submenus e `PipeRead` para gerar itens dinamicamente. O que ele **não** faz nativamente é o item de duas linhas (nome + descrição) nem a faixa lateral com texto vertical. Duas formas de chegar lá sem sair do fvwm3:

1. **Menu nativo + formatação:** item em uma linha ("Terminal — Em uso: o st já está aberto…") — funciona, mas perde o desenho nome/descrição.
2. **Menu Kickoff como painel `FvwmButtons` (recomendado):** um painel temporário 352×463 com botões de 46 px (ícone + duas linhas de texto via `Title` com fonte e cores por botão) reproduz **exatamente** a faixa lateral, o cartão de cabeçalho, os itens e o rodapé — o `FvwmButtons` já é o mecanismo do painel do Toca, então o visual é o mesmo vocabulário. É o mesmo raciocínio do item 3 (FvwmScript) aplicado ao menu.

**O que adaptar:** lista fixa dos 7 itens + rodapé (os mesmos do Toca), ícones de `toca-assets/icons/`, faixa lateral como coluna de botões com texto vertical (ou imagem), hover em degradê via colorset, abertura em (4, `H − 40 − 463 − 4`) por Alt+F1/Ctrl+Esc/Super. Nada de terceiros.

---

## 11. Compositor leve p/ sombra + transparência real

**O que o Toca tem:** pseudo-transparência (estilo KDE 3) em menus, painel e notificações; sombra suave gaussiana de 14 px, deslocada +4 px para baixo, **só na janela com foco** e não maximizada; brilho no hover; esmaecimento das notificações. Nada disso exige compositor de verdade — o Toca desenha tudo ele mesmo.

**Projetos avaliados:**

| Projeto | URL | Licença | Deps (modo sem GL) | Tamanho |
|---|---|---|---|---|
| xcompmgr 1.1.10 | https://www.freedesktop.org/Software/xapps (fonte: freedesktop xorg/app/xcompmgr) | MIT | libX11, libXcomposite, libXdamage, libXfixes, libXrender, libXext — **nada de GL** | tarball 133 KiB; pacote ~28 KiB |
| picom 13 | https://github.com/yshui/picom | MIT + MPL-2.0 | xcb + xcb-util-*, pixman, libconfig, libev, libdbus (opcional, `-Ddbus=false`), libGL/EGL (opcional, `-Dopengl=false`); meson | fonte alguns MB; binário ~1 MB |
| compton | https://github.com/chjj/compton | MIT | como o picom, mais libdrm/libGL opcionais | **Morto** (último commit 2016) — não usar |

**Pré-requisito que decide tudo: a extensão Composite no Xfbdev.** Os dois projetos exigem Composite + Damage + Fixes + Render no servidor. No build local, `build-xserver/include/xorg-server.h` traz `#define COMPOSITE 1` (compilado no servidor), mas isso **não prova** que o Xfbdev anuncia a extensão em runtime. **Verificação pendente (bloqueia a decisão):** `xdpyinfo | grep -i composite` no Xfbdev do OVSB rodando. E mesmo com Composite, o servidor é fbdev sem GLX — o picom teria que rodar com backend `xrender` (`--backend xrender`, sem `--experimental-backends` GL).

**Fidelidade: ◐ Parcial (se o Composite existir).** Um compositor dá sombra real e transparência real (ARGB) — o xcompmgr tem sombra com raio/deslocamento configuráveis (`-r`, `-o`, `-c`, `-f` para fade) e o picom tem sombra com raio/offset/opacity por janela, o que permite aproximar a sombra de 14 px +4 px só na janela focada (regra por `focus`). Mas **nenhum dos dois reproduz o visual do Toca por si só**: a pseudo-transparência do Toca (fundo desfocado/escurecido desenhado pelo próprio app) é diferente da transparência real, e o brilho de hover/esmaecimento continuam sendo desenho do WM. Ou seja: o compositor entrega *sombra + transparência real*, e o resto do efeito continua na config do fvwm3.

**Recomendação: testar o xcompmgr primeiro (menor, só XRender, sem GL, sem meson, sem xcb).** Se o Composite não existir no Xfbdev, **nada serve — fica só a pseudo-transparência do fvwm3**, que já é o que o Toca faz de verdade (o Toca nem usa compositor). O picom é o plano B se o xcompmgr faltar algum controle (sombra por janela, fade, regras). **Não adotar compositor por padrão:** ele é opcional e só entra se o Composite existir e a sombra real ficar visivelmente igual à do Toca; caso contrário, é peso morto no initramfs.

---

## Resumo — um item por função

| # | Função | Recomendado | Licença | Fidelidade ao Toca | O que adaptar / observar |
|---|---|---|---|---|---|
| 1 | Config/tema fvwm3 KDE 3/4 | **Do zero** (config própria; trechos do `default-config`, xenolith, noskla) | — (fvwm3 é GPL) | ● por construção | Cores/geometria da SPEC; `ButtonStyle` com PNGs do `toca-assets` |
| 2 | Notificação balão + histórico | **Estender o notifyd** (histórico + sino); dunst como plano B | BSD-3 (dunst) | ● no notifyd; ◐ no dunst | notifyd: guardar últimas N + viewer do sino; dunst: balão aproximado, sem sino |
| 3 | Central de configurações | **Do zero** (FvwmScript, ou C/Xlib) | — | ● por construção | Janela única c/ sidebar; ler/escrever settingsd; 5 temas de destaque |
| 4 | Monitor do sistema | **Do zero** (janela Xlib/FvwmScript) | — | ● por construção | Dados de `/proc` + lista de janelas do fvwm; conky descartado (overlay, não janela) |
| 5 | Executar (Alt+F2) | **Do zero** (lançador Xlib pequeno); dmenu como plano B | MIT (dmenu) | ● do zero; ◐ dmenu | Lista fixa de 7 apps c/ nome+descrição+ícone + "Executar ..." |
| 6 | Ícones na mesa | **idesk 0.7.5 (neagix)** | a confirmar no repo | ● | `.lnk` p/ ícones do `toca-assets`, grade 92×92, rótulo c/ sombra; imlib2 é o custo do porte |
| 7 | Tela de boot c/ progresso | **splash.c atual já basta** | — | ● | Nada novo; se faltar %, copiar o modelo FIFO do BusyBox `fbsplash` p/ dentro do splash.c |
| 8 | Relógio no painel | **FvwmScript-DateTime** (já vem no fvwm3) | GPL (fvwm3) | ● c/ adaptação | Formato pt-BR, geometria 40 px, colorset do painel, clique p/ segundos |
| 9 | Diálogo desligar | **FvwmScript-ConfirmQuit adaptado** (copiar e reescrever) | GPL (fvwm3) | ● c/ adaptação | 3 botões grandes c/ ícones + Cancelar; `poweroff`/`reboot`/`Restart` |
| 10 | Menu c/ descrições | **Menu nativo fvwm3 / painel FvwmButtons** | GPL (fvwm3) | ● (via FvwmButtons) | Painel 352×463 c/ faixa lateral, cabeçalho, itens 46 px, rodapé |
| 11 | Compositor sombra/transparência | **xcompmgr (testar)**; picom plano B; se não houver Composite, nada | MIT (xcompmgr) | ◐ | **Bloqueado por verificação:** `xdpyinfo` precisa mostrar `Composite` no Xfbdev; sem isso, só pseudo-transparência do fvwm3 |

## O que NÃO tem nada pronto (fazer do zero)

1. **Config/tema fvwm3 estilo Toca/KDE 3/4** — nenhum tema pronto chega perto; a config é o próprio trabalho.
2. **Central de configurações** — nenhum projeto cobre aparência + áreas + notificações + relógio + sistema num desktop sem DE.
3. **Monitor do sistema (janela)** — conky e cia. são overlay/TUI, não a janela do Toca.
4. **Executar Alt+F2 fiel** — dmenu/rofi/bemenu funcionam mas não reproduzem o diálogo nome+descrição; o fiel é um lançador pequeno do zero.
5. **Histórico de notificações + sino** — o dunst tem histórico mas não tem sino; o fiel é estender o notifyd.

## O que TEM projeto pronto e serve

- **idesk** (ícones na mesa) — único encaixe quase perfeito desta pesquisa.
- **FvwmScript-DateTime** e **FvwmScript-ConfirmQuit** (já dentro do fvwm3) — resolvem relógio e desligar com adaptação.
- **xcompmgr** (compositor) — serve *se* o Composite existir no Xfbdev; a confirmar.
- **dunst** (plano B de notificações) e **dmenu/rofi** (planos B de Executar/menu) — funcionam, mas com visual diferente do Toca.

## Verificações pendentes (para a fase de implementação)

1. `xdpyinfo` no Xfbdev do OVSB: a extensão `Composite` aparece? (decide o item 11).
2. Licença do fork neagix/idesk: confirmar o arquivo LICENSE/COPYING antes de usar (item 6).
3. `/proc` no OVSB: o que existe para o monitor do sistema (item 4) — confirmar `MemTotal`, lista de processos e uptime.
4. Locale pt-BR no OVSB: o `date` do busybox formata `%a %b` em português? (item 8 — senão, fixar formato numérico).
5. imlib2: custo real do porte estático musl para o idesk (item 6) — ou trocar o carregador de PNG pelo que o OVSB já tem.
6. D-Bus de sessão: o barramento que o notifyd/settingsd usam atende um eventual dunst? (só relevante se o plano B do item 2 for acionado).

## Fontes consultadas (principais)

- fvwm-themes: http://fvwm-themes.sf.net ; fvwmorg/fvwm3 issue #27: https://github.com/fvwmorg/fvwm3/issues/27
- dunst: https://github.com/dunst-project/dunst ; man dunstctl: https://manpages.debian.org/unstable/dunst/dunstctl.1.en.html
- lxappearance: https://packages.debian.org/en/sid/x11/lxappearance ; https://github.com/lxde/lxappearance
- conky: https://github.com/brndnmtthws/conky ; https://www.freshports.org/sysutils/conky/
- dmenu: https://tools.suckless.org/dmenu/ ; https://www.freshports.org/x11/dmenu/
- rofi: https://github.com/davatorium/rofi ; https://www.freshports.org/x11/rofi/
- bemenu: https://github.com/Cloudef/bemenu
- idesk: https://github.com/neagix/idesk ; https://packages.debian.org/en/sid/x11/idesk
- plymouth: https://manpages.debian.org/testing/plymouth/plymouth.8.en.html ; fbsplash Gentoo: https://wiki.gentoo.org/wiki/Fbsplash ; BusyBox fbsplash: https://browse.dgit.debian.org/busybox.git/tree/miscutils/fbsplash.c
- fvwm3 default-config (scripts lidos no fonte local `xorg-build/src/fvwm3-1.1.1/default-config/`; espelho: https://git.launchpad.net/ubuntu/+source/fvwm3/tree/default-config — acesso negado 403 na leitura, conteúdo confirmado localmente)
- oblogout-py3: https://github.com/trizen/oblogout-py3
- xcompmgr: https://www.freshports.org/x11-wm/xcompmgr/ ; picom: https://github.com/yshui/picom
- Toca Desktop: `~/workspace/toca-desktop/` (README, `docs/capturas/*.png`) — referência visual/comportamental, **código não copiado**
- SPEC visual: `~/workspace/ovsbk-orra/userland/toca-assets/SPEC.md`
