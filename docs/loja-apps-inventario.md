# Loja de apps do OVSB — formato de pacote, repo no QEMU e inventário honesto

> Pesquisa, não implementação. Levantamento feito em 2026-12-13 lendo os
> arquivos de `~/workspace/ovsbk-orra/` (fontes, docs, harnesses, logs e
> prints). Nada aqui foi executado nem testado por esta pesquisa.
>
> **Regra de honestidade (ordem do Mateus): sem prova, é "não testado".**
> Um app só é "funciona" quando há evidência citada (log, print ou
> harness com veredito). Todo o resto é parcial, bloqueado ou não testado.
>
> Legenda de status:
> - ✅ **Funciona (provado)** — há evidência citada de funcionamento no QEMU.
> - ⚠️ **Parcial / contestado** — parte provada, parte não; ou prova antiga
>   contradita por regressão posterior.
> - 🔶 **Bloqueado** — porte pronto, mas travado num bug conhecido.
> - ❌ **Não provado** — existe binário, mas nunca abriu/funcionou de verdade.
> - ⏸️ **Não testado** — sem nenhuma evidência naquele sistema.

---

## 1. O formato de pacote `.orra` e o gerenciador `pkg`

### 1.1 O pacote `.orra`

Fonte: `userland/apps/pkg.c` (cabeçalho + extrator), `tools/mkpkg.py`,
`docs/userland/apps/pkg.c.md`, `docs/tools/mkpkg.py.md`.

- **Formato: tar ustar SEM compressão** (sem gzip — o ORRA ainda não tem
  gzip em userspace para descompactar na instalação; o `busybox tar -xzf`
  existe para outros formatos, mas o `pkg` não o usa).
- **Primeira entrada obrigatória: `PKGINFO`** (texto, `< 2048` bytes):
  ```
  name=<nome>
  version=<versão>
  desc=<descrição>
  ```
  `name=` e `version=` são obrigatórios; sem eles o install falha.
  Se a primeira entrada não for `PKGINFO`, o pacote é rejeitado.
- **Demais entradas: caminhos relativos a `/home`** (ex.: `bin/ola`,
  `share/ola.txt`). O instalador grava tudo sob `/home` (o initramfs é
  só-leitura; `/home` é o ext2 gravável do disco virtio-blk `/dev/vda`).
- **Modos:** o modo do tar é respeitado e aplicado com `chmod`; arquivos
  em `bin/` ou `sbin/` ganham **0755 forçados** mesmo que o tar venha 0644.
- **Segurança do extrator:** rejeita caminho absoluto e qualquer `..`
  (nunca escreve fora de `/home`); diretórios (`typeflag 5`) viram
  `mkdir`; links e outros tipos são **pulados** (conteúdo ignorado).
- **Limites do extrator:** no máximo **512 arquivos** por pacote; cada
  arquivo no máximo **256 MiB**; tar truncado ou tamanho inválido aborta.
- **Ferramenta de host:** `tools/mkpkg.py <dir> <nome> <versão> [desc] -o <saída.orra>`
  monta o `.orra` a partir de um diretório (primeira entrada `PKGINFO`,
  `mtime=0`, `uid=gid=0`, ordem ordenada) e imprime a linha do INDEX.
  Exemplo real (o pacote de exemplo do item 22):
  ```
  python3 tools/mkpkg.py build/repo-staging ola 1.0 "Programa de exemplo do gerenciador" -o build/repo/ola-1.0.orra
  ```

### 1.2 O gerenciador `pkg` (`userland/apps/pkg.c`, `/bin/pkg`, base 0x35A00000)

Comandos (todos provados no QEMU, ver §1.4):

| Comando | O que faz |
|---|---|
| `pkg install <nome\|url\|arquivo>` | Instala do repo (por nome, via INDEX), de URL `http://` direta, ou de arquivo local |
| `pkg remove <nome>` | Apaga exatamente os arquivos listados no banco e o registro |
| `pkg list` | Lista os pacotes instalados com versão (lê o banco por `readdir`) |
| `pkg search <texto>` | Busca por substring no nome, no INDEX do repo |
| `pkg files <nome>` | Lista os arquivos instalados de um pacote |
| `pkg repo [url]` | Mostra a URL do repo, ou troca e persiste |

Detalhes de funcionamento (lidos no fonte):

- **Onde instala:** `/home`. O `pkg` monta `/dev/vda` em `/home` sozinho
  se ainda não estiver montado (`EBUSY` = já montado, ok). Binários vão
  para `/home/bin` — o PATH do desktop (`xstart`/`init`/shell) inclui
  `/home/bin`, então o programa instalado roda pelo nome.
- **Banco de pacotes:** `/home/etc/pkgdb/<nome>` — `name=`/`version=` +
  um caminho instalado por linha. O `remove` apaga esses arquivos e
  tenta remover os diretórios-pai vazios (sem subir além de `/home`).
- **Cache:** downloads vão para `/home/.pkg-cache/` e são apagados após
  instalar.
- **Repo padrão:** `http://10.0.2.2:18081/repo/` (o gateway slirp do QEMU;
  ver §2). Troca com `pkg repo <url>` (persiste em
  `/home/etc/pkg-repo`) ou pela variável de ambiente `ORRA_REPO`
  (precedência: `ORRA_REPO` > `/home/etc/pkg-repo` > `/tmp/pkg-repo` >
  padrão). A URL ganha `/` no fim automaticamente.
- **Download:** `userland/apps/http_get.h` (o mesmo cliente do `curl`):
  HTTP/1.0 em streaming (sem carregar o corpo inteiro na memória),
  resolver DNS real (`dns_resolve.h`: DHCP-opção-6 UDP → TCP → 8.8.8.8),
  suporte a `http_proxy`/`HTTP_PROXY` (forma absoluta) com `no_proxy` e
  bypass automático para IP privado. **Só HTTP — `https://` é rejeitado.**
  Sem seguir redirect (3xx não é seguido) e sem chunked (HTTP/1.0 +
  `Content-Length` ou EOF). Timeout de `select()` tolera até 200 stalls
  seguidos (o `select` do ORRA mede timeout em iterações do escalonador,
  não em tempo real — ver PROGRESS.md, item 32).
- **Checagem de integridade:** só o **tamanho** do INDEX é conferido
  (`stat` do baixado vs. o tamanho da linha do INDEX). **Não há
  checksum/SHA, não há assinatura.**

### 1.3 O índice do repositório (`INDEX`)

- **Formato:** texto, uma linha por pacote, 4 campos separados por espaço:
  ```
  <nome> <versão> <arquivo> <tamanho-em-bytes>
  ```
  Exemplo real (única linha do `build/repo/INDEX` atual):
  ```
  ola 1.0 ola-1.0.orra 40960
  ```
- O `pkg` baixa `<repo>/INDEX` para o cache e faz `sscanf` de 4 campos;
  linhas malformadas são ignoradas silenciosamente.
- **O INDEX não descreve dependências.** Limitação honesta, registrada
  no fonte e na doc: **sem dependências transitivas** — instalar um
  pacote instala só ele. Também **não há `upgrade`** (reinstalar por cima
  é o caminho atual) e o `pkg list` some com o pacote se o banco sumir,
  sem aviso.
- **O que falta para uma loja de verdade (gap de formato, não de código
  ainda):** campo de dependências no INDEX (ou no PKGINFO), checksum
  (SHA-256) por pacote, e — quando houver TLS — HTTPS. Nada disso existe
  hoje; decidir o formato antes de publicar o repo, porque mudar o INDEX
  depois quebra os `pkg` já instalados.

### 1.4 O que foi provado do gerenciador (item 22)

Fonte: `userland/apps/pkgtest.c`, `tests/dbg-pkg.py`, PROGRESS.md
(item 22), `docs/item22-prova-gentoo.md`.

- **`pkgtest` 8/8 no QEMU** (`tests/dbg-pkg.py`, Boot A): (1) `curl`
  baixa o `.orra` do repo (40.960 bytes, HTTP 200); (2) `pkg install`
  do arquivo local; (3) `/home/bin/ola` roda e imprime
  `Ola do pacote ORRA!`; (4) arquivo de dados `/home/share/ola.txt`
  no lugar; (5) `pkg list` mostra `ola 1.0`; (6) `pkg install ola`
  pelo nome via INDEX; (7) `pkg remove ola` tira binário + dados e
  some da lista; (8) reinstala pelo nome, deixando instalado para o
  Boot B. Prova manual no st no mesmo boot: `pkg list` → `ola 1.0`,
  `ola` → saudação + conteúdo do `share/ola.txt`.
- **Persistência (Boot B):** após reboot, `pkg list` mostra `ola 1.0`
  e `/home/bin/ola` roda — o pacote sobrevive no disco ext2.
  Verificação no host por `debugfs`: `/bin/ola` 100755 (35.008 bytes),
  `/share/ola.txt`, `/etc/pkgdb/ola` corretos.
- **Revalidação:** regressão de 2026-12-10 registrou `pkgtest 8/8`
  de novo (o "FAIL ambiente" daquela tabela foi conflito de porta
  18081 + repo fora do ar por outro agente, não falha do `pkg`).
- **Status do item 22: `[~]` (não fechado).** O que falta é a prova do
  pacote **real** — baixar um binário de verdade da internet de verdade
  e rodar — que só dá no PC Gentoo (rede de verdade). Detalhes e
  comandos exatos em `docs/item22-prova-gentoo.md` (toybox 0.8.15 +
  3 pacotes Debian/Alpine; URLs verificadas no host em 2026-12-10:
  HTTP 200, sem redirect). A execução de binário do ext2 já foi provada
  no QEMU (busybox-static Debian rodando com rc=0, bateria
  `runtests5.sh`); o que falta provar no Gentoo é o **download** pela
  rede real. Sem isso, o item segue `[~]`.

---

## 2. Como o repositório de teste foi servido no QEMU (sandbox)

Fontes: `tests/dbg-pkg.py` (`build_repo()` + `http_server_repo()`),
`tests/dbg-pkg-proxy.py`, `tests/dbg-pkg-fwdsanity.py`, PROGRESS.md
(item 22), `docs/item22-prova-gentoo.md`.

### 2.1 O mecanismo que funciona (e é o único que funciona no sandbox)

- **Servidor HTTP no host, na porta 18081.** O harness
  (`tests/dbg-pkg.py`) sobe uma thread Python com `socket` puro em
  `0.0.0.0:18081`:
  - `/` serve uma página HTML de teste ("ORRA - pagina de teste",
    usada também pelo `nettest`/`appstest`/`web`);
  - `/repo/*` serve os arquivos de `build/repo/` (`INDEX` +
    `*.orra`), com `Content-Type: application/octet-stream` e
    `Content-Length` correto; 404 se o arquivo não existir.
- **O guest alcança o servidor pelo gateway slirp `10.0.2.2:18081`.**
  É exatamente a URL padrão do `pkg`
  (`http://10.0.2.2:18081/repo/`). Nada de DNS, nada de nome — IP
  literal do gateway.
- **O repo é montado na hora pelo harness** (`build_repo()`): copia
  `userland/build/ola-pkg` para `build/repo-staging/{bin,share}`,
  roda `tools/mkpkg.py` gerando `build/repo/ola-1.0.orra` e escreve
  `build/repo/INDEX` com a linha impressa pelo `mkpkg.py`.
- **Ordem importante no harness:** o `ext2test` roda ANTES do
  `pkgtest` — o `pkg` monta `/home` sozinho, e o `ext2test` falha se
  `/home` já estiver montado quando começa (o 1º mount dele espera 0).

### 2.2 O limite duro da rede do sandbox (provado, não chutado)

- **O guest só alcança o gateway `10.0.2.2`.** Qualquer outro
  `10.0.2.x` é inalcançável (o ARP para endereços que não são o
  gateway não é respondido). Prova: `tests/dbg-pkg-fwdsanity.py` —
  `curl http://10.0.2.100:18081/` falha enquanto
  `curl http://10.0.2.2:18081/` retorna 200.
- **Rota do proxy está morta (3 runs, `tests/dbg-pkg-proxy.py`):**
  sem guestfwd o TCP do guest para fora falha (direto `-111`, proxy
  `198.19.0.1:3128` inalcançável); guestfwd em `10.0.2.2:3128` é
  rejeitado pelo QEMU ("Conflicting/invalid host:port"); guestfwd em
  `10.0.2.100:3128` é aceito mas o guest não alcança `10.0.2.100`.
- **TCP externo até conecta, mas o middlebox devolve texto de política
  em vez do binário** — o `curl` nunca recebe o payload HTTP real
  (ver `tests/dbg-tcpext.py` / pcap do `tcpext`).
- **Conclusão para a loja: no sandbox do QEMU, a única validação
  possível é contra um servidor HTTP no host, alcançado via
  `10.0.2.2:<porta>`.** Um repo público na internet NÃO pode ser
  validado a partir do guest neste sandbox — nem direto, nem via proxy,
  nem via guestfwd. A validação de repo real é no PC Gentoo
  (tethering USB, rede de verdade), mesma rota da prova do item 22.

### 2.3 Como validar a loja no QEMU (receita pronta, derivada do harness)

1. No host, gerar os `.orra` com `tools/mkpkg.py` e o `INDEX`
   (uma linha por pacote) num diretório, ex. `build/repo/`.
2. Servir esse diretório em HTTP no host na porta 18081 (o próprio
   `http_server_repo()` de `tests/dbg-pkg.py` serve de molde — basta
   trocar o conteúdo de `build/repo/`; o servidor já serve `/repo/*`
   de lá). Qualquer porta serve, desde que o `pkg` aponte para
   `http://10.0.2.2:<porta>/repo/`.
3. No guest: `pkg repo http://10.0.2.2:18081/repo/` (ou deixar o
   padrão), `pkg search <nome>`, `pkg install <nome>`, rodar o app.
4. Para persistência: reboot e `pkg list` + rodar o app de novo
   (mesmo padrão do Boot B do `dbg-pkg.py`).
5. **Atenção:** o `pkg`/`curl` não seguem redirect e não fazem TLS —
   o servidor da loja tem que servir HTTP puro, sem redirect, com
   `Content-Length` (o `http_get.h` aceita EOF como fim, mas
   `Content-Length` é o caminho testado). E o INDEX tem que refletir o
   tamanho exato de cada `.orra`, senão o install aborta por
   "tamanho divergente".

### 2.4 Estado atual do diretório do repo

- `build/repo/` hoje tem **só o pacote de exemplo**: `INDEX`
  (1 linha: `ola 1.0 ola-1.0.orra 40960`) + `ola-1.0.orra` +
  `hello-1.0.orra` (**órfão**: existe no disco mas NÃO está no INDEX,
  então o `pkg` não o encontra por nome).
- Não existe ainda nenhum repo público `.orra`, nem site/loja — é o
  que este levantamento prepara.

---

## 3. Inventário honesto dos apps

### 3.1 Como ler a tabela

- **OVSB OS** = status neste sistema, com a evidência. **TipOS** = status
  no TipOS. **Não foi encontrada nenhuma prova de teste de qualquer
  app desta lista rodando no TipOS** em nenhum arquivo lido (a relação
  OVSB↔TipOS documentada é só técnica de kernel/escalonador — ver
  `docs/tipos-pr86-no-ovsb.md`, PR #86: MLFQ, arena, ELF dinâmico).
  Por isso a coluna TipOS é **⏸️ não testado em tudo**, sem exceção.
- **Versão "—"** = não registrada no fonte/binário lido (não inventada).
- Binários em `userland/build/` (tamanhos medidos em 2026-12-13).
  Nem tudo em `userland/build/` é app: ferramentas de teste
  (`pkgtest`, `appstest`, `toolstest`, `*test.elf`, `spdiag*`,
  `evtest`, `tmuxdiag`, `proctest` etc.) NÃO entram na tabela —
  estão listadas no §4.
- **Infraestrutura do desktop** (Xfbdev, fvwm3, st, D-Bus, settingsd)
  está na tabela porque é o que faz os apps rodarem — mas não é
  "app de loja": é sistema. Marcado como tal.

### 3.2 Tabela

| App | O que é | Versão | Tamanho (`build/`) | OVSB OS | TipOS | Evidência |
|---|---|---|---|---|---|---|
| **ola** | Programa de exemplo do pacote (payload do `ola-1.0.orra`) | 1.0 | 35.008 B (`ola-pkg`) | ✅ Funciona | ⏸️ Não testado | `pkgtest` 8/8 + persistência Boot B + `debugfs` no host (`/bin/ola`, `/share/ola.txt`, `/etc/pkgdb/ola`). Fonte `userland/pkg/ola.c`, doc `docs/userland/pkg/ola.c.md`. |
| **pkg** | Gerenciador de pacotes | — (item 22) | 74.344 B | ✅ Funciona | ⏸️ Não testado | `pkgtest` 8/8 (install local + por nome, list, remove, reinstall) + Boot B. Fonte `userland/apps/pkg.c`. Limites: sem deps, sem checksum/assinatura, sem upgrade, só HTTP. |
| **curl** | Download HTTP estilo curl | — (item 22) | 58.648 B | ✅ Funciona | ⏸️ Não testado | Passo 1 do `pkgtest` (baixa 40.960 B, HTTP 200) + `nettest`/`dnstest`. Sem HTTPS, sem redirect, sem chunked. Fonte `userland/apps/curl.c`. |
| **st** | Terminal X (suckless st) | **0.9.2** | 2.184.832 B | ✅ Funciona | ⏸️ Não testado | Terminal do desktop em todos os harnesses; digitação validada (ex.: `dbg-input.py`, `echo hi` no st). Fonte em `xorg-build/src/st-0.9.2/`. |
| **xterm** | (não é app) wrapper shell p/ o st | — | 937 B (script) | ⚠️ Parcial | ⏸️ Não testado | `userland/xterm`: script que traduz `xterm -title/-name/-e` p/ `st -t/-n/-e`. Não existe xterm de verdade (faltar ia `libXaw/libXmu/libXt`). Só serve ao `FvwmConsole`. Não listar como terminal. |
| **Xfbdev** | Servidor X real (infra) | **1.19.6** | 2.811.160 B | ✅ Funciona | ⏸️ Não testado | Sobe e fica rodando, desenha no fb, keymap XKB, `egl-test` OK (virgl, OpenGL ES 3.0). PROGRESS.md 2026-12-04. Não é app de loja. |
| **fvwm3** | Gerenciador de janelas + desktop estilo Toca (infra) | **1.1.1** | 3.419.528 B (+ módulos `FvwmButtons`/`FvwmConsole`/`FvwmIconMan`/`FvwmPager`/`FvwmScript`, 1–3 MB cada) | ✅ Funciona (com ressalva) | ⏸️ Não testado | Desktop sobe com wallpaper, dock/Kickoff, pager e menus — prints `build/fvwm3-acab6-final-screen.png`, `build/desktop-final.png`, serial `build/serial-fvwm3-acab6.log` ("desktop iniciado"). **Ressalva:** relatado como bloqueador da Fase 10 que o X para de aceitar clientes novos depois de ~7 (memória do projeto); não re-verificado nesta leitura — não declarar resolvido. |
| **fm** | Gerenciador de arquivos X | — (item 20) | 1.196.688 B | ✅ Funciona | ⏸️ Não testado | `tests/dbg-apps.py` Boot A: lista `/bin`, navega e volta; prints `prints/apps/-A-fm-*.png`. Fonte `userland/apps/fm.c`. |
| **imgview** | Visualizador/editor de imagens X (PNG, inverte/cinza/espelha, salva BMP) | — (item 20) | 1.258.928 B | ✅ Funciona | ⏸️ Não testado | `dbg-apps.py`: abre `/wallpaper.png`, inverte, salva em `/home/wallpaper-edit.bmp` conferido no host via `debugfs`; prints `prints/apps/-A-img-*.png`. Fonte `userland/apps/imgview.c`. |
| **vidplay** | Player de vídeo X (formato `.ovv` próprio) | — (item 20) | 1.194.504 B | ✅ Funciona | ⏸️ Não testado | `dbg-apps.py`: toca `/video/test.ovv` + `/video/test.wav`, frames mudam no fb e áudio no WAV do host; prints `prints/apps/-A-vid*.png`. Fonte `userland/apps/vidplay.c`. |
| **wavplay** | Player WAV (via audiod) | — (item 20/33) | 41.112 B | ✅ Funciona | ⏸️ Não testado | `dbg-apps.py`: toca melodia 44,1 kHz (resample p/ 48 kHz); prints `prints/apps/-A-wav*.png`. Ver ressalva de áudio em `audiod` abaixo. |
| **web** | Navegador de texto X (estilo w3m) | — (item 20) | 1.199.096 B | ✅ Funciona | ⏸️ Não testado | `dbg-apps.py`: busca `http://orra.test:18081/`, renderiza o texto e segue o link [1] p/ `/pagina2`; prints `prints/apps/-A-web*.png`. Fonte `userland/apps/web.c`. Não é o Surf. |
| **appstest** | (não é app) teste headless dos motores dos apps | — | 45.336 B | — | — | Ver §4. Os 5 checks (WAV/PNG/FS/WEB/VID) deram `APPSTEST PASS 5/5` na regressão de 2026-12-08 (`dbg-pkg.py` Boot A) — é a evidência de base dos motores de fm/imgview/vidplay/wavplay/web. |
| **audiod** | Daemon de áudio (mixer PCM, socket `/tmp/orra-audio`) | — (item 33) | 59.288 B | ⚠️ Parcial / contestado | ⏸️ Não testado | **Control-plane provado:** `AUDIOTEST PASS mix/vol/clientvol/mute` + `mixer` CTLs PASS (`dbg-audio.py`, 2026-12-07/08; WAV analisado por Goertzel no host). **Data-plane contestado:** revalidação de 2026-12-09 achou o mix como ruído sem tom e tons únicos fracos (causa não isolada — mixer vs. underrun sob TCG; follow-up: re-rodar no Gentoo com KVM). Não declarar áudio "ok" até revalidar. |
| **mixer** | Mixer de linha de comando p/ o audiod | — (item 33) | 29.728 B | ✅ Funciona | ⏸️ Não testado | `mixer` CTLs PASS + CLI no st (`volume=100`, `mute=0`) em `dbg-audio.py`. Fonte `userland/apps/mixer.c`. |
| **surf** | Navegador gráfico (WebKitGTK, GTK3, API 4.1) | **surf-orra 0.1 / WebKitGTK 2.46.6** | 215.870.688 B (não vai no initramfs; vai no disco ext2 `/home`) | ❌ Não provado (trava no launch) | ⏸️ Não testado | **Nunca abriu janela nem carregou site.** O binário executa (7 threads, ~166 MB RSS) mas nunca spawna o `WebKitWebProcess` — travado em `WTF::RunLoop::create → BinarySemaphore::wait()` (2º travamento caracterizado, 2026-12-10; Miro na 2ª leva). Antes disso: loader com streaming destravou o execve de binário > heap (bigexec 100 MiB PASS) e os symlinks `/usr/local/libexec/webkit2gtk-4.1/* → /home/webkit2gtk-4.1/*` já estão no `initramfs.rs` (o binário Release ignora `WEBKIT_EXEC_PATH`). Sem HTTPS (item 40 `[~]`, proxy barra TCP externo). Prints existentes mostram só o desktop/terminal com erro — nenhum mostra site carregado. Fonte `userland/surf/surf.c`; harness `tests/dbg-wk-surf.py`; disco via `debugfs` a partir de `xorg-build/webkit/stripped-disk/`. |
| **geany** | Editor gráfico leve (GTK3 + Scintilla) | **2.1.0** | 39.207.520 B (vai no initramfs, diferente do surf) | 🔶 Bloqueado (fix no working tree, sem boot provado) | ⏸️ Não testado | **Porte pronto e validado no host** (Xvfb :99: `geany --version` = `geany 2.1 (built on 2026-12-13 with GTK 3.24.43, GLib 2.80.5)`, janela aberta). **No QEMU não bootava:** kernel 98 → 141 MB, `.bss`/heap acima de 0x10000000 fora do mapa do `is_kernel_pd_index` (só PDs 64..127) → triple fault em `spawn_elf("/bin/init")` (`docs/geany-port.md`). **Novidade desde o doc:** o fix dos 3 pontos (1) `is_kernel_pd_index` até `PD(kernel_end-1)`, (2) `dyn_slot_alloc` pulando a imagem+heap, (3) `vaddr_ok` até `kernel_end` **já está aplicado no working tree** (`kernel/src/kernel/addrspace.rs`, `kernel/src/compat/linux/elf.rs` — diff não commitado) e o `build/kernel.elf` atual tem 141.383.592 B (tamanho do build com Geany). **Mas não há boot provado com o Geany após o fix** (não existe `build/geany-*-screen.png`; `build/serial-geany.log` é da bateria A/B sem Geany). Próximo passo: rodar `tests/dbg-geany.py`. VTE desligado por desenho (sem terminal embutido). |
| **gb / gbx** | Emulador Game Boy (Peanut-GB; `gb` = tela cheia no fb, `gbx` = janela X) | — (Peanut-GB, DMG) | `gb` 51.248 B, `gbx` 1.212.360 B | ✅ Funciona (ROM de teste) | ⏸️ Não testado | `tests/dbg-gbgx.py` v5 (2026-12-08): `gb` roda no fb com o rosto do `dmg-acid2.gb` (800x720) quando o display está livre; `gb` despacha p/ `gbx` quando o display está reivindicado pelo X (ioctl `FB_OWNER_QUERY`). Prints `prints/gbgx/`. Ressalva: validado com a ROM de teste `dmg-acid2.gb`; jogo completo (ex.: Tobu) não foi validado aqui. Fontes `userland/gameboy/gb.c`, `gbx.c`. |
| **bash** | Shell GNU (vendored, musl estático) | **5.2.37** | 1.210.368 B | ✅ Funciona (`-c`/`--version`) | ⏸️ Não testado | `toolstest` 39/39 (`dbg-tools.py`, 2026-12-07): `bash -c` e `--version` OK. O shell interativo do sistema continua sendo o shell próprio (`ovsb#`), não o bash. |
| **busybox** | Applets Unix + `sh` (ash) | **1.35.0** | 1.296.968 B | ✅ Funciona | ⏸️ Não testado | Validado 2026-12-03 (`busybox`, `echo`, `ls /`, `ls /bin`, `cat`, `pwd`, `uname -a`, `sh -c ...`, todos exit 0) e em uso contínuo desde então (53 symlinks em `/bin`). Fonte: binário pré-compilado, `docs/userland/busybox.md`. |
| **coreutils** | Comandos Unix single-binary (ls/echo/seq/id/df/cp/...) | **9.5** | 1.307.488 B | ✅ Funciona (checks do toolstest) | ⏸️ Não testado | `toolstest` 39/39 (2026-12-07). Ressalva: nem todos os flags exóticos foram testados; `df` sem args mostra `none` p/ `/`. |
| **nano** | Editor de texto de terminal | **8.4** | 674.704 B | ⚠️ Parcial (só `--version`) | ⏸️ Não testado | Só `--version` validado no harness (editor interativo não é testável pelo `toolstest`). Binário real, musl estático. |
| **git** | Controle de versão | **2.48.1** | 3.261.064 B | ⚠️ Parcial (local, sem rede) | ⏸️ Não testado | `init`/`add`/`commit`/`log`/`status`/`config` validados (`toolstest` 39/39). `clone`/`fetch`/`push` (rede) NÃO validados. |
| **tmux** | Multiplexador de terminal | **3.5a** | 1.150.048 B | ⚠️ Contestado — revalidar | ⏸️ Não testado | **2026-12-07:** `new-session -d`, `ls` e `kill-server` validados (`toolstest` 39/39); attach interativo (teclado no pane) NÃO validado. **2026-12-10:** regressão reproduziu hang do tmux **2×, determinístico (~1506 s e ~1508 s)**. As duas coisas estão registradas; o status atual é "revalidar antes de declarar". |
| **man** | Páginas de manual (vendored) | — | `userland/man/` | ⚠️ Parcial | ⏸️ Não testado | `man ls`/`git-add`/`fm` validados no `toolstest`. Só existem as páginas vendored em `man/` — não há man pages do sistema todo. |
| **settingsd** | Serviço de configurações D-Bus `org.orra.Settings` (infra) | — (item 31) | 60.848 B | ✅ Funciona | ⏸️ Não testado | `DBUSTEST PASS 23/23` (`dbg-dbus.py`, 2026-12-08) + settings persistidas no Boot B. Persistência em `$HOME/.orra-settings` ou `/home/etc/orra-settings`. Não é app de loja. |
| **display-settings** | Janela X de configuração do display (item 39) | — | 1.192.240 B | ⚠️ Parcial | ⏸️ Não testado | `displaytest` headless `PASS 8/8` + `dbg-resolution.py` **35/35 checks** (boots em 640x480, 1280x800 e 1920x1080). A janela em si só foi validada em fumaça no Xvfb do host (480x430, 7 modos, botões desenhados); o D-Bus Set em sessão logada ficou pendente do fix do login. |
| **display-set** | CLI de resolução (`--list`/`--get`/modo) | — (item 39) | 75.080 B | ✅ Funciona | ⏸️ Não testado | Coberto por `dbg-resolution.py` 35/35 (aplica o modo via `xstart`, grava a cópia de sistema, reinicia o desktop). |
| **notifyd / lockd / dbus-daemon / dbus-send** | Serviços D-Bus do desktop (infra) | — (item 31) | 60–74 KB cada | ✅ Funciona | ⏸️ Não testado | `DBUSTEST PASS 23/23`, notify popup PASS, lock/unlock PASS (`dbg-dbus.py`). Não são apps de loja. |
| **egl-test** | (não é app) teste EGL/GLES2 | — | 20.161.040 B | — | — | Ver §4. Triângulo virgl / OpenGL ES 3.0 PASS. |

### 3.3 Resumo por categoria

- **Prontos para a loja (com prova):** `ola` (exemplo), `pkg`, `curl`,
  `st`, `fm`, `imgview`, `vidplay`, `wavplay`, `web`, `gb`/`gbx`,
  `bash`, `busybox`, `coreutils`, `mixer`, `display-set`.
  São 15 itens com evidência de funcionamento no QEMU.
- **Parciais (entram com ressalva explícita):** `nano` (só `--version`),
  `git` (só local), `man` (só páginas vendored), `display-settings`
  (janela só em fumaça no host), `audiod` (control-plane ok,
  data-plane contestado), `tmux` (validado em 2026-12-07, hang
  reproduzido em 2026-12-10 — revalidar).
- **Bloqueado:** `geany` (fix no working tree, falta o boot de prova).
- **Não provado:** `surf` (nunca abriu janela/site; trava no launch do
  WebProcess).
- **TipOS: tudo ⏸️ não testado.** Nenhuma evidência de teste de qualquer
  app no TipOS foi encontrada nos arquivos lidos. A coluna só muda com
  prova real no TipOS — não com "deve funcionar porque o código é
  parecido".

---

## 4. O que NÃO é app (não entra na loja)

- **Ferramentas de teste** (não instalar, não listar): `pkgtest`,
  `appstest`, `toolstest`, `logintest`, `dbustest`, `audiotest`,
  `displaytest`, `ext2test`, `tmpfstest`, `nettest`, `dnstest`,
  `sndtest`, `usbtest`, `proctest`, `multitest`, `sectest`,
  `addrtest`, `forktest`, `exectest`, `memstress`, `sptest`,
  `spdiag2–8`, `evtest`, `evtest2`, `tmuxdiag`, `fbowner`,
  `cleanisotest`, `splashtest`, `egl-test`, `xinfo`, `xevtest`,
  `xkeypty`, `ximtest`, `xfocus`, `ptytest`, `ptyio`, `dyntest`,
  `dynhello`, `linuxtest`, `linux-hello`, `musljob`, `jobctl`,
  `killtest`, `segvtest`, `stattest`, `printargv`, `phdr-test`,
  `blktest`, `drm-test`, `epoll-test`, `socktest`, `inittest`,
  `hello`, `hello-pie`, `hog`, `temp`, `dltest`, `libdlplug.so`,
  `javatest`, `i915test`, `mkfs.ext2`, `vintrtest`, `xdm-server`
  (servidor), `xstart` (lançador do desktop), `xsession`, `xlogin`,
  `getty`, `login`, `passwd`, `su`, `sudo`, `who`, `lockd`,
  `notifyd`, `dbus-daemon`, `dbus-send`, `settingsd`, `audiod`
  (daemon — o app é o `mixer`/`wavplay`), `init`, `splash`.
  Vários só entram na ISO dev (`cfg(dev-tests)`); a ISO limpa não
  os embute.
- **`xterm`**: wrapper script para o `st`, não um app.
- **`hello-1.0.orra`** em `build/repo/`: pacote órfão, fora do INDEX.
- **Binários de sistema que são apps em outros sistemas mas aqui são
  infra**: `Xfbdev`, `fvwm3` (+ módulos), `st` (o terminal é sistema,
  mas pode ser listado como "Terminal" — decisão da coordenação).

---

## 5. Gaps e próximos passos (para a coordenação decidir)

1. **Formato do INDEX antes de publicar:** decidir se o INDEX ganha
   `dependências` e `sha256` agora (quebra compatível com o `pkg`
   atual — o `sscanf` de 4 campos ignora campos extras? Não: ele
   exige exatamente 4 campos e ignora a linha se não casar; mudar o
   formato exige mudar o `pkg.c` junto). Sem isso, a loja nasce sem
   deps e sem verificação além de tamanho.
2. **Empacotar os 15 prontos:** cada um precisa de um diretório de
   staging (`bin/<app>` + dados, ex.: `geany-data/`, fontes DejaVu do
   surf, `share/`) e de uma linha no INDEX. Atenção aos tamanhos:
   `surf` (206 MB) e `geany` (39 MB) estouram o que cabe no initramfs
   e o `.orra` é tar sem compressão — o `pkg` aceita arquivo de até
   256 MiB, mas baixar 206 MB por HTTP/1.0 sob TCG é lento; e o
   `surf` hoje nem funciona. Empacotar só o que tem prova.
3. **Validar a loja no QEMU** com a receita do §2.3 (servidor host em
   `10.0.2.2:18081`, `pkg install` por nome, reboot, `pkg list`).
   Estender o `tests/dbg-pkg.py` (ou um harness novo) para instalar
   N pacotes reais de uma vez, em vez de só o `ola`.
4. **Destravar o Geany:** o fix do kernel já está no working tree
   (não commitado); falta rodar `tests/dbg-geany.py` e, se passar,
   commitar o fix (kernel + espelho) antes de empacotar o Geany.
5. **Surf fora da loja até abrir janela:** não listar o Surf como
   "navegador" enquanto não houver print de site carregado. O
   trabalho em curso é do Miro (2ª leva, RunLoop) + item 40 (TLS).
6. **Revalidar `tmux` e `audiod`** antes de listá-los como
   "funciona": o hang do tmux e o data-plane do áudio foram
   contestados por regressões posteriores às provas originais.
7. **Coluna TipOS:** só muda com prova real no TipOS. Hoje é
   "não testado" em tudo — e deve continuar assim até alguém rodar
   cada app lá e registrar log/print.
8. **Item 22 segue `[~]`:** a loja não fecha o item 22 sozinha — a
   prova do pacote real no Gentoo (`docs/item22-prova-gentoo.md`)
   continua pendente.

---

## Apêndice — arquivos consultados

- Formato/`pkg`: `userland/apps/pkg.c`, `userland/apps/pkgtest.c`,
  `userland/apps/curl.c`, `userland/apps/http_get.h`,
  `userland/pkg/ola.c`, `tools/mkpkg.py`, `docs/userland/apps/pkg.c.md`,
  `docs/userland/pkg/ola.c.md`, `build/repo/INDEX`.
- Repo no QEMU: `tests/dbg-pkg.py`, `tests/dbg-pkg-proxy.py`,
  `tests/dbg-pkg-fwdsanity.py`, `docs/item22-prova-gentoo.md`,
  PROGRESS.md (item 22).
- Apps: `userland/apps/{fm,imgview,vidplay,wavplay,web,mixer,audiod,
  settingsd,display-settings}.c`, `userland/apps/appstest.c`,
  `userland/surf/surf.c`, `userland/gameboy/{gb,gbx}.c`,
  `userland/x11/term.c`, `userland/xterm`, `userland/Makefile`,
  `kernel/src/kernel/initramfs.rs` (entradas `/bin/*`, symlinks
  WebKit, entradas Geany), `docs/geany-port.md`,
  `docs/tipos-pr86-no-ovsb.md`, PROGRESS.md (itens 20, 22, 31, 32,
  33, 39, WebKitGTK/Surf, Geany), `tests/dbg-apps.py`,
  `tests/dbg-wk-surf.py`, `tests/dbg-geany.py`, `tests/dbg-gbgx.py`,
  `prints/apps/`, `prints/surf/`, `prints/2026-12-12-surf-i22/`,
  `prints/gbgx/`, `build/serial-apps.log`, `build/serial-geany.log`,
  `build/serial-wk-surf.log`, `build/fvwm3-acab6-final-screen.png`.
- Versões vendored: PROGRESS.md item 32 (coreutils 9.5, bash 5.2.37,
  nano 8.4, git 2.48.1, tmux 3.5a), `docs/userland/busybox.md`
  (BusyBox 1.35.0), `xorg-build/src/st-0.9.2/` (st 0.9.2),
  `xorg-build/src/fvwm3-1.1.1/` (fvwm3 1.1.1),
  `userland/fvwm3-config.txt`, `tools/webkit-build/build-webkit.sh`
  (WebKitGTK 2.46.6).
