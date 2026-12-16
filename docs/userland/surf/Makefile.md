# Makefile - Build do Surf p/ o ORRA

**Caminho do Código:** `userland/surf/Makefile`
**Linguagem:** Make (invoca o g++ musl + pkg-config estatico do sysroot)
**Depende de:** [surf.c](surf.c.md), `tools/webkit-build/env.sh` (caminhos), WebKitGTK + GTK3 no sysroot (libs da Lia, item 20)
**É dependência de:** `userland/Makefile` (condicional SURFAPP delega p/ ca com `$(MAKE) -C surf`)

## 📌 Responsabilidade
- Compilar o [surf.c](surf.c.md) num binario estatico musl (`userland/build/surf`, base `0x34E00000`) e falhar com erro claro enquanto GTK3/WebKitGTK nao existirem no sysroot (alvo `check`).

## ⚙️ Detalhes de Implementação
- **Uso:** `make [-C userland/surf] [SURF_GTK4=1]`. Padrao: GTK3 + `webkit2gtk-4.1` (`-DSURF_GTK3`) — o caminho da Lia. `SURF_GTK4=1` troca os pacotes p/ `webkitgtk-6.0 gtk4` e tira o define.
- **Flags:** mesmo molde dos apps X (`gbx`/`web`): `-static -no-pie -Os -fno-stack-protector -fno-pie`, `-Wl,-Ttext-segment=0x34E00000`, `--build-id=sha1`, `-u` p/ os simbolos fracos de pthread do Mesa. O link usa `--start-group/--end-group` ao redor do `--libs` do pkg-config (deps circulares do WebKit estatico).
- **Base `0x34E00000`:** a antiga `0x36400000` colidia com o xsession (ver `userland/Makefile`, SESSAPPS). Slot livre na grade de 2 MB (lockd `0x34C00000`, FvwmPager `0x35000000`), com 178 MB ate o teto do loader (`0x40000000`, ver `kernel/src/compat/linux/elf.rs`) p/ o binario estatico do WebKit (ordem de 100 MB+). Cada processo tem seu address space, entao a base so precisa caber no espaco do proprio processo.

## 💡 Notas e Débitos Técnicos
- **Chamado pelo `userland/Makefile` (2026-12-08):** condicional SURFAPP — so quando `webkit2gtk-4.1.pc` existe no sysroot; sem as libs o `make -C userland` pula o surf com aviso e nao quebra (mesmo padrao do egl-test/XCLIENTS).
