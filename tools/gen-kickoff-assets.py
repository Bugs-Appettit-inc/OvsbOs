#!/usr/bin/env python3
"""Gera os PNGs do acabamento da Fase 10 (dock azul + menu Kickoff).

Fontes: icones do Toca em userland/toca-assets/icons/, Pytin em
userland/toca-assets/pytin.png e Noto Sans em
userland/fonts/truetype/ (a mesma fonte do desktop).
Saida: userland/toca-assets/kickoff/*.png (20 arquivos).

Geometria (SPEC.md): faixa do dock 44x760 com Pytin 32 no topo e
"OvsbOS" + "fvwm3" verticais embaixo; menu Kickoff 352x463 com faixa
lateral 30 px, cartao de cabecalho 302x62 e itens 302x46 (icone 32 +
nome em negrito + descricao). Cada item tem a versao normal (fundo
claro) e a versao hover (degrade azul, texto branco).
Uso: python3 tools/gen-kickoff-assets.py
"""
import os
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
ASSETS = os.path.join(ROOT, "userland", "toca-assets")
ICONS = os.path.join(ASSETS, "icons")
FONTS = os.path.join(ROOT, "userland", "fonts", "truetype")
OUT = os.path.join(ASSETS, "kickoff")

BLUE_L = (0x5A, 0xA7, 0xF0)
BLUE = (0x2B, 0x74, 0xD6)
BLUE_D = (0x1D, 0x4F, 0x96)
MENU_TOP = (0xF4, 0xF6, 0xFA)
MENU_BOT = (0xE4, 0xE9, 0xF0)
INK = (0x22, 0x2A, 0x38)
DESC = (0x6A, 0x74, 0x86)
SUB = (0x5C, 0x66, 0x78)
WHITE = (255, 255, 255)
CARD_BOT = (0xF0, 0xF3, 0xF8)
LINE = (40, 48, 64, 48)          # #283040 com alfa 19%
DESC_HOVER = (0xE8, 0xF0, 0xFC)  # branco 85% sobre azul


def font(name, size):
    return ImageFont.truetype(os.path.join(FONTS, name), size)


def vgrad(w, h, top, bottom):
    """Degrade vertical RGB top -> bottom."""
    img = Image.new("RGB", (w, h))
    px = img.load()
    for y in range(h):
        t = y / max(1, h - 1)
        c = tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        for x in range(w):
            px[x, y] = c
    return img


def gloss(img, a_top, a_bot, frac=1.0):
    """Brilho branco (alfa a_top -> a_bot) na fracao superior."""
    w, h = img.size
    gh = max(1, int(h * frac))
    ov = Image.new("RGBA", (w, gh), (0, 0, 0, 0))
    px = ov.load()
    for y in range(gh):
        a = round(a_top + (a_bot - a_top) * (y / max(1, gh - 1)))
        for x in range(w):
            px[x, y] = (255, 255, 255, a)
    img.paste(ov, (0, 0), ov)
    return img


def vtext(text, fnt, fill):
    """Texto vertical (le-se de baixo p/ cima, como no Toca): desenha
    na horizontal e gira 90 graus anti-horario."""
    tmp = Image.new("RGBA", (10, 10))
    d = ImageDraw.Draw(tmp)
    bbox = d.textbbox((0, 0), text, font=fnt)
    w, h = bbox[2] - bbox[0], bbox[3] - bbox[1]
    layer = Image.new("RGBA", (w + 4, h + 4), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    d.text((2 - bbox[0], 2 - bbox[1]), text, font=fnt, fill=fill)
    return layer.rotate(90, expand=True)


def paste_vtext(img, text, fnt, fill, x, bottom):
    """Cola um texto vertical com a base (fim) a `bottom` px do topo."""
    vt = vtext(text, fnt, fill)
    img.paste(vt, (x, bottom - vt.size[1]), vt)
    return vt.size[1]


def fit(draw, text, fnt, max_w):
    """Comprimento do texto; avisa se estourar a largura disponivel."""
    n = draw.textlength(text, font=fnt)
    if n > max_w:
        print("  AVISO: texto longo (%.0f > %d): %r" % (n, max_w, text))
    return n


ITEMS = [
    # (icone 32, nome, descricao)
    ("terminal-32.png", "Terminal", "Em uso: o st já está aberto (uma cópia por vez)"),
    ("editor-32.png", "Editor de texto", "Em uso: o st já está aberto (uma cópia por vez)"),
    ("monitor-32.png", "Monitor do sistema", "Memória, janelas e processos"),
    ("monitor-32.png", "Informações do X", "Em uso: o st já está aberto (uma cópia por vez)"),
    ("config-32.png", "Central de Configurações", "Aparência, áreas e notificações"),
    ("terminal-32.png", "Executar comando...", "Alt+F2 · roda programas do /bin"),
    ("pytin-32.png", "Sobre o OvsbOS", "Versão e créditos"),
]


def dock_strip():
    img = vgrad(44, 760, BLUE_L, BLUE).convert("RGBA")
    gloss(img, 71, 15, 0.45)  # branco 28% -> 6% no topo
    pytin = Image.open(os.path.join(ASSETS, "pytin.png")).resize((32, 32), Image.LANCZOS)
    img.paste(pytin, (6, 8), pytin)
    # Textos verticais embaixo (como o Toca: titulo grande a esquerda,
    # versao menor a direita, ambos lidos de baixo p/ cima).
    paste_vtext(img, "OvsbOS", font("NotoSans-Bold.ttf", 26),
                WHITE + (240,), 3, 740)
    paste_vtext(img, "fvwm3", font("NotoSans-Bold.ttf", 14),
                WHITE + (160,), 30, 748)
    img.convert("RGB").save(os.path.join(OUT, "dock-strip.png"))
    print("dock-strip.png 44x760")


def menu_strip():
    img = vgrad(30, 463, BLUE, BLUE_D).convert("RGBA")
    gloss(img, 64, 0, 0.33)  # brilho branco 25% no terco de cima
    pytin = Image.open(os.path.join(ASSETS, "pytin.png")).resize((22, 22), Image.LANCZOS)
    img.paste(pytin, (4, 8), pytin)
    paste_vtext(img, "OvsbOS", font("NotoSans-Bold.ttf", 18),
                WHITE + (240,), 1, 453)
    paste_vtext(img, "fvwm3", font("NotoSans-Bold.ttf", 9),
                WHITE + (160,), 20, 453)
    img.convert("RGB").save(os.path.join(OUT, "menu-strip.png"))
    print("menu-strip.png 30x463")


def menu_bg(w, h):
    return vgrad(w, h, MENU_TOP, MENU_BOT).convert("RGBA")


def header():
    img = menu_bg(322, 78)
    card = vgrad(302, 62, WHITE, CARD_BOT).convert("RGBA")
    mask = Image.new("L", (302, 62), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, 301, 61], radius=8, fill=255)
    border = Image.new("RGBA", (302, 62), (0, 0, 0, 0))
    ImageDraw.Draw(border).rounded_rectangle([0, 0, 301, 61], radius=8,
                                             outline=LINE, width=1)
    img.paste(card, (10, 10), mask)
    img.paste(border, (10, 10), border)
    pytin = Image.open(os.path.join(ASSETS, "pytin.png")).resize((48, 48), Image.LANCZOS)
    img.paste(pytin, (18, 17), pytin)
    d = ImageDraw.Draw(img)
    d.text((74, 38), "Olá, user!", font=font("NotoSans-Bold.ttf", 20),
           fill=INK + (255,), anchor="ls")
    d.text((74, 56), "OvsbOS · kernel OvsbK · fvwm3",
           font=font("NotoSans-Regular.ttf", 11), fill=SUB + (255,), anchor="ls")
    img.convert("RGB").save(os.path.join(OUT, "kickoff-header.png"))
    print("kickoff-header.png 322x78")


def separator():
    img = menu_bg(322, 11)
    d = ImageDraw.Draw(img)
    d.line([(10, 5), (312, 5)], fill=LINE, width=1)
    img.convert("RGB").save(os.path.join(OUT, "kickoff-sep.png"))
    print("kickoff-sep.png 322x11")


def item(i, icon, name, desc, hover):
    if hover:
        img = vgrad(322, 46, BLUE_L, BLUE).convert("RGBA")
        gloss(img, 79, 15, 0.5)  # branco 31% -> 6%
        fg_name, fg_desc = WHITE, DESC_HOVER
    else:
        img = menu_bg(322, 46)
        fg_name, fg_desc = INK, DESC
    ic = Image.open(os.path.join(ICONS, icon))
    img.paste(ic, (18, 7), ic)
    d = ImageDraw.Draw(img)
    fit(d, name, font("NotoSans-Bold.ttf", 13), 252)
    fit(d, desc, font("NotoSans-Regular.ttf", 11), 252)
    d.text((60, 20), name, font=font("NotoSans-Bold.ttf", 13),
           fill=fg_name + (255,), anchor="ls")
    d.text((60, 36), desc, font=font("NotoSans-Regular.ttf", 11),
           fill=fg_desc + (255,), anchor="ls")
    tag = "-active" if hover else ""
    img.convert("RGB").save(os.path.join(OUT, "kickoff-item-%d%s.png" % (i, tag)))
    print("kickoff-item-%d%s.png 322x46" % (i, tag))


def footer(hover):
    if hover:
        img = vgrad(322, 40, BLUE_L, BLUE).convert("RGBA")
        gloss(img, 79, 15, 0.5)
        fg_name, fg_desc = WHITE, DESC_HOVER
    else:
        img = menu_bg(322, 40)
        fg_name, fg_desc = INK, DESC
    ic = Image.open(os.path.join(ICONS, "fechar-32.png")).resize((22, 22), Image.LANCZOS)
    img.paste(ic, (18, 9), ic)
    d = ImageDraw.Draw(img)
    d.text((50, 17), "Reiniciar o fvwm3", font=font("NotoSans-Bold.ttf", 13),
           fill=fg_name + (255,), anchor="ls")
    d.text((50, 32), "Recarrega o desktop", font=font("NotoSans-Regular.ttf", 11),
           fill=fg_desc + (255,), anchor="ls")
    tag = "-active" if hover else ""
    img.convert("RGB").save(os.path.join(OUT, "kickoff-footer%s.png" % tag))
    print("kickoff-footer%s.png 322x40" % tag)


def main():
    os.makedirs(OUT, exist_ok=True)
    dock_strip()
    menu_strip()
    header()
    separator()
    for i, (icon, name, desc) in enumerate(ITEMS, 1):
        item(i, icon, name, desc, hover=False)
        item(i, icon, name, desc, hover=True)
    footer(hover=False)
    footer(hover=True)
    print("total:", len(os.listdir(OUT)), "arquivos em", OUT)


if __name__ == "__main__":
    main()
