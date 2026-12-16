# Driver DRM i915 pra HD 2500 (Ivy Bridge, Gen7) no OvsbOS-ORRA — pesquisa

- **Data:** 2026-12-13
- **Escopo:** só pesquisa — nada foi implementado, nada commitado, nada buildado.
- **Pergunta:** como fazer o driver 3D da placa integrada Intel HD 2500 no OvsbK, pra rodar o Minecraft 1.7.10 (Fase 12) no PC real (gabicnt-2, i3-3220) com o Mesa crocus/i965 em vez da GT 610.
- **Método:** leitura dos relatórios irmãos (`docs/minecraft-1.7.10-investigacao.md`, `docs/hardware-real-gaps.md`), do `kernel/src/kernel/drm.rs` (DRM do virgl, Fase 7), da árvore do Mesa 25.2.8 do OVSB (o que o crocus realmente chama), e pesquisa na web pública (documentação do kernel Linux, PRM da Intel, drivers de outros kernels hobby).

## Resposta curta

**Dá, e a HD 2500 é a placa certa — mas é o maior trabalho de driver do OVSB, maior que o kernel inteiro hoje.** O Linux i915 tem duas metades (display/KMS e render/GEM) e centenas de milhares de linhas; o OvsbK não precisa de tudo. O mínimo viável é **só a metade de render**: PCI + MMIO, GTT, GEM, ring buffer do render e o `EXECBUFFER2` — sem KMS, sem power management, sem execlists. O display continua no VESA 2D que já existe, e o buffer renderizado é copiado pro framebuffer VESA. Com isso o Mesa crocus abre, submete batches e o gl4es + Minecraft rodam (lento no começo, jogável depois). O KMS completo (tirar o VESA e ligar a saída HDMI/VGA pelo driver) é uma fase separada, depois.

**Por que a Gen7 é a melhor geração pra um driver mínimo:** a Ivy Bridge ainda usa o modelo **legacy ring buffer** (um anel por engine, `RING_TAIL`/`RING_HEAD`), não o execlists do Gen8+. O execlists é mais complexo (contextos lógicos, ELSP, preempção). Na Gen7, submeter trabalho é: escrever o batchbuffer num BO, escrever `MI_BATCH_BUFFER_START` no ring e atualizar o tail. É o modelo mais simples que o Mesa ainda suporta.

---

## 1. O hardware (gabicnt-2)

| Coisa | Valor |
|---|---|
| GPU | Intel HD Graphics 2500, Ivy Bridge **GT1**, **Gen7** |
| EUs | **6** (48 shading units), 1 sampler, clocks 650–1150 MHz |
| PCI ID | **`8086:0152`** (GT1 desktop; 0x0156 mobile, 0x015A server; GT2/HD 4000 é 0x0162) |
| Onde está | `00:02.0`, VGA compatible controller, no próprio die do i3-3220 |
| BAR 0 (MMIO) | 4 MB, não-prefetchable (ex.: `0xf7800000–0xf7bfffff`) — todos os registradores da GPU |
| BAR 2 (aperture) | 256 MB (ex.: `0xe0000000–0xefffffff`) — janela da GTT (GTTADR) |
| I/O | portas `0xf000–0xf03f` (legado, pouco uso) |
| Memória | **UMA** (Unified Memory Access): a GPU não tem VRAM própria, usa a RAM do sistema via GTT |
| OpenGL (Mesa crocus) | 4.2, GLES 3.0 |

Fontes: `i915_pciids.h` do libdrm (`INTEL_IVB_D_GT1_IDS`: `0x0152` GT1 desktop), ticket do Haiku #13669 (HD 2500, `8086:0152`, HP Elite 8300), Notebookcheck (GT1, 6 EUs, 650–1150 MHz), dump de `lspci` de um PC com 0x0152 (BARs acima).

**Detalhe que importa:** a GT 610 (GF119, Fermi) não é alternativa — o nouveau em Fermi não tem reclocking (presa nos clocks de boot) e o driver 390 da NVIDIA é binário fechado, impossível no OvsbK. Ver `docs/minecraft-1.7.10-investigacao.md` §6.

---

## 2. Como o i915 do Linux funciona (o que o driver faz, por dentro)

O driver tem **duas metades independentes**, e o mínimo viável só precisa da segunda:

### 2.1. Display / KMS (NÃO é o mínimo viável)

- Modesetting próprio: o i915 é o único driver DRM que **não usa os helpers comuns de modesetting** do DRM — tem infra própria (`display/intel_display.c`, `intel_atomic.c`).
- Cadeia: **CRTC (pipe) → encoder → connector** (HDMI, VGA, DP, LVDS, eDP), com **planes** (primário, cursor, sprites) e **watermarks** de FIFO.
- Saídas do gabicnt-2: o PC usa VGA e/ou HDMI/DVI no monitor — o driver teria que programar o pipe, o PLL, o encoder e o conector certo, e ler o EDID do monitor.
- **Fora do MVP:** o VESA do GRUB já programa 1024x768x32 e o Xfbdev já desenha em cima. O KMS só vira necessário quando o VESA for aposentado (resolução nativa, múltiplos monitores, vsync de verdade).

### 2.2. GEM — gerenciamento de memória (SIM, é o MVP)

Tudo que a GPU lê/escreve é um **GEM buffer object (BO)**. O userspace nunca sabe onde o BO está na memória da GPU — o kernel resolve isso na hora de submeter.

- **Criação:** `DRM_IOCTL_I915_GEM_CREATE` (tamanho → handle). O BO é RAM do sistema (shmem no Linux; no OvsbK, páginas do alocador de frames).
- **Acesso pela CPU:** `GEM_MMAP` / `GEM_MMAP_GTT` / `GEM_MMAP_OFFSET` — mapeia o BO no espaço do processo pra CPU escrever (upload de texturas, vértices) e ler (readback).
- **Domínio e cache:** `GEM_SET_DOMAIN` (CPU ↔ GPU ↔ GTT), `GEM_SET_CACHING` (cacheable/uncached), `GEM_SET_TILING` / `GEM_GET_TILING` (tiling X/Y das superfícies — a Gen7 usa X-tiling nas superfícies de render; sem o tiling certo, a imagem sai embaralhada).
- **Endereçamento — GTT:** antes do Gen8 há **uma única tabela global, a GGTT** (`i915_ggtt.c`). A GPU vê um espaço virtual contíguo; a GTT traduz pra páginas físicas.
  - Tamanho da GTT: 128/256/512 KB → aperture de 128/256/512 MB; cada PTE tem 4 bytes e traduz 1 página de 4 KB.
  - Base programada no registrador `PGTBL_CTL`; a tabela é acessada pela faixa `GTTADR` (a BAR 2).
  - O display e os rings **sempre** usam a GGTT. O **PPGTT** (per-process GTT, 2 níveis, desde o Gen6) dá um espaço virtual privado por contexto — no MVP dá pra viver só com a GGTT e deixar o PPGTT pra depois.
  - Fonte: PRM Vol 1 Part 2 (Ivy Bridge), §2 "Virtual Memory" (GTT Range, PTEs, PPGTT).
- **Espera e ocupação:** `GEM_BUSY` (o BO ainda está sendo usado pela GPU?), `GEM_WAIT` (esperar um BO ficar livre), `GEM_THROTTLE` (limitar a fila).

### 2.3. Submissão de comandos — o ring buffer (SIM, é o MVP)

É o coração do driver. O userspace entrega um **batchbuffer** (um BO com comandos da GPU) e o kernel manda a GPU executá-lo.

**No hardware (Gen7, legacy ring, engine de render RCS):** o ring é um buffer circular na GGTT, controlado por 4 registradores MMIO (base `0x2000`):

| Registrador | Offset | O quê |
|---|---|---|
| `RING_TAIL` | `0x2030` | onde o software escreve (o tail avança quando há comando novo) |
| `RING_HEAD` | `0x2034` | onde o hardware está lendo |
| `RING_START` | `0x2038` | endereço GPU do início do ring |
| `RING_CTL` | `0x203C` | tamanho do ring + bit de enable |

(Blitter BCS: base `0x22000`; vídeo VCS: `0x12000`; VECS: `0x1A000`. Só o RCS importa pro MVP — o blitter e o vídeo são extra.)

**O que o kernel escreve no ring pra executar um batch (do comentário `DOC: User command execution` do `i915_gem_execbuffer.c` do Linux):**

1. Comando pra carregar o contexto de HW (na Gen7, legacy: o contexto é o estado global, não há execlists).
2. Comando de invalidação de caches.
3. `MI_BATCH_BUFFER_START` (opcode `0x31`, com `MI_BATCH_NON_SECURE_I965` quando o batch não é seguro) + endereço GPU do batchbuffer.
4. Pipeline flush.
5. Escrita de memória (`MI_STORE_DATA_IMM`) com o número de sequência — é assim que o kernel sabe que a GPU terminou.
6. `MI_USER_INTERRUPT` (opcode `0x01000000`, ou seja `0x02<<23`) — a GPU gera interrupção quando termina.
7. Atualizar o tail (`RING_TAIL`) — aí o hardware começa a ler.

**No ioctl (`DRM_IOCTL_I915_GEM_EXECBUFFER2`), o kernel faz em fases:** validação → reserva (dar endereço GPU pra cada BO da lista) → relocação (reescrever os endereços embutidos no batch pros endereços finais — é o "patching") → serialização (ordenar com dependências) → construção do request → submissão. A reserva é a fase mais complicada; o Linux tenta manter cada BO onde já está e só move o que precisa.

**Contextos:** `GEM_CONTEXT_CREATE` devolve um id de 32 bits; o driver garante que comandos do mesmo contexto executam em ordem (escrita anterior visível pra leitura seguinte). Entre contextos diferentes, só há sincronização com fences. Na Gen7 o contexto de HW é (quase todo) o estado da GPU, e o kernel o restaura quando o contexto é usado — o userspace não precisa restaurar o estado a cada batch.

### 2.4. Interrupções, workarounds e power management

- **Interrupções:** o `MI_USER_INTERRUPT` gera IRQ quando o batch termina; o Linux usa isso pra acordar quem espera (`GEM_WAIT`) e pro hangcheck. **No MVP dá pra começar sem IRQ:** poll no número de sequência escrito na memória (o `MI_STORE_DATA_IMM` do passo 5) — o OvsbK já é polling em quase tudo (xHCI, teclado). IRQ depois.
- **Workarounds (WA):** a Gen7 tem uma lista longa de workarounds de hardware (`gt/intel_workarounds.c` no Linux, e o estado inicial de render em `gt/gen7_renderstate.c`). São writes em registradores específicos na inicialização; pular um WA pode dar hang silencioso ou render errado. **É a parte mais traiçoeira do MVP:** a lista só existe documentada no código do Linux — tem que ser extraída de lá (como receita: registrador + valor + condição), não inventada.
- **Power management:** RC6 (a GPU dorme sozinha), clocks, power wells (o GT precisa de "ForceWake" pra aceitar acesso a registradores — o driver do Fuchsia mostra isso: `ForceWake::request` antes de tocar nos registradores). **Fora do MVP:** sem PM a GPU roda nos clocks default; o chip se protege sozinho (PROCHOT a 105 °C, THERMTRIP ~125–130 °C) e o sensor do pacote (MSR `0x1B1`, já lido pelo `thermal.rs`) cobre o monitoramento. PM é fase posterior, não bloqueia o primeiro triângulo.

### 2.5. Tamanho do i915 do Linux (pra calibrar a expectativa)

O driver do Linux é **maior que o kernel do OVSB inteiro** — centenas de arquivos, da ordem de centenas de milhares de linhas, cobrindo Gen2 até as Arc/Xe atuais, com GuC, execlists, SR-IOV, debugfs, sysfs, power management, todos os outputs e todos os workarounds. O projeto edos (outro hobby OS) resume: *"A real GPU driver (i915, amdgpu). Each is larger than this entire kernel."* O MVP do OvsbK não é um port disso — é um driver novo, em Rust, só pra Gen7, só com o que o crocus precisa. Mesmo assim, é trabalho de **semanas a meses**, em fases, não de dias.

---

## 3. O que o Mesa crocus precisa do kernel (verificado na árvore do Mesa 25.2.8 do OVSB)

O build atual do Mesa no OVSB: `gallium-drivers = ['virgl']`, `vulkan-drivers = []`, `glx = disabled`, `egl = enabled`, `llvm = disabled`, `platforms = ['x11']`. O crocus **não precisa de LLVM** (usa o compilador ELK, em C) — o `llvm = disabled` não bloqueia. O que falta é o driver `crocus` no build + o kernel com a ABI abaixo.

Ioctls que o crocus + `intel/common` + o winsys `crocus/drm` realmente chamam (grep na árvore `xorg-build/mesa-25.2.8`, contagem de ocorrências):

| ioctl | Uso no crocus | Prioridade no MVP |
|---|---|---|
| `DRM_IOCTL_I915_GETPARAM` | `CHIPSET_ID` (0x0152), `HAS_EXEC_SOFTPIN`, `PXP_STATUS` — identificar a GPU e as features | **Alta** (primeiro que o Mesa chama) |
| `DRM_IOCTL_I915_GEM_GET_APERTURE` | tamanho da aperture (GTT) — o crocus dimensiona o gerenciador de memória por ele | **Alta** |
| `DRM_IOCTL_I915_GEM_CREATE` | criar BOs | **Alta** |
| `DRM_IOCTL_I915_GEM_MMAP` / `GEM_MMAP_GTT` / `GEM_MMAP_OFFSET` | mapear BO pra CPU | **Alta** |
| `DRM_IOCTL_I915_GEM_SET_DOMAIN` | mover BO entre CPU/GPU | **Alta** |
| `DRM_IOCTL_I915_GEM_SET_CACHING` | cache do BO | **Alta** |
| `DRM_IOCTL_I915_GEM_SET_TILING` / `GEM_GET_TILING` | tiling das superfícies | **Alta** (sem tiling, render sai errado) |
| `DRM_IOCTL_I915_GEM_EXECBUFFER2` | **submeter o batch** — o coração. Comentário do `crocus_batch.c`: *"We submit batches to the kernel using the I915_GEM_EXECBUFFER2 ioctl. The kernel will make sure these are resident and pinned at the correct virtual memory address before executing our batch."* | **Alta** |
| `DRM_IOCTL_I915_GEM_BUSY` / `GEM_WAIT` | saber se a GPU terminou / esperar | **Alta** |
| `DRM_IOCTL_I915_GEM_CONTEXT_CREATE` (+ `_EXT`, `SETPARAM`, `GETPARAM`, `DESTROY`) | um contexto por thread de render | **Alta** |
| `DRM_IOCTL_I915_GEM_THROTTLE` | limitar a fila de batches | Média (dá pra responder "ok" sem fazer nada no começo) |
| `DRM_IOCTL_I915_GEM_MADVISE` | dica de descarte de BO | Média (dá pra aceitar e ignorar) |
| `DRM_IOCTL_I915_GEM_USERPTR` | BO a partir de memória do userspace | Baixa (o crocus usa pouco; pode dar `-ENODEV` no começo) |
| `DRM_IOCTL_I915_QUERY` | topologia (slices/subslices) — mais usado no Gen8+ | Baixa (na Gen7 o crocus sabe os valores por tabela) |
| `DRM_IOCTL_I915_GET_RESET_STATS` | saber se a GPU resetou | Baixa (sem hangcheck no MVP, não há reset pra reportar) |
| `DRM_IOCTL_I915_REG_READ` | ler registrador pra debug | Baixa (só debug) |

**E o que o crocus NÃO precisa no MVP:** nada de KMS (`DRM_IOCTL_MODE_*` — o crocus é só render; o display fica com o Xfbdev/VESA), nada de PRIME/dma-buf, nada de `GEM_CREATE_EXT`, nada de Vulkan (o crocus é OpenGL/GLES; Vulkan na Intel Gen7 não existe no Mesa).

**Como o crocus submete:** com relocations por padrão na Gen7 (ele pergunta `HAS_EXEC_SOFTPIN` ao kernel; sem softpin, usa relocations — o kernel tem que implementar **um dos dois**, e relocations é o mais simples pra começar). Cada batch vem com a lista de validação (os BOs que o batch lê/escreve); BO fora da lista "não existe" pro kernel.

**Onde o crocus vive no Mesa:** `src/gallium/drivers/crocus/` (o driver em si, clonado do iris e portado do i965), `src/gallium/winsys/crocus/drm/crocus_drm_winsys.c` (a ponte com o kernel) e `src/intel/common/intel_gem.c` (o gerenciador de buffers GEM compartilhado). O EGL por cima usa a plataforma X11 (DRI2/DRI3) ou GBM — no OVSB, o caminho do gl4es é EGL + GLES 2.0.

---

## 4. O que dá pra portar e o que tem que ser escrito do zero

| Peça | Portar ou escrever? | De onde |
|---|---|---|
| Definições de registradores e comandos (offsets, opcodes, bitfields) | **Reaproveitar como especificação** — são dados, não código | PRM da Intel (Vol 1 Part 2 e Part 6, Vol 2c Command Reference) + `i915_drm.h` (header UAPI, licença MIT, já está na árvore do Mesa) |
| Sequência de init (que registrador escrever, em que ordem) | **Reaproveitar como receita** — ler o código do Linux e reescrever a sequência em Rust | `intel_ringbuffer.c` (`intel_init_render_ring_buffer`), `gen7_renderstate.c`, `intel_workarounds.c` |
| Lista de workarounds Gen7 | **Extrair do Linux** — não existe em outro lugar documentado | `gt/intel_workarounds.c` (só os WAs de Gen7/IVB) |
| GTT / GEM / ring / execbuffer | **Escrever do zero, em Rust**, seguindo o modelo do Linux | Arquitetura descrita na seção 2; o padrão de código é o `kernel/src/kernel/drm.rs` do virgl (dispatch de ioctl, `/dev/dri/card0`, handles por arquivo) |
| Driver i915 do Linux inteiro | **NÃO portar** — é GPL-2.0 e depende do núcleo inteiro do Linux (DRM core, PCI, DMA, IRQ, workqueues, shmem, GEM/TTM). Portar seria reescrever o Linux em Rust. O que se porta são as sequências e os números, não o código | — |
| Modos de display (KMS) | **Reaproveitar como referência** quando chegar a fase de KMS | `managarm/lil` (biblioteca leve de modesetting Intel, C++, com suporte a LVDS na Ivy Bridge — display, não render) e o driver `intel_extreme` do Haiku (modesetting na Ivy Bridge, ticket #13669) |
| Arquitetura de driver pra kernel não-Linux | **Estudar** — é o precedente mais próximo do OvsbK | Driver de GPU Intel do **Fuchsia** (`drivers/gpu/msd-intel-gen`): engine command streamer, ringbuffer, contextos, address spaces, ForceWake, render init batch — tudo fora do Linux. **Ressalva:** ele só suporta **Gen8 (Broadwell 0x1616) e Gen9 (Skylake/Kaby Lake)**, não a Gen7; a Gen7 difere (legacy ring em vez de execlists, outro render init, outros workarounds). Serve como modelo de arquitetura, não como receita pronta |

**Licenças (pra não criar problema depois):** o PRM é documentação pública da Intel; o header UAPI `i915_drm.h` é MIT; o código do Linux é GPL-2.0 — se algum trecho do Linux for traduzido literalmente, ele carrega a GPL-2.0; escrever a partir da especificação (PRM) evita a questão. O Mesa crocus é MIT.

---

## 5. Desenho do driver mínimo pro OvsbK

### 5.1. Decisão de arquitetura (a mais importante do relatório)

**Render-only, sem KMS no MVP.** O driver i915 do OvsbK faz só a metade de render (GEM + execbuffer). O display continua sendo o VESA 2D do GRUB + Xfbdev, que já funciona. O scanout é uma **cópia do front buffer pra `/dev/fb0`**: o jogo (Minecraft) roda em tela cheia, então copiar o buffer renderizado pro framebuffer VESA *é* mostrar o jogo na tela. O KMS completo (programar pipe/encoder/connector e aposentar o VESA) é uma fase separada, depois do primeiro triângulo.

Consequência prática: o driver não precisa implementar nenhum ioctl `MODE_*` no MVP, e o X continua exatamente como está.

### 5.2. Peças do driver (arquivos novos, seguindo o padrão do kernel)

| Peça | Arquivo sugerido | O quê |
|---|---|---|
| PCI + MMIO | `kernel/src/drivers/i915.rs` | Achar `8086:0152` no PCI (`drivers/pci.rs`), mapear a BAR 0 (MMIO 4 MB) e a BAR 2 (aperture/GTTADR). **Pré-requisito:** generalizar as janelas MMIO — hoje só existem 2 janelas de 4 MB (`paging.rs`), e a aperture tem 256 MB (ver `docs/hardware-real-gaps.md` §5) |
| ForceWake + init | `i915.rs` | Acordar o GT (ForceWake), ler o device ID/revisão, aplicar os workarounds Gen7, carregar o render state inicial |
| GTT | `kernel/src/kernel/i915_gtt.rs` (ou dentro de `i915.rs`) | Programar `PGTBL_CTL`, montar a tabela global, alocar endereços GPU pros BOs, mapear/desmapear páginas físicas |
| GEM | `kernel/src/kernel/i915_gem.rs` | Tabela de BOs por arquivo DRM, `CREATE`/`CLOSE`/`MMAP`/`SET_DOMAIN`/`SET_CACHING`/`SET_TILING`/`GET_APERTURE` |
| Ring + execução | `kernel/src/kernel/i915_exec.rs` | Alocar o ring do RCS na GGTT, programar `RING_START`/`HEAD`/`TAIL`/`CTL`, escrever `MI_BATCH_BUFFER_START` + flush + store do seqno + `MI_USER_INTERRUPT`, poll no seqno pra saber que terminou |
| Dispatch DRM | `kernel/src/kernel/drm.rs` (estender) | `/dev/dri/card0` passa a despachar os ioctls i915 além dos virgl — mesmo padrão da Fase 7 (números de ioctl, handles por arquivo, contexto por arquivo) |
| Scanout | `kernel/src/kernel/i915_scanout.rs` (ou função no `i915.rs`) | Copiar o front buffer (BO) pro framebuffer VESA (`/dev/fb0`), com conversão de tiling se precisar |

### 5.3. O que o kernel já tem e o driver reaproveita

- PCI (`drivers/pci.rs`), MMIO (janelas — precisa generalizar, ver acima), framebuffer VESA (`drivers/vesa.rs`, `/dev/fb0`).
- O padrão do DRM do virgl (`kernel/src/kernel/drm.rs`, 776 linhas): dispatch de ioctl por número, `/dev/dri/card0`, handles GEM por arquivo, contexto por arquivo, execução síncrona (o `EXECBUFFER` submete e espera dentro do ioctl — o mesmo modelo serve pro i915 no MVP, sem fences assíncronos).
- Térmica: o sensor do pacote (MSR `0x1B1`) já cobre a GPU on-die — o risco T2 (Minecraft 3D por horas) continua valendo, ver `docs/hardware-real-gaps.md` §9.
- RAM: o alocador só usa 2 GB dos 7,7 GB — os BOs GEM saem desse pool; suficiente pro MVP (o Minecraft com heap de 512 MB + texturas cabe).

### 5.4. O que o Mesa precisa no build (quando o kernel estiver pronto)

- Rebuild do Mesa com `gallium-drivers = ['virgl', 'crocus']` (o crocus não precisa de LLVM).
- O EGL do OVSB passa a ter o crocus como driver DRI; o gl4es (Fase 12, item 7) usa o EGL + GLES 2.0 por cima, como já planejado.

---

## 6. Ordem de implementação (o que vem primeiro, o que depende do quê)

| # | Passo | Depende de | Prova (o que mostra que funcionou) |
|---|---|---|---|
| 0 | **Verificar no PC real**: `lspci -nn` no Gentoo (confirmar `8086:0152`, ver as BARs) e boot VESA pelo pendrive (Fase 11, item 11.5) | Nada | Sem isso, todo o resto é no escuro |
| 1 | PCI probe + MMIO: achar a GPU, mapear a BAR 0, ler device ID e revisão, ForceWake | 0 + generalizar janelas MMIO | Log no serial: `i915: HD 2500 8086:0152, MMIO ok` |
| 2 | GTT: programar `PGTBL_CTL`, montar a tabela global, reservar a aperture | 1 | Escrever um valor via GTTADR e ler de volta; log do tamanho da aperture |
| 3 | GEM mínimo: `CREATE`/`CLOSE`/`MMAP` + escrita/leitura de um BO pela CPU | 2 | Teste em userspace: criar BO, escrever padrão, ler de volta — igual ao `javatest` da Fase 12 |
| 4 | Ring do render (RCS): alocar o ring na GGTT, programar `START`/`HEAD`/`TAIL`/`CTL`, submeter um batch vazio (`MI_BATCH_BUFFER_END` + `MI_USER_INTERRUPT`) e esperar o seqno | 2, 3 | **Primeira prova de que a GPU executa**: o seqno avança; log `RCS executou batch vazio` |
| 5 | Workarounds Gen7 + render state inicial (lista extraída do Linux) | 4 | O batch vazio continua funcionando depois dos WAs; sem eles, o passo 6 trava ou erra |
| 6 | `EXECBUFFER2` com relocations + `GEM_BUSY`/`GEM_WAIT` + contextos (`GEM_CONTEXT_CREATE`) | 4, 5 | Teste em userspace: submeter um batch que escreve um padrão num BO e esperar — a GPU escreveu |
| 7 | Resto da ABI que o crocus chama: `GETPARAM` (chipset, softpin), `GET_APERTURE`, `SET_DOMAIN`, `SET_CACHING`, `SET_TILING`/`GET_TILING` | 6 | `eglinfo`/`glxinfo` do Mesa reconhecem o crocus (sem abrir janela ainda) |
| 8 | Mesa com crocus + primeiro triângulo: build do Mesa com `crocus`, teste de render offscreen (um triângulo num BO, lido de volta pela CPU) | 7 | **Primeiro pixel desenhado pela GPU**: o BO tem o triângulo |
| 9 | Scanout: copiar o front buffer pro framebuffer VESA e mostrar na tela | 8 | Print do desktop com o triângulo/janela 3D na tela — o marco visual da fase |
| 10 | Minecraft: gl4es + LWJGL + HotSpot (Fase 12) por cima do crocus, no PC real | 9 + Fase 12 itens 1–7 | O jogo abre e desenha o mundo (FPS a medir depois) |
| 11 | **Depois:** KMS completo (aposentar o VESA), power management (RC6/clocks), PPGTT, IRQ no lugar do poll, hangcheck + reset do engine, blitter/vídeo | 10 | Cada um é uma fase própria |

**Estimativa honesta de tamanho:** os passos 0–4 são o "olá, GPU" (dias a 1–2 semanas); 5–7 são o grosso do driver (semanas); 8–10 são integração com o Mesa e o jogo (semanas). No total, **semanas a meses** em fases, com o ciclo de teste lento porque o QEMU não emula a HD 2500 — todo teste de 3D é no PC real (gabicnt-2). Não há atalho: nenhum outro kernel hobby tem um i915 pronto pra copiar (o Fuchsia só cobre Gen8/9, o lil só faz display, o Haiku só faz modesetting).

---

## 7. Maiores riscos

| # | Risco | Por quê | Mitigação |
|---|---|---|---|
| R1 | **GPU trava sem recuperação** | Um batch ruim (endereço errado, comando inválido, WA faltando) pendura o engine; sem hangcheck/reset, só reboot resolve | Começar com batches mínimos e conhecidos; watchdog por seqno com timeout + reset do ring (escrever `RING_CTL` e re-init) antes de aceitar batches do Mesa |
| R2 | **Workarounds Gen7 incompletos** | A lista só existe no código do Linux; pular um WA dá hang silencioso ou render errado, e o sintoma não diz qual WA faltou | Extrair a lista completa do `intel_workarounds.c` + `gen7_renderstate.c` do Linux e aplicar todos os de Gen7/IVB, mesmo sem entender cada um; testar cada WA ligado/desligado se houver hang |
| R3 | **Relocations erradas** | Se o kernel calcular o endereço final errado, a GPU lê/escreve no lugar errado — corrupção silenciosa ou fault | Testar relocations com um batch conhecido (o teste do passo 6) antes de ligar o Mesa; o Mesa tem modo de debug que mostra os endereços |
| R4 | **Tiling** | Superfícies Gen7 usam X-tiling; se o kernel ou o scanout ignorar o tiling, a imagem sai embaralhada | Implementar `SET_TILING`/`GET_TILING` de verdade (fence registers) e testar o scanout com uma superfície tiled conhecida |
| R5 | **Ciclo de teste só no PC real** | O QEMU não tem `-device` pra HD 2500; cada teste exige bootar o PC pelo pendrive e olhar a tela | Manter o VESA funcionando como fallback (se o i915 falhar, o desktop 2D continua); logs no serial + no pendrive pra debugar sem tela |
| R6 | **Térmica (T2)** | Minecraft 3D por horas = CPU+GPU no mesmo die; sem PM, a GPU não baixa clock sozinha | Sensor do pacote + limites 85/95 °C (`thermal.rs`) + `temp`; validar com sessão longa quando o 3D chegar; ventilar o PC (ver `docs/hardware-real-gaps.md` §9) |
| R7 | **Aperture/BAR maior que as janelas MMIO** | O kernel só tem 2 janelas de 4 MB; a BAR da aperture tem 256 MB | Generalizar pra N janelas antes do passo 1 (trabalho pequeno, já mapeado no gaps §5) |
| R8 | **Escopo crescendo** | "Já que estamos aqui, vamos fazer KMS / PM / Vulkan / execlists" — cada um é outro projeto | Travar o MVP no que está na seção 5: render-only, sem KMS, sem PM, sem execlists; o resto é fase posterior, com decisão do usuário |

---

## 8. Fontes

- Intel Open Source Graphics PRM, Gen7 (Ivy Bridge) — espelho: https://kiwitree.net/~lina/intel-gfx-docs/prm/ (git: https://gitlab.freedesktop.org/linyaa/intel-gfx-docs) — Vol 1 Part 2 (MMIO, GTT, PPGTT), Vol 1 Part 6 (GT Interface Registers), Vol 3 Parts 3/4 (display), Vol 4 (subsystem/cores, EU ISA), Vol 2c (Command Reference: Registers, Haswell — os offsets do ring são os mesmos da Gen7).
- Documentação do driver i915 no kernel Linux: https://www.kernel.org/doc/html/latest/gpu/i915.html — "Intel GPU Basics" (engines, GEM, execbuffer, contextos, GTT/PPGTT).
- `drivers/gpu/drm/i915/gem/i915_gem_execbuffer.c` (Linux) — comentário `DOC: User command execution` (fases do execbuffer, relocations, submissão).
- `drivers/gpu/drm/i915/intel_ringbuffer.c` (Linux, versão antiga) — `gen6_ring_dispatch_execbuffer`, `intel_init_render_ring_buffer` (RCS, `MI_BATCH_BUFFER_START`).
- Mesa 25.2.8, árvore local `xorg-build/mesa-25.2.8`: `src/gallium/drivers/crocus/crocus_batch.c` (submissão via `I915_GEM_EXECBUFFER2`), `src/gallium/drivers/crocus/crocus_screen.c` (`GET_APERTURE`), `src/intel/common/intel_gem.c` (gerenciador GEM), `src/gallium/winsys/crocus/drm/crocus_drm_winsys.c`, `include/drm-uapi/i915_drm.h` (números dos ioctls).
- managarm `lil` (biblioteca leve de modesetting Intel, Ivy Bridge LVDS): https://github.com/managarm/lil
- Driver de GPU Intel do Fuchsia (`drivers/gpu/msd-intel-gen` — Gen8/Gen9, referência de arquitetura fora do Linux): https://fuchsia.googlesource.com/garnet/+/HEAD/drivers/gpu/msd-intel-gen/ (teste do engine command streamer com os registradores do ring: `RING_TAIL 0x2030`, `RING_HEAD 0x2034`, `RING_START 0x2038`, `RING_CTL 0x203C`).
- Haiku `intel_extreme` (modesetting Ivy Bridge, HD 2500 `8086:0152`): ticket #13669, https://dev.haiku-os.org/ticket/13669
- `i915_pciids.h` do libdrm (`INTEL_IVB_D_GT1_IDS`: `0x0152` GT1 desktop): https://chromium.googlesource.com/chromiumos/third_party/libdrm/+/refs/heads/main/intel/i915_pciids.h
- Projeto edos, `doc/HARDWARE-ROADMAP.md` (ordem de trabalho pra GPU num hobby OS; "A real GPU driver (i915, amdgpu). Each is larger than this entire kernel."): https://github.com/edg-l/edos/blob/HEAD/doc/HARDWARE-ROADMAP.md
- Relatórios irmãos do OVSB: `docs/minecraft-1.7.10-investigacao.md` (§6 hardware, §8 bloqueadores, §10 progresso) e `docs/hardware-real-gaps.md` (§1 vídeo, §5 boot/MMIO, §9 térmica).
- `kernel/src/kernel/drm.rs` (DRM do virgl, Fase 7 — o padrão de dispatch de ioctl a seguir) e `docs/kernel-toca-check.md`.

---

## 9. O que NÃO foi verificado (limites desta pesquisa)

- Nada foi testado no PC real: o `lspci` do gabicnt-2 nunca foi rodado (o SSH da VM pro PC está bloqueado), então o `8086:0152` e as BARs são o esperado pra um i3-3220, não o medido. O passo 0 da seção 6 existe por isso.
- A lista exata de workarounds Gen7 não foi extraída — só apontado onde ela está (`intel_workarounds.c`, `gen7_renderstate.c`); extrair é trabalho da implementação.
- Não foi medido o tamanho em linhas do i915 do Linux — "centenas de milhares de linhas" é ordem de grandeza, não contagem.
- Não foi verificado se o crocus 25.2.8 precisa de mais alguma coisa além dos ioctls listados na seção 3 (a lista veio de grep no código; o teste real é o passo 7 — o `eglinfo` diria o que falta).
