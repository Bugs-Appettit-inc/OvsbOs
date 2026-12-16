# WebKitGTK libs — ORRA (Lia)

Scripts de build das libs que faltam p/ o WebKitGTK 2.42.x (GTK3) + Surf.
Documentação completa: `docs/webkit-libs.md`.

## Rodar (nesta cópia, em ordem)

```
./00-mesa-pc.sh     # .pc egl/glesv2 + Mesa p/ o sysroot
./01-apk-libs.sh    # Alpine 3.21 -static/-dev
./01b-icu-data.sh   # icudt74l.dat (icu-data-full) -> libicudata.a com dados reais
./01c-icu-data-small.sh  # .dat aparado (4,6 MB) -> objeto p/ o wk-smoke-small
./02-xlibs.sh       # autotools: libtasn1, hyphen, libXi/Xrandr/Xcomposite/Xdamage
./03-meson-libs.sh  # meson: epoxy, atk, gdk-pixbuf, glib-networking, libsoup3
./03b-atspi.sh      # at-spi2-core 2.52.0 + dbus 1.14.10 da fonte (sem LTO)
./03c-cairo.sh      # rebuild cairo 1.18.4 com -Dglib=enabled (GObject)
./04-gtk.sh         # meson: GTK+ 3.24.43 (só X11)
./05-extra.sh       # openjpeg, woff2, enchant
./06-compat.sh      # injeta statx() no libgio-2.0.a + __glibcxx_assert_fail no libicui18n.a (rodar antes do 03 se o sysroot for refeito)
```

Ambiente: `env.sh` (toolchain musl + sysroot DESTA cópia). O cross-file
original (`xorg-build/musl-cross.ini`) aponta p/ a árvore principal e
NÃO pode ser usado aqui. Não dar push — o coordenador faz o merge.

Testes: `tests/wk-smoke.c`, `tests/wk-gtk.c`, `tests/wk-soup.c`
(regras WKTESTS no `userland/Makefile`; binários versionados em
`userland/build/`). Validação no QEMU: `python3 tests/dbg-wk.py`
(boota o desktop, roda os 3 testes, lê a saída via debugfs).
