#!/usr/bin/env python3
"""Gera os 3 papéis de parede do OvsbOS em 1280x800 (tela do QEMU).

Fonte da geometria: ~/workspace/toca-desktop/src/fundo.c — base_aurora,
base_entardecer, base_grade e detalhe (estrelas, linhas da grade,
ruído) portados para numpy, avaliados por pixel (o C usa grade 4x4 +
bilinear; o resultado é o mesmo desenho, ver SPEC.md). A marca no
canto inferior direito (logo "O" 160 + "OvsbOS", com sombras) é a de
desenha_extras, sem a marca do Toca.

Saída (commitada, em userland/toca-assets/):
- wallpaper-aurora-800.png, wallpaper-entardecer-800.png,
  wallpaper-grade-800.png (1280x800, RGB)
- central/wallpaper-thumb-0.png, -1.png, -2.png (120x72, RGB)

Também copia entardecer/grade para build/ (caminhos do initramfs).
O build/wallpaper.png (papel padrão) NÃO é gerado aqui: é o desenho
do usuário (userland/wallpaper-bug.png), copiado à mão para build/.

Uso: python3 userland/toca-assets/gen-wallpapers.py
"""
import os

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = HERE
BUILD = os.path.join(os.path.dirname(ASSETS), "build")
FONTS = os.path.join(os.path.dirname(ASSETS), "fonts", "truetype")

W, H = 1280, 800


def font(bold, size):
    name = "NotoSans-Bold.ttf" if bold else "NotoSans-Regular.ttf"
    return ImageFont.truetype(os.path.join(FONTS, name), size)


def ovsb160():
    """Logo 'O' 160x160 (gerado por gen-toca-pngs.py — rodar ele antes)."""
    return Image.open(os.path.join(ASSETS, "icons", "ovsb-160.png")).convert("RGBA")


def hash32(x):
    """hash() de fundo.c, em uint32 (o overflow embrulha)."""
    x = np.asarray(x, dtype=np.uint32)
    x = x ^ (x >> np.uint32(16))
    x = x * np.uint32(0x7FEB352D)
    x = x ^ (x >> np.uint32(15))
    x = x * np.uint32(0x846CA68B)
    x = x ^ (x >> np.uint32(16))
    return x


def rgb_clip(r, g, b):
    return (np.clip(np.round(r), 0, 255).astype(np.uint8),
            np.clip(np.round(g), 0, 255).astype(np.uint8),
            np.clip(np.round(b), 0, 255).astype(np.uint8))


def base_aurora(xx, yy):
    Wf, Hf = float(W), float(H)
    t = yy / Hf
    r = 10 + 10 * t
    g = 24 + 40 * t
    b = 58 + 40 * t
    cores = np.array([[59, 227, 192], [74, 163, 255], [167, 123, 255]], dtype=float)
    for k in range(3):
        yc = Hf * (0.28 + 0.09 * k) + 46 * np.sin(xx * 0.0058 + k * 1.7) + 18 * np.sin(xx * 0.017 + k)
        d = (yy - yc) / (34.0 + 10 * k)
        i = np.exp(-d * d) * (0.45 + 0.35 * np.sin(xx * 0.0041 + k * 2.1))
        cortina = np.where(yy > yc, np.exp(-(yy - yc) / 140.0) * 1.2, 1.0)
        i = i * cortina
        r = r + cores[k][0] * i * 0.55
        g = g + cores[k][1] * i * 0.55
        b = b + cores[k][2] * i * 0.55
    dx = (xx - Wf * 0.78) / (Wf * 0.5)
    dy = (yy - Hf) / (Hf * 0.45)
    gl = np.exp(-(dx * dx + dy * dy) * 2.2)
    r = r + 120 * gl
    g = g + 60 * gl
    b = b + 10 * gl
    return rgb_clip(r, g, b)


def base_entardecer(xx, yy):
    Wf, Hf = float(W), float(H)
    t = yy / Hf
    u = t / 0.62
    r = np.where(t < 0.62, 40 + (230 - 40) * u * u, 255.0)
    g = np.where(t < 0.62, 26 + (110 - 26) * u * u, 160.0)
    b = np.where(t < 0.62, 80 + (120 - 80) * u, 90.0)
    sx, sy = Wf * 0.68, Hf * 0.60
    d = np.sqrt((xx - sx) ** 2 + (yy - sy) ** 2)
    sol = d < 62
    r = np.where(sol, 255.0, r)
    g = np.where(sol, 226.0, g)
    b = np.where(sol, 150.0, b)
    gl = np.exp(-(d - 62) / 120.0)
    r = np.where(sol, r, r + 60 * gl)
    g = np.where(sol, g, g + 50 * gl)
    b = np.where(sol, b, b + 20 * gl)
    m1 = Hf * 0.66 + 30 * np.sin(xx * 0.006) + 14 * np.sin(xx * 0.021 + 1)
    m2 = Hf * 0.75 + 36 * np.sin(xx * 0.0045 + 2) + 10 * np.sin(xx * 0.03)
    r = np.where(yy > m1, 92 - (yy - m1) * 0.05, r)
    g = np.where(yy > m1, 50.0, g)
    b = np.where(yy > m1, 104.0, b)
    r = np.where(yy > m2, 46.0, r)
    g = np.where(yy > m2, 28.0, g)
    b = np.where(yy > m2, 68 - (yy - m2) * 0.04, b)
    return rgb_clip(r, g, b)


def base_grade(xx, yy):
    Hf = float(H)
    Wf = float(W)
    d1x = (xx - Wf * 0.3) / 300.0
    d1y = (yy - Hf * 0.35) / 260.0
    d2x = (xx - Wf * 0.78) / 260.0
    d2y = (yy - Hf * 0.72) / 220.0
    g1 = np.exp(-(d1x * d1x + d1y * d1y))
    g2 = np.exp(-(d2x * d2x + d2y * d2y))
    r = 13 + 8 * yy / Hf + 30 * g1 + 110 * g2
    g = 20 + 14 * yy / Hf + 80 * g1 + 55 * g2
    b = 34 + 24 * yy / Hf + 150 * g1 + 10 * g2
    return rgb_clip(r, g, b)


def detalhe(xx, yy, papel, r, g, b):
    """detalhe() de fundo.c: ruído de 1 nível + estrelas (aurora) +
    linhas da grade (grade)."""
    h = hash32(xx.astype(np.uint32) * np.uint32(7919) + yy.astype(np.uint32) * np.uint32(104729))
    n = ((h >> np.uint32(8)) & np.uint32(3)).astype(np.int32) - 1
    r = r.astype(np.int32) + n
    g = g.astype(np.int32) + n
    b = b.astype(np.int32) + n
    if papel == 0:
        estrela = (yy < H * 0.55) & ((h & np.uint32(1023)) == 0)
        e = (90 + ((h >> np.uint32(24)) % np.uint32(120))).astype(np.int32)
        r = np.where(estrela, r + e, r)
        g = np.where(estrela, g + e, g)
        b = np.where(estrela, b + e, b)
    if papel == 2:
        linha = (xx % 32 == 0) | (yy % 32 == 0)
        k = 10 + (b - 34) // 3
        r = np.where(linha, r + k // 2, r)
        g = np.where(linha, g + k * 4 // 5, g)
        b = np.where(linha, b + k, b)
        cruz = (xx % 32 == 0) & (yy % 32 == 0)
        r = np.where(cruz, r + 60, r)
        g = np.where(cruz, g + 80, g)
        b = np.where(cruz, b + 90, b)
    return (np.clip(r, 0, 255).astype(np.uint8),
            np.clip(g, 0, 255).astype(np.uint8),
            np.clip(b, 0, 255).astype(np.uint8))


def marca(img):
    """Marca do OvsbOS no canto inferior direito (desenha_extras):
    logo 'O' 160 + "OvsbOS", com sombras."""
    mx, my = W - 196, H - 40 - 206
    # sombra elíptica embaixo do logo
    s = Image.new("RGBA", img.size, (0, 0, 0, 0))
    ImageDraw.Draw(s).ellipse((mx + 30, my + 140, mx + 140, my + 156), fill=(0, 0, 0, 70))
    s = s.filter(ImageFilter.GaussianBlur(9))
    img.alpha_composite(s)
    img.alpha_composite(ovsb160(), (mx, my))
    d = ImageDraw.Draw(img)
    f_grande = font(True, 30)
    lw = round(f_grande.getlength("OvsbOS"))
    # sombra (+1,+1, preto 0x80) + texto
    d.text((mx - lw - 10 + 1, my + 128 + 1), "OvsbOS", font=f_grande,
           fill=(0, 0, 0, 128), anchor="ls")
    d.text((mx - lw - 10, my + 128), "OvsbOS", font=f_grande,
           fill=(255, 255, 255, 0xF0), anchor="ls")


def main():
    xx, yy = np.meshgrid(np.arange(W, dtype=float), np.arange(H, dtype=float))
    bases = [base_aurora, base_entardecer, base_grade]
    nomes = ["aurora", "entardecer", "grade"]
    for papel, (base, nome) in enumerate(zip(bases, nomes)):
        r, g, b = base(xx, yy)
        r, g, b = detalhe(xx.astype(np.int32), yy.astype(np.int32), papel, r, g, b)
        arr = np.dstack([r, g, b])
        img = Image.fromarray(arr, "RGB").convert("RGBA")
        marca(img)
        img = img.convert("RGB")
        img.save(os.path.join(ASSETS, "wallpaper-%s-800.png" % nome))
        img.resize((120, 72), Image.LANCZOS).save(
            os.path.join(ASSETS, "central", "wallpaper-thumb-%d.png" % papel))
        print("wallpaper", nome, "ok")
    # cópias para o build/ (caminhos do initramfs). O build/wallpaper.png
    # (papel padrão) NÃO vem daqui: é o desenho do usuário.
    import shutil
    shutil.copy(os.path.join(ASSETS, "wallpaper-entardecer-800.png"),
                os.path.join(BUILD, "wallpaper-entardecer.png"))
    shutil.copy(os.path.join(ASSETS, "wallpaper-grade-800.png"),
                os.path.join(BUILD, "wallpaper-grade.png"))
    print("build/ atualizado")


if __name__ == "__main__":
    main()
