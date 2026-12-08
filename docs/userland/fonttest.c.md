# fonttest.c - Diagnóstico das fontes core do X (Item 23)

**Caminho do Código:** `userland/fonttest.c`, binário `/bin/fonttest` (base `0x36400000`), diagnóstico manual — roda no `st` com o desktop no ar, ou no `Xsetup_0` se adicionado lá (hoje o `Xsetup_0` NÃO o executa)
**Linguagem:** C (musl estático, `-no-pie`, só libX11)
**Depende de:** libX11 (`XOpenDisplay`, `XGetFontPath`, `XListFonts`, `XLoadQueryFont`, `XSetFontPath`)
**É dependência de:** `xdm` (o greeter precisa de uma fonte core para desenhar a caixa de login)

## 📌 Responsabilidade

- Dizer o que o X realmente resolve em fontes core: imprime o font path (`XGetFontPath`), lista as fontes (`XListFonts`), testa `XLoadQueryFont` para vários nomes (`fixed`, aliases `9x15`/`10x20`, XLFDs completos) e tenta `XSetFontPath` para `/usr/share/fonts/X11/misc`. Também testa o VFS (`opendir`/`readdir` do diretório de fontes, `fopen` do `fonts.dir` e do `9x15.pcf.gz`).
- Saída sem buffer (`setvbuf` `_IONBF`): o fonttest roda no `Xsetup_0` e o serial é lido por polling — sem isso, se o programa travar/morrer no meio (ex.: no `XSetFontPath`), o que já foi impresso se perde no buffer do stdio.

## ⚙️ Detalhes de Implementação

- **Marcador:** todas as linhas começam com `FONTTEST: `.
- **Ordem dos testes:** VFS primeiro (diretório lista? `fonts.dir` lê? o `.pcf.gz` lê e tem header gzip `1f 8b`?), depois o display (font path, lista de fontes, `XLoadQueryFont` por nome, `XSetFontPath`).
- **Roda como root** (no `st` com o desktop no ar, ou no `Xsetup_0` se adicionado lá).

## 🔗 Interligações

- **Conexão com Userland:** o `Xsetup_0` (`userland/xdm-config/Xsetup_0`) o executa e redireciona a saída para o serial; o `xdm-config/Xresources` usa o resultado para escolher a fonte do greeter.
- **Conexão com Kernel:** o initramfs embute o binário como `/bin/fonttest` (`kernel/src/kernel/initramfs.rs`).

## 💡 Notas e Débitos Técnicos

- **Achado (2026-12-08):** o Xfbdev sobe com o font path só `built-ins` — o `-fp /usr/share/fonts/X11/misc` do `Xservers` não pega (o `SetDefaultFontPath` falha), `XSetFontPath` para o misc dá `BadAlloc`, e nem os XLFDs completos nem os aliases (`9x15`/`10x20`) resolvem; as mesmas fontes descomprimidas (`.pcf`) também não carregam — o problema NÃO é o `.gz`/zlib, e sim a inicialização do font path element no libXfont do X (a investigar: provavelmente o `FontFileReadDirectory`/`RegisterBitmapSource` no servidor). Por isso TODAS as fontes do greeter usam `fixed`, a única fonte core que resolve (built-in 6x13 do próprio X). O texto fica pequeno (6x13), mas legível; o logo + tema escuro dão a cara. Se o font path for corrigido no futuro, voltar para `10x20`/`9x15` no `Xresources`.
