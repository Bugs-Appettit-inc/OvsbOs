# integrate-libs.sh - Cola do build de integracao WebKitGTK/Surf

**Caminho do Código:** `tools/webkit-build/integrate-libs.sh` (host, bash — o env.sh usa `${BASH_SOURCE[0]}`)
**Linguagem:** shell (pkg-config do sysroot)
**Depende de:** [env.sh](env.sh.md) (PKG_CONFIG_LIBDIR restrito ao sysroot desta copia), `xorg-build/pkg-config-static`
**É dependência de:** [build-webkit.sh](build-webkit.sh.md) (rodar antes do configure gtk3)

## 📌 Responsabilidade
- Dizer se as libs da Lia ja estao no sysroot desta copia e se o `build-webkit.sh configure` (modo gtk3, API 4.1) pode rodar — sem tentar o configure e sem adivinhar: cada lib e checada pelo `.pc` no sysroot, com a versao minima do `Source/cmake/OptionsGTK.cmake` do WebKitGTK 2.46.6.

## ⚙️ Detalhes de Implementação
- **Uso:** `tools/webkit-build/integrate-libs.sh [--strict]` (a partir da raiz do repo). Sem arg: relata e sai 0 (tudo OK) ou 1 (faltam libs). `--strict` exige tambem o diretorio `userland/webkit-libs/` (a entrega da Lia) presente.
- **Lista checada:** entrega da Lia — `gtk+-3.0` (>= 3.22, Lia 3.24.43), `libsoup-3.0` (>= 3.0, Lia 3.4.4), `icu-uc`/`icu-i18n` (>= 61.2, Lia 74.2), `libjpeg`, `libwebpdemux`, `sqlite3`, `libgcrypt` (>= 1.7), `libtasn1`, `epoxy` (>= 1.5.4), `atk`, `atspi-2` (>= 2.5.3), `gdk-pixbuf-2.0` — e a base ja presente: `glib-2.0`, `cairo`, `pango`, `harfbuzz`, `libxml-2.0`, `libpng`, `freetype2`, `fontconfig`, `libdrm`, `egl`, `glesv2`. Saida `[OK]`/`[VELHA]`/`[FALTA]` com a versao encontrada.
- **Regra de honestidade:** antes do merge o script sai 1 com a tabela de gaps — esse e o resultado esperado, nao erro do script.

## 💡 Notas e Débitos Técnicos
- **Validado 2026-12-08 (pre-merge):** 13/13 libs da Lia `[FALTA]`, 11/11 da base `[OK]`, `userland/webkit-libs/` ausente, exit 1. O freetype2 reporta versao `26.1.20` no `.pc` (versao libtool, nao a release 2.13.2) — por isso a nota no script explica a diferenca.
- **Depois do merge:** rodar o script de novo; com tudo `[OK]`, o proximo passo e `tools/webkit-build/build-webkit.sh configure`.
