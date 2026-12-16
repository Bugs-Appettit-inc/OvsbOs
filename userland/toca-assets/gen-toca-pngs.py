#!/usr/bin/env python3
"""Gera os PNGs do desktop OvsbOS (Fase 10, hibrido fvwm3 + estilo Toca).

Fonte da geometria/cores: o codigo do Toca Desktop
(~/workspace/toca-desktop/src/, tools/gerar_assets.py) — geometria,
cores e desenhos copiados do fonte, nao da imagem de referencia. A
MARCA e do OvsbOS: nada de Toca/TipOS/Pytin no que aparece na tela
(logo "O" azul no lugar do mascote). Paleta e geometria em
userland/toca-assets/SPEC.md.

Saida (tudo commitado; vai para o initramfs em
/usr/share/fvwm3/images/toca/ — ver kernel/src/kernel/initramfs.rs):
- icons/<nome>-{16,22,32,48}.png: os 14 icones do Toca desenhados em
  256x256 e reduzidos com LANCZOS (igual a tools/gerar_assets.py), mais
  ovsb-{16,22,32,48,96,160}.png (a joaninha do Mateus, logo do OvsbOS —
  ver extrair-joaninha.py).
- buttons/*.png: botoes arredondados dos dialogos (chips 150x26,
  +/- 36x30, enviar 230x30, fechar/executar/cancelar 100x30,
  AteLogo 110x96) — o PushButton usa o PNG como Icon com Title {}.
- panel/task-focus.png e panel/task-plain.png (200x40): botoes de
  tarefa do IconMan (colorset Pixmap + ReliefThickness 0).
- kickoff/kickoff-faixa.png (30x463) e kickoff/dock-faixa.png (30x460):
  faixa lateral azul (degrade c2->escuro + retangulo escuro a direita +
  brilho; a do menu tem o logo 22 em cima e "OvsbOS" vertical em
  baixo; a do dock e lisa, sem texto).
- kickoff/kickoff-cabecalho.png (322x78): cartao branco "Ola, user!".
- kickoff/kickoff-item-<nome>.png (322x46) e -hover: itens do menu.
- kickoff/kickoff-rodape-desligar.png (322x40) e -hover: rodape
  "Desligar..." (abre o dialogo de sair — o codigo do Toca manda
  "Desligar...", nao "Reiniciar o Toca").
- kickoff/kickoff-separador.png (322x11), kickoff/kickoff-filler.png
  (322x10): separador e preenchimento do fundo do menu.
- pager/pager-<N>-{active,inactive,inactive-hover}.png (36x26, RGBA):
  botoes do pager com o desenho exato do painel do Toca (degrade com
  alfa pre-misturado sobre o fundo do painel + contorno branco 0x50 +
  numero branco 0xB0, cantos r=4 transparentes).
- panel/panel-bg.png (1x40): fundo do painel (degrade + brilho + linha
  de topo azul) para Colorset Pixmap (stretch).
- panel/title-active.png (1x26) e panel/title-inactive.png (1x26):
  barras de titulo (degrade + brilho + linhas de cima/baixo).
- icons/sino-badge-<N>.png (36x40, RGBA): sino 22 + emblema azul com
  o numero de nao lidas (1..9).
- central/swatch-<N>.png e swatch-<N>-sel.png (64x42): amostras de
  destaque (5 temas) para a Central de Configuracoes.

Uso: python3 userland/toca-assets/gen-toca-pngs.py
"""
import math
import os

from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = HERE
FONTS = os.path.join(os.path.dirname(ASSETS), "fonts", "truetype")

# ---------------------------------------------------------------- paleta
C1 = (0x5A, 0xA7, 0xF0)      # destaque claro (Azul OvsbOS)
C2 = (0x2B, 0x74, 0xD6)      # destaque forte
ESCURO = (0x1D, 0x4F, 0x96)  # destaque escuro
MENU_TOP = (0xF4, 0xF6, 0xFA)
MENU_BOT = (0xE4, 0xE9, 0xF0)
TEXTO = (0x22, 0x2A, 0x38)
SUB = (0x5C, 0x66, 0x78)
DESC = (0x6A, 0x74, 0x86)
LINHA_MENU = (40, 48, 64)    # #283040
PAINEL_TOP = (0x1E, 0x26, 0x36)
PAINEL_BOT = (0x10, 0x14, 0x1C)
TIT_INA_TOP = (0xEE, 0xF1, 0xF5)
TIT_INA_BOT = (0xD2, 0xD8, 0xE0)
TIT_INA_TEXTO = (0x50, 0x5A, 0x6A)

DESTAQUES = [  # (nome, claro, forte) — conf.c
    ("azul", (0x5A, 0xA7, 0xF0), (0x2B, 0x74, 0xD6)),
    ("cenoura", (0xFF, 0xB6, 0x5C), (0xEE, 0x7D, 0x1C)),
    ("menta", (0x6F, 0xDC, 0xAA), (0x24, 0xA8, 0x73)),
    ("lavanda", (0xB9, 0x99, 0xFF), (0x7A, 0x52, 0xE0)),
    ("grafite", (0x8D, 0x99, 0xAB), (0x56, 0x62, 0x7A)),
]

S = 256  # tela de desenho dos icones (reduzida depois, com antialias)


def font(bold, size):
    name = "NotoSans-Bold.ttf" if bold else "NotoSans-Regular.ttf"
    return ImageFont.truetype(os.path.join(FONTS, name), size)


def font_dejavu(bold, size):
    """DejaVu Sans p/ texto embutido nos botoes: o Noto Sans do guest
    nao tem as setas (U+2190/U+2192) nem o menos (U+2212) — o chip
    'Ctrl+Alt+← / →' e o botao '−' sairiam como quadrado vazio.
    O DejaVu tem todos os glifos; a 11-13 px e visualmente igual."""
    name = "DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf"
    return ImageFont.truetype(os.path.join(FONTS, name), size)


def blend(fg, alfa, bg):
    """Mistura fg (RGB) com alfa 0..255 sobre bg (RGB)."""
    a = alfa / 255.0
    return tuple(round(a * fg[i] + (1 - a) * bg[i]) for i in range(3))


def vgrad_rgb(w, h, top, bottom):
    """Degrade vertical RGB top -> bottom (interpolacao linear)."""
    img = Image.new("RGB", (w, h))
    d = ImageDraw.Draw(img)
    for y in range(h):
        t = y / max(h - 1, 1)
        c = tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        d.line([(0, y), (w, y)], fill=c)
    return img


def vgrad_rgba(w, h, top, bottom):
    """Degrade vertical RGBA top -> bottom (interpolacao linear)."""
    img = Image.new("RGBA", (w, h))
    px = img.load()
    for y in range(h):
        t = y / max(h - 1, 1)
        c = tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(4))
        for x in range(w):
            px[x, y] = c
    return img


def shine(img, y0, y1, a_top, a_bot):
    """Brilho branco (alfa a_top -> a_bot) sobre as linhas y0..y1-1.

    img e RGBA; o brilho e composto por cima do que ja existe.
    """
    over = Image.new("RGBA", img.size, (0, 0, 0, 0))
    px = over.load()
    for y in range(y0, min(y1, img.size[1])):
        t = (y - y0) / max(y1 - 1 - y0, 1)
        a = int(a_top + (a_bot - a_top) * t)
        for x in range(img.size[0]):
            px[x, y] = (255, 255, 255, a)
    img.alpha_composite(over)


# ------------------------------------------------- helpers do Toca (copiados)
def grad(tam, c1, c2, vertical=True):
    w, h = tam
    g = Image.new('RGBA', (w, h))
    px = g.load()
    n = h if vertical else w
    for i in range(n):
        t = i / max(1, n - 1)
        c = tuple(int(c1[k] + (c2[k] - c1[k]) * t) for k in range(4))
        if vertical:
            for x in range(w):
                px[x, i] = c
        else:
            for y in range(h):
                px[i, y] = c
    return g


def forma(img, caixa, raio, c1, c2, contorno=None, larg=6):
    x0, y0, x1, y1 = caixa
    m = Image.new('L', img.size, 0)
    ImageDraw.Draw(m).rounded_rectangle(caixa, raio, fill=255)
    g = grad((img.size[0], y1 - y0 + 1), c1, c2)
    camada = Image.new('RGBA', img.size, (0, 0, 0, 0))
    camada.paste(g, (0, y0))
    img.paste(camada, (0, 0), m)
    if contorno:
        ImageDraw.Draw(img).rounded_rectangle(caixa, raio, outline=contorno, width=larg)


def elipse_grad(img, caixa, c1, c2, contorno=None, larg=6):
    m = Image.new('L', img.size, 0)
    ImageDraw.Draw(m).ellipse(caixa, fill=255)
    g = grad((img.size[0], caixa[3] - caixa[1] + 1), c1, c2)
    camada = Image.new('RGBA', img.size, (0, 0, 0, 0))
    camada.paste(g, (0, caixa[1]))
    img.paste(camada, (0, 0), m)
    if contorno:
        ImageDraw.Draw(img).ellipse(caixa, outline=contorno, width=larg)


def sombra(img, desloc=8, raio=10, alfa=90):
    a = img.split()[3]
    s = Image.new('RGBA', img.size, (0, 0, 0, 0))
    s.putalpha(a.point(lambda v: v * alfa // 255))
    s = s.filter(ImageFilter.GaussianBlur(raio))
    base = Image.new('RGBA', img.size, (0, 0, 0, 0))
    base.alpha_composite(s, (0, desloc))
    base.alpha_composite(img)
    return base


def brilho(img, caixa, raio):
    x0, y0, x1, y1 = caixa
    m = Image.new('L', img.size, 0)
    ImageDraw.Draw(m).rounded_rectangle((x0, y0, x1, y0 + (y1 - y0) // 2), raio, fill=70)
    branco = Image.new('RGBA', img.size, (255, 255, 255, 255))
    camada = Image.new('RGBA', img.size, (0, 0, 0, 0))
    camada.paste(branco, (0, 0), m)
    img.alpha_composite(camada)


def tela():
    return Image.new('RGBA', (S, S), (0, 0, 0, 0))


# ------------------------------------------------- icones do Toca (copiados)
def ic_terminal():
    i = tela(); d = ImageDraw.Draw(i)
    forma(i, (18, 30, 238, 226), 26, (98, 108, 126, 255), (52, 58, 72, 255), (30, 34, 44, 255), 5)
    forma(i, (36, 56, 220, 208), 12, (28, 36, 52, 255), (12, 18, 28, 255))
    d.line((62, 96, 100, 128, 62, 160), fill=(102, 230, 140, 255), width=16, joint='curve')
    d.rectangle((114, 150, 178, 164), fill=(102, 230, 140, 255))
    for k, c in enumerate([(255, 95, 86), (255, 189, 46), (39, 201, 63)]):
        d.ellipse((40 + k * 26, 38, 56 + k * 26, 50), fill=c + (255,))
    brilho(i, (36, 56, 220, 208), 12)
    return sombra(i)


def ic_config():
    i = tela(); d = ImageDraw.Draw(i)
    cx = cy = 128
    pts = []
    for k in range(48):
        a = k * 2 * math.pi / 48
        r = 104 if (k // 3) % 2 == 0 else 80
        pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    m = Image.new('L', i.size, 0)
    ImageDraw.Draw(m).polygon(pts, fill=255)
    g = grad(i.size, (128, 182, 255, 255), (34, 92, 196, 255))
    i.paste(g, (0, 0), m)
    d.polygon(pts, outline=(20, 60, 140, 255), width=5)
    elipse_grad(i, (78, 78, 178, 178), (236, 242, 250, 255), (178, 192, 214, 255), (20, 60, 140, 255), 6)
    elipse_grad(i, (104, 104, 152, 152), (40, 80, 150, 255), (90, 140, 220, 255))
    return sombra(i)


def ic_monitor():
    i = tela(); d = ImageDraw.Draw(i)
    forma(i, (20, 34, 236, 188), 18, (210, 218, 230, 255), (150, 160, 178, 255), (70, 80, 98, 255), 5)
    forma(i, (36, 50, 220, 172), 8, (22, 40, 70, 255), (14, 24, 44, 255))
    for x in range(44, 216, 24):
        d.line((x, 56, x, 166), fill=(40, 70, 110, 255), width=2)
    pts = [(44, 150), (74, 128), (100, 138), (126, 92), (150, 112), (178, 70), (212, 90)]
    d.line(pts, fill=(255, 166, 66, 255), width=10, joint='curve')
    pts2 = [(44, 160), (84, 150), (120, 156), (160, 136), (212, 144)]
    d.line(pts2, fill=(90, 200, 255, 255), width=8, joint='curve')
    forma(i, (100, 190, 156, 214), 4, (150, 160, 178, 255), (110, 118, 134, 255))
    forma(i, (64, 212, 192, 230), 9, (190, 198, 212, 255), (120, 128, 144, 255), (70, 80, 98, 255), 4)
    brilho(i, (36, 50, 220, 172), 8)
    return sombra(i)


def ic_computador():
    i = tela(); d = ImageDraw.Draw(i)
    forma(i, (22, 26, 234, 178), 16, (236, 240, 246, 255), (176, 186, 202, 255), (70, 80, 98, 255), 5)
    forma(i, (38, 42, 218, 160), 6, (70, 150, 240, 255), (22, 76, 170, 255))
    d.rounded_rectangle((104, 86, 154, 130), 6, fill=(255, 152, 56, 255), outline=(34, 40, 66, 255), width=4)
    d.ellipse((106, 52, 122, 92), fill=(250, 247, 252, 255), outline=(34, 40, 66, 255), width=4)
    d.ellipse((136, 52, 152, 92), fill=(250, 247, 252, 255), outline=(34, 40, 66, 255), width=4)
    d.rounded_rectangle((104, 86, 154, 130), 6, outline=(34, 40, 66, 255), width=4)
    brilho(i, (38, 42, 218, 160), 6)
    forma(i, (96, 180, 160, 206), 3, (160, 168, 184, 255), (120, 128, 144, 255))
    forma(i, (50, 204, 206, 232), 10, (220, 226, 236, 255), (150, 158, 174, 255), (70, 80, 98, 255), 4)
    return sombra(i)


def ic_executar():
    i = tela(); d = ImageDraw.Draw(i)
    elipse_grad(i, (20, 20, 236, 236), (255, 196, 110, 255), (232, 110, 20, 255), (150, 64, 6, 255), 6)
    d.polygon([(100, 72), (100, 184), (188, 128)], fill=(255, 255, 255, 255))
    brilho(i, (40, 30, 216, 226), 90)
    return sombra(i)


def ic_sair():
    i = tela(); d = ImageDraw.Draw(i)
    elipse_grad(i, (20, 20, 236, 236), (255, 120, 110, 255), (196, 30, 40, 255), (120, 10, 20, 255), 6)
    d.arc((70, 74, 186, 190), 300, 240, fill=(255, 255, 255, 255), width=18)
    d.rounded_rectangle((119, 52, 137, 128), 9, fill=(255, 255, 255, 255))
    brilho(i, (40, 30, 216, 226), 90)
    return sombra(i)


def ic_info():
    i = tela(); d = ImageDraw.Draw(i)
    elipse_grad(i, (20, 20, 236, 236), (120, 190, 255, 255), (30, 100, 210, 255), (14, 54, 130, 255), 6)
    d.ellipse((112, 58, 144, 90), fill=(255, 255, 255, 255))
    d.rounded_rectangle((112, 104, 144, 196), 10, fill=(255, 255, 255, 255))
    brilho(i, (40, 30, 216, 226), 90)
    return sombra(i)


def ic_areas():
    i = tela()
    cores = [((120, 190, 255, 255), (40, 110, 210, 255)), ((255, 196, 110, 255), (232, 120, 30, 255)),
             ((150, 230, 170, 255), (40, 160, 90, 255)), ((210, 170, 255, 255), (130, 70, 210, 255))]
    for k, (c1, c2) in enumerate(cores):
        x = 22 + (k % 2) * 112; y = 30 + (k // 2) * 102
        forma(i, (x, y, x + 100, y + 88), 12, c1, c2, (40, 50, 70, 255), 4)
    return sombra(i)


def ic_janela():
    i = tela(); d = ImageDraw.Draw(i)
    forma(i, (18, 30, 238, 226), 18, (246, 248, 252, 255), (206, 212, 222, 255), (70, 80, 98, 255), 5)
    forma(i, (18, 30, 238, 76), 18, (90, 160, 240, 255), (40, 104, 200, 255))
    d.rectangle((18, 60, 238, 76), fill=(40, 104, 200, 255))
    d.rounded_rectangle((18, 30, 238, 226), 18, outline=(70, 80, 98, 255), width=5)
    for k in range(4):
        d.rounded_rectangle((44, 100 + k * 28, 212 - (k % 2) * 50, 112 + k * 28), 5, fill=(170, 180, 196, 255))
    return sombra(i)


def ic_sino():
    i = tela(); d = ImageDraw.Draw(i)
    m = Image.new('L', i.size, 0)
    md = ImageDraw.Draw(m)
    md.pieslice((54, 40, 202, 188), 180, 360, fill=255)
    md.polygon([(54, 114), (202, 114), (226, 194), (30, 194)], fill=255)
    g = grad(i.size, (255, 226, 120, 255), (236, 160, 20, 255))
    i.paste(g, (0, 0), m)
    d.ellipse((104, 186, 152, 226), fill=(200, 120, 10, 255))
    d.ellipse((116, 22, 140, 46), fill=(236, 160, 20, 255))
    return sombra(i)


def ic_editor():
    i = tela(); d = ImageDraw.Draw(i)
    forma(i, (40, 18, 206, 238), 12, (255, 255, 255, 255), (226, 232, 240, 255), (80, 90, 110, 255), 5)
    for k in range(7):
        d.line((66, 58 + k * 24, 180 - (k % 3) * 30, 58 + k * 24), fill=(120, 150, 200, 255), width=8)
    d.polygon([(206, 92), (236, 122), (132, 226), (102, 196)], fill=(255, 196, 60, 255), outline=(120, 80, 10, 255))
    d.polygon([(102, 196), (132, 226), (92, 236)], fill=(250, 220, 180, 255), outline=(120, 80, 10, 255))
    d.polygon([(206, 92), (236, 122), (246, 112), (216, 82)], fill=(240, 120, 140, 255))
    return sombra(i)


def ic_servidor_x():
    i = tela(); d = ImageDraw.Draw(i)
    forma(i, (24, 24, 232, 232), 40, (180, 120, 255, 255), (96, 40, 190, 255), (50, 16, 110, 255), 6)
    d.line((76, 70, 180, 186), fill=(255, 255, 255, 255), width=30)
    d.line((180, 70, 76, 186), fill=(255, 255, 255, 255), width=14)
    brilho(i, (24, 24, 232, 232), 40)
    return sombra(i)


def ic_pasta():
    i = tela(); d = ImageDraw.Draw(i)
    forma(i, (18, 40, 120, 90), 14, (110, 170, 240, 255), (70, 130, 220, 255))
    forma(i, (18, 64, 238, 222), 18, (130, 190, 255, 255), (40, 110, 210, 255), (20, 70, 150, 255), 5)
    brilho(i, (18, 64, 238, 222), 18)
    return sombra(i)


def ic_reiniciar():
    i = tela(); d = ImageDraw.Draw(i)
    elipse_grad(i, (20, 20, 236, 236), (130, 230, 160, 255), (30, 150, 80, 255), (10, 90, 40, 255), 6)
    d.arc((70, 70, 186, 186), 40, 330, fill=(255, 255, 255, 255), width=18)
    d.polygon([(186, 52), (196, 120), (132, 96)], fill=(255, 255, 255, 255))
    brilho(i, (40, 30, 216, 226), 90)
    return sombra(i)


def ic_fechar():
    # Botao fechar do Toca (wm.c desenha_botao): circulo vermelho
    # degradê #F06A5C -> #C43A2E com X branco.
    i = tela(); d = ImageDraw.Draw(i)
    elipse_grad(i, (20, 20, 236, 236), (240, 106, 92, 255), (196, 58, 46, 255))
    for k in (-3, -2, -1, 0, 1, 2, 3):
        d.ellipse((128 + k * 14 - 8, 128 + k * 14 - 8, 128 + k * 14 + 8, 128 + k * 14 + 8), fill=(255, 255, 255, 255))
        d.ellipse((128 + k * 14 - 8, 128 - k * 14 - 8, 128 + k * 14 + 8, 128 - k * 14 + 8), fill=(255, 255, 255, 255))
    return sombra(i)


def ic_minimizar():
    # Circulo cinza degradê #C9CFD8 -> #B3BBC6 com traco #5B6473.
    i = tela(); d = ImageDraw.Draw(i)
    elipse_grad(i, (20, 20, 236, 236), (201, 207, 216, 255), (179, 187, 198, 255))
    d.rectangle((70, 118, 186, 138), fill=(91, 100, 115, 255))
    return sombra(i)


def ic_maximizar():
    # Circulo cinza degradê com quadrado #5B6473 (barra no topo).
    i = tela(); d = ImageDraw.Draw(i)
    elipse_grad(i, (20, 20, 236, 236), (201, 207, 216, 255), (179, 187, 198, 255))
    d.rectangle((76, 76, 180, 180), outline=(91, 100, 115, 255), width=10)
    d.rectangle((76, 76, 180, 100), fill=(91, 100, 115, 255))
    return sombra(i)


ICONES = {
    'terminal': ic_terminal, 'config': ic_config, 'monitor': ic_monitor,
    'computador': ic_computador, 'executar': ic_executar, 'sair': ic_sair,
    'info': ic_info, 'areas': ic_areas, 'janela': ic_janela, 'sino': ic_sino,
    'editor': ic_editor, 'servidor_x': ic_servidor_x, 'pasta': ic_pasta,
    'reiniciar': ic_reiniciar, 'fechar': ic_fechar,
    'minimizar': ic_minimizar, 'maximizar': ic_maximizar,
}
TAMANHOS = (16, 22, 32, 48)


JOANINHA = os.path.join(ASSETS, "joaninha.png")


def ovsb(tam):
    """Logo do OvsbOS: a joaninha do Mateus (desenho dele, sem a caixa
    branca — extraida por extrair-joaninha.py), encaixada no quadrado
    tam x tam preservando a proporcao, com folga transparente.

    Substitui a caixa-coelho do Toca (o Pytin) em tudo: botao do menu
    no painel, cabecalho do Kickoff, dock, AteLogo, Central, Sobre e
    balao do notifyd. Em 16/22 px o traco fino some um pouco — e a
    ordem dele (a joaninha e a logo), entao segue literal."""
    src = Image.open(JOANINHA).convert("RGBA")
    w, h = src.size
    esc = min(tam / w, tam / h)
    nw, nh = max(1, round(w * esc)), max(1, round(h * esc))
    im = Image.new("RGBA", (tam, tam), (0, 0, 0, 0))
    im.alpha_composite(src.resize((nw, nh), Image.LANCZOS),
                       ((tam - nw) // 2, (tam - nh) // 2))
    return im


# ------------------------------------------------- fundo do menu (degradê)
MENU_H = 463
DOCK_H = 460


def menu_bg_row(y):
    """Cor do degradê do menu (#F4F6FA -> #E4E9F0) na linha y (0..462)."""
    t = y / max(MENU_H - 1, 1)
    return tuple(int(MENU_TOP[i] + (MENU_BOT[i] - MENU_TOP[i]) * t) for i in range(3))


def base_menu(w, h, y0):
    """PNG RGB com o fundo do menu (fatia do degradê vertical, y0..y0+h)."""
    img = Image.new("RGB", (w, h))
    d = ImageDraw.Draw(img)
    for r in range(h):
        d.line([(0, r), (w, r)], fill=menu_bg_row(y0 + r))
    return img


def rounded_grad_rgba(img, box, raio, top4, bot4):
    """Retângulo arredondado com degradê vertical RGBA sobre img (RGBA)."""
    x0, y0, x1, y1 = box
    w, h = x1 - x0 + 1, y1 - y0 + 1
    g = vgrad_rgba(w, h, top4, bot4)
    m = Image.new("L", (w, h), 0)
    ImageDraw.Draw(m).rounded_rectangle((0, 0, w - 1, h - 1), raio, fill=255)
    camada = Image.new("RGBA", img.size, (0, 0, 0, 0))
    camada.paste(g, (x0, y0), m)
    img.alpha_composite(camada)


def rounded_outline_rgba(img, box, raio, cor4, larg=1):
    """Contorno de retângulo arredondado (RGBA) sobre img (RGBA)."""
    camada = Image.new("RGBA", img.size, (0, 0, 0, 0))
    ImageDraw.Draw(camada).rounded_rectangle(box, raio, outline=cor4, width=larg)
    img.alpha_composite(camada)


def vtext(img, texto, bold, size, x, y_fim, cor4):
    """Texto vertical do Toca: começa em y_fim e sobe (gira 90° anti-horário).

    Equivale a pc_texto_vertical(s, f, x, y_fim, txt, cor): o pixel (i,j)
    do texto horizontal vai para (x+j, y_fim-i). Em PIL: renderiza
    horizontal, gira 90° anti-horário e cola em (x, y_fim-largura+1).
    """
    ft = font(bold, size)
    larg = round(ft.getlength(texto))
    asc, desc = ft.getmetrics()
    h = asc + desc
    tmp = Image.new("RGBA", (max(larg, 1), h), (0, 0, 0, 0))
    ImageDraw.Draw(tmp).text((0, asc), texto, font=ft, fill=cor4, anchor="ls")
    rot = tmp.transpose(Image.ROTATE_90)
    img.alpha_composite(rot, (x, y_fim - larg + 1))


# ------------------------------------------------- faixa (menu e dock)
def gen_faixa(h, saida, vertical=True):
    """Faixa lateral azul 30xH (menu.c: faixa + retangulo escuro + brilho;
    a do menu tem o logo 22 em cima e 'OvsbOS' vertical em baixo; a do
    dock e lisa, sem texto nem icone)."""
    img = base_menu(30, h, 0).convert("RGBA")
    # faixa: retângulo arredondado (1,1,30,H-2) r=7, degradê c2->escuro
    rounded_grad_rgba(img, (1, 1, 30, h - 1), 7, C2 + (255,), ESCURO + (255,))
    # retângulo escuro à direita (x=24..30)
    d = ImageDraw.Draw(img)
    d.rectangle((24, 1, 30, h - 1), fill=ESCURO + (255,))
    # brilho branco 0x40->0 no terço superior (1,1,30,H/3)
    terc = h // 3
    br = Image.new("RGBA", (30, terc), (0, 0, 0, 0))
    px = br.load()
    for yy in range(terc):
        a = int(0x40 * (1 - yy / max(terc - 1, 1)))
        for xx in range(30):
            px[xx, yy] = (255, 255, 255, a)
    img.alpha_composite(br, (1, 1))
    if vertical:
        # texto vertical "OvsbOS" (em baixo) + logo 22 em (4,8)
        vtext(img, "OvsbOS", True, 20, 4, h - 14, (255, 255, 255, 0xF0))
        img.alpha_composite(ovsb(22), (4, 8))
    img.convert("RGB").save(saida)


# ------------------------------------------------- cabeçalho do Kickoff
def gen_cabecalho(saida):
    """Cartão branco 'Olá, user!' — 322x80 (78 do cabeçalho + 2 de folga)."""
    img = base_menu(322, 80, 0).convert("RGBA")
    # cartão (10,10,302,62) r=8, degradê branco -> #F0F3F8
    rounded_grad_rgba(img, (10, 10, 311, 71), 8,
                      (255, 255, 255, 255), (0xF0, 0xF3, 0xF8, 255))
    rounded_outline_rgba(img, (10, 10, 311, 71), 8, LINHA_MENU + (0x30,))
    img.alpha_composite(ovsb(48), (18, 17))
    d = ImageDraw.Draw(img)
    d.text((76, 38), "Olá, user!", font=font(True, 20), fill=TEXTO + (255,), anchor="ls")
    d.text((77, 56), "OvsbOS · kernel OvsbK",
           font=font(False, 11), fill=SUB + (255,), anchor="ls")
    img.convert("RGB").save(saida)


# ------------------------------------------------- itens do Kickoff
ITENS = [
    ("terminal", "Terminal", "Shell BusyBox no st", "terminal"),
    ("editor", "Editor de texto", "vi do BusyBox, num terminal", "editor"),
    ("monitor", "Monitor do sistema", "Memória, janelas e processos", "monitor"),
    ("xinfo", "Informações do X", "Extensões e telas do Xfbdev", "servidor_x"),
    ("config", "Central de Configurações", "Aparência, áreas e notificações", "config"),
    ("executar", "Executar comando…", "Alt+F2 · roda programas do /bin", "executar"),
    ("sobre", "Sobre o OvsbOS", "OvsbOS Desktop", "ovsb"),
]


def item_png(nome, titulo, desc, icone, y0, hover, saida):
    """Um item do Kickoff (322x46): ícone 32 em (18,7), nome em (60,20),
    descrição em (60,36). Hover: retângulo (10,1,302,44) r=6 + brilho."""
    img = base_menu(322, 46, y0).convert("RGBA")
    if hover:
        rounded_grad_rgba(img, (10, 1, 311, 44), 6, C1 + (255,), C2 + (255,))
        rounded_grad_rgba(img, (11, 2, 310, 23), 5,
                          (255, 255, 255, 0x50), (255, 255, 255, 0x10))
        ct, cd = (255, 255, 255, 255), (255, 255, 255, 0xD8)
    else:
        ct, cd = TEXTO + (255,), DESC + (255,)
    ic = Image.open(os.path.join(ASSETS, "icons", icone + "-32.png")).convert("RGBA")
    img.alpha_composite(ic, (18, 7))
    d = ImageDraw.Draw(img)
    d.text((60, 20), titulo, font=font(True, 13), fill=ct, anchor="ls")
    d.text((60, 36), desc, font=font(False, 11), fill=cd, anchor="ls")
    img.convert("RGB").save(saida)


def gen_rodape(y0, hover, saida):
    """Rodapé 'Desligar…' (322x40): ícone sair 22 em (23,9), nome (60,18),
    descrição (60,32)."""
    img = base_menu(322, 40, y0).convert("RGBA")
    if hover:
        rounded_grad_rgba(img, (10, 1, 311, 38), 6, C1 + (255,), C2 + (255,))
        rounded_grad_rgba(img, (11, 2, 310, 20), 5,
                          (255, 255, 255, 0x50), (255, 255, 255, 0x10))
        ct, cd = (255, 255, 255, 255), (255, 255, 255, 0xD8)
    else:
        ct, cd = TEXTO + (255,), DESC + (255,)
    ic = Image.open(os.path.join(ASSETS, "icons", "sair-22.png")).convert("RGBA")
    img.alpha_composite(ic, (23, 9))
    d = ImageDraw.Draw(img)
    d.text((60, 18), "Desligar…", font=font(True, 13), fill=ct, anchor="ls")
    d.text((60, 32), "Desligar, reiniciar ou recarregar o OvsbOS",
           font=font(False, 11), fill=cd, anchor="ls")
    img.convert("RGB").save(saida)


def gen_separador(y0, saida):
    """Separador 322x11: linha em y=5, x=16..306, cor #283040 alfa 0x30."""
    img = base_menu(322, 11, y0).convert("RGBA")
    camada = Image.new("RGBA", (322, 11), (0, 0, 0, 0))
    ImageDraw.Draw(camada).line((16, 5, 306, 5), fill=LINHA_MENU + (0x30,), width=1)
    img.alpha_composite(camada)
    img.convert("RGB").save(saida)


def gen_filler(y0, saida):
    base_menu(322, 10, y0).save(saida)


# ------------------------------------------------- pager do painel
def painel_bg_row(y):
    """Cor do degradê do painel (#1E2636 -> #10141C) na linha y (0..39)."""
    t = y / 39.0
    return tuple(int(PAINEL_TOP[i] + (PAINEL_BOT[i] - PAINEL_TOP[i]) * t) for i in range(3))


def gen_painel_bg(saida):
    """Fundo do painel 1x40: degradê + brilho (branco 0x22->0x04 na
    metade de cima) + linha de topo azul (alfa 0x90)."""
    img = Image.new("RGB", (1, 40))
    d = ImageDraw.Draw(img)
    for y in range(40):
        c = painel_bg_row(y)
        if y < 20:
            # brilho: branco, alfa 0x22 (y=0) -> 0x04 (y=19)
            a = 0x22 + (0x04 - 0x22) * (y / 19.0)
            c = blend((255, 255, 255), int(a), c)
        if y == 0:
            # linha de topo: destaque claro, alfa 0x90
            c = blend(C1, 0x90, c)
        d.point((0, y), fill=c)
    img.save(saida)


def gen_titlebar(active, saida):
    """Barra de título 1x26: degradê + brilho + linha de cima/baixo."""
    img = Image.new("RGB", (1, 26))
    d = ImageDraw.Draw(img)
    for y in range(26):
        t = y / 25.0
        if active:
            c = tuple(int(C1[i] + (C2[i] - C1[i]) * t) for i in range(3))
            if y < 13:
                a = 0x48 + (0x10 - 0x48) * (y / 12.0)
                c = blend((255, 255, 255), int(a), c)
            if y == 0:
                c = blend((255, 255, 255), 0x80, c)
            if y == 25:
                c = blend((0, 0, 0), 0x60, c)
        else:
            c = tuple(int(TIT_INA_TOP[i] + (TIT_INA_BOT[i] - TIT_INA_TOP[i]) * t) for i in range(3))
            if y == 0:
                c = (255, 255, 255)
            if y == 25:
                c = blend((0, 0, 0), 0x30, c)
        d.point((0, y), fill=c)
    img.save(saida)


def pager_button(numero, ativo, hover, saida):
    """Botão do pager 36x26 (RGBA, cantos r=4 transparentes).

    Ativo: degradê c1->c2 com alfa 0xD0 pré-misturado sobre o fundo do
    painel; inativo: branco 0x30->0x18 sobre o painel; hover (inativo):
    branco 0x50->0x30. Contorno branco 0x50, número branco 0xB0
    (fonte pequena, baseline y=17, centrado).
    """
    img = Image.new("RGBA", (36, 26), (0, 0, 0, 0))
    # fundo: degradê pré-misturado (o botão fica em y=7..33 do painel)
    for yy in range(26):
        t = yy / 25.0
        bg = painel_bg_row(7 + yy)
        if ativo:
            top = blend(C1, 0xD0, painel_bg_row(7))
            bot = blend(C2, 0xD0, painel_bg_row(32))
        elif hover:
            top = blend((255, 255, 255), 0x50, painel_bg_row(7))
            bot = blend((255, 255, 255), 0x30, painel_bg_row(32))
        else:
            top = blend((255, 255, 255), 0x30, painel_bg_row(7))
            bot = blend((255, 255, 255), 0x18, painel_bg_row(32))
        c = tuple(int(top[i] + (bot[i] - top[i]) * t) for i in range(3)) + (255,)
        for xx in range(36):
            img.putpixel((xx, yy), c)
    # recorta os cantos (r=4) e desenha o contorno
    m = Image.new("L", (36, 26), 0)
    ImageDraw.Draw(m).rounded_rectangle((0, 0, 35, 25), 4, fill=255)
    a = img.split()[3]
    a = Image.composite(a, Image.new("L", (36, 26), 0), m)
    img.putalpha(a)
    camada = Image.new("RGBA", (36, 26), (0, 0, 0, 0))
    ImageDraw.Draw(camada).rounded_rectangle((0, 0, 35, 25), 4,
                                             outline=(255, 255, 255, 0x50), width=1)
    img.alpha_composite(camada)
    # número
    d = ImageDraw.Draw(img)
    d.text((18, 17), str(numero), font=font(False, 11),
           fill=(255, 255, 255, 0xB0), anchor="ms")
    img.save(saida)


def gen_sino_badge(numero, saida):
    """Sino com emblema 36x40 (RGBA): sino 22 em (7,9) + círculo azul
    r=7 em (27,11) + anel branco 0x30 + número branco centrado."""
    img = Image.new("RGBA", (36, 40), (0, 0, 0, 0))
    ic = Image.open(os.path.join(ASSETS, "icons", "sino-22.png")).convert("RGBA")
    img.alpha_composite(ic, (7, 9))
    d = ImageDraw.Draw(img)
    d.ellipse((20, 4, 34, 18), fill=C2 + (255,))
    d.ellipse((20, 4, 34, 18), outline=(255, 255, 255, 0x30), width=1)
    d.text((27, 11), str(numero), font=font(False, 11),
           fill=(255, 255, 255, 255), anchor="mm")
    img.save(saida)


def gen_painel_sep(saida):
    """Separador vertical do painel 2x40 (RGBA): linha branca 0x30 em
    x=0, y=8..31 (o Toca desenha o separador em x=50, de y=8 a y=32)."""
    img = Image.new("RGBA", (2, 40), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.line((0, 8, 0, 31), fill=(255, 255, 255, 0x30), width=1)
    img.save(saida)


def gen_sino_off(saida):
    """Sino 22 com alfa 110 (notificações silenciadas, como o Toca)."""
    ic = Image.open(os.path.join(ASSETS, "icons", "sino-22.png")).convert("RGBA")
    r, g, b, a = ic.split()
    a = a.point(lambda v: v * 110 // 255)
    ic.putalpha(a)
    ic.save(saida)


def gen_swatch(idx, sel, saida):
    """Amostra de destaque 64x42 para a Central: degradê c1->c2 56x34
    (brilho branco na metade de cima) + nome embaixo (o nome é o título
    do widget). Selecionada: fundo escuro arredondado atrás."""
    nome, c1, c2 = DESTAQUES[idx]
    img = Image.new("RGBA", (64, 42), (0, 0, 0, 0))
    if sel:
        ImageDraw.Draw(img).rounded_rectangle((0, 0, 63, 41), 6,
                                              fill=(0x22, 0x2A, 0x38, 255))
    # degradê + brilho (o brilho do Toca: branco 0x50->0x10 na metade)
    g = vgrad_rgba(56, 34, c1 + (255,), c2 + (255,))
    shine(g, 0, 17, 0x50, 0x10)
    img.alpha_composite(g, (4, 4))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((4, 4, 59, 37), 4, outline=(40, 48, 64, 0x30), width=1)
    img.save(saida)


def botao_redondo(w, h, raio, top, bot, texto, bold, size, cor_texto,
                  icone=None, icone_y=10, texto_y=None, saida=None):
    """Botao arredondado RGBA (cantos transparentes) p/ os dialogos
    FvwmScript: o PushButton usa o PNG como Icon com Title {} e um
    colorset com bg == fundo do dialogo e hi == sh == bg (relevo
    invisivel) — o widget cresce +10 px em cada lado e o icone fica
    centrado com 5 px de folga; a folga some no fundo do dialogo e
    so o retangulo arredondado aparece. O texto (e o icone, nos
    botoes grandes do AteLogo) vai desenhado no PNG.

    top/bot: degrade vertical do botao; texto: rotulo centrado
    (texto_y = centro vertical do texto; padrao = meio do botao)."""
    img = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    rounded_grad_rgba(img, (0, 0, w - 1, h - 1), raio, top + (255,), bot + (255,))
    shine(img, 0, h // 2, 0x40, 0x10)
    if icone is not None:
        ic = Image.open(icone).convert("RGBA")
        img.alpha_composite(ic, ((w - ic.size[0]) // 2, icone_y))
    d = ImageDraw.Draw(img)
    if texto:
        cy = h // 2 if texto_y is None else texto_y
        d.text((w // 2, cy), texto, font=font_dejavu(bold, size),
               fill=cor_texto + (255,), anchor="mm")
    img.save(saida)


def gen_botoes(out):
    """Todos os botoes redondos dos dialogos (ordem do Mateus 10:00,
    feedback da amiga dele). Estilos do Toca: chip cinza claro p/ os
    atalhos da Central, azul p/ acao principal, branco translucido
    (pre-misturado) p/ os dialogos escuros (Executar/AteLogo)."""
    os.makedirs(out, exist_ok=True)
    cinza_top, cinza_bot = (0xE3, 0xE8, 0xEF), (0xD9, 0xDF, 0xE7)
    esc_top, esc_bot = (0x2E, 0x35, 0x47), (0x23, 0x2A, 0x3A)
    chips = [
        ("chip-ctrl-f1", "Ctrl+F1 … F4"),
        ("chip-ctrl-alt", "Ctrl+Alt+← / →"),
        ("chip-rodinha", "Rodinha no painel"),
        ("chip-menu-janela", "Menu da janela"),
        ("chip-alt-tab", "Alt+Tab"),
        ("chip-alt-f2", "Alt+F2"),
    ]
    for nome, texto in chips:
        botao_redondo(150, 26, 6, cinza_top, cinza_bot, texto, False, 11,
                      TEXTO, saida=os.path.join(out, nome + ".png"))
    botao_redondo(36, 30, 6, cinza_top, cinza_bot, "−", True, 18, TEXTO,
                  saida=os.path.join(out, "btn-menos.png"))
    botao_redondo(36, 30, 6, cinza_top, cinza_bot, "+", True, 18, TEXTO,
                  saida=os.path.join(out, "btn-mais.png"))
    botao_redondo(230, 30, 6, C1, C2, "Enviar notificação de teste",
                  True, 13, (255, 255, 255),
                  saida=os.path.join(out, "btn-enviar.png"))
    botao_redondo(100, 30, 6, C1, C2, "Fechar", True, 13, (255, 255, 255),
                  saida=os.path.join(out, "btn-fechar.png"))
    botao_redondo(100, 30, 6, esc_top, esc_bot, "Executar", True, 13,
                  (255, 255, 255), saida=os.path.join(out, "btn-executar.png"))
    botao_redondo(100, 30, 6, esc_top, esc_bot, "Fechar", True, 13,
                  (255, 255, 255), saida=os.path.join(out, "btn-fechar-escuro.png"))
    botao_redondo(104, 30, 6, esc_top, esc_bot, "Cancelar", True, 13,
                  (255, 255, 255), saida=os.path.join(out, "btn-cancelar.png"))
    ic = os.path.join(ASSETS, "icons")
    botao_redondo(110, 96, 8, esc_top, esc_bot, "Desligar", False, 11,
                  (255, 255, 255), icone=os.path.join(ic, "sair-48.png"),
                  icone_y=12, texto_y=82,
                  saida=os.path.join(out, "btn-atelogo-desligar.png"))
    botao_redondo(110, 96, 8, esc_top, esc_bot, "Reiniciar", False, 11,
                  (255, 255, 255), icone=os.path.join(ic, "reiniciar-48.png"),
                  icone_y=12, texto_y=82,
                  saida=os.path.join(out, "btn-atelogo-reiniciar.png"))
    botao_redondo(110, 96, 8, esc_top, esc_bot, "Recarregar o OvsbOS",
                  False, 10, (255, 255, 255),
                  icone=os.path.join(ic, "ovsb-48.png"),
                  icone_y=12, texto_y=82,
                  saida=os.path.join(out, "btn-atelogo-recarregar.png"))


def gen_task_btn(saida, focus):
    """Botao de tarefa do painel 200x40 (IconMan): o colorset usa
    Pixmap (stretch) e o ReliefThickness vai a 0 — o retangulo
    arredondado r=6 com cantos transparentes e o que arredonda o
    botao. Com foco: degrade azul + brilho; sem foco: branco 0x1E->0x0C
    pre-misturado sobre o fundo do painel (#373E4B->#1D212C)."""
    img = Image.new("RGBA", (200, 40), (0, 0, 0, 0))
    if focus:
        rounded_grad_rgba(img, (0, 0, 199, 39), 6, C1 + (255,), C2 + (255,))
        shine(img, 0, 20, 0x48, 0x10)
        d = ImageDraw.Draw(img)
        d.rounded_rectangle((0, 0, 199, 39), 6, outline=(255, 255, 255, 0x50), width=1)
    else:
        rounded_grad_rgba(img, (0, 0, 199, 39), 6,
                          (0x37, 0x3E, 0x4B, 255), (0x1D, 0x21, 0x2C, 255))
        shine(img, 0, 20, 0x20, 0x08)
    img.save(saida)


def gen_icones():
    """Todos os ícones em 16/22/32/48 + logo OvsbOS em 16/22/32/48/96/160."""
    out = os.path.join(ASSETS, "icons")
    os.makedirs(out, exist_ok=True)
    for nome, fn in ICONES.items():
        base = fn()
        for t in TAMANHOS:
            base.resize((t, t), Image.LANCZOS).save(
                os.path.join(out, "%s-%d.png" % (nome, t)))
    for t in (16, 22, 32, 48, 96, 160):
        ovsb(t).save(os.path.join(out, "ovsb-%d.png" % t))


def main():
    kd = os.path.join(ASSETS, "kickoff")
    pg = os.path.join(ASSETS, "pager")
    pn = os.path.join(ASSETS, "panel")
    ct = os.path.join(ASSETS, "central")
    bt = os.path.join(ASSETS, "buttons")
    for d in (kd, pg, pn, ct, bt):
        os.makedirs(d, exist_ok=True)
    gen_icones()
    print("icones ok")
    gen_botoes(bt)
    print("botoes ok")
    gen_faixa(MENU_H, os.path.join(kd, "kickoff-faixa.png"), vertical=True)
    gen_faixa(DOCK_H, os.path.join(kd, "dock-faixa.png"), vertical=False)
    gen_cabecalho(os.path.join(kd, "kickoff-cabecalho.png"))
    for i, (nome, titulo, desc, icone) in enumerate(ITENS):
        y0 = 80 + i * 46
        item_png(nome, titulo, desc, icone, y0, False,
                 os.path.join(kd, "kickoff-item-%s.png" % nome))
        item_png(nome, titulo, desc, icone, y0, True,
                 os.path.join(kd, "kickoff-item-%s-hover.png" % nome))
    gen_separador(402, os.path.join(kd, "kickoff-separador.png"))
    gen_rodape(413, False, os.path.join(kd, "kickoff-rodape-desligar.png"))
    gen_rodape(413, True, os.path.join(kd, "kickoff-rodape-desligar-hover.png"))
    gen_filler(453, os.path.join(kd, "kickoff-filler.png"))
    print("kickoff ok")
    for n in (0, 1, 2, 3):
        pager_button(n + 1, True, False, os.path.join(pg, "pager-d%d-active.png" % n))
        pager_button(n + 1, False, False, os.path.join(pg, "pager-d%d-inactive.png" % n))
        pager_button(n + 1, False, True, os.path.join(pg, "pager-d%d-inactive-hover.png" % n))
    print("pager ok")
    gen_painel_bg(os.path.join(pn, "panel-bg.png"))
    gen_painel_sep(os.path.join(pn, "panel-sep.png"))
    gen_task_btn(os.path.join(pn, "task-focus.png"), True)
    gen_task_btn(os.path.join(pn, "task-plain.png"), False)
    gen_titlebar(True, os.path.join(pn, "title-active.png"))
    gen_titlebar(False, os.path.join(pn, "title-inactive.png"))
    gen_sino_off(os.path.join(ASSETS, "icons", "sino-22-off.png"))
    for n in range(1, 10):
        gen_sino_badge(n, os.path.join(ASSETS, "icons", "sino-badge-%d.png" % n))
    print("painel/titulo/sino ok")
    for i in range(len(DESTAQUES)):
        gen_swatch(i, False, os.path.join(ct, "swatch-%d.png" % i))
        gen_swatch(i, True, os.path.join(ct, "swatch-%d-sel.png" % i))
    print("swatches ok")


if __name__ == "__main__":
    main()
