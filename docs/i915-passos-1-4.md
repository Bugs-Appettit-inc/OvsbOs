# Driver i915 (HD 2500) — passos 1–4

**Data:** 2026-12-13. **Status: implementado, aguardando prova no PC real.**
**Alvo:** Intel HD Graphics 2500 (Ivy Bridge GT1, Gen7), PCI ID `8086:0152`.
**Base:** `docs/i915-hd2500-pesquisa.md` (plano, §6) e
`docs/i915-gen7-workarounds.md` (13 workarounds + render state).

> **O que isto é e o que não é.** MVP só da metade de render: PCI +
> MMIO, GTT, GEM mínimo, ring RCS + batch vazio. Sem KMS, sem power
> management, sem EXECBUFFER2 (passo 6), sem workarounds de contexto/
> GT (passo 5, exceto os 3 writes de init do ring), sem render state
> (passo 5). O display continua no VESA 2D.
>
> **Todo teste de 3D é no PC real.** O QEMU não emula a HD 2500: sem
> `8086:0152` no PCI o driver desliga limpo (`i915: ausente`) e o
> resto do sistema segue normal. Nada abaixo foi provado numa GPU de
> verdade — a prova é o usuário bootando o pendrive no gabicnt-2.

## Passo 1 — PCI/MMIO + ForceWake

**Arquivos:** `kernel/src/drivers/i915.rs` (novo),
`kernel/src/drivers/pci.rs` (+`write16`),
`kernel/src/kernel/paging.rs` (janelas MMIO generalizadas),
`kernel/src/kernel/addrspace.rs` (`sync_mmio_windows`).

- **Janelas MMIO generalizadas (pré-requisito):** antes só havia 2
  janelas de 4 MB (slots 0/1, entradas 510/511 e 508/509 da PD).
  Agora `map_mmio_window_n(phys, slot)` com aritmética
  (`entrada = 510 − 2·slot`, `VA = 0x3FC00000 − slot·4 MB`), até 8
  slots (PD 496..511, VA 0x3E000000..0x40000000). `map_mmio_window`
  (slot 0, virtio-gpu) e `map_mmio_window2` (slot 1, xHCI) mantêm o
  comportamento idêntico. O `invlpg` agora invalida só as duas bases
  do slot mapeado (antes invalidava 4 bases fixas — as outras duas
  pertencem ao slot 1, ainda não mapeado na hora do slot 0).
- **`sync_mmio_windows` copia só as janelas:** antes copiava as
  entradas 508..511 sempre; agora copia 496..511 pulando as
  entradas identidade (`entry & !0x60 == idx·2 MB | 0x87`) — copiar
  uma entrada identidade com `& !PTE_USER` tiraria o acesso do
  userspace àquela RAM.
- **Slots i915:** 2 = BAR 0 (MMIO), 3 = tabela GTT, 4 = fatia da
  aperture. Total usado: 5 (0 virtio-gpu, 1 xHCI, 2–4 i915).
- **Probe:** `pci::find(0x8086, 0x0152)` → lê device/revisão, liga
  MEM+BUS_MASTER no command (0x04) com o novo `pci::write16` (um
  `write32` em 0x04 escreveria também no status 0x06,
  write-1-to-clear). Tamanho das BARs por probe padrão (escreve
  0xFFFFFFFF, lê a máscara, restaura); aperture fora de 64–512 MB
  ou não-potência-de-2 cai para 256 MB com aviso.
- **ForceWake (Linux v4.19 `intel_uncore.c`, IVB):** zera FORCEWAKE
  (0xA18C), posting-read ECOBUS (0xA180), tenta o MT
  (FORCEWAKE_MT 0xA188 = `0x00010001`, poll FORCEWAKE_MT_ACK
  0x130040 bit 0); se o ECOBUS não tiver `FORCEWAKE_MT_ENABLE`
  (bit 5), fallback para o FORCEWAKE simples (poll FORCEWAKE_ACK
  0x130090 bit 0). Depois espera o GT thread C0
  (GEN6_GT_THREAD_STATUS_REG 0x13805c, máscara 0x7 == 0).
  Todos os waits têm teto em polls (o PIT pode não estar contando
  no init). O put escreve `0x00010000` no mesmo registrador.
- **Init no `main.rs`:** `i915::init()` depois do xHCI, antes do
  netdev. Retorna 0 (OK), −1 (ausente — esperado no QEMU) ou −2
  (presente mas falhou — desliga o driver sem travar o boot).

**Prova:** log de boot `Fase 12 - i915: HD 2500 8086:0152 rev …,
BAR0=0x… BAR2=0x…` + `ForceWake OK (MT|simples)`. **No QEMU:**
`Fase 12 - i915: ausente` (provado — ver § Provas).

## Passo 2 — GTT

**Arquivo:** `kernel/src/drivers/i915_gtt.rs` (novo).

- **PTE Gen6/7 (32 bits):** VALID bit 0, cache bits 2:1
  (01 = UNCACHED, 10 = LLC, 11 = L3+LLC), endereço bits 31:12.
  O MVP mapeia tudo **UNCACHED** (mais lento, sem risco de
  incoerência CPU↔GPU).
- **Alocador GGTT first-fit:** free-list de até 32 faixas, split no
  alloc, insert no free, sem coalescing. Base = `max(16 MB,
  align_up(fim do uso do BIOS, 1 MB))` — o `init()` varre a tabela
  (lida via PGTBL_CTL 0x02020, endereço nos bits [31:12]) para
  achar o maior PTE usado pelo BIOS e não pisar no display/stolen.
- **Sem invalidação de TLB da GTT em map/unmap:** a GPU só lê os
  PTEs durante execução; a TLB é invalidada no init do ring (passo
  4) e antes de cada submit (passo 6).
- **`test_aperture()`:** aloca 1 frame, mapeia na GGTT, escreve
  `0xDEADBEEF / 0x12345678 / 0xA5A5A5A5` via GTTADR (janela 4,
  BAR 2 + GGTT) e confere na RAM pelo backing.

**Prova:** log `GTT tabela=0x… PGTBL_ER=0x…` +
`GTT pronta, alocador a partir de GGTT 0x…` + `prova GTTADR OK`.
**Só no PC real.**

## Passo 3 — GEM mínimo

**Arquivo:** `kernel/src/drivers/i915_gem.rs` (novo).
**Extensão:** `kernel/src/kernel/drm.rs` (ioctls i915).

- **Tabela própria de BOs** (32, por arquivo; `next_handle` por
  slot): `create` arredonda para página, `frame_alloc_contig`,
  zera, mapeia na GGTT, devolve handle; `close` desmapeia e libera;
  `close_all_for_file` no `drm::file_close`; `lookup` para o mmap.
  Backing contíguo (mesmo padrão do virgl). Sem cap artificial
  além da aperture/RAM (ENOMEM quando não couber).
- **Ioctls novos no `drm.rs`** (números do header UAPI do Mesa
  25.2.8, o que o crocus usa; o kernel despacha só por `cmd &
  0xFF`):
  - `GETPARAM` 0x46 — `drm_i915_getparam` (16 B): param s32 @0,
    value `int*` @8. Valores honestos p/ os passos 1–4:
    CHIPSET_ID → 0x0152, HAS_GEM → 1, HAS_LLC → 1,
    HAS_RELAXED_FENCING → 1, REVISION → revisão PCI,
    SUBSLICE_TOTAL → 1, EU_TOTAL → 6, **HAS_EXECBUF2 → 0**
    (ainda não existe — vira 1 no passo 6),
    HAS_ALIASING_PPGTT → 0, HAS_EXEC_SOFTPIN → 0, resto → 0;
    parâmetro desconhecido → −EINVAL.
  - `GEM_CREATE` 0x5B — size u64 @0 (in; devolve arredondado),
    handle u32 @8 (out).
  - `GEM_MMAP_OFFSET` 0x64 — handle u32 @0, offset u64 @8 (out).
    Offset codificado `((slot+1)<<32)|(handle<<12)`, mesmo esquema
    do `mmap_lookup`.
  - `GEM_GET_APERTURE` 0x63 — aper_size u64 @0, aper_available
    u64 @8 (GGTT livre).
  - ENOTTY (−25) por enquanto: GEM_MMAP 0x5E, SET_DOMAIN,
    SET_TILING/GET_TILING, EXECBUFFER2, BUSY, WAIT, THROTTLE,
    CONTEXT_CREATE, SET_CACHING (passos 6–7).
- **Roteamento por presença do dispositivo:** os números 0x40+
  colidem com os do virgl (ex.: 0x46 = GETPARAM i915 vs
  TRANSFER_FROM_HOST virgl). Com o i915 presente, o braço com
  guarda no `ioctl_drm` despacha os i915 antes dos virgl; sem
  i915, o comportamento é o de sempre (QEMU). `VERSION` devolve
  "i915"/"20180719"/"Intel Graphics", 1.6.0, quando o i915 está
  presente. `GEM_CLOSE` (0x09, genérico) tenta o virgl e depois o
  i915. `mmap_lookup` tenta a tabela virgl e depois a i915 (o
  trecho comum pa/size→VA virou o helper `map_shared`).
- **Teste userspace:** `userland/i915test.c` (novo, modelo
  `drm-test.c`, base `-Ttext` 0x30200000, `/bin/i915test` no
  initramfs com `dev-tests`): open → VERSION "i915" → GETPARAM
  CHIPSET_ID == 0x0152 → GET_APERTURE ≥ 128 MB → GEM_CREATE 1 MB
  → GEM_MMAP_OFFSET → mmap SHARED → escreve o padrão e lê de
  volta → GEM_CLOSE. Saída 0 = OK, 1 = falha (passo + errno),
  **3 = sem i915 (esperado no QEMU)**.

**Prova:** `/bin/i915test` com saída 0 no PC real. **Só no PC real.**

## Passo 4 — Ring RCS + batch vazio

**Arquivo:** `kernel/src/drivers/i915_exec.rs` (novo).

Sequência do Linux v4.19 (`intel_ringbuffer.c`) como receita:

- **Recursos:** ring 32 páginas (128 KiB), HWS 1 página, scratch
  1 página — todos contíguos, zerados, mapeados na GGTT.
- **`stop_ring`:** MI_MODE (0x209c) = `0x01000100` (masked-enable
  STOP_RING bit 8); espera MODE_IDLE (bit 9) em RING_MI_MODE;
  HEAD=TAIL; HEAD=0; TAIL=0; CTL=0; ok se `(HEAD & 0x001FFFFC)==0`.
  (Se o idle não setar com o ring vazio, o Linux segue se
  HEAD==TAIL — mesmo fallback aqui.)
- **HWS (Gen7 RCS):** `RING_HWSTAM` (0x20a8) = `0xFFFFFFFE`;
  `RENDER_HWS_PGA_GEN7` (**0x04080** — atenção: o §6.2 do relatório
  de workarounds cita 0x2080, que é a fórmula Gen5; o correto p/
  Gen7 RCS é 0x4080, confirmado no v4.19) = HWS_GGTT; posting
  read; flush de TLB via `RING_INSTPM` (0x20c0) = `0x02200220`
  (masked-enable TLB_INVALIDATE bit 9 + SYNC_FLUSH bit 5), espera
  o bit 5 limpar.
- **Ring:** `RING_START` (0x2038) = ring GGTT; HEAD=0; TAIL=0;
  readback do TAIL; `RING_CTL` (0x203c) = `0x0001F001`
  (128 KiB − 4 KiB | VALID); espera RING_VALID; MI_MODE
  masked-disable STOP_RING (`0x01000000`).
- **Init do engine (`init_render_ring` Gen7):** MI_MODE =
  `0x40004000` (E6, ASYNC_FLIP_PERF_DISABLE bit 14);
  `RING_MODE_GEN7` (0x229c) = `0x28002800` (E4, TLB explicita bit
  13 + replay bit 11); INSTPM = `0x00800080` (C1, FORCE_ORDERING
  bit 7). Os outros WAs (G1–G4, E1–E3, E5, C2–C3) são o passo 5.
- **Prova — batch vazio no próprio ring** (só comandos MI, não
  precisa de render state, que é passo 5):
  ```
  MI_BATCH_BUFFER_END      0x05000000
  MI_STORE_DWORD_INDEX     0x10800001
  HWS_SEQNO_INDEX << 2     0x80
  seqno                    1
  MI_USER_INTERRUPT        0x01000000   (0x02<<23 — corrigido)
  ```
  TAIL = 20; poll do dword 0x20 da HWS page até == 1 (teto de
  2 M polls). Em timeout, parka o ring (CTL=0) e retorna erro
  **sem travar o boot**. O `HWS_SEQNO_INDEX` 0x20 é o slot de
  seqno do kernel — o define não foi localizado nos headers
  buscados (ver relatório §9); CPU e GPU usam o mesmo offset, o
  que é autoconsistente para o MVP.

**Prova:** log `RCS executou batch vazio (seqno 1, head 0x…)`.
**Só no PC real — é a primeira prova de que a GPU executa.**

## Provas

### No QEMU (regressão) — feito 2026-12-13

- `cargo check` passa (só warnings pré-existentes do padrão
  `static mut` + 3 do mesmo padrão em `i915_gem.rs`).
- `make iso DEV_TESTS=1` OK — `build/ovsbos-orra.iso`, 102.643.712
  bytes; `/bin/i915test` embutido (confirmado por `strings`
  no `kernel.elf`: `i915test OK`, `i915test: sem i915 (VERSION=`).
- Boot QEMU (durável, `-m 1024 -vga virtio -display none`,
  `-serial file:`): **`Fase 12 - i915: ausente`** no log — o driver
  desliga limpo sem 8086:0152 e o boot segue (xHCI, netdev,
  user_test rodam depois dele). Sem panic/EXC/SEGFAULT no log.
- **BLOQUEADOR — o boot NÃO chega ao prompt `ovsb# ` (nem ao
  `/bin/i915test`) nesta árvore, e NÃO é culpa do i915:**
  o boot morre com `KSTACK-CANARY pid=1 name=/bin/init
  kstack_top=0xe005000 canary=0xffc0c0c0ffc0c0c0 (esperado
  0x4b535441434b5f47)` + `SCHED-TRACE total=0` e o kernel para no
  `cli; hlt` do `kstack_canary_fail` (process.rs). Reproduzido
  2/2 boots, valor idêntico.
  - **Mecanismo (provado pelos símbolos):** o `SCANOUT_PIXELS`
    (BSS, `[u32; 1920*1080 + 262144]` = 9.342.976 bytes) nesta
    build começa em **0xDE3F030** e vai até 0xE6C8030 — ou seja,
    **cobre a arena fixa de stacks de kernel
    (0xE000000–0xE200000, process.rs)**. O canário do PID 1 fica
    em 0xE001000, dentro do buffer do framebuffer. O padrão de
    teste do VESA (a cor `0xFFC0C0C0` é `bars[7]` em
    `vesa.rs:475`) escreve por cima do canário; o check a cada
    troca de contexto pega e para tudo. O i915 nunca executa no
    QEMU — o gatilho é o crescimento da imagem do kernel (a
    frente de rede, com +450 linhas no xhci + netdev/rndis/
    thermal novos, mais este driver) empurrando o BSS para cima
    de 0xE000000.
  - **A/B (kernel limpo `f1554a1`, mesma userland, mesma linha
    de QEMU):** `SCANOUT_PIXELS` em 0xD34000C (termina em
    0xDC2900C, sem sobreposição) — o boot passa do teste de
    canário e chega aos processos do desktop (xwallpaper etc.).
    O A/B também não chegou ao prompt `ovsb# ` em 300 s, então
    a demora do prompt é pré-existente/ambiental (TCG lento e/ou
    QEMU mínimo sem disco), separada do canário.
  - **O que falta para destravar:** um fix de layout (mover a
    arena de kstacks para cima, tirar o `SCANOUT_PIXELS` do BSS
    para alocação em runtime, ou um assert de link-time
    `fim-do-BSS < KERNEL_STACK_ARENA`). É trabalho fora dos
    passos 1–4 e afeta todas as frentes — precisa de decisão do
    Igor antes de mexer (não foi feito aqui para não tocar em
    código de outras frentes nem no layout do kernel por conta
    própria).
  - Consequência direta: **o `/bin/i915test` (saída 3 esperada
    no QEMU) não foi rodado nesta sessão** — sem boot até o
    prompt, não há shell para rodá-lo. O teste userspace segue
    válido para o PC real (onde o VESA usa a tag do Multiboot2,
    não o SCANOUT_PIXELS do virtio-gpu — mas o layout do BSS é
    o mesmo, então o fix de layout também é pré-requisito do
    teste no pendrive; ver § PC real).

### No PC real (pendente — usuário testa no pendrive)

1. **Pré-requisito: o fix de layout do § Provas/QEMU.** O
   `SCANOUT_PIXELS` em BSS cruza a arena de kstacks nesta árvore;
   no PC real o display é VBE (não virtio-gpu), mas o BSS é o
   mesmo e o canário pode corromper do mesmo jeito se o padrão
   de teste ou o splash escrever na região. Não entregar pendrive
   com esta árvore antes do fix.
2. Bootar o pendrive no gabicnt-2 (BIOS com integrada primária,
   monitor na saída da placa-mãe).
3. No log serial (se houver) ou na tela: `HD 2500 8086:0152`,
   `ForceWake OK`, `prova GTTADR OK`, `RCS executou batch vazio
   (seqno 1)`.
4. No shell: `/bin/i915test` → `i915test OK`, saída 0.
5. Se algum passo falhar, o log diz qual (`ForceWake TIMEOUT`,
   `prova GTTADR FALHOU`, `batch vazio TIMEOUT (seqno nao
   avancou)`, `ring RCS FALHOU (N)`) e o sistema segue no VESA 2D.

## O que falta (depois dos passos 1–4)

- **Passo 5:** workarounds Gen7 completos (C1–C3, G1–G4, E1–E6 —
  valores já calculados em `docs/i915-gen7-workarounds.md`) +
  render state de 240 dwords (`gen7_renderstate.c`, Anexo A).
- **Passo 6:** EXECBUFFER2 + relocations + contextos.
- **Passo 7:** resto da ABI (SET_DOMAIN, SET_CACHING,
  SET_TILING/GET_TILING, BUSY/WAIT, MMAP_GTT).
- **Passo 8:** Mesa com crocus + primeiro triângulo.
- **Passo 9:** scanout (copiar o buffer renderizado p/ o
  framebuffer VESA). **Passo 10:** Minecraft. **Passo 11:**
  KMS/PM/PPGTT/IRQ/hangcheck.
- **Passo 0 pendente do usuário:** `lspci -nn` no Gentoo para
  confirmar `8086:0152` e as BARs antes do teste no pendrive.

## Commits (sem push — proxy bloqueia SSH)

- OvsbK (`kernel/`): **`b13b840`** — 8 arquivos, 1405 inserções:
  `paging.rs`, `addrspace.rs`, `pci.rs`, `drm.rs`,
  `drivers/i915.rs`, `drivers/i915_gtt.rs`,
  `drivers/i915_gem.rs`, `drivers/i915_exec.rs`.
- OvsbOs (raiz): commit mais recente da raiz (ver `git log`) —
  6 arquivos, 1570 inserções: `userland/i915test.c`,
  `docs/i915-passos-1-4.md` (este arquivo), espelho dos 4 arquivos
  novos do driver.
- **Não commitados (de propósito):** `drivers/mod.rs`,
  `kernel/main.rs`, `kernel/initramfs.rs`, `userland/Makefile` —
  têm mudanças não commitadas da frente de rede; as linhas do
  i915 em cada um ficam como working-tree até a frente de rede
  commitar. **Consequência: o commit `b13b840` sozinho não
  compila** (os módulos não estão declarados no `mod.rs` nem o
  init chamado no `main.rs`) — o glue entra quando a rede
  commitar. O espelho do resto do kernel na raiz segue com o lag
  pré-existente.
