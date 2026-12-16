# surf.c - Navegador grafico minimo p/ o ORRA (WebKitGTK / GTK3)

**Caminho do Código:** `userland/surf/surf.c`, binario `/bin/surf` (base `0x34E00000`)
**Linguagem:** C (compilado com o g++ musl, ver [Makefile](Makefile.md))
**Depende de:** WebKitGTK 2.46.6 (API `webkit2gtk-4.1`) + GTK 3.22+ — ambos AUSENTES no sysroot (libs da Lia, item 20); Mesa EGL/GLES2 (ja no sysroot, ver `xorg-build/sysroot`); config em `/etc/surf.conf` (ver [surf.conf](../surf.conf.md))
**É dependência de:** nada ainda (primeiro navegador grafico do ORRA; item 20/WebKitGTK)

## 📌 Responsabilidade
- Ser o navegador grafico do ORRA: uma janela GTK3 com barra de endereco e um `WebKitWebView` carregando a URL pedida. Estilo suckless surf 2.1 portado p/ GTK3 + `webkit2gtk-4.1` (o surf original e GTK3 + `webkit2gtk-4.0`).
- Sem dmenu (nao existe no ORRA): a barra de endereco e um `GtkEntry` embutido no topo da janela.
- Configuracao em runtime (`/etc/surf.conf`, formato `chave=valor`): `homepage`, `search_url` (modelo com `%s`), `zoom`. Sem o arquivo, valem os padroes (`http://info.cern.ch`, DuckDuckGo HTML, zoom 1.0).

## ⚙️ Detalhes de Implementação
- **Uso:** `surf [-c ARQUIVO] [url]` (sem url: pagina inicial). `-v`/`--version` imprime a versao, `-h`/`--help` lista uso + atalhos. Args ja parseados antes do `GtkApplication` (o `g_application_run` recebe so `argv[0]` p/ nao tratar a URL como arquivo a abrir).
- **Tratamento de URL (`normalize_uri`):** vazia/`about:home` → homepage; com esquema (`://`) passa direto; palavra solta ou texto com espaco → busca (`search_url`, pesquisa URL-escapada via `g_uri_escape_string`); resto ganha `http://`.
- **Atalhos:** `Ctrl+R` recarrega, `Ctrl+L` foca a barra de endereco, `Ctrl+Q` fecha, `Alt+Left`/`Alt+Right` voltar/avancar, `Alt+Home` pagina inicial, `F11` tela cheia, `Ctrl++`/`Ctrl+=`/`Ctrl+-` zoom, `Ctrl+0` zoom do config. O titulo da janela segue o `<title>` da pagina (`notify::title`); "Carregando... - Surf" enquanto carrega; ao fim do load a barra mostra a URI real (`load-changed`).
- **GTK4 (opt-in):** `make SURF_GTK4=1` compila contra `webkitgtk-6.0` + GTK4 (os 4 pontos de diferenca — includes, `gtk_window_set_child`/`gtk_box_append`/`gtk_scrolled_window_set_child`, `GDK_ALT_MASK` vs `GDK_MOD1_MASK` — estao sob `#ifdef SURF_GTK3`). O uso do WebKit e identico nas duas APIs.
- **Base:** `0x34E00000` (ver [Makefile](Makefile.md)) — a antiga `0x36400000` colidia com o xsession.

## 🔗 Interligações
- **Conexão com Kernel:** nenhuma direta — todo o I/O passa pelo WebKit (que usa a stack TCP/DNS real do ORRA via libsoup; o fix do TCP externo ja esta dentro).
- **Conexão com Userland:** usa o mesmo molde dos outros apps X (`gbx`/`web`): binario estatico musl, `-Ttext-segment`, `-u` p/ os simbolos fracos de pthread do Mesa. Entra no `make -C userland` pelo condicional SURFAPP do `userland/Makefile` (so quando `webkit2gtk-4.1.pc` existe no sysroot); entrada no menu Programs do fvwm (`userland/fvwm-config.txt`, `Test (x surf)` — so aparece quando o binario existir).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** so HTTP — o ORRA nao tem TLS ainda (o `curl` tambem e HTTP-only); `https://` vai falhar no load ate o TLS existir — e a busca padrao (DuckDuckGo HTML) redireciona p/ HTTPS. Sem abas, sem historico, sem downloads.
- **Nao compilado ainda (2026-12-08):** GTK3 + WebKitGTK nao existem no sysroot — o `make` falha com erro claro ate as libs da Lia entrarem. Sintaxe validada no host 2026-12-08 (`gcc -fsyntax-only -Wall`, zero warnings) nas duas APIs: GTK3 + `webkit2gtk-4.1` e, com `SURF_GTK4=1`, GTK4 + `webkitgtk-6.0`. Logica pura (config + `normalize_uri`) testada no host 2026-12-08 (`/tmp/surf-test.c`, 14 casos, OK).
- **Pendente p/ o fechamento:** ligar o WebKitGTK estatico (`JavaScriptCore/WebKit_LIBRARY_TYPE=STATIC`) — o loader do ORRA hoje so roda ET_EXEC estatico; e validar no desktop com `http://info.cern.ch` (primeiro render real).
