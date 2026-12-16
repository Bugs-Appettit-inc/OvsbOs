# musl-cross-kit.ini - Cross file meson p/ esta copia (webkit-kit)

**Caminho do Código:** `tools/webkit-build/musl-cross-kit.ini` (host, meson)
**Linguagem:** INI do meson
**Depende de:** toolchain musl, sysroot desta copia, `xorg-build/pkg-config-static`
**É dependência de:** futuros builds meson de dependencias do WebKitGTK (ex.: GTK4, libsoup — trabalho da Lia, quando for integrado aqui)

## 📌 Responsabilidade
- Ser o cross file meson desta copia: mesmos compiladores e sysroot do [toolchain-musl.cmake](toolchain-musl.cmake.md), no formato que o meson entende.

## ⚙️ Detalhes de Implementação
- **Uso:** `meson setup --cross-file tools/webkit-build/musl-cross-kit.ini ...`
- **Diferenca p/ o `xorg-build/musl-cross.ini`:** aquele aponta p/ a arvore principal (`ovsbk-orra`); este aponta p/ ESTA copia (`ovsbk-orra-webkit-kit`). Nunca usar o original aqui — ele faria o build linkar libs da arvore principal.
- **Meson quebrado (resolvido 2026-12-08):** o `~/.local/bin/meson` falhava com `ModuleNotFoundError: No module named 'mesonbuild'` (o python do sistema tem `PYTHONNOUSERSITE=1`); reinstalado via pip (`meson 1.12.1`) e o [env.sh](env.sh.md) exporta o `PYTHONPATH` que faltava.

## 💡 Notas e Débitos Técnicos
- **Nao usado ainda:** nenhuma dependencia meson foi compilada com ele nesta leva — o WebKitGTK usa CMake. O arquivo existe p/ quando as libs da Lia (GTK4, libsoup3 — ambas meson) forem integradas.
