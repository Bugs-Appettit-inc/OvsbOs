# Toca Desktop → fvwm3 (OvsbOS-ORRA) — especificação visual

Extraído do código-fonte do **Toca Desktop** (`~/workspace/toca-desktop/src/`,
`tools/gerar_assets.py`) e conferido nas capturas
`docs/capturas/desktop.png` e `menu.png` (1024×768). Nada aqui foi
inventado: todo valor tem a origem citada; o que não estava no fonte está
marcado como **estimado da captura**.

Crédito: visual original do **Toca Desktop / TipOS** (licença MIT).
Mascote **Pytin** é do TipOS. Ícones desenhados pelo próprio Toca
(`tools/gerar_assets.py`); fontes Noto Sans (SIL OFL 1.1).
Este diretório só copia/deriva esses assets — o repo do Toca não foi
alterado e nada aqui foi commitado.

## Arquivos

| Arquivo | O que é | Onde vai no fvwm3 |
|---|---|---|
| `wallpaper-aurora.png` (1280×1024, RGB) | Papel de parede "Aurora", sem texto e sem Pytin | Fundo da raiz (`xwallpaper` / `FvwmBacker` / `fvwm-root`) |
| `pytin.png` (200×200, RGBA) | Mascote Pytin, cópia exata de `assets/pytin.png` | Botão do menu no painel e marca do desktop |
| `icons/terminal-{48,32}.png` | Terminal (janela escura, `>_` verde) | Ícone de mesa / atalho do painel / menu |
| `icons/editor-{48,32}.png` | Editor de texto (folha + lápis) | Ícone de mesa / menu |
| `icons/config-{48,32}.png` | Configurações (engrenagem azul) | Ícone de mesa / atalho do painel / menu |
| `icons/monitor-{48,32}.png` | Meu computador / Monitor do sistema (tela com gráficos) | Ícone de mesa / atalho do painel / menu |
| `icons/sino-{48,32}.png` | Sino de notificações (amarelo) | Painel, lado direito |
| `icons/pytin-{48,32}.png` | Pytin recortado (sem borda vazia) | Botão do menu no painel (32) |
| `icons/fechar-{48,32}.png` | Botão fechar (círculo vermelho, X branco) | Botão da barra de título |
| `icons/minimizar-{48,32}.png` | Botão minimizar (círculo cinza, traço) | Botão da barra de título |
| `icons/maximizar-{48,32}.png` | Botão maximizar (círculo cinza, quadrado) | Botão da barra de título |

Ícones de mesa usam o tamanho **48**; ícones do painel usam **32**
(Pytin do painel é o 32; atalhos do painel usam 22 no Toca — ver
"geometria" — mas só geramos 32/48, então o fvwm deve reduzir o 32).
Os botões fechar/min/max no Toca têm 16 px de diâmetro na barra de
título; os PNGs 32/48 são ampliações fiéis do mesmo desenho
(ver "Botões da janela").

## Paleta exata (destaque padrão: "Azul Toca")

`src/conf.c` — `destaques[]`, índice 0 é o padrão (`conf_padrao`).
Formato no fonte: ARGB `0xAARRGGBB`; abaixo, hex RGB + alfa quando há.

| Uso | Cor | Origem |
|---|---|---|
| Destaque claro (`c1`) | `#5AA7F0` | `conf.c`: `0xff5aa7f0` |
| Destaque forte (`c2`) | `#2B74D6` | `conf.c`: `0xff2b74d6` |
| Destaque escuro | `#1D4F96` | `conf.c`: `0xff1d4f96` |
| Título ativo (degradê) | `#5AA7F0 → #2B74D6` | `wm.c`: `d->c1 → d->c2` |
| Título ativo, brilho superior | branco 28% → 6% (`0x48ffffff → 0x10ffffff`) | `wm.c` |
| Título ativo, linha de cima | branco 50% (`0x80ffffff`) | `wm.c` |
| Título ativo, linha de baixo | preto 38% (`0x60000000`) | `wm.c` |
| Título ativo, borda da moldura | `#1D4F96` (destaque escuro) | `wm.c` |
| Título ativo, texto | `#FFFFFF`, sombra preta 44% (`0x70000000`, desloc. +1,+1) | `wm.c` |
| Título inativo (degradê) | `#EEF1F5 → #D2D8E0` | `wm.c` |
| Título inativo, borda | `#B8C0CC` | `wm.c` |
| Título inativo, texto | `#505A6A` | `wm.c` |
| Título inativo, linha de cima | `#FFFFFF` | `wm.c` |
| Título inativo, linha de baixo | preto 19% (`0x30000000`) | `wm.c` |
| Botão fechar (normal) | `#F06A5C → #C43A2E`, glifo branco | `wm.c` `desenha_botao` |
| Botão fechar (hover) | `#FF8A7C → #E0483A`, glifo branco | `wm.c` |
| Botão min/max, janela ativa | branco 25% → 13% (`0x40ffffff → 0x20ffffff`), glifo branco | `wm.c` |
| Botão min/max, janela ativa, hover | branco 44% → 31% (`0x70ffffff → 0x50ffffff`) | `wm.c` |
| Botão min/max, janela inativa | `#C9CFD8 → #B3BBC6`, glifo `#5B6473` | `wm.c` |
| Botão min/max, janela inativa, hover | `#D9DEE6 → #C0C7D1` | `wm.c` |
| Painel, vidro (transparência ligada) | `rgba(24,32,48,208) → rgba(12,16,24,232)` (`0xd0182030 → 0xe80c1018`) | `painel.c` |
| Painel, vidro (transparência desligada) | `#1E2636 → #10141C` | `painel.c` |
| Painel, brilho superior (metade de cima) | branco 13% → 2% (`0x22ffffff → 0x04ffffff`) | `painel.c` |
| Painel, linha de cima | destaque claro com alfa 56% (`#5AA7F0` + `0x90`) | `painel.c` |
| Painel, separadores verticais | branco 19% (`0x30ffffff`) | `painel.c` |
| Painel, botão de tarefa com foco | `#5AA7F0 → #2B74D6` + brilho branco 25% → 3% | `painel.c` |
| Painel, botão de tarefa normal | branco 12% → 5% (`0x1effffff → 0x0cffffff`) | `painel.c` |
| Painel, botão de tarefa hover | branco 25% → 13% (`0x40ffffff → 0x20ffffff`) | `painel.c` |
| Painel, botão de tarefa, texto | `#FFFFFF` (minimizada: branco 56% `0x90ffffff`) | `painel.c` |
| Pager, área ativa | destaque claro/forte com alfa 82% (`0xd0`) | `painel.c` |
| Pager, área inativa | branco 19% → 9% (`0x30ffffff → 0x18ffffff`) | `painel.c` |
| Pager, área inativa, hover | branco 31% → 19% (`0x50ffffff → 0x30ffffff`) | `painel.c` |
| Pager, contorno | branco 31% (`0x50ffffff`) | `painel.c` |
| Pager, número (área vazia) | branco 69% (`0xb0ffffff`) | `painel.c` |
| Pager, mini-janela | branco 88% com foco (`0xe0ffffff`), 56% sem foco (`0x90ffffff`) | `painel.c` |
| Sino, emblema de contagem | destaque forte `#2B74D6`, anel branco 19%, número branco | `painel.c` |
| Relógio, hora | `#FFFFFF` (negrito) | `painel.c` |
| Relógio, data | `#DFE6F0` com alfa 75% (`0xc0dfe6f0`) | `painel.c` |
| Menu, vidro (transparência ligada) | `rgba(244,246,250,238) → rgba(228,233,240,242)` (`0xeef4f6fa → 0xf2e4e9f0`) | `menu.c` |
| Menu, vidro (transparência desligada) | `#F4F6FA → #E4E9F0` | `menu.c` |
| Menu, contorno | `#283040` com alfa 44% (`0x70283040`) | `menu.c` |
| Menu, faixa lateral (degradê) | `#2B74D6 → #1D4F96` (forte → escuro) + brilho branco 25% no terço de cima | `menu.c` |
| Menu, faixa, texto "TipOS" | branco 94% (`0xf0ffffff`) | `menu.c` |
| Menu, faixa, texto "Toca 0.1.0" | branco 63% (`0xa0ffffff`) | `menu.c` |
| Menu, cartão do cabeçalho | `#FFFFFF → #F0F3F8`, contorno `#283040` alfa 19% (`0x30283040`) | `menu.c` |
| Menu, título "Olá, user!" | `#222A38` | `menu.c` |
| Menu, subtítulo | `#5C6678` | `menu.c` |
| Menu, item normal (nome / descrição) | `#222A38` / `#6A7486` | `menu.c` |
| Menu, item com hover | `#5AA7F0 → #2B74D6` + brilho branco 31% → 6%; texto branco, descrição branco 85% (`0xd8ffffff`) | `menu.c` |
| Menu, separador | `#283040` alfa 19% (`0x30283040`) | `menu.c` |
| Pop-up, fundo | `rgba(247,249,252,244) → rgba(232,237,243,244)` (`0xf4f7f9fc → 0xf4e8edf3`) | `menu.c` |
| Pop-up, contorno / item hover | `#283040` alfa 44% / degradê de destaque, texto branco | `menu.c` |
| Ícone de mesa selecionado | branco 33% → 19% (`0x55ffffff → 0x30ffffff`), contorno branco 56% (`0x90ffffff`) | `fundo.c` |
| Rótulo de ícone de mesa | `#FFFFFF`, sombra preta 75% (`0xc0000000`) | `fundo.c` |
| Marca "TipOS" no desktop | branco 94% (`0xf0ffffff`), sombra preta 50% (`0x80000000`) | `fundo.c` |
| Marca "Toca Desktop 0.1.0" | branco 82% (`0xd0ffffff`), sombra preta 50% | `fundo.c` |
| Notificação "Bem-vindo" (captura) | Vidro escuro igual ao do painel, borda esquerda de destaque — **estimado da captura** `desktop.png` (o código de `notif.c` não foi incluído nas fontes lidas) | captura |

### Outros temas de destaque (`conf.c`, para o seletor de aparência)

| Tema | Claro | Forte | Escuro |
|---|---|---|---|
| Azul Toca (padrão) | `#5AA7F0` | `#2B74D6` | `#1D4F96` |
| Cenoura | `#FFB65C` | `#EE7D1C` | `#A9520C` |
| Menta | `#6FDCAA` | `#24A873` | `#17704C` |
| Lavanda | `#B999FF` | `#7A52E0` | `#51339C` |
| Grafite | `#8D99AB` | `#56627A` | `#353D4D` |

## Geometria exata

`src/toca.h`: `ALT_TITULO 26`, `BORDA 4`, `ALT_PAINEL 40`, `SOMBRA 14`,
`MAX_AREAS 4`. `src/wm.c`: `RAIO 7`, `DESLOC_SOMBRA 4`, `BOTAO_R 8`.
Versão: `TOCA_VERSAO "0.1.0"`.

### Janela / barra de título (`wm.c`)

- Moldura: `largura = w + 2×4`, `altura = h + 26 + 4`. Cantos de cima
  arredondados, raio 7 (0 quando maximizada). Sombra: 14 px ao redor,
  deslocada +4 px para baixo, alfa máximo 150, sigma ≈ 6,4
  (`SOMBRA / 2,2`), só na janela com foco e não maximizada.
- Barra de título: 26 px de altura. Ícone 16×16 em x=7, y=5
  (clicável: abre o menu da janela; zona de hover x<28).
- Texto do título: negrito, x=32 (sombra em x=33, y+1), linha de base
  y=18 (`ALT_TITULO/2 + 5`). Largura máxima = `W − 110`.
- Botões: círculos de raio 8, centro y=14 (`ALT_TITULO/2 + 1`).
  Centros x: fechar `W−18`, maximizar `W−40`, minimizar `W−62`.
  X do fechar: dois traços diagonais de k=−3..3, círculos de raio 0,9.
  Maximizar: quadrado 9×9 com barra no topo (restaurar: dois quadrados
  sobrepostos, 7×6). Minimizar: traço 9×2.
- Janela mínima: 120×40 (`limita_tela`); redimensionar mínimo 140×60.
- Cascata de janelas novas: x=`130 + 34k`, y=`24 + 30k`, k mod 8.

### Painel (`painel.c`)

- Altura 40, embaixo, largura total. Fundo de reserva `0xff10141c`
  (`#10141C`).
- Botão do Pytin: zona de 48 px de largura; ícone 32×32 em (8, 4);
  hover/menu aberto: brilho elíptico de destaque claro (alfa `0xb0`).
  Separador vertical em x=50.
- Atalhos (Terminal, Configurações, Monitor): zonas de 30×32 a partir
  de x=58, passo 32; ícones 22×22; hover: fundo branco 25%→9%, raio 6.
- Botões de tarefa: altura 30 (y=5), largura máx. 200, raio 6; ícone
  16×16 a +8 px; texto a +30 px. Ordem estável por id da janela.
- Pager: 4 áreas, cada 36×26, gap 4, raio 4, centralizado na altura;
  mini-janelas desenhadas em escala dentro (mín. 3×3).
- Sino: zona de 32 px; ícone 22×22; emblema: círculo raio 7 em
  (sx+25, 11), número máx. "9"; ícone com alfa 110 quando as
  notificações estão silenciadas.
- Relógio: hora em negrito (y=18), data em fonte pequena (y=32),
  centralizados; clique alterna segundos; sem RTC mostra "desde o boot".
- Rodinha do mouse sobre o painel troca de área de trabalho.

### Menu Kickoff (`menu.c`)

- Tamanho 352 de largura; altura 463 =
  `78 (cabeçalho) + 2 + 7×46 (itens) + 11 (separador) + 40 (rodapé) + 10`.
  Posição: (4, `H − 40 − 463 − 4`). Cantos arredondados, raio 8.
- Faixa lateral: 30 px de largura, raio 7; "TipOS" vertical (fonte
  título) + "Toca 0.1.0" vertical; Pytin 22×22 em (4, 8).
- Cabeçalho: cartão em (40, 10), 302×62, raio 8; Pytin 48×48 em
  (48, 17); "Olá, user!" em y=38; subtítulo
  "TipOS · kernel OvsbK · Toca Desktop" em y=56.
- Itens: 46 px de altura, ícone 32×32 a x0+8, nome a x0+50 (y+20),
  descrição a x0+50 (y+36); hover com raio 6. Ordem: Terminal, Editor
  de texto, Monitor do sistema, Informações do X, Central de
  Configurações, Executar comando…, Sobre o TipOS; rodapé "Desligar…"
  (40 px, ícone 22×22).
- Pop-up (menu de contexto): item 28 px, separador 9 px, raio 6,
  ícone 16×16, texto a 36 px; largura 180–420 conforme o rótulo.

### Área de trabalho / papel de parede (`fundo.c`)

- Ícones de mesa: célula 92×92, origem (14, 14), coluna única à
  esquerda. Ícone 48×48 em (x+22, y+8); rótulo em y+72, centralizado,
  até 2 linhas (quebra no primeiro espaço). Ordem: Meu computador,
  Terminal, Editor de texto, Configurações, Sobre o TipOS.
- Marca no canto inferior direito (sem painel por cima): Pytin 160×160
  em (`W−196`, `H−40−206`), com sombra elíptica 110×16 embaixo;
  "TipOS" (fonte grande) à esquerda do Pytin, y+128; "Toca Desktop
  0.1.0" (fonte ui) em y+150. **No `wallpaper-aurora.png` esses dois
  elementos foram omitidos de propósito** — o Pytin vai como
  `pytin.png` e o texto é responsabilidade do fvwm.
- Papel de parede "Aurora" (`base_aurora` + `detalhe`):
  - Degradê de base: topo RGB (10, 24, 58) → base (20, 64, 98),
    linear em y.
  - 3 faixas de aurora onduladas (senos em x), centros em
    28% / 37% / 46% da altura, largura ~34/44/54 px, cores
    (59, 227, 192) verde-água, (74, 163, 255) azul e (167, 123, 255)
    roxo, intensidade 0,45 + 0,35·sen(x), com "cortina" caindo
    (atenuação exp(−Δy/140)·1,2 abaixo do centro).
  - Brilho laranja no horizonte: centro (78% W, H), raio ~50% W,
    soma (120, 60, 10) — "cor da cenoura do Pytin".
  - Estrelas: y < 55% da altura, 1 em cada 1024 pixels (hash
    determinístico), brilho +90..+209 em cada canal.
  - Ruído de 1 nível (−1..+2) por pixel, para esconder as faixas do
    degradê.
  - Nota de fidelidade: o C calcula a base numa grade de 4×4 px e
    interpola bilinearmente; aqui a mesma função foi avaliada por
    pixel (mesmo desenho, sem o atalho). Conferido contra a fórmula
    escalar em 5 pontos (diferença ≤ 1 nível, só o ruído).

### Fontes (`gerar_assets.py`)

Noto Sans: ui Regular 13, ui negrito 13, pequena Regular 11,
título negrito 20, grande negrito 30. No fvwm, usar a Noto Sans
instalada no sistema com esses tamanhos.

## Mapeamento sugerido para o fvwm3

- `wallpaper-aurora.png` → fundo da raiz (ex.: `xwallpaper` ou
  `FvwmBacker`); 1280×1024 é o tamanho de referência do Toca — o fvwm
  deve esticar/cortar para a resolução real.
- `TitleStyle` / `Colorset` da barra ativa: degradê `#5AA7F0 → #2B74D6`,
  texto branco; inativa `#EEF1F5 → #D2D8E0`, texto `#505A6A`;
  `BorderWidth 4`, cantos via `TitleStyle` + sombra do compositor.
- `icons/fechar|minimizar|maximizar-*.png` → `ButtonStyle` dos botões
  1/2/4 da barra de título (o Toca usa: fechar à direita, depois max,
  depois min).
- `icons/pytin-32.png` → botão do menu no `FvwmButtons`/painel;
  `pytin.png` (200) → marca do desktop / "Sobre".
- Cores do painel/menu → `Colorset`s do `FvwmButtons`/`FvwmPager`
  (fundo `#10141C`–`#1E2636`, linha superior de destaque, pager 36×26
  com área ativa em destaque).
