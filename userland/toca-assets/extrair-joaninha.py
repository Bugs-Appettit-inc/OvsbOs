#!/usr/bin/env python3
"""Extrai a joaninha do desenho do Mateus, tirando o branco de FORA.

Entrada: o JPG original (traco preto sobre papel branco).
Saida:  userland/toca-assets/joaninha.png  (RGBA, fundo transparente)

Metodo: flood-fill a partir das bordas sobre pixels quase-brancos
(lum > 235) — so o branco de fora some; o branco de DENTRO da
joaninha continua opaco (o desenho continua branco por dentro,
com o traco preto). Borda com rampa de alfa p/ nao ficar serrilhada.
"""
import sys
from collections import deque

import numpy as np
from PIL import Image

SRC = "/home/hatch/workspace/user/files/Screenshot_2026-12-13-08-55-17-303_jp.ne.ibis.ibispaintx.app-edit_3_nh23.jpg"
DST = "/home/hatch/workspace/ovsbk-orra/userland/toca-assets/joaninha.png"


def main():
    im = Image.open(SRC).convert("RGB")
    a = np.asarray(im).astype(np.int32)  # int16 estoura: 255*299 > 32767
    lum = (a[:, :, 0] * 299 + a[:, :, 1] * 587 + a[:, :, 2] * 114) // 1000
    h, w = lum.shape
    white = lum > 235

    # flood-fill do branco exterior (4-vizinhanca) a partir das bordas
    ext = np.zeros((h, w), dtype=bool)
    dq = deque()
    for x in range(w):
        for y in (0, h - 1):
            if white[y, x] and not ext[y, x]:
                ext[y, x] = True
                dq.append((y, x))
    for y in range(h):
        for x in (0, w - 1):
            if white[y, x] and not ext[y, x]:
                ext[y, x] = True
                dq.append((y, x))
    while dq:
        y, x = dq.popleft()
        for ny, nx in ((y - 1, x), (y + 1, x), (y, x - 1), (y, x + 1)):
            if 0 <= ny < h and 0 <= nx < w and white[ny, nx] and not ext[ny, nx]:
                ext[ny, nx] = True
                dq.append((ny, nx))

    # alfa: exterior -> 0; interior branco -> 255; cinza de borda -> rampa
    alpha = np.full((h, w), 255, dtype=np.float32)
    alpha[ext] = 0
    mid = (~ext) & (lum >= 200) & (lum < 235)
    alpha[mid] = (235 - lum[mid]) / 35.0 * 255.0
    alpha = np.clip(alpha, 0, 255).astype(np.uint8)

    # recorta p/ a caixa do desenho + 4 px de folga
    ys, xs = np.where(alpha > 0)
    y0, y1 = max(0, ys.min() - 4), min(h, ys.max() + 5)
    x0, x1 = max(0, xs.min() - 4), min(w, xs.max() + 5)
    rgb = np.asarray(im)[y0:y1, x0:x1]
    al = alpha[y0:y1, x0:x1]
    out = np.dstack([rgb, al]).astype(np.uint8)
    Image.fromarray(out, "RGBA").save(DST)
    print(f"joaninha: {SRC.split('/')[-1]} {w}x{h} -> crop {x1-x0}x{y1-y0} -> {DST}")
    print(f"branco exterior removido: {ext.mean()*100:.1f}% dos pixels; alfa>0: {(al>0).mean()*100:.1f}% do crop")

    # previews: sobre azul escuro (painel) e sobre branco (cartao do Kickoff)
    for nome, fundo in (("escuro", (30, 38, 54)), ("claro", (255, 255, 255))):
        bg = Image.new("RGB", (x1 - x0, y1 - y0), fundo)
        bg.paste(Image.fromarray(out, "RGBA"), (0, 0), Image.fromarray(out, "RGBA"))
        bg.save(f"/tmp/joaninha-prev-{nome}.png")
    print("previews: /tmp/joaninha-prev-escuro.png /tmp/joaninha-prev-claro.png")


if __name__ == "__main__":
    main()
