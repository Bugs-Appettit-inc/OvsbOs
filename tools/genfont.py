#!/usr/bin/env python3
"""genfont.py — gera userland/apps/font16.h: fonte bitmap proporcional
para os clientes X do ORRA (fm, imgview, web, vidplay).

Fonte: DejaVuSans.ttf (ja vendada no repo, userland/fonts/truetype/),
renderizada com PIL a 16 px e limiarizada p/ 1 bit. Cada glifo (ASCII
imprimivel 0x20..0x7E) vira ate 16 linhas de 16 bits + largura propria
(fonte proporcional — 'i' estreito, 'W' largo). Sem depender das
fontes core do servidor X (nenhum cliente X do ORRA usa XDrawString
ate hoje; a fonte do servidor pode nao resolver "fixed").

Uso: python3 tools/genfont.py
Saida: userland/apps/font16.h
"""
import os
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..")
TTF = os.path.join(ROOT, "userland", "fonts", "truetype", "DejaVuSans.ttf")
OUT = os.path.join(ROOT, "userland", "apps", "font16.h")
SIZE = 16
H = 16

font = ImageFont.truetype(TTF, SIZE)
widths = []
rows = []  # por glifo: 16 uint16_t (bit 15 = pixel x=0)
for code in range(0x20, 0x7F):
    ch = chr(code)
    # bbox do glifo (left, top, right, bottom) relativo a origem.
    l, t, r, b = font.getbbox(ch)
    w = r - l
    if w <= 0:
        w = 4  # espaco e cia: largura fixa, bitmap vazio
    if w > 16:
        w = 16
    widths.append(w)
    img = Image.new("L", (32, 32), 0)
    d = ImageDraw.Draw(img)
    d.text((8 - l, 8 - t), ch, font=font, fill=255)
    grow = []
    for y in range(H):
        bits = 0
        for x in range(16):
            if img.getpixel((8 + x, 8 + y)) >= 128:
                bits |= 1 << (15 - x)
        grow.append(bits)
    rows.append(grow)

with open(OUT, "w") as f:
    f.write("// Fonte bitmap 16 px (DejaVu Sans, gerada por tools/genfont.py).\n")
    f.write("// ASCII imprimivel 0x20..0x7E, proporcional: widths[c-0x20] e a\n")
    f.write("// largura do glifo; bits[c-0x20][y] tem 16 bits (bit 15 = x 0).\n")
    f.write("// 1 bit por pixel; 0 = transparente (fundo), 1 = cor do texto.\n")
    f.write("#ifndef ORRA_FONT16_H\n#define ORRA_FONT16_H\n\n")
    f.write("#define FONT16_H 16\n\n")
    f.write("static const unsigned char font16_widths[95] = {\n")
    for i in range(0, 95, 16):
        f.write("    " + ", ".join(str(w) for w in widths[i:i + 16]) + ",\n")
    f.write("};\n\n")
    f.write("static const unsigned short font16_bits[95][16] = {\n")
    for gi in range(95):
        f.write("    { " + ", ".join("0x%04x" % v for v in rows[gi]) + " },\n")
    f.write("};\n\n#endif\n")

print("fonte gerada:", OUT, "glifos:", len(widths),
      "larguras min/max:", min(widths), max(widths))
