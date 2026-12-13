# Minecraft 1.7.10 no OvsbOS-ORRA — investigação

- **Data:** 2026-12-12
- **Escopo:** só pesquisa — nada foi alterado em código, nada commitado, nada buildado, nada baixado.
- **Pergunta do usuário:** dá pra rodar o Minecraft 1.7.10 no OVSB usando o Java (HotSpot) do TipOS? E no hardware real (PC gabicnt-2, i3-3220), é melhor usar a placa integrada HD 2500 do que a GT 610?

## Resposta curta

**Dá, em tese — mas não direto, e não rápido.** O caminho existe e já foi andado por outros projetos (gl4es roda Minecraft em Raspberry Pi e Android), mas no OVSB faltam várias peças antes, e a maior delas não é o gráfico: é o Java em si. O HotSpot é um programa dinâmico, pesado em syscalls, que o OvsbK nunca rodou. O primeiro teste é `java -version` + Hello World — sem isso, nada de Minecraft.

**E sim, a integrada HD 2500 é melhor pro OVSB do que a GT 610.** O motivo está na seção 6.

**Sobre o Minecraft em si:** é jogo comercial. Este relatório não baixa o jogo e não inclui os arquivos dele — o usuário precisa ter a conta e os arquivos dele (o launcher oficial baixa tudo com a conta).

---

## 1. O que o Minecraft 1.7.10 precisa

| Coisa | O que a 1.7.10 usa |
|---|---|
| Java | Oficial: Java 6. Na prática: **Java 7 ou 8** (o launcher moderno usa Java 8 para 1.7–1.16.5) |
| LWJGL | **2.9.1** (não 2.9.3): `lwjgl-2.9.1.jar`, `lwjgl_util-2.9.1.jar`, `lwjgl-platform-2.9.1-natives-linux` |
| OpenGL | Pipeline fixo **GL 1.3/1.5**, e usa FBOs quando GL 3.0 (ou a extensão) existe. Na prática qualquer GPU com OpenGL 2.0+ roda |
| Som | OpenAL, via Paulscode SoundSystem + OpenAL do LWJGL (o binário empacotado é OpenAL Soft) |
| Launcher | `1.7.10.jar` (main `net.minecraft.client.main.Main`), ~30 jars de libs (netty, guava, gson, authlib, log4j 2.0-beta9, jinput 2.0.5…), `assets/indexes/1.7.10.json` + objetos, e as **natives extraídas** num diretório passado em `java.library.path` |

**LWJGL 2.9.x roda com OpenGL ES? Não, no uso do Minecraft.** O `Display.create()` padrão sempre cria um contexto OpenGL de desktop (GLX + `libGL.so`). Existe um pacote `org.lwjgl.opengles` experimental, mas o jogo não usa. Saídas: gl4es (seção 4) ou trocar o LWJGL pelo mod `lwjgl3ify` (porta a 1.7.10 para LWJGL 3 + Java 17+ — mais invasivo).

Fontes: https://minecraft.wiki/w/Java_Edition_1.7.10 · https://github.com/MultiMC/Launcher/issues/1742 · https://forgejo.sukonbu.party/GTNewHorizons/lwjgl3ify

---

## 2. O Java (HotSpot) do TipOS no OVSB

### O que o TipOS tem

- O roadmap do Toca lista a JVM como ideia futura: "Integração com a JVM (HotSpot) que está sendo portada para o TipOS" (`~/workspace/toca-desktop/ROADMAP.md`).
- No repo público `TipGroup-inc/TipOS-staging` (branch `main`, commit `b0688b0`), **não há menção a Java, HotSpot ou JVM no README nem na raiz** — a árvore tem `OvsbK/`, `src/userland/`, `userland-tipos/`, `docs/`, `tools/`, `website/`. A busca de código do GitHub exige login, então não dá para afirmar que não existe nada em nenhum arquivo/commit — só que não está visível no README/raiz.
- **O que fazer:** perguntar ao pessoal do TipOS onde está o port (branch? outro repo? binário?) e o que ele precisou do kernel. Sem ver o port, não dá para afirmar que "é só copiar".

### O que o HotSpot precisa do kernel/libc

A partir do `os_linux.cpp` do OpenJDK:

- `mmap`/`munmap`/`mprotect` — o heap é reservado com `mmap` (gigabytes virtuais) e páginas de guarda de stack;
- threads NPTL (`pthread`, `clone`, `futex`, `gettid`, TLS/FS.base);
- **sinais** — `SIGSEGV`/`SIGBUS` para null-check e stack overflow, sinais de suspend/resume, `sigaction`/`sigreturn`;
- `/proc` (contagem de CPUs — sem `/proc` ele assume 1 CPU e elide locks), `sysinfo`, `clock_gettime`, `nanosleep`;
- FPU/SSE — no x86-64 o HotSpot assume SSE2 como baseline e usa SSE/AVX quando detecta.

### OpenJDK 8 no musl

- **Não existe OpenJDK 8 musl oficial.** A JEP 386 (port Alpine/musl) entrou no JDK 16; o backport para o `jdk8u` foi proposto em 2022 e não foi aceito upstream.
- **Mas existem binários JDK 8 musl de vendors:** Alpine empacota `openjdk8`; **Eclipse Temurin 8 tem build Alpine** (`OpenJDK8U-jre_x64_alpine-linux_hotspot_8u512b09.tar.gz`); Azul Zulu 8 Alpine também. Ou seja: dá para pegar um JRE 8 musl pronto sem compilar — desde que o kernel satisfaça o HotSpot.
- Nenhum registro encontrado de HotSpot rodando sobre kernel hobby/Rust. O ponto de atenção: o HotSpot é um programa **dinâmico** (`java` → `libjvm.so` → `libjava.so`, `libawt`, `libjawt`, via `ld.so` + `dlopen`), com dezenas de threads e `mmap` de gigabytes virtuais — ordens de magnitude mais exigente que os binários musl estáticos que o OvsbK já roda.

### O que já existe no OvsbK e o que falta (verificado no código)

| Precisa | Estado no OvsbK atual (branch `roadmap/fase1-addrspace`) |
|---|---|
| Threads (`clone` CLONE_VM, `pthread_create`) | **EXISTE** — `do_clone_thread` em `kernel/src/compat/linux/syscalls.rs`, com o fix da ABI r10/r8 |
| Espaço de memória por processo (CR3 por processo) | **EXISTE** — Fase 1, `kernel/src/kernel/addrspace.rs` |
| `mmap` anônimo grande (heap de 1 GB) | **FALTA — bloqueador nº 1.** A arena anônima por processo tem **48 MB** (`USER_ARENA_SIZE`, `addrspace.rs:105`); todo `mmap` anônimo passa por `anon::alloc` e acima de 48 MB dá `ENOMEM`. É exatamente o que o TipOS mudou ("aumentar a arena pra caber o GB e o heap do Java") |
| `munmap` parcial | **FALTA** — `do_munmap` ignora o `len` e libera o bloco inteiro (`docs/kernel-toca-check.md`) |
| FPU/SSE por processo | **FALTA** — a troca de contexto só salva GPRs, sem XMM (`docs/kernel-toca-check.md`) |
| Binário dinâmico (ET_DYN / `ld-musl`) | **QUEBRADO** — o `dynhello`/`ld-musl` gira em userspace sem fazer syscalls (relocação incompleta). O `java` dinâmico precisa do loader funcionando |
| `reboot(2)` | Existe |
| `/proc`, `clock_gettime`, `futex` | Existem (o X e o WebKit já usam) — sinais precisam de conferência caso a caso |

---

## 3. As natives do LWJGL 2.9.1 (o outro lado do Java)

Arquivos em `native/linux/`: `liblwjgl64.so` (OpenGL, janela, input), `libopenal64.so` (áudio) e `libjinput-linux64.so` (do `jinput-platform-2.0.5-natives-linux`).

Dependências reais (`readelf -d liblwjgl64.so`): `libm.so.6`, `libX11.so.6`, `libXext.so.6`, `libXcursor.so.1`, `libXrandr.so.2`, `libXxf86vm.so.1`, `libpthread.so.0`, `libjawt.so`, `libc.so.6`. O `libopenal` depende de ALSA (`libasound.so`) ou PulseAudio.

**No musl, não funciona direto.** Os `.so` são linkados contra **glibc** (SONAMEs `*.so.6`, `libc.so.6`) e o `libjawt.so` é do próprio JDK. Opções:

1. **gcompat** — camada de compatibilidade glibc sobre musl. O wiki do Gentoo documenta exatamente este caso: o Prism Launcher compila no musl, mas "usa os binários LWJGL fornecidos pela Mojang, que são linkados com glibc. É possível contornar com `sys-libs/gcompat`", mais OpenAL do sistema e `-Dorg.lwjgl.openal.libname=/usr/lib/libopenal.so.1 -Dorg.lwjgl.system.allocator=system`.
2. **Rebuild das natives contra musl** a partir do fonte do LWJGL 2.9.x + jinput 2.0.5.

Detalhe: o OVSB tem `libX11`/`libXext`/`libXcursor`/`libXrandr` no sysroot (a pilha do X já foi portada), mas `libXxf86vm` precisa de conferência — o Xfbdev não tem VidMode.

Fontes: https://wiki.gentoo.org/wiki/Minecraft · http://forum.lwjgl.org/index.php?topic=3235.0

---

## 4. O gráfico: gl4es (OpenGL de desktop → OpenGL ES)

**gl4es** (ptitSeb/gl4es, MIT) é uma biblioteca C que traduz **OpenGL 2.1/1.5 → OpenGL ES 2.0/1.1**, com emulador de pipeline fixo e conversor de shaders em tempo real. O README lista **Minecraft** entre os jogos testados (junto com OpenMW, Serious Sam 1 e 2, Half-Life 1 e 2, Blender 2.68). Plataformas: Raspberry Pi 2/3, ODroid, Android, iOS, x86/x86_64 Linux (mesa-egl). O fork `AOF-Dev/gl4es` é usado nos launchers de Minecraft Java no Android (Boat / MCinaBox).

- **Cobertura:** "a maioria das funções OpenGL até 1.5", mais parte do 2.x. Para a 1.7.10 (GL 1.3 + FBOs), em tese é suficiente — mas é "testado e funciona", não certificado.
- **Limites declarados:** leitura de depth/stencil não funciona, modo `GL_FEEDBACK` não implementado, sem emulação de Accum, conversão de shader é simples (só shaders simples funcionam).
- **O que precisa no host:** EGL + GLES 2.0 (ou 1.1); no Linux x86_64 foi testado com mesa-egl. Fornece um `libGL.so.1` que **substitui** o libGL do sistema (põe-se em `LD_LIBRARY_PATH`). Por padrão usa X11 (`libX11`, funções glX) — o caminho natural no OVSB, que já tem Xfbdev + fvwm. Opção `DEFAULT_ES=2` para o backend GLES 2.0.
- **No OVSB:** o virgl entrega GLES 3.0 — mais que o GLES 2.0 que o gl4es pede — então o gl4es deve aceitar o backend. Caveat: é uma camada extra de tradução (GL → GLES → virgl → GL do host), e cada camada custa performance.

Fontes: https://github.com/ptitSeb/gl4es · https://hysenlabs.com/projects/ptitseb-gl4es

**Alternativa ao gl4es:** trocar o LWJGL pelo mod `lwjgl3ify` (porta a 1.7.10 para LWJGL 3 + Java 17+) — mais invasivo, porque muda o jogo e exige Java 17, que não tem no musl do OVSB.

---

## 5. Som — não é bloqueador

- **O jogo não trava sem som.** Se o OpenAL não abre dispositivo nem cria contexto, o log mostra `Error starting SoundSystem. Turning off sounds & music` / `Failed to open OpenAL device` e o jogo roda sem som (bug MC-9974: `Switching to No Sound (Silent Mode)`).
- **Backend nulo existe no OpenAL Soft:** no Linux os backends são `pulse, alsa, oss, null, wave`. O `null` "sempre fornece um dispositivo dummy, que não emite nada". Ele não é auto-selecionado, mas pode ser forçado com `ALSOFT_DRIVERS=null` (ou `drivers = null` no `alsoft.conf`).
- **No OVSB, o som existe no kernel** (verificado no código): driver AC97 (`/dev/dsp`, 48 kHz S16 stereo, `kernel/src/drivers/ac97.rs`) + daemon `audiod` (mixer em userspace via socket Unix `/tmp/orra-audio`, Fase 8 item 33). Ele só funciona se o QEMU for chamado com `-device AC97` — os harnesses de teste já usam (`tests/dbg-audio.py`, `tests/dbg-apps.py`). O "som não funciona" que aparece nas pendências é: (a) o comando do QEMU no teste do PC Gentoo não tinha o dispositivo AC97; (b) não há OpenAL/ALSA no userland — só `/dev/dsp` (estilo OSS). O OpenAL Soft tem backend OSS, então no futuro daria para ligar o som de verdade; para o Minecraft, o backend `null` resolve sem tocar nisso.
- No hardware real o alvo certo seria HDA (item 19 do roadmap, não feito) — o AC97 é dispositivo de QEMU, não existe no PC real.

Fontes: https://mojira.dev/MC-9974 · https://errors.astroworldmc.com/launcher-linux-audio-issue

---

## 6. Hardware real: HD 2500 integrada é melhor que a GT 610 — sim

| | HD Graphics 2500 (Ivy Bridge GT1, Gen7) | GeForce GT 610 (GF119, Fermi) |
|---|---|---|
| Driver Mesa | **crocus** (Gallium, Gen4–Gen7) | **nouveau** (Gallium `nvC0`) |
| OpenGL máx. (Mesa) | **4.2** (GLSL 4.20) | **4.3** |
| OpenGL ES máx. | **3.0** | **3.1** |
| Driver proprietário | — (só Mesa) | NVIDIA 390.x (legado; já instalado no Gentoo dele) |

**Por que a integrada ganha pro OVSB, mesmo com o número menor no papel:**

1. **Reclocking.** O nouveau em Fermi **não tem reclocking no driver em árvore** — a placa fica presa nos clocks de boot do VBIOS (na casa de 270 MHz core / 405 MHz memória no GF119). Ou seja: a GT 610 é lenta de verdade no Mesa, apesar do GL 4.3 nominal. A HD 2500 tem power management e reclocking funcionais no Mesa.
2. **Para o OVSB, o driver aberto é o único caminho.** O OVSB não tem — e não pode ter — o driver proprietário 390 da NVIDIA (é binário fechado, para o kernel Linux). Se um dia o OVSB tiver driver DRM, o da Intel é aberto, documentado e o Mesa crocus é maduro; o da NVIDIA seria o nouveau, com o problema do item 1.
3. **No QEMU tanto faz.** Rodando no QEMU com virtio-gpu/virgl, o guest não vê nem a HD 2500 nem a GT 610 — vê o `virgl`. A GPU física só importa no host (QEMU), e o teto do guest é o do virgl.

**Ressalva honesta:** no Gentoo/Linux (não no OVSB), a GT 610 **com o driver 390 proprietário** rende mais que a HD 2500 — é o driver que já está instalado no PC dele. A resposta "integrada é melhor" vale para o OVSB; para jogar no Linux, a GT 610 com o 390 continua sendo a melhor do PC dele.

**Mas atenção — no hardware real o OVSB hoje não tem 3D nenhum.** O build do Mesa do OVSB só tem o driver **virgl** (`gallium-drivers = ['virgl']`, sem llvmpipe, sem Vulkan, `llvm` desligado, `glx` desligado). Sem o dispositivo virtio-gpu, o EGL não encontra driver. O display no hardware real seria só o framebuffer VESA 2D (o GRUB programa 1024x768x32 e o kernel usa o framebuffer do Multiboot2 como `/dev/fb0` — verificado em `kernel/src/drivers/vesa.rs`). Para ter 3D no hardware real, faltaria: um driver DRM/KMS para a i915 (trabalho grande, é o caminho certo para a HD 2500) ou o llvmpipe (software, precisa de LLVM — build grande e lento).

**Boot no PC real via pendrive:** a ISO é bootável (El Torito + MBR, `build/ovsbos-orra.iso`, ~61 MB) e o `dd` no pendrive é o caminho padrão. Teclado USB HID existe no kernel (`/dev/usbhid` via xhci). Não há driver de disco (ATA/AHCI) — o boot vive do initramfs em RAM, o que basta para ligar e testar. O trabalho de fazer o OVSB rodar no PC real via pendrive está sendo feito em separado (outra frente, despachada em 2026-12-12).

Fontes: https://wiki.gentoo.org/wiki/Intel · https://www.phoronix.com/review/nvidia_nouveau_fermkep · https://github.com/Twilight0/nouveau-dkms

---

## 7. Performance — estimativa honesta (ordem de grandeza, não promessa)

Nenhum FPS aqui foi medido — é estimativa, e o teste real diria o número.

- **No QEMU (TCG, sem KVM), com virgl + gl4es: muito lento, na casa de 1–5 FPS.** São três camadas de lentidão empilhadas: o QEMU emula a CPU por software (TCG) numa VM com 1,5 CPU compartilhada; o virgl passa o GL para o Mesa do host da VM (que é software, llvmpipe); e o gl4es traduz GL→GLES por cima. Carregar o mundo demoraria minutos. Serviria só como prova de conceito ("abre e desenha"), não para jogar.
- **No hardware real (i3-3220 + HD 2500), se o OVSB tivesse 3D de verdade:** no Linux, um i3-3220 + HD 2500 roda a 1.7.10 na casa de 30–60 FPS em configurações baixas (720p, gráficos rápidos, render distance curta). No OVSB, o número seria menor que no Linux, porque o kernel e o Mesa do OVSB ainda são jovens — mas é a única configuração onde jogar de verdade seria plausível.
- **No hardware real com llvmpipe (software, se fosse buildado):** na casa de 5–15 FPS em resolução baixa — jogável com boa vontade, mas longe do ideal. E o llvmpipe nem está no build do Mesa do OVSB hoje.
- **Gargalos, em ordem:** (1) CPU emulada no QEMU; (2) tradução gl4es + virgl; (3) JIT do HotSpot aquecendo (o jogo compila muito código na largada); (4) RAM — o QEMU hoje usa `-m 1024` (1 GB) e o jogo com heap de 1 GB não cabe aí; no PC real são 7,7 GB, sem esse problema.

---

## 8. Bloqueadores, em ordem

1. **HotSpot no OvsbK** — maior risco. Antes de qualquer coisa de Minecraft: `java -version` + Hello World no OVSB. Precisa de loader dinâmico, `mmap`/`mprotect`, threads + `futex`, sinais e `/proc`. E localizar o port do TipOS (não está visível no repo público).
2. **Arena anônima de 48 MB** — o heap de 1 GB não cabe. Precisa aumentar (o que o TipOS fez) ou criar um caminho de `mmap` grande separado. Kernel.
3. **ET_DYN / `ld-musl` quebrado** — o `java` é dinâmico; sem loader, nem começa. Kernel + loader.
4. **FPU/SSE por processo** — o HotSpot assume SSE2 e usa SSE/AVX; sem salvar XMM na troca de contexto, o estado se corrompe quando outro processo usa SSE. Kernel (o Toca já pediu esse fix).
5. **`munmap` parcial** — o HotSpot e o malloc devolvem pedaços; hoje o kernel libera o bloco inteiro. Kernel (o Toca já pediu esse fix).
6. **Natives glibc** — `gcompat` ou rebuild musl do LWJGL 2.9.1 + jinput 2.0.5.
7. **OpenGL de desktop** — gl4es (build estático musl, backend GLES 2.0, X11) + `libGL.so.1` no caminho do jogo.
8. **Som — não é bloqueador.** `ALSOFT_DRIVERS=null` ou o fallback "No Sound" do próprio jogo.
9. **3D no hardware real** — sem driver DRM i915 (ou llvmpipe), o OVSB no PC real só tem VESA 2D. É o trabalho maior do lado do hardware.

---

## 9. Passos para rodar (quando o usuário autorizar a implementação)

1. Perguntar ao pessoal do TipOS onde está o port da HotSpot e o que ele precisou do kernel.
2. Teste mínimo: JRE 8 musl (Temurin 8 Alpine) no OVSB — `java -version`, depois Hello World.
3. Kernel: aumentar a arena anônima (ou mmap grande), FPU/SSE por processo, `munmap` parcial, e consertar o loader dinâmico (ET_DYN).
4. Resolver as natives: `gcompat` ou rebuild musl do LWJGL 2.9.1 + jinput 2.0.5.
5. Buildar o gl4es estático (musl, backend GLES 2.0, X11) e pôr o `libGL.so.1` no `java.library.path` do jogo.
6. Rodar o Minecraft 1.7.10 com os arquivos da conta do usuário, `ALSOFT_DRIVERS=null`, heap `-Xmx1G`, e validar no QEMU com print (prova de conceito).
7. Hardware real: boot via pendrive (frente separada, em andamento), usar a **HD 2500 integrada**; 3D real depende do driver DRM i915 (ou llvmpipe como paliativo).

Nada desta lista foi feito — é só o plano, para o usuário autorizar.

---

## 10. Progresso — 2026-12-13 (Fase 12, coordenação Minecraft)

Trabalho feito nesta data (sem hardware real, só QEMU). Nada foi
baixado de Minecraft; nenhum arquivo comercial tocado.

### 10.1 O port HotSpot do TipOS foi localizado

Existe, e está mais andado do que a investigação de 2026-12-12
conseguiu ver (o README/raiz não menciona Java):

- **Repo:** `TipGroup-inc/TipOS-staging`, diretório
  `userland-tipos/hotspot/`, documento `PORT.md` (commit `b0688b0`).
- **O que é:** port do **HotSpot 26 (OpenJDK)** como processo de
  userland (ring 3), usando a **ABI nativa do TipOS (`int 0x80`)**,
  não a camada de compatibilidade Linux. Referência de caminho: o
  port da BataraOS (`~/repo/BataraOS/hotspot/`).
- **Estado (2026-12-12, M2):** o wave completo **compila (865
  objetos, 0 erros)** e o `libjvm.elf` **LINKA em 0x38000000**.
  **Não executa Java ainda:** faltam TLS real (`Thread::_thr_current`
  é `__thread`), threads de verdade (fork+handshake), o java.base
  (jimage + nativos) e o bring-up do `JNI_CreateJavaVM` (M4–M6).
  O port da BataraOS, referência, também não executa — morre no
  `FindClass("java/lang/Object")`.
- **Pré-requisitos de kernel que o PORT.md lista** (e diz que o
  TipOS já tem, 2026-12-12): sinais reais, futex com fila de espera,
  `set_tls` nativo, `clock_gettime`/`nanosleep` nativos.
- **Orçamento de memória do port:** `-Xms64m -Xmx512m
  -XX:MaxDirectMemorySize=256m` + módulos (164 MB mmap de arquivo,
  do disco, não do initramfs) + libjvm (~18 MB stripped).
- **Licença/origem:** OpenJDK (GPLv2 + Classpath Exception); o port
  é código do TipOS no repo público. Nada foi baixado aqui — só lido
  via API do GitHub.
- **Consequência para o plano:** há DOIS caminhos de Java, não um:
  (A) JRE 8 musl (Temurin Alpine) via camada Linux — o caminho da
  seção 2, que precisa do loader dinâmico consertado; (B) HotSpot 26
  do TipOS via ABI nativa — sem loader dinâmico, mas o port em si
  ainda não roda (M4–M6 pendentes no TipOS). O caminho B é o que o
  usuário perguntou ("o Java do TipOS") e é o mais próximo do OVSB
  (a ABI é a do OvsbK). Nenhum dos dois roda hoje.
- **Ressalva para a 1.7.10 no HotSpot 26:** a 1.7.10 é bytecode Java 6
  (major 50); o HotSpot 26 ainda carrega essas versões, mas as
  natives LWJGL 2.9.1 (glibc, `libjawt.so` do JDK) e o launcher
  continuam pendentes — o M6 do port é só Hello World, não Minecraft.

### 10.2 Bloqueador 4 (FPU/SSE por processo) — FEITO E PROVADO

- **Implementação:** estado FPU/SSE por processo com FXSAVE/FXRSTOR
  (`kernel/src/kernel/process.rs`): campo `fpu: [u8; 528]` +
  `fpu_ok` no PCB, `fpu_save`/`fpu_restore` chamados no
  `scheduler_inner` (junto com o save/restore do frame Linux),
  `fpu_restore` no `enter_userland`, herança no `fork_current`
  (o filho copia o estado do pai; threads via `fork_thread` ganham
  área própria) e reset no `execve` (`fpu_ok = false` — imagem nova
  começa com `fninit` + MXCSR `0x1F80`). Adaptado do patch do Toca
  (`~/workspace/toca-desktop/integracao/kernel-correcoes.patch`),
  que era para a estrutura antiga do kernel (arena global, MLFQ).
- **Caveat honesto:** o save acontece no escalonador, depois que
  código Rust do kernel já rodou desde a saída do Ring 3 — se esse
  código usar XMM, o estado salvo já vem clobberado. O teste abaixo
  prova que, nos caminhos exercitados (yield, fork, preempção),
  basta. Se um dia houver corrupção de XMM através de syscall, o
  save tem de descer para os stubs de entrada de syscall/IRQ.
- **Prova (QEMU, `-m 2048`, teste `userland/javatest.c` como PID 1,
  saída no serial):** T1a pai e filho com padrões XMM diferentes,
  200 `sched_yield` cada — PASS nos dois; T1b busy-loop sem syscall
  (só preempção por timer) — PASS. MXCSR no boot: `0x1F80`.
- **Controle negativo (mesmo teste, kernel sem o fix):** T1a pai
  FAIL (`off=1` — o XMM0 do pai voltou com o padrão do filho);
  T1a filho e T1b PASS. O teste discrimina o bug.

### 10.3 Bloqueador 5 (munmap parcial) — FEITO E PROVADO

- **Implementação:** `AddrSpace::arena_free_range(addr, len)`
  (`kernel/src/kernel/addrspace.rs`) + `anon::free_range` +
  `do_munmap` passa a usar a faixa (`kernel/src/kernel/syscall.rs`).
  Só as páginas da faixa são desmapeadas; o resto do bloco continua
  válido e a tabela é ajustada (encolhe a cabeça/cauda ou divide o
  bloco no meio; o pedaço liberado vira entrada livre reutilizável).
  Sem slot para registrar uma divisão, o VA vaza até o exit — nunca
  há double-free nem corrupção. `addr` não alinhado a página não
  desmapeia nada (o Linux dá EINVAL). Diferente do workaround do
  Toca (ignorar o parcial), aqui o parcial é feito de verdade.
- **Prova (mesmo teste):** T2 munmap do meio, T2b munmap da cabeça,
  T3b munmap da cabeça (3 páginas), T3 munmap da cauda, T5 munmap do
  bloco inteiro — todos PASS no kernel com o fix.
- **Controle negativo (kernel sem o fix):** T2 passa (o munmap com
  endereço no meio do bloco era no-op — nenhum bloco começa ali);
  T2b mata o filho com SIGSEGV (`EXC vec=14 cr2=0x5005000`,
  `exit pid=4 code=139`, status `35584`): o munmap da cabeça
  liberava o bloco inteiro e a leitura da página 1 faultava. O
  teste discrimina o bug.
- **Onde o teste vive:** `userland/javatest.c` (base `0x30100000`),
  embutido como `/bin/javatest` só no build de dev (feature
  `dev-tests`); no teste ele roda como PID 1 no lugar do init.

### 10.4 Bloqueador 2 (arena anônima de 48 MB) — NÃO FEITO (medido)

- **Medido pelo teste:** T4 `mmap` de 256 MB retorna ENOMEM no
  kernel com e sem os fixes acima. A arena continua em 48 MB
  (`USER_ARENA_BASE 0x05000000`, `USER_ARENA_SIZE` 48 MB).
- **Por que não é só aumentar o número:** o VA acima da arena é o
  da imagem do kernel (`0x08000000..0x10000000`) e a faixa
  `0x10000000..0x40000000` está toda fatiada em slots ET_DYN de
  32 MB. Um heap de 512 MB (o `-Xmx512m` do port do TipOS) não cabe
  em nenhum VA livre atual.
- **Desenho do fix (para a próxima sessão):** abrir uma segunda
  região de VA em `0x40000000..0x80000000` (1 GB) com um segundo PDP
  (PDP[1]) no `AddrSpace` — criar PDP+PD em `addrspace_new`,
  ensinar o passeio (`lookup_va`, `is_page_mapped`,
  `is_user_page_mapped`, `pt_for`, `map/unmap_page`) a escolher o PD
  pelo VA, estender o passeio do fork (`addrspace_fork_copy`) e da
  destruição (`addrspace_destroy`) ao segundo PD, e dar à arena um
  segundo bump (`arena2_bump`) nessa região, usado quando o pedido
  não cabe na arena de 48 MB. O `mmap` do OvsbK aloca os frames na
  hora (eager): uma reserva de 512 MB aloca 512 MB de RAM — com
  `-m 2048` e sem desktop cabe, mas o teste tem de rodar com o
  javatest como PID 1 (sem desktop) ou com `-m 2048` e desktop leve.
  Nada disso foi implementado — é só o desenho.

### 10.5 Bloqueadores 1, 3, 6, 7, 9 — sem mudança

- **(1) HotSpot no OvsbK:** continua sem rodar. O port do TipOS
  (seção 10.1) é o caminho, mas ele mesmo ainda não executa Java
  (M4–M6 pendentes no TipOS). Sem `java -version` ainda.
- **(3) ET_DYN / ld-musl:** continua quebrado (relocação
  incompleta, `dynhello` gira sem syscalls). Não mexido. O caminho B
  (HotSpot 26 nativo) não precisa dele; o caminho A (JRE 8 musl)
  precisa.
- **(6) Natives LWJGL 2.9.1:** nada feito (gcompat ou rebuild musl
  pendentes).
- **(7) gl4es:** nada feito (build musl pendente).
- **(9) 3D no hardware real:** depende da Fase 11 (pendrive) e do
  DRM i915 ou llvmpipe. Nada feito aqui.

### 10.6 Bloqueio de infra encontrado no caminho

- **Cota de disco da home estourou no meio da sessão** (`Disk quota
  exceeded`, nem `touch` funcionava; `cargo build` falhou). Todo o
  trabalho de build/teste foi feito num scratch em
  `/opt/ovsb-scratch/` (cópia da árvore + `CARGO_TARGET_DIR` lá +
  QEMU durável de `~/workspace/qemu-x86/`), e o teste final foi
  refeito na árvore real depois que a home voltou a aceitar escrita
  (a cota foi liberada por outro agente/trabalho paralelo — não por
  mim; eu não apaguei nada). Arquivos grandes em
  `build/` (`usbhome.img` 8,6 GB, `ovsbos-orra-usb.img` 7,5 GB)
  continuam lá — limpeza só com aprovação do usuário.
- **Trabalho paralelo na mesma árvore:** outros coordenadores
  estavam editando o kernel ao mesmo tempo (o commit de item 22
  `55af647` entrou durante a sessão). Os patches desta seção foram
  aplicados com `git apply --check` limpo e os commits abaixo
  contêm só os hunks desta frente (nada do trabalho alheio).

### 10.7 Commits

- Kernel (OvsbK): FPU/SSE por processo + munmap parcial (+ reset
  de FPU no execve) — `git commit -s` em `kernel/`, sem push.
- Raiz (OvsbOs): `userland/javatest.c` + Makefile + entrada
  `dev-tests` no initramfs + esta seção do doc — `git commit -s`
  na raiz, sem push.
- Arquivos: `kernel/src/kernel/process.rs`,
  `kernel/src/kernel/addrspace.rs`, `kernel/src/kernel/anon.rs`,
  `kernel/src/kernel/syscall.rs`, `userland/javatest.c`,
  `userland/Makefile`, `kernel/src/kernel/initramfs.rs`.
- Próximo passo: o fix da arena (seção 10.4) e, quando o TipOS
  fechar o M4–M6, o primeiro `java -version` no OVSB.
