# env.sh - Ambiente de build do WebKitGTK/Surf p/ o ORRA

**Caminho do Código:** `tools/webkit-build/env.sh` (host, sh)
**Linguagem:** shell (p/ `source`, nao p/ executar)
**Depende de:** toolchain musl, `~/.local/bin` (ninja, meson), `~/.cargo/bin` (rustc, p/ o kernel)
**É dependência de:** [build-webkit.sh](build-webkit.sh.md) (faz `source` dele)

## 📌 Responsabilidade
- Montar o ambiente de build desta copia: `PATH` com toolchain musl + ninja/meson + cargo, `PYTHONPATH` p/ o meson do pip, `PKG_CONFIG_LIBDIR`/`PKG_CONFIG_SYSROOT_DIR` restritos ao sysroot desta copia, `PKG_CONFIG` apontando p/ o wrapper estatico.

## ⚙️ Detalhes de Implementação
- **Uso:** `. tools/webkit-build/env.sh` (a partir da raiz do repo). Resolve o `KIT_ROOT` via `BASH_SOURCE` — funciona quando feito `source` (o `$0` de um script dado `source` e o shell, nao o arquivo).
- **`PYTHONPATH`:** o python do sistema tem `PYTHONNOUSERSITE=1` — sem isto o meson (instalado via `pip --user`) nao acha o modulo `mesonbuild` e falha com `ModuleNotFoundError`.
- **`PKG_CONFIG_SYSROOT_DIR`:** obrigatorio — os `.pc` do sysroot usam `prefix=/usr` e sem a reescrita o pkg-config devolveria `-I/usr/include/...` do host.

## 💡 Notas e Débitos Técnicos
- **Validado 2026-12-08:** com este env, um programa de teste musl estatico linka glib + cairo + pango + pangocairo do sysroot desta copia (ver rascunho do PROGRESS.md).
