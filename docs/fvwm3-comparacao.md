# fvwm3 estilo Toca — comparação (Fase 10)

Data: 2026-12-12 (testes t1–t7 no QEMU + baseline 2.6.9). ISO fvwm3:
`build/ovsbos-orra.iso` (70.633.472 B, build 2026-12-13 00:06). Baseline
2.6.9: `~/workspace/ovsbk-orra-i22/build/ovsbos-orra.iso` (91.140.096 B,
2026-12-12 01:22). QEMU TCG, 1024 MB, tela 1280×800.

Prints (todos em `build/`):
- fvwm3: `fvwm3-t7-a-desktop-screen.png` (desktop), `fvwm3-t6-d-menu-screen.png`
  (menu, o melhor), `fvwm3-t7-a2-terminal-screen.png` (sem terminal — ver §5).
- 2.6.9: `~/workspace/ovsbk-orra-i22/build/fvwm3-base269-a2-terminal-screen.png`
  (terminal aberto), `fvwm3-base269-c-ram-screen.png` (RAM),
  `fvwm3-base269-d-menu-screen.png` (menu 2.6.9).
- Toca (referência): `~/workspace/toca-desktop/docs/capturas/desktop.png`,
  `menu.png`, `desligar.png`, `executar.png`, `notificacao.png`, `sobre.png`.

## 1. Resumo

O desktop fvwm3 estilo Toca **subiu e está visualmente próximo do Toca** no
que dá pra ver sem terminal: dock, painel, menu, papel de parede e relógio
funcionam. O **bloqueador nº 1 (o X parar de aceitar clientes novos depois
de ~7, §5) está resolvido**: o terminal (st) abre janela, o xfocus foca e
o xinfo completa o `XOpenDisplay` (provado na rodada fix1, 2026-12-13). O
que falta: o **FvwmConsole** (Alt+F2) abre a janela mas é lento sob TCG
(30–90 s) e ainda não foi provado digitando comando nele; o **AteLogo**
(Ctrl+Alt+Del) abre o diálogo pelo menu, mas a tecla Ctrl+Alt+Del ainda
não o abriu nas rodadas — os dois tinham outra causa que não o limite de
clientes (ver §5). A baseline 2.6.9 (só 5–6 clientes X) funciona inteira,
o que confirmou o diagnóstico do limite.

## 2. O que foi construído

- **fvwm3 1.1.1** compilado (musl estático, sem pango), binários relinkados
  ET_EXEC em `userland/build/`: `fvwm3` (3.419.528 B), `FvwmIconMan`,
  `FvwmButtons`, `FvwmPager`, `fvwm-root`, `FvwmScript`, `FvwmConsole`.
  O fvwm 2.6.9 continua intacto (`/bin/fvwm`); o xsession tenta o fvwm3
  primeiro e cai pro 2.6.9 se falhar.
- **Config** em `userland/fvwm3-config.txt` (`/usr/share/fvwm3/config`):
  colorsets da SPEC do Toca, título 26 px em degradê azul com botões PNG,
  painel FvwmButtons 1280×40 embaixo (Pytin + atalhos + IconMan + Pager +
  sino + relógio TocaClock), dock FvwmButtons 110×460 à esquerda (5 ícones
  com rótulos), menu Kickoff nativo com ícones + descrições, 4 áreas,
  atalhos (Alt+F1 menu, Alt+F2 console, Ctrl+Alt+T terminal, Ctrl+Alt+Del
  desligar, Ctrl+F1..F4 áreas), `EwmhBaseStruts 0 0 0 40`.
- **Assets** em `userland/toca-assets/`: `SPEC.md` (paleta/geometria exatas),
  `wallpaper-aurora.png`, `pytin.png` (cópia byte a byte do Toca),
  21 ícones PNG, Noto Sans Regular+Bold (OFL). Papel de parede final em
  `userland/build/wallpaper.png` (aurora + Pytin 160 px + "OvsbOS" +
  "fvwm3 · estilo Toca").
- **Scripts FvwmScript** em `userland/xorg-data/fvwm3-1.1.1/default-config/`:
  `FvwmScript-TocaClock` (110×40, data pt-BR `%d/%m`, Noto Bold) e
  `FvwmScript-AteLogo` (520×260, Desligar/Reiniciar/Recarregar + Cancelar).
- **xsession** (`userland/apps/xsession.c`): espera do xfocus com limite de
  10 s (antes travava pra sempre), dump de RAM em `/proc/*/stat` no log
  serial, sonda xinfo (árvore de janelas + `_NET_ACTIVE_WINDOW`).

## 3. Comparação visual — o que ficou igual / diferente

| Peça | Toca (referência) | fvwm3 (t6/t7) | Veredito |
|---|---|---|---|
| Papel de parede | aurora procedural + "TipOS" + Pytin | aurora PNG + "OvsbOS" + Pytin 160 px | **igual** (marca trocada de propósito) |
| Ícones da mesa (dock esq.) | 5 ícones 48 px, célula 92×92, rótulos | 5 ícones, mesmos nomes/ícones, mesma posição | **igual** |
| Barra de título | degradê azul `#5AA7F0→#2B74D6`, 26 px, cantos arredondados, botões min/max/fechar | degradê azul 26 px, botões PNG iguais | **quase igual** — sem cantos arredondados (fvwm3 não faz sem compositor); sem janela aberta pra fotografar (st não abre, §5) |
| Painel embaixo | escuro `#1E2636→#10141C`, 40 px: Pytin, atalhos, barra de tarefas, paginador 4 áreas, sino, relógio | mesmo layout e cores; Pytin + 3 atalhos + IconMan + Pager + sino + relógio | **quase igual** — pager mostra só "1" (o FvwmPager numa área pequena, não 4 botões numerados como o Toca); IconMan cinza-claro listando a si mesmo (§6) |
| Menu Kickoff | faixa lateral azul "TipOS Toca 0.1.0" vertical + cartão "Olá, user!" com Pytin + itens com ícone, nome em negrito e descrição | título azul "OvsbOS" + mesmos 8 itens com ícone, nome e descrição | **próximo, não igual** — falta a faixa lateral e o cartão de cabeçalho (o passo seguinte é o painel FvwmButtons 352×463); itens e descrições batem |
| Relógio | "00:00 / desde o boot" (conta desde o boot) | "00:04 / 01/01", hora real | **melhor que o Toca** (relógio real, por decisão do usuário; não replica o "desde o boot") |
| Terminal | janela com título azul, fundo preto, `/bin/sh: can't access tty` + `#` | **abre** (fix1: janela 492×326 em (271,0), cliente 0x1c00002; comandos digitados executam) | **igual** (o prompt exato do Toca depende do shell) |
| Notificação boas-vindas | balão "Bem-vindo ao TipOS!" com Pytin, borda esquerda azul, X pra fechar | notifyd existe e registra o nome no D-Bus; nenhum balão foi disparado no teste | **não validado** (falta disparar uma notificação de teste com o desktop no ar) |
| Executar Alt+F2 | diálogo "Executar comando" | **janela abre** (mod2/mod3: janela preta sem título, topo-direita; lenta sob TCG, 30–90 s) — comando digitado ainda não provado | **quase** (falta provar a execução de comando) |
| Desligar Ctrl+Alt+Del | diálogo "Até logo!" com 3 botões | **diálogo abre pelo menu** (mod4: "Ate logo!" + Desligar/Reiniciar/Recarregar/Cancelar); pela tecla Ctrl+Alt+Del ainda não abriu | **quase** (falta a tecla; ver §5) |
| Menu 2.6.9 (baseline) | — | menu simples teal/cinza, sem ícones nem descrições | o fvwm3 é um salto visual enorme sobre o 2.6.9 |

## 4. RAM — medido vs estimado

### Como medir (honesto)

O procfs do OvsbK reporta `rss == vsize` (sem paginação por demanda: tudo
que o processo mapeou conta como residente). Medido com
`awk '{print $1, $2, $24}' /proc/[0-9]*/stat` (rss em páginas de 4 KiB).
Os valores são uniformes (~8–11 MiB por processo) porque existe um
**overhead fixo de ~8,0 MiB por processo** (init/getty/xstart medem
2048–2049 páginas = 8,00 MiB com binários minúsculos). O modelo
`vsize ≈ 8,0 MiB + tamanho do binário` bate com tudo que foi medido
(ex.: fvwm3: 8,0 + 3,26 = 11,26 ≈ 11,31 medido; st: 8,0 + 2,08 = 10,08
≈ 10,10 medido). Ou seja: o custo "real" de cada processo é o binário +
heap; os ~8 MiB fixos são do kernel/stack e pesam igual pra todo mundo.
As duas leituras (vsize e binário) estão nas tabelas abaixo.

### Medido — fvwm3 (t7, dump do xsession no log serial)

| pid | processo | rss (págs) | MiB |
|---|---|---|---|
| 12 | Xfbdev | 2772 | 10,83 |
| 14 | InputThread | 2770 | 10,82 |
| 27 | fvwm3 | 2895 | 11,31 |
| 28 | FvwmButtons (painel) | 2750 | 10,74 |
| 29 | FvwmButtons (dock) | 2750 | 10,74 |
| 30 | FvwmIconMan | 2685 | 10,49 |
| 31 | FvwmPager | 2743 | 10,71 |
| 32 | FvwmScript (relógio) | 2774 | 10,84 |
| 33 | xwallpaper | 2310 | 9,02 |
| 34 | settingsd | 2066 | 8,07 |
| 35 | notifyd | 2304 | 9,00 |
| 25 | dbus-daemon | 2330 | 9,10 |
| 38 | st | 2585 | 10,10 |
| 39 | xfocus | 2293 | 8,96 |

### Medido — fvwm3 depois do fix do limite de clientes (fix1, 2026-12-13)

Mesma medição, rodada `build/fvwm3-fix1` com a ISO do fix (tabela de
endpoints 64→256, epoll 16→64). Os valores são **idênticos aos de t7**
dentro de 1 página — o fix não custa RAM (só levantou os tetos das
tabelas, sem processo novo nem alocação por cliente).

| pid | processo | rss (págs) | MiB |
|---|---|---|---|
| 12 | Xfbdev | 2772 | 10,83 |
| 14 | InputThread | 2770 | 10,82 |
| 27 | fvwm3 | 2895 | 11,31 |
| 28 | FvwmButtons (painel) | 2750 | 10,74 |
| 29 | FvwmButtons (dock) | 2750 | 10,74 |
| 30 | FvwmIconMan | 2685 | 10,49 |
| 31 | FvwmPager | 2743 | 10,71 |
| 32 | FvwmScript (relógio) | 2774 | 10,84 |
| 33 | xwallpaper | 2310 | 9,02 |
| 34 | settingsd | 2066 | 8,07 |
| 35 | notifyd | 2304 | 9,00 |
| 25 | dbus-daemon | 2330 | 9,10 |
| 38 | st | 2586 | 10,10 |
| 40 | xfocus | 2293 | 8,96 |
| 42 | xinfo | 2294 | 8,96 |

O `xinfo` (42), que em t7 travava no `XOpenDisplay`, agora completa e
mede 2294 págs (8,96 MiB) — o 8º+ cliente conecta sem custo extra
visível. Totais: WM+módulos+X = 86,5 MiB; desktop completo (14
processos da tabela) = 131,7 MiB — iguais aos de t7.

### Medido — fvwm3 depois do acabamento (2026-12-13, rodada `build/fvwm3-acab`)

Mesma medição, com o dock azul + painel semi-3D + Kickoff + pager de
4 botões + notifyd. O FvwmPager foi removido (o pager agora são 4
botões do próprio painel) — é o único processo a menos, e o RSS por
processo é **idêntico ao do fix1 dentro de 1 página**: o acabamento
não custa RAM (só PNGs e colorsets, sem processo novo).

| pid | processo | rss (págs) | MiB |
|---|---|---|---|
| 12 | Xfbdev | 2772 | 10,83 |
| 14 | InputThread | 2770 | 10,82 |
| 27 | fvwm3 | 2895 | 11,31 |
| 28 | FvwmButtons (painel) | 2750 | 10,74 |
| 29 | FvwmButtons (dock) | 2750 | 10,74 |
| 31 | FvwmIconMan | 2685 | 10,49 |
| 32 | FvwmScript (relógio) | 2774 | 10,84 |
| 33 | xwallpaper | 2310 | 9,02 |
| 34 | settingsd | 2066 | 8,07 |
| 35 | notifyd | 2304 | 9,00 |
| 25 | dbus-daemon | 2330 | 9,10 |
| 37 | st | 2586 | 10,10 |
| 39 | xfocus | 2293 | 8,96 |

Totais: WM+módulos+X = 75,8 MiB (19396 págs); desktop completo
(mesmo conjunto da tabela do fix1) = 121,1 MiB (30992 págs). Delta
vs fix1: −10,7 MiB no WM+X e −10,6 MiB no desktop — exatamente o
FvwmPager removido (10,71 MiB). Binários WM+módulos: fvwm3 + 4
módulos = 13,96 MiB (3,26 + 2×2,72 + 2,46 + 2,80), −2,70 MiB do
FvwmPager. O Kickoff não aparece na tabela porque só existe enquanto
está aberto (é um FvwmButtons como o dock e o painel: +10,74 MiB de
RSS enquanto aberto, 0 quando fechado).

### Medido — fvwm 2.6.9 (baseline, print c-ram)

| processo | rss (págs) | MiB |
|---|---|---|
| Xfbdev | 2771 | 10,82 |
| InputThread | 2770 | 10,82 |
| fvwm 2.6.9 | 2656 | 10,38 |
| FvwmIconMan | 2681 | 10,47 |
| FvwmPager | 2726 | 10,65 |
| xwallpaper / settingsd / notifyd / dbus / st | 2310 / 2066 / 2304 / 2330 / 2586 | 9,02 / 8,07 / 9,00 / 9,10 / 10,10 |

### Tamanho dos binários (em disco, medido)

| binário | bytes | MiB |
|---|---|---|
| fvwm3 | 3.419.528 | 3,26 |
| FvwmButtons (×2) | 2.848.776 | 2,72 |
| FvwmIconMan (fvwm3) | 2.582.776 | 2,46 |
| FvwmPager (fvwm3) | 2.828.200 | 2,70 |
| FvwmScript | 2.930.952 | 2,80 |
| **fvwm3 + 5 módulos** | — | **16,65** |
| fvwm 2.6.9 | 3.312.752 | 3,16 |
| FvwmIconMan (2.6.9) | 2.566.400 | 2,45 |
| FvwmPager (2.6.9) | 2.754.064 | 2,63 |
| **2.6.9 + 2 módulos** | — | **8,24** |
| Xfbdev | 2.811.160 | 2,68 |
| FvwmConsole | 66.984 | 0,06 |
| FvwmConsoleC | 42.800 | 0,04 |
| xterm (wrapper p/ o st) | 937 | 0,00 |

### Estimado — Toca sozinho (não medido; não rodar nem compilar o Toca)

Âncoras: o Toca é um cliente X mínimo que fala o protocolo X cru por
socket (sem libX11, `src/xp.c`), linka só libc + libm, fontes rasterizadas
em build-time em atlas de bitmaps (sem fontconfig/Xft). Binário estimado
~300–500 KB (entre o settingsd, 60 KB/381 linhas, e o notifyd, 1,2 MB com
D-Bus+Xlib). vsize ≈ 8,0 MiB fixo + ~0,4 MiB = **~8,4 MiB (1 processo)**.

### Estimado — híbrido (fvwm3 + peças do Toca separadas)

fvwm3 core (11,31) + X (21,64) + N peças do Toca. Cada peça é um processo
pequeno estilo Toca (~0,4 MiB de binário → ~8,4 MiB de vsize). Com 3 peças
(painel, menu, notificações): 11,31 + 21,64 + 25,2 = **~58 MiB**. Com 4
peças (+ relógio/monitor): **~67 MiB**. Binários: fvwm3 3,26 + 3×0,4 ≈
**~4,5 MiB**.

### Totais comparados

| Caminho | WM+módulos+X (vsize) | Desktop completo* (vsize) | Binários WM+módulos |
|---|---|---|---|
| **Toca sozinho** (est.) | **~30 MiB** | ~75 MiB (~57 MiB sem xwallpaper/notifyd, que o Toca faz interno) | **~0,4 MiB** |
| **fvwm 2.6.9** (medido) | 53,1 MiB | 98,4 MiB | 8,24 MiB |
| **Híbrido** (est.) | ~58–67 MiB | ~104–112 MiB (~85–94 MiB sem xwallpaper/notifyd) | ~4,5 MiB |
| **fvwm3 puro** (medido, pós-acabamento) | **75,8 MiB** | **121,1 MiB** | **13,96 MiB** |

\* Desktop completo = WM+módulos+X + xwallpaper + notifyd + settingsd +
dbus-daemon + st (o mesmo conjunto de serviços OVSB nos 4 caminhos, pra
comparação ser justa; na prática o Toca — e o híbrido, nas peças que ele
assume — dispensam o xwallpaper e o notifyd, o que tira ~18 MiB dos
números deles, como indicado entre parênteses).

### Veredito: qual é o mais leve e por quê

**O Toca sozinho é o mais leve, de longe.** Um processo só (paga os ~8 MiB
fixos uma vez) + binário minúsculo (~0,4 MiB, sem libX11 nem fontconfig).
**O fvwm3 puro é o mais pesado**: 6 processos (fvwm3 + 5 módulos) pagando
~8 MiB fixos cada = ~48 MiB só de overhead, e cada módulo é um binário
estático de ~2,7 MB porque linka sozinho a pilha X/fontes inteira
(libX11, Xft, fontconfig, freetype). O core do fvwm3 em si é só ~0,9 MiB
mais pesado que o 2.6.9 (11,31 vs 10,38); o peso vem dos **3 módulos a
mais** (painel, dock, relógio: +33,3 MiB de vsize, +8,4 MiB de binário).
**O híbrido fica no meio e é mais leve que o fvwm3 puro** (~58–67 vs 86,5
MiB de vsize; ~4,5 vs 16,65 MiB de binário) porque troca os módulos
pesados do fvwm3 por peças leves do Toca — mas continua mais pesado que o
Toca sozinho, porque soma o core do fvwm3 + o X em cima. Em binário puro
o híbrido (~4,5 MiB) chega a ser mais leve que o 2.6.9 (8,24 MiB); em
vsize ele perde pro 2.6.9 porque tem mais processos (o fixo de 8 MiB por
processo domina). Moral: **o número de processos pesa mais que o tamanho
dos binários** nesse kernel. O preço da leveza do Toca é a robustez: um
processo só significa que um crash derruba o desktop inteiro; no fvwm3
o FvwmScript segfaultou no t3 e o desktop continuou no ar.

## 5. Bloqueador nº 1: o X para de aceitar clientes novos (~7) — RESOLVIDO

### Sintomas (t3–t7, todos reproduzíveis)

- O st nasce (pid 38, vivo) mas **nunca cria janela**. O xsession
  confirma: `st pid=38 waitpid WNOHANG ret=0` (vivo, não saiu).
- O xfocus **nunca volta**: o xsession esperava 10 s e ele não terminava
  (t6: `xfocus pid=41 wait ret=0 ... estado=R (st pid=38 estado=R)` —
  o `R` do procfs é grosso: é R pra tudo que não é zumbi/parado, então
  só prova que estão vivos, não que estão girando).
- O **xinfo** (sonda, t7) imprime `passo 1 (antes XOpenDisplay)` e **nunca**
  imprime o passo 2 — trava **dentro do XOpenDisplay**.
- FvwmConsole (Alt+F2) e AteLogo (Ctrl+Alt+Del) **saem com código 1**
  (`exit pid=46 code=1`, `exit pid=47 code=1` no t6/t7).
- O menu Alt+F1, o dock, o painel e o relógio funcionam (são os módulos
  que conectaram no início).

### Causa raiz (provada): dois tetos do kernel, não o fvwm3

1. **`MAX_ENTRIES = 16` por instância de epoll** (`kernel/src/kernel/epoll.rs`):
   o Xfbdev usa epoll via ospoll (`HAVE_EPOLL_CREATE1`). `AllocNewConnection`
   (`os/connection.c`) chama `ospoll_add(...)` e **ignora o retorno** — quando
   o `epoll_ctl(ADD)` falha com ENOSPC, o cliente aceito nunca é registrado
   no epoll e trava em `XOpenDisplay` pra sempre. Prova no log serial:
   `[EPOLL] ENOSPC inst=0 fd=28/29/30`.
2. **`MAX_ENDPOINTS = 64` na tabela global de endpoints Unix**
   (`kernel/src/kernel/socket.rs`): também estourava (`[SOCK] create: tabela
   cheia (64 endpoints)`). O grosso são conexões vivas (56 peered = 28 pares:
   clientes X, clientes dbus, pipes — `pipe()` é socketpair, 2 endpoints por
   pipe), não vazamento.

O fix: `MAX_ENDPOINTS` 64→256 e `MAX_ENTRIES` 16→64. **Atenção: os dois
bumps já estavam na árvore quando a frente X foi aplicá-los** (outra frente
trabalhando em paralelo na mesma árvore os escreveu, junto com os
comentários/docs); a frente X os verificou de ponta a ponta e acrescentou
a instrumentação de diagnóstico (`census()`/`print_socket_holders()` em
`socket.rs`, print de ENOSPC em `epoll.rs`). O `MAXCLIENTS` do X é 2048 e
a tabela de FDs por processo é 64 — nenhum dos dois era o limite.

### Prova do fix (rodada fix1, ISO 2026-12-13 06:43)

- **st abre janela**: frame 492×326 em (271,0), cliente 0x1c00002; comandos
  digitados executam (`build/fvwm3-fix1-a2-terminal-screen.png`).
- **xfocus foca**: sai com código 0; `xfocus: ponteiro em (517,176), foco
  na janela 0x1c00002 (484x292)`.
- **xinfo completa o XOpenDisplay**: `display ok vendor='The X.Org
  Foundation' proto=11.0`, QueryTree OK, `_NET_CLIENT_LIST n=3`.
- **Menu Alt+F1 funciona** (print `fvwm3-fix1-d-menu-screen.png`).
- **Zero `[EPOLL] ENOSPC` / `[SOCK] tabela cheia`** no log (só os dois
  motivo=1 benignos: nscd e dbus).
- **RAM re-medida (§4)**: idêntica à t7 dentro de 1 página — o fix não
  custa RAM.

### FvwmConsole e AteLogo tinham OUTRA causa (não o limite)

O §1 antigo dizia que os quatro sintomas tinham a mesma causa — **errado
para os dois últimos**, descoberto nas rodadas de diagnóstico (mod1–mod6):

- **FvwmConsole**: o módulo em si **não é cliente X** — ele executa
  `xterm -title FvwmConsole -name FvwmConsole -e FvwmConsoleC`. O ORRA
  **não tinha xterm nem FvwmConsoleC**, então o filho morria com exit 1
  no `execvp` e o pai ficava bloqueado no `accept()` do socket. Fix (esta
  frente): `FvwmConsoleC` compilado (já existia em
  `xorg-build/build-fvwm3/modules/FvwmConsole/`, copiado p/
  `userland/build/FvwmConsoleC`, 42.800 B) + wrapper `/bin/xterm`
  (`userland/xterm`: traduz `-title`/`-name` p/ `-t`/`-n` do st e executa
  o st) — ambos no initramfs. **A janela abre** (mod2/mod3: janela preta
  sem título no topo-direita, painel mostra "FvwmConsole"), mas é **lenta
  sob TCG (30–90 s, variação grande com a carga)** e a execução de
  comando digitado nela ainda não foi provada (as rodadas mod4/mod5 não
  conseguiram entregar a digitação no console — o foco ficava no st).
- **AteLogo**: o diálogo **abre pelo menu** (mod4: Alt+F1 → 8× Down →
  Enter → "Ate logo!" com Desligar/Reiniciar/Recarregar/Cancelar,
  `build/fvwm3-mod4-8-atelogo-menu-screen.png`). O script FvwmScript
  funciona. O que não funciona é a **tecla Ctrl+Alt+Del** (mod2/mod3/mod5:
  nada em 6–15 s). O keymap XKB está certo (`<DELE> = 119`, `[ Delete ]`,
  `modifier_map Control { <LCTL> }`, `Mod1 { <LALT> }`), o driver PS/2 do
  kernel mapeia E0 0x53 → KEY_DELETE (111), o qcode `delete` do QMP é
  válido, e não há handler de Ctrl+Alt+Del no kernel. O binding
  `Key Delete A C M` também é sintaticamente certo — e os bindings só-M
  (Alt+F1, Alt+F2) funcionam, enquanto os C+M (Ctrl+Alt+T, Ctrl+Alt+Del)
  não. Resta provar onde o acorde se perde: a rodada mod6 (xevtest grab)
  diz se o Delete com Ctrl+Alt chega ao X e com qual `state`.
  **Resultado mod7 (2026-12-13): o acorde CHEGA ao X, certo.** O
  `xevtest grab 180` (rodada mod7, com esperas longas — a digitação
  chega com 60–90 s de atraso sob TCG) registrou, na ordem:
  `press keycode=37 keysym=0xffe3 (Control_L) state=0x0`,
  `press keycode=64 keysym=0xffe9 (Alt_L) state=0x4`,
  `press keycode=119 keysym=0xffff (Delete) state=0xc`,
  e os releases correspondentes. O Delete sozinho também chega
  (`keycode=119 keysym=0xffff state=0x0`). Ou seja: **o X recebe
  Delete + Control + Mod1 (state 0xc), que é exatamente a máscara
  que o fvwm3 monta p/ `Key Delete A C M`** (`libs/modifiers.c`:
  `'c' → ControlMask, 'm' → Mod1Mask`). A entrega ao X está provada;
  o que não acontece é o **fvwm3 disparar o binding** — e o mesmo
  vale p/ `Ctrl+Alt+T` (mod5: nenhum 2º st em 100 s). A config tem
  um único `Key Delete` (linha 245, sem conflito), o `Silent` não
  esconde erro de grab no log, e não há outro cliente com grab do
  teclado. **Causa raiz do Ctrl+Alt+Del ainda aberta**: falta
  depurar do lado do fvwm3 (ex.: trocar temporariamente o binding
  p/ um `Exec` observável, ou log verboso de teclas do fvwm3) —
  trabalho de uma próxima frente, não desta. O diálogo em si funciona
  (abre pelo menu); só o atalho está quebrado.

### Impacto e direção do fix

Sem terminal o desktop não é usável; sem xfocus o teclado não tem pra
onde ir; sem console/diálogo faltam duas funções do Toca. O fix do limite
foi no **servidor X / kernel** (levantar os tetos das tabelas), não na
config do fvwm3. Paliativo (não recomendado como fix): reduzir o nº de
módulos (ex.: juntar painel+dock+relógio num só FvwmButtons) pra caber no
limite — esconderia o bug e perderia função. Também anotado: o `waitpid
WNOHANG` do xinfo retornou -1 com o filho vivo (t7: `xinfo pid=41 wait
ret=-1`) — possível race no `waitpid` do kernel com filho recém-criado;
o probe precisa tolerar o -1.

## 6. Outros bugs (menores, config)

- **IconMan cinza-claro listando a si mesmo**: o botão "FvwmIconMan"
  aparece na barra. `Colorset 10` foi posto mas a barra continua clara
  (o `Colorset` é o fundo do manager; o dos botões é `PlainColorset` —
  ver `FvwmIconMan.adoc` linhas 91–137). O `Style "FvwmIconMan"
  WindowListSkip` não parece casar. Corrigir quando o st estiver
  rodando (pra ver se aparece um segundo botão).
- **FvwmScript segfault (t3, resolvido)**: crash em `get_meta` do
  malloc-ng (corrupção de heap) com o `Else` no TocaClock. Remover o
  `Else`/toggle resolveu (t4–t7 sem crash). Causa raiz não provada.
- **Relógio**: funciona e mostra a hora real, mas avança devagar sob
  TCG (RTC do guest em 01/01 00:04–00:06 nos prints). Formato pt-BR
  `%d/%m` ok.
- **Greeter "NAO pintou em 240 s"**: detecção de pintura instável sob
  TCG em todos os testes; o login funciona mesmo assim.
- **Mouse via HMP não move o ponteiro do X** como esperado (t4) — usar
  teclado nos testes.

## 7. Integração EWMH (pro híbrido — verificada no fonte do fvwm3)

O fvwm3 **publica na raiz**: `_NET_CLIENT_LIST`,
`_NET_CLIENT_LIST_STACKING`, `_NET_ACTIVE_WINDOW`, `_NET_CURRENT_DESKTOP`,
`_NET_NUMBER_OF_DESKTOPS`, `_NET_DESKTOP_NAMES`, `_NET_SUPPORTED`,
`_NET_SUPPORTING_WM_CHECK`. **Lê dos clientes**: `_NET_WM_NAME`,
`_NET_WM_ICON`, `_NET_WM_DESKTOP`, `_NET_WM_STATE` (HIDDEN, MAXIMIZED,
MODAL, SHADED, SKIP_PAGER, SKIP_TASKBAR), `_NET_WM_WINDOW_TYPE`,
`_NET_WM_STRUT`. Gap: `_NET_WM_STRUT_PARTIAL` é TODO no fonte ("should
be implemented") — a peça painel do Toca deve setar o `_NET_WM_STRUT`
simples (bottom=40), não o `_PARTIAL`. `_NET_WM_WINDOW_TYPE_SPLASH/
UTILITY` também são TODOs. Contrato do híbrido: painel lê
`_NET_CLIENT_LIST` + `_NET_ACTIVE_WINDOW` + `_NET_WM_NAME/_NET_WM_ICON/
_NET_WM_DESKTOP`; pager lê `_NET_NUMBER_OF_DESKTOPS/_NET_DESKTOP_NAMES/
_NET_CURRENT_DESKTOP`; painel reserva os 40 px via `_NET_WM_STRUT` (ou
via `EwmhBaseStruts`, que já está na config); notificações via D-Bus
(notifyd já existe); papel de parede via root window (xwallpaper); boot
via fbdev (splash.c).

## 8. Checagem das 5 correções de kernel do Toca (resumo)

Detalhe em `docs/kernel-toca-check.md`. 1. FPU/SSE por processo — FALTA
(latente). 2. Envelhecimento MLFQ — NÃO SE APLICA (OvsbK é round-robin).
3. `munmap` parcial — FALTA (latente). 4. Socket 32 KB — FALTA (ainda
4 KB). 5. `reboot(2)` — EXISTE (e melhor que o patch). Veredito: nenhuma
bloqueia o fvwm3. Não aplicar patch cegamente; não mexer no kernel sem
necessidade real.

## 9. Próximos passos (nesta ordem)

1. **Fix do limite de clientes X (~7)** — lado Xfbdev/kernel. ~~Sem isso o
   desktop fvwm3 não é usável (sem terminal). Depois do fix, re-rodar o
   harness e confirmar: st abre, xfocus foca, console e AteLogo abrem.~~
   **FEITO 2026-12-13** (rodada fix1): st abre, xfocus foca, xinfo
   completa, menu funciona, RAM re-medida (§4). O FvwmConsole e o AteLogo
   tinham outra causa (ver §5): o console abre a janela (falta provar
   comando digitado); o AteLogo abre pelo menu (falta a tecla
   Ctrl+Alt+Del — bindings C+M não disparam; xevtest p/ isolar onde o
   acorde se perde).
2. **IconMan**: `PlainColorset` pro fundo dos botões + `WindowListSkip`
   casando o próprio IconMan.
3. **Menu Kickoff completo**: painel FvwmButtons 352×463 com faixa
   lateral azul + cartão "Olá, user!" com Pytin (o menu nativo atual é o
   passo intermediário).
4. **Pager com 4 botões numerados** (como o Toca) em vez do "1" atual.
5. **Notificação de boas-vindas**: disparar um `notify-send` de teste e
   fotografar o balão; depois o histórico + sino.
6. **Central de configurações / monitor / Executar**: conforme
   `docs/fvwm3-pesquisa-web.md` (FvwmScript + lançador Xlib pequeno).
7. ~~Re-medir a RAM depois do fix (o st e o xfocus vão entrar na conta) e
   atualizar a tabela do §4.~~ **FEITO 2026-12-13** (fix1, §4): idêntica
   à t7 — o fix não custa RAM.

## 10. Arquivos

- Config: `userland/fvwm3-config.txt`; assets: `userland/toca-assets/`
  (`SPEC.md`, `wallpaper-aurora.png`, `pytin.png`, `icons/`); scripts:
  `userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-TocaClock`,
  `FvwmScript-AteLogo`; binários: `userland/build/fvwm3`,
  `FvwmButtons`, `FvwmIconMan`, `FvwmPager`, `FvwmScript`,
  `FvwmConsole`, `FvwmConsoleC`, `fvwm-root`; wrapper xterm:
  `userland/xterm`; sessão: `userland/apps/xsession.c`;
  initramfs: `kernel/src/kernel/initramfs.rs`; harness:
  `tests/dbg-fvwm3.py` (principal), `tests/dbg-modules.py` (diagnóstico
  FvwmConsole/AteLogo, rodadas mod1–mod7); logs: `build/serial-fvwm3-t7.log`,
  `build/serial-fvwm3-base269.log` (cópia em
  `~/workspace/ovsbk-orra-i22/build/serial-fvwm3-base269.log`), prints
  fix1 em `build/fvwm3-fix1-*-screen.png`, prints modN em
  `build/fvwm3-modN-*-screen.png`.
- Pesquisa web: `docs/fvwm3-pesquisa-web.md`; kernel:
  `docs/kernel-toca-check.md`.
