# Workarounds Gen7/IVB + estado inicial de render do i915 — extração do Linux

- **Data da extração:** 2026-12-13
- **Escopo:** só pesquisa/extração — nada implementado, nada commitado.
- **Alvo:** Intel HD Graphics 2500, Ivy Bridge GT1, Gen7, PCI ID `8086:0152` (OvsbOS-ORRA, Fase 12, passo 5).
- **O que isto é:** a lista completa de workarounds Gen7/IVB do driver i915 do Linux, com registrador (offset + nome), valor exato de 32 bits a escrever, condição e nome/ID do WA — mais a sequência de init do ring RCS e o estado inicial de render (`gen7_renderstate.c`) decodificado comando a comando.
- **O que isto NÃO é:** código pronto nem port. Os valores são dados extraídos do código-fonte do Linux (GPL-2.0) e do PRM da Intel; reescrever a sequência em Rust a partir daqui é o trabalho da implementação.

## Resumo executivo

- **13 workarounds/tunings aplicados** na IVB GT1 (HD 2500), em 3 listas: **3 de contexto** (reaplicados por contexto), **4 de GT** (MMIO, uma vez no init) e **6 de engine RCS** (MMIO, uma vez no init do engine) — tabelas §1, §2, §3.
- **1 workaround explicitamente PROIBIDO na GT1:** HiZ Raw Stall Optimization — o código do Linux tem `if (0)` com o comentário *"causes HiZ corruption on ivb:gt1"* (§4). É a armadilha clássica: o mesmo bit é ligado no Haswell.
- **1 correção ao relatório de pesquisa:** `MI_USER_INTERRUPT` vale **`0x01000000`**, não `0x02000000` como constava em `/tmp/i915-hd2500-pesquisa.md` §2.3 (`MI_INSTR(0x02,0)` = `0x02<<23`).
- **Render state:** o `gen7_renderstate.c` é um batch pré-gerado de **240 dwords (960 bytes)**, inalterado desde 2014 (gerador `intel-gpu-tools-1.8-220-g01153e7`): 140 dwords de comandos (31 comandos 3DSTATE/MI + `3DPRIMITIVE` dummy) e 100 dwords de área de estado, com 4 relocs. Decodificação completa em §6.
- **Diferença entre versões:** no Linux **v6.12**, 2 dos WAs de contexto ainda viviam na lista de engine (aplicados uma vez via MMIO); no **master (7.4-rc6)** foram movidos para a lista de contexto (re-emitidos por contexto via `MI_LOAD_REGISTER_IMM`). O conjunto é o mesmo; o mecanismo mudou (§5).

## Como ler as tabelas

**Convenção de escrita mascarada (registradores "masked"):** a maioria desses registradores tem os 16 bits altos como máscara — escrever `(máscara << 16) | valor` altera só os bits da máscara, sem read-modify-write. As funções do Linux:

| Função no Linux | O que escreve no registrador (32 bits) |
|---|---|
| `wa_masked_en(reg, bits)` | `(bits << 16) \| bits` — liga os bits |
| `wa_masked_dis(reg, bits)` | `(bits << 16) \| 0` — desliga os bits |
| `wa_masked_field_set(reg, mask, val)` | `(mask << 16) \| val` — escreve o campo |
| `wa_write(reg, val)` | RMW: limpa tudo (`~0`) e escreve `val` |
| `wa_write_clr(reg, bits)` | RMW: limpa `bits`, resto preservado |
| `wa_write_clr_set(reg, clr, set)` | RMW: limpa `clr`, liga `set` |

(`REG_MASKED_FIELD(mask, val) = (mask<<16)|val`, `REG_MASKED_FIELD_ENABLE(a) = (a<<16)|a`, `REG_MASKED_FIELD_DISABLE(a) = (a<<16)|0` — `include/drm/intel/reg_bits.h`.)

A coluna **"Valor a escrever"** já traz o dword final calculado. A coluna **"Efeito"** traz o resultado lógico (bits ligados/desligados após a escrita). Offsets são relativos à BAR 0 (MMIO). Registradores de engine usam a base do RCS: `RENDER_RING_BASE = 0x2000`.

## 1. Workarounds de contexto — `gen7_ctx_workarounds_init()` (RCS, por contexto)

Fonte: `drivers/gpu/drm/i915/gt/intel_workarounds.c`, função `gen7_ctx_workarounds_init()`.

**Como o Linux aplica:** a cada criação/troca de contexto, o driver emite no ring `MI_LOAD_REGISTER_IMM(n)` seguido de pares `(offset, valor)` (`intel_engine_emit_ctx_wa()`), precedido de um flush (`emit_flush(EMIT_BARRIER)`). Para registradores mascarados o valor emitido é o dword da tabela (máscara no alto). Como o MVP do OvsbK tem um único contexto global, aplicar esses 3 uma vez via MMIO no init equivale ao que o Linux v6.12 fazia (ver §5).

| # | WA (nome no código) | Registrador | Offset | Valor a escrever | Efeito | Condição |
|---|---|---|---|---|---|---|
| C1 | *(sem nome "Wa" no código — "force sync command ordering", commit `487020e7`, Gen6+)* | `INSTPM` (`RING_INSTPM(RCS)` = base `0x2000` + `0xc0`) | `0x20c0` | `0x00800080` | Liga `INSTPM_FORCE_ORDERING` (bit 7) — ordena comandos de sincronização com estado 3D e primitivas | Gen7 todo (Gen6+) |
| C2 | `WaDisable_RenderCache_OperationalFlush:ivb,vlv,hsw` | `CACHE_MODE_0_GEN7` | `0x7000` | `0x00010000` | Desliga `RC_OP_FLUSH_ENABLE` (bit 0) — desabilita o flush operacional do render cache | Gen7 (IVB/VLV/HSW) |
| C3 | `WaDisable4x2SubspanOptimization:ivb,hsw` | `CACHE_MODE_1` | `0x7004` | `0x00400040` | Liga `PIXEL_SUBSPAN_COLLECT_OPT_DISABLE` (bit 6) — desabilita a otimização de subspan 4x2 | Gen7 (IVB/HSW). O comentário no código diz que a BSpec exige ligar mesmo o WA não estando listado para VLV |

## 2. Workarounds de GT — `ivb_gt_workarounds_init()` (MMIO, uma vez no init)

Fonte: `drivers/gpu/drm/i915/gt/intel_workarounds.c`, função `ivb_gt_workarounds_init()`, chamada por `intel_gt_init_workarounds()` quando `IS_IVYBRIDGE`. Aplicados via MMIO com ForceWake (`intel_gt_apply_workarounds()` → `wa_list_apply()`), e re-aplicados após reset completo do GT.

| # | WA (nome no código) | Registrador | Offset | Valor a escrever | Efeito | Condição |
|---|---|---|---|---|---|---|
| G1 | `WaDisableRHWOOptimizationForRenderHang:ivb` | `GEN7_COMMON_SLICE_CHICKEN1` | `0x7010` | `0x04000000` | Desliga `GEN7_CSC1_RHWO_OPT_DISABLE_IN_RCC` (bit 10) — desabilita otimização RHWO no RCC (hang de render) | Só IVB |
| G2 | `WaApplyL3ControlAndL3ChickenMode:ivb` | `GEN7_L3CNTLREG1` | `0xb01c` | `0x3C47FF8C` | Escrita total (`GEN7_WA_FOR_GEN7_L3_CONTROL` = `0x3C47FF8C`) — controle do L3 | Só IVB |
| G3 | `WaApplyL3ControlAndL3ChickenMode:ivb` (mesmo WA, 2º registrador) | `GEN7_L3_CHICKEN_MODE_REGISTER` | `0xb030` | `0x20000000` | Escrita total (`GEN7_WA_L3_CHICKEN_MODE` = `0x20000000`) — chicken mode do L3 | Só IVB |
| G4 | `WaForceL3Serialization:ivb` | `GEN7_L3SQCREG4` | `0xb034` | RMW: limpar bit 27 (`0x08000000`) | Desliga `L3SQ_URB_READ_CAM_MATCH_DISABLE` (bit 27) — força serialização no L3 | Só IVB |

## 3. Workarounds de engine (RCS) — `rcs_engine_wa_init()` (MMIO, uma vez no init do engine)

Fonte: `drivers/gpu/drm/i915/gt/intel_workarounds.c`, função `rcs_engine_wa_init()`, chamada por `intel_engine_init_workarounds()` quando `engine->class == RENDER_CLASS`. Aplicados via MMIO no init do engine (e re-aplicados após reset do engine). Só os blocos cuja condição casa com IVB/Gen7 estão listados — o resto da função é Gen8+ e não se aplica.

| # | WA (nome no código) | Registrador | Offset | Valor a escrever | Efeito | Condição |
|---|---|---|---|---|---|---|
| E1 | `WaDisableEarlyCull:ivb` | `_3D_CHICKEN3` | `0x2090` | `0x04000400` | Liga `_3D_CHICKEN_SF_DISABLE_OBJEND_CULL` (bit 10) — desabilita early cull no SF | Só IVB |
| E2 | `WaVSThreadDispatchOverride:ivb,vlv` | `GEN7_FF_THREAD_MODE` | `0x20a0` | RMW: limpar `0x0077070`, ligar `0x0` | Zera os 3 campos de scheduling (`GEN7_FF_TS_SCHED_HW` bits 16–18 = 0, `GEN7_FF_VS_SCHED_HW` bits 12–14 = 0, `GEN7_FF_DS_SCHED_HW` bits 4–6 = 0) — dispatch por hardware em TS/VS/DS | IVB/VLV |
| E3 | `WaDisablePSDDualDispatchEnable:ivb` | `GEN7_HALF_SLICE_CHICKEN1` | `0xe100` | `0x00080008` | Liga `GEN7_PSD_SINGLE_PORT_DISPATCH_ENABLE` (bit 3) — dispatch de PSD por porta única | **Só IVB GT1** (`INTEL_INFO->gt == 1`) — a HD 2500 É GT1, então APLICA; HD 4000 (GT2) não |
| E4 | `WaBCSVCSTlbInvalidationMode:ivb,vlv,hsw` | `RING_MODE_GEN7(RCS)` = base `0x2000` + `0x29c` | `0x229c` | `0x28002800` | Liga `GFX_TLB_INVALIDATE_EXPLICIT` (bit 13) + `GFX_REPLAY_MODE` (bit 11) — invalidação explícita de TLB | Gen7 todo (IVB/VLV/HSW) |
| E5 | *(sem nome de WA — tuning do BSpec, "performance guide": "BSpec recommends 8x4 when MSAA is used, however in practice 16x4 seems fastest")* | `GEN7_GT_MODE` | `0x7008` | `0x02800200` | Campo WIZ hashing: máscara `GEN6_WIZ_HASHING_MASK` = `0x280` (bits 9 e 7), valor `GEN6_WIZ_HASHING_16x4` = `0x200` (bit 9) — hashing 16x4 | Gen7 todo |
| E6 | `WaDisableAsyncFlipPerfMode:snb,ivb,hsw,vlv` | `RING_MI_MODE(RCS)` = base `0x2000` + `0x9c` | `0x209c` | `0x40004000` | Liga `ASYNC_FLIP_PERF_DISABLE` (bit 14) — necessário para usar `MI_WAIT_FOR_EVENT` no command streamer (o comentário diz que já deve vir `1` por default em todos os produtos) | Gen6–7 |

## 4. O que NÃO aplicar — armadilha da GT1

| WA | Registrador | Por que não |
|---|---|---|
| HiZ Raw Stall Optimization (`HIZ_RAW_STALL_OPT_DISABLE`, bit 2 de `CACHE_MODE_0_GEN7` = `0x7000`) | `0x7000` | O código do Linux tem o bloco dentro de `if (0)` com o comentário *"causes HiZ corruption on ivb:gt1"*. No Haswell o mesmo bit É ligado (`WaSampleCChickenBitEnable` não — é outro bloco: em HSW o Linux faz `wa_masked_dis(CACHE_MODE_0_GEN7, HIZ_RAW_STALL_OPT_DISABLE)`). Na IVB **GT1** (a HD 2500) ligar esse bit corrompe o HiZ. Não escrever `0x00040000` em `0x7000`. |

## 5. Diferença entre Linux v6.12 e master (7.4-rc6) — o que mudou de lugar

- **v6.12:** `gen7_ctx_workarounds_init()` tinha **só C1** (INSTPM). C2 (`WaDisable_RenderCache_OperationalFlush`) e C3 (`WaDisable4x2SubspanOptimization`) estavam em `rcs_engine_wa_init()`, no bloco `if (GRAPHICS_VER(i915) == 7)` / IVB — aplicados uma vez via MMIO no init do engine.
- **Master (7.4-rc6):** C2 e C3 foram movidos para `gen7_ctx_workarounds_init()` — passam a ser re-emitidos a cada contexto via `MI_LOAD_REGISTER_IMM`.
- **O conjunto de 13 é idêntico nas duas versões.** Para o MVP do OvsbK (contexto único global), a forma v6.12 — aplicar C1–C3 uma vez via MMIO no init — é equivalente e mais simples. Se um dia houver múltiplos contextos, C1–C3 têm que ir para a imagem do contexto (são estado de contexto, não estado global).
- Todo o resto (G1–G4, E1–E6, e o `if (0)` do HiZ) é **idêntico** entre v6.12 e master (conferido por diff das funções).

## 6. Sequência de init do ring do render (RCS) — Linux v4.19, `intel_ringbuffer.c`

O arquivo `intel_ringbuffer.c` não existe mais no master (o init do ring foi espalhado); a sequência canônica do modelo legacy está no **v4.19** (`intel_init_render_ring_buffer()` → `intel_init_ring_buffer()` → `init_ring_common()` + `init_render_ring()`). Registradores do RCS, base `0x2000`: `RING_TAIL 0x2030`, `RING_HEAD 0x2034`, `RING_START 0x2038`, `RING_CTL 0x203c`.

### 6.1. Criação do ring

- Ring de **32 páginas (128 KiB)**, criado e pinado na GGTT (`intel_engine_create_ring(engine, timeline, 32 * PAGE_SIZE)` + `intel_ring_pin()`).
- Scratch page de 1 página (4 KiB) por engine (o endereço dela vira o `I915_GEM_HWS_SCRATCH_ADDR` dos flushes).

### 6.2. `init_ring_common()` — ordem exata dos writes MMIO

1. `ForceWake ALL` (pegar forcewake antes de tocar nos registradores).
2. `stop_ring()`: escrever `MI_MODE` (`0x209c`) com `_MASKED_BIT_ENABLE(STOP_RING)` (bit 8 → `0x01000100`); esperar `MODE_IDLE` (bit 9) em `RING_MI_MODE` (timeout 1000); `WRITE_HEAD(READ_TAIL())`; `WRITE_HEAD(0)`; `WRITE_TAIL(0)`; `WRITE_CTL(0)` (ring tem que estar vazio antes de desabilitar); retorna verdadeiro se `(READ_HEAD() & HEAD_ADDR) == 0`.
3. Setup da status page (HWS — hardware status page, onde o seqno/breadcrumb é escrito; endereço GGTT dela vai para `RING_HWS_PGA`, base `0x2000` + `0x80` = `0x2080`).
4. Reset dos breadcrumbs (seqno de volta a 0).
5. `READ_HEAD()` (o readback impõe ordenação).
6. `WRITE_START(ggtt_offset_do_ring)` — `RING_START = 0x2038`.
7. `WRITE_HEAD(ring->head)` (`0x2034`), `WRITE_TAIL(ring->tail)` (`0x2030`), `READ_TAIL()` (ordenação).
8. `WRITE_CTL(RING_CTL_SIZE(size) | RING_VALID)` — `RING_CTL = 0x203c`, `RING_CTL_SIZE(size) = size - PAGE_SIZE`, `RING_VALID = 0x00000001`. Para o ring de 128 KiB: `0x1F000 | 0x1 = 0x0001F001`.
9. Esperar `RING_VALID` em `RING_CTL` (timeout 50); se o head não voltar a 0, o ring está morto.

### 6.3. `init_render_ring()` — writes Gen7 (MMIO, no init do engine)

Depois do `init_ring_common()`, para Gen7 o Linux escreve (valores já com máscara nos 16 bits altos, como em §1):

| Ordem | Registrador | Offset | Valor | Origem |
|---|---|---|---|---|
| 1 | `MI_MODE` (`RING_MI_MODE(RCS)`) | `0x209c` | `0x40004000` (liga `ASYNC_FLIP_PERF_DISABLE`, bit 14) | `WaDisableAsyncFlipPerfMode` (= E6) |
| 2 | `GFX_MODE_GEN7` (`RING_MODE_GEN7(RCS)`) | `0x229c` | `0x28002800` (liga bits 13 + 11) | `WaBCSVCSTlbInvalidationMode` (= E4) |
| 3 | `INSTPM` | `0x20c0` | `0x00800080` (liga bit 7) | force ordering (= C1) |
| 4 | `IMR` do engine | — | `~irq_keep_mask` | máscara de interrupções do engine |

(No master esses 3 writes vivem nas listas de WA (§1/§3); no v4.19 eram writes diretos aqui. São os mesmos bits — prova cruzada de que E4/E6/C1 são writes de init do engine, não de batch.)

### 6.4. Submissão de um batch (o que o ring executa)

`gen6_emit_bb_start()` (Gen6 e Gen7 usam a mesma; Haswell tem a sua):

- dword 0: `MI_BATCH_BUFFER_START | (seguro ? 0 : MI_BATCH_NON_SECURE_I965)` = `0x18800000 | 0x100` = **`0x18800100`** (não-seguro; `MI_BATCH_BUFFER_START = 0x31<<23 = 0x18800000`, `MI_BATCH_NON_SECURE_I965 = 1<<8`).
- dword 1: endereço GGTT do batchbuffer (offset de 32 bits).
- O comentário no código diz *"bit0-7 is the length on GEN6+"* junto ao dword do endereço — a semântica exata do campo de comprimento está no PRM Vol 1 Part 3 §1.2.7 (`MI_BATCH_BUFFER_START (Render)`); confirmar lá antes de implementar.

`gen6_ring_flush()` (flush antes do breadcrumb):

- dword 0: `MI_FLUSH_DW` = `(0x26<<23)|1` = `0x13000001`, mais `MI_FLUSH_DW_STORE_INDEX (1<<21) | MI_FLUSH_DW_OP_STOREDW (1<<14)` → **`0x13204001`**; com `EMIT_INVALIDATE`, mais `MI_INVALIDATE_TLB (1<<18) | MI_INVALIDATE_BSD (1<<7)` → `0x13244081`.
- dword 1: `I915_GEM_HWS_SCRATCH_ADDR | MI_FLUSH_DW_USE_GTT (1<<2)` — endereço da scratch page na GGTT.
- dword 2: `0`; dword 3: `MI_NOOP` (`0x00000000`).

`i9xx_emit_breadcrumb()` (seqno + interrupção, no fim do request):

- dword 0: `MI_STORE_DWORD_INDEX` = `(0x21<<23)|1` = **`0x10800001`**.
- dword 1: `I915_GEM_HWS_INDEX << 2` (índice do seqno dentro da HWS page, em dwords).
- dword 2: o número de sequência (`global_seqno`).
- dword 3: `MI_USER_INTERRUPT` = `(0x02<<23)` = **`0x01000000`** — ⚠️ correção ao relatório de pesquisa, que dizia `0x02000000`.

Ordem dentro de um contexto novo no RCS (`intel_rcs_ctx_init()`, v4.19): **(1)** emitir os workarounds de contexto (§1) via `MI_LOAD_REGISTER_IMM`; **(2)** emitir o render state (§6.5) via `MI_BATCH_BUFFER_START`. Só depois disso o contexto aceita batches do userspace.

## 7. Estado inicial de render — `gen7_renderstate.c`

Fonte: `drivers/gpu/drm/i915/gt/gen7_renderstate.c` (master e v6.12 **idênticos**, byte a byte). Gerado por `intel-gpu-tools-1.8-220-g01153e7` (2014); o batch é o mesmo desde o Linux v3.18.

### 7.1. Estrutura

- **Total: 240 dwords = 960 bytes.**
- **Comandos: bytes `0x000–0x22c` (140 dwords)**, terminando em `MI_BATCH_BUFFER_END` (`0x05000000`) no byte `0x22c`.
- **Área de estado: bytes `0x230–0x3bf` (100 dwords)**, referenciada pelos comandos via ponteiros relativos ao início do BO.
- **Relocs (4):** bytes `0x00c`, `0x010`, `0x018`, `0x1ec` — no setup, cada dword nessas posições é somado ao endereço GGTT do BO (`render_state_setup()`: `novo = velho + endereço_GGTT_do_BO`). Os 3 primeiros são as bases do `STATE_BASE_ADDRESS` (surface state, dynamic state, instruction state): o valor estático `1` é o bit 0 ("modify enable") do campo de endereço — depois da relocação o endereço vira `endereço_GGTT_do_BO + 1`, isto é, base = início do BO com modify ligado. O 4º é o endereço do vertex buffer dummy (`0x340` + endereço GGTT do BO).
- **Como o Linux submete:** `intel_renderstate_emit()` chama `engine->emit_bb_start(batch_offset, batch_size, I915_DISPATCH_SECURE)` — ou seja, o batch do null state roda como um batchbuffer normal, **seguro** (sem `MI_BATCH_NON_SECURE`), a partir do endereço GGTT do BO. O `aux_offset` (área de estado) só é submetido se `aux_size > 8`.
- **Decodificação:** feita a partir do `gen70.xml`/`gen60.xml` do Mesa (opcodes 3DSTATE) e do `brw_defines.h` do Mesa 21.3.9 (`_3DSTATE_VERTEX_BUFFERS 0x7808`, `_3DSTATE_VERTEX_ELEMENTS 0x7809`, `_3DSTATE_DRAWING_RECTANGLE 0x7900`). Formato do header 3D: bits 31:29 = 3 (tipo 3D), 28:27 = 3 (subtipo), 26:24 = opcode, 23:16 = sub-opcode, 7:0 = comprimento-2 (bias 2; `PIPELINE_SELECT` tem bias 1 e 1 dword).

### 7.2. Tabela decodificada (ordem de execução)

Valores dos argumentos como estão no arquivo; `reloc` = posição corrigida pelo endereço GGTT do BO.

| # | Byte | Comando | Dwords | Argumentos (hex) |
|---|---|---|---|---|
| 1 | `0x000` | `3DSTATE_PIPELINE_SELECT` | 1 | — (seleciona pipeline 3D; o dword seguinte é outro comando) |
| 2 | `0x004` | `STATE_BASE_ADDRESS` | 10 | `0x00000000` (general state base), `0x00000001` ← reloc `0x00c` (surface state base), `0x00000001` ← reloc `0x010` (dynamic state base), `0x00000000` (indirect object base), `0x00000001` ← reloc `0x018` (instruction base), `0x00000000`, `0x00000001`, `0x00000000`, `0x00000001` |
| 3 | `0x02c` | `3DSTATE_MULTISAMPLE` | 4 | `0x00000000`, `0x00000000`, `0x00000000` |
| 4 | `0x03c` | `3DSTATE_SAMPLE_MASK` | 2 | `0x00000001` |
| 5 | `0x044` | `3DSTATE_PUSH_CONSTANT_ALLOC_PS` | 2 | `0x00000008` |
| 6 | `0x04c` | `3DSTATE_URB_VS` | 2 | `0x02010040` |
| 7 | `0x054` | `3DSTATE_URB_HS` | 2 | `0x04000000` |
| 8 | `0x05c` | `3DSTATE_URB_DS` | 2 | `0x04000000` |
| 9 | `0x064` | `3DSTATE_URB_GS` | 2 | `0x02000000` |
| 10 | `0x06c` | `3DSTATE_VS` | 6 | `0x00000000` ×5 (VS desligado, kernel nulo) |
| 11 | `0x084` | `3DSTATE_HS` | 7 | `0x00000000` ×6 (HS desligado) |
| 12 | `0x0a0` | `3DSTATE_TE` | 4 | `0x00000000` ×3 (tessellation desligada) |
| 13 | `0x0b0` | `3DSTATE_DS` | 6 | `0x00000000` ×5 (DS desligado) |
| 14 | `0x0c8` | `3DSTATE_GS` | 7 | `0x00000000` ×6 (GS desligado) |
| 15 | `0x0e4` | `3DSTATE_CLIP` | 4 | `0x00000000` ×3 |
| 16 | `0x0f4` | `3DSTATE_VIEWPORT_STATE_POINTERS_SF_CLIP` | 2 | `0x00000000` |
| 17 | `0x0fc` | `3DSTATE_SF` | 7 | `0x00000000`, `0x20000000`, `0x04000000`, `0x00000000` ×3 |
| 18 | `0x118` | `3DSTATE_WM` | 3 | `0x20000800`, `0x00000000` |
| 19 | `0x124` | `3DSTATE_STREAMOUT` | 3 | `0x00000000`, `0x00000000` |
| 20 | `0x130` | `3DSTATE_DEPTH_BUFFER` | 7 | `0xe0040000`, `0x00000000` ×5 |
| 21 | `0x14c` | `3DSTATE_CLEAR_PARAMS` | 3 | `0x00000000`, `0x00000000` |
| 22 | `0x158` | `3DSTATE_BLEND_STATE_POINTERS` | 2 | `0x00000240` → estado em `0x240` |
| 23 | `0x160` | `3DSTATE_VIEWPORT_STATE_POINTERS_CC` | 2 | `0x00000260` → estado em `0x260` |
| 24 | `0x168` | `3DSTATE_SAMPLER_STATE_POINTERS_PS` | 2 | `0x00000280` → estado em `0x280` |
| 25 | `0x170` | `3DSTATE_SBE` | 14 | `0x00400810`, `0x00000000` ×12 |
| 26 | `0x1a8` | `3DSTATE_PS` | 8 | `0x000002c0` (kernel em `0x2c0`), `0x08080000`, `0x00000000`, `0x28000402`, `0x00060000`, `0x00000000`, `0x00000000` |
| 27 | `0x1c8` | `3DSTATE_VERTEX_ELEMENTS` | 7 | 3 elementos × 2 dwords: (`0x02000000`, `0x22220000`), (`0x02f60000`, `0x11230000`), (`0x02f60004`, `0x11230000`) |
| 28 | `0x1e4` | `3DSTATE_VERTEX_BUFFERS` | 5 | `0x00006008`, `0x00000340` ← reloc `0x1ec` (endereço do VB dummy), `0xffffffff`, `0x00000000` |
| 29 | `0x1f8` | `3DSTATE_BINDING_TABLE_POINTERS_PS` | 2 | `0x00000360` → tabela em `0x360` |
| 30 | `0x200` | `3DSTATE_DRAWING_RECTANGLE` | 4 | `0xffffffff`, `0x00000000`, `0x00000000` |
| 31 | `0x210` | `3DPRIMITIVE` | 7 | dword1 `0x0000000f` (topologia 15 = PATCHLIST_4 pela tabela `3D_PrimTopoType` do PRM: 12=PATCHLIST_1 … 15=PATCHLIST_4), dword2 `0x00000003` (3 vértices por instância), dword3 `0x00000000` (start vertex 0), dword4 `0x00000001` (1 instância), dword5 `0x00000000`, dword6 `0x00000000` |
| 32 | `0x22c` | `MI_BATCH_BUFFER_END` | 1 | `0x05000000` — fim dos comandos |

### 7.3. Área de estado (bytes `0x230–0x3bf`, só os dwords não-zero)

| Byte | Conteúdo | Referenciado por |
|---|---|---|
| `0x240` | `0x00000031`, `0x00000003` | `3DSTATE_BLEND_STATE_POINTERS` (blend state) |
| `0x260` | `0xf99a130c`, `0x799a130c` | `3DSTATE_VIEWPORT_STATE_POINTERS_CC` (viewport/CC state: guardband/viewport) |
| `0x28c` | `0x00000492` | `3DSTATE_SAMPLER_STATE_POINTERS_PS` (sampler state; resto zero) |
| `0x2c0` | `0x0080005a`, `0x2e2077bd`, `0x000000c0`, `0x008d0040`, `0x0080005a`, `0x2e6077bd`, `0x000000d0`, `0x008d0040`, `0x02800031`, `0x21801fa9`, `0x008d0e20`, `0x08840001`, `0x00800001`, `0x2e2003bd`, `0x008d0180`, (…), `0x05800031`, `0x20001fa8`, `0x008d0e20`, `0x90031000` | `3DSTATE_PS` (kernel EU do pixel shader nulo — código de shader embutido, ~30 dwords) |
| `0x340` | tudo zero (64 bytes) | `3DSTATE_VERTEX_BUFFERS` (área do vertex buffer dummy) |
| `0x360` | `0x00000380`, `0x000003a0` | `3DSTATE_BINDING_TABLE_POINTERS_PS` (2 entradas: surface states em `0x380` e `0x3a0`, ambos zerados) |

**Observação importante:** o batch inteiro pode ser copiado literalmente (são dados, 240 dwords — o arquivo-fonte está no Anexo A). A decodificação acima serve para entender e para validar; na implementação, o caminho correto é copiar o array, aplicar as 4 relocs somando o endereço GGTT do BO e submeter com `MI_BATCH_BUFFER_START` seguro, exatamente como `intel_renderstate_emit()` faz. Não reinventar os valores dos estados (blend, viewport, sampler, kernel PS) — eles são o "estado nulo válido" calibrado pela Intel.

## 8. Ordem de aplicação recomendada (resumo operacional — não é implementação)

1. PCI probe + BAR 0 (MMIO) + ForceWake do GT (sem ForceWake os registradores não aceitam escrita — ver relatório de pesquisa §2.4).
2. GTT/GGTT pronta (o ring e o BO do render state vivem na GGTT).
3. **GT WAs (§2, G1–G4)** via MMIO.
4. Criar o ring RCS (§6.1–6.2) e programar `START/HEAD/TAIL/CTL`.
5. **Engine WAs (§3, E1–E6)** via MMIO — ou, equivalentemente, os writes de `init_render_ring()` (§6.3) para E4/E6/C1.
6. **Context WAs (§1, C1–C3)** — no MVP, via MMIO no init (forma v6.12); via `MI_LOAD_REGISTER_IMM` no ring se houver contexto.
7. **Render state (§7)**: copiar o batch de 960 bytes para um BO na GGTT, aplicar as 4 relocs, submeter com `MI_BATCH_BUFFER_START` seguro (`0x18800000`, sem bit non-secure) e esperar o seqno/breadcrumb.
8. Só então aceitar batches do userspace (o Mesa crocus espera esse estado inicial — sem ele, o primeiro batch 3D roda com estado indefinido e pode dar hang).

## 9. O que ficou pendente / não foi extraído

- **Whitelist de registradores (command parser):** o Linux tem uma whitelist por geração (`intel_engine_init_whitelist()`) que diz quais registradores o userspace pode escrever via `MI_LOAD_REGISTER_IMM` dentro de um batch. Não foi extraída — ela só importa quando o parser de comandos for implementado (o crocus usa `MI_LOAD_REGISTER_IMM` em batches; o kernel precisa saber o que é permitido). Não bloqueia o passo 5.
- **Valores exatos de `I915_GEM_HWS_INDEX` e `I915_GEM_HWS_SCRATCH_ADDR`:** o mecanismo está documentado (§6.4 — seqno vai para a HWS page, endereço dela programado em `RING_HWS_PGA` = `0x2080`), mas os dois defines não foram localizados nos headers buscados. Verificar em `i915_gem.h`/`intel_engine_regs.h` do v4.19 na implementação.
- **Semântica do campo de comprimento do `MI_BATCH_BUFFER_START` Gen6+:** o código do Linux comenta *"bit0-7 is the length on GEN6+"* no dword do endereço; confirmar no PRM Vol 1 Part 3 §1.2.7 antes de implementar.
- **Topologia do `3DPRIMITIVE` dummy (valor 15):** reportado como PATCHLIST_4 pela tabela `3D_PrimTopoType` do PRM; é um draw dummy do estado nulo, não afeta a implementação (o batch é copiado literalmente).
- **ForceWake:** citado como pré-requisito mas os registradores/domínios de ForceWake da Gen7 não foram extraídos aqui (fora do escopo: passo 1 do plano, não passo 5).
- **Nada foi validado em hardware:** todos os valores vêm do código-fonte; a prova real é o passo 4→5 no PC (batch vazio continua funcionando depois dos WAs).

## 10. Fontes (URLs + versão)

| Fonte | Versão/commit | URL |
|---|---|---|
| `drivers/gpu/drm/i915/gt/intel_workarounds.c` | **master, Linux 7.4-rc6** (baixado 2026-12-13; `VERSION=7 PATCHLEVEL=4 SUBLEVEL=0 EXTRAVERSION=-rc6`) | https://raw.githubusercontent.com/torvalds/linux/master/drivers/gpu/drm/i915/gt/intel_workarounds.c |
| `drivers/gpu/drm/i915/gt/intel_workarounds.c` | **v6.12** (comparação §5) | https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/gpu/drm/i915/gt/intel_workarounds.c |
| `drivers/gpu/drm/i915/gt/intel_workarounds.h` (helpers `wa_*`) | master | https://raw.githubusercontent.com/torvalds/linux/master/drivers/gpu/drm/i915/gt/intel_workarounds.h |
| `drivers/gpu/drm/i915/gt/intel_gt_regs.h` (offsets `0x7000–0x7010`, `0xb01c–0xb034`, `0xe100`, `0x2090`, `0x20a0`) | master | https://raw.githubusercontent.com/torvalds/linux/master/drivers/gpu/drm/i915/gt/intel_gt_regs.h |
| `drivers/gpu/drm/i915/i915_reg.h` (`RENDER_RING_BASE 0x2000`, `RING_MI_MODE`/`RING_MODE_GEN7` via `gt/intel_engine_regs.h`) | master | https://raw.githubusercontent.com/torvalds/linux/master/drivers/gpu/drm/i915/i915_reg.h |
| `include/drm/intel/reg_bits.h` (`REG_MASKED_FIELD*`) | master | https://raw.githubusercontent.com/torvalds/linux/master/include/drm/intel/reg_bits.h |
| `drivers/gpu/drm/i915/gt/intel_renderstate.c` (`render_state_setup`, `intel_renderstate_emit`) | master | https://raw.githubusercontent.com/torvalds/linux/master/drivers/gpu/drm/i915/gt/intel_renderstate.c |
| `drivers/gpu/drm/i915/gt/gen7_renderstate.c` | master e v6.12 **idênticos** | https://raw.githubusercontent.com/torvalds/linux/master/drivers/gpu/drm/i915/gt/gen7_renderstate.c |
| `drivers/gpu/drm/i915/intel_ringbuffer.c` (init do ring, `gen6_emit_bb_start`, `gen6_ring_flush`, `i9xx_emit_breadcrumb`) | **v4.19** (o arquivo foi removido do master) | https://raw.githubusercontent.com/torvalds/linux/v4.19/drivers/gpu/drm/i915/intel_ringbuffer.c |
| `drivers/gpu/drm/i915/intel_gpu_commands.h` (opcodes MI) | v4.19 | https://raw.githubusercontent.com/torvalds/linux/v4.19/drivers/gpu/drm/i915/intel_gpu_commands.h |
| `drivers/gpu/drm/i915/i915_reg.h` (v4.19: `RING_CTL`, `RING_VALID`, `GFX_MODE_GEN7 0x229c`, `MI_MODE 0x209c`) | v4.19 | https://raw.githubusercontent.com/torvalds/linux/v4.19/drivers/gpu/drm/i915/i915_reg.h |
| Mesa `src/intel/genxml/gen70.xml` + `gen60.xml` (opcodes 3DSTATE Gen7) | Mesa main (2026-12-13) | https://gitlab.freedesktop.org/mesa/mesa/-/raw/main/src/intel/genxml/gen70.xml |
| Mesa `src/mesa/drivers/dri/i965/brw_defines.h` (`_3DSTATE_VERTEX_BUFFERS 0x7808`, `_3DSTATE_VERTEX_ELEMENTS 0x7809`, `_3DSTATE_DRAWING_RECTANGLE 0x7900`) | **mesa-21.3.9** | https://gitlab.freedesktop.org/api/v4/projects/mesa%2Fmesa/repository/files/src%2Fmesa%2Fdrivers%2Fdri%2Fi965%2Fbrw_defines.h/raw?ref=mesa-21.3.9 |
| PRM Haswell Vol 7: 3D Media GPGPU Engine (texto de `3DSTATE_VERTEX_BUFFERS`/`VERTEX_ELEMENTS`; o batch Gen7 é o mesmo formato) | Rev. 1.0, 2014-01-21 | https://kiwitree.net/~lina/intel-gfx-docs/prm/hsw/intel-gfx-prm-osrc-hsw-3d-media-gpgpu-engine_0.pdf |
| `INSTPM 0x20c0` / `INSTPM_FORCE_ORDERING (1<<7)` | patch lore.kernel.org (movido para header comum; valor confirmado em vários kernels estáveis) | https://lore.kernel.org/all/20251217062209.852324-12-uma.shankar@intel.com/ |

## Anexo A — `gen7_null_state_batch` literal (240 dwords, do Linux)

Copiado verbatim de `gt/gen7_renderstate.c` (master). Relocs em `gen7_null_state_relocs[] = { 0x0c, 0x10, 0x18, 0x1ec, -1 }`.

```
0x69040000, 0x61010008, 0x00000000, 0x00000001, 0x00000001, 0x00000000,
0x00000001, 0x00000000, 0x00000001, 0x00000000, 0x00000001, 0x790d0002,
0x00000000, 0x00000000, 0x00000000, 0x78180000, 0x00000001, 0x79160000,
0x00000008, 0x78300000, 0x02010040, 0x78310000, 0x04000000, 0x78320000,
0x04000000, 0x78330000, 0x02000000, 0x78100004, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x781b0005, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x781c0002, 0x00000000,
0x00000000, 0x00000000, 0x781d0004, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x78110005, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x78120002, 0x00000000, 0x00000000, 0x00000000,
0x78210000, 0x00000000, 0x78130005, 0x00000000, 0x20000000, 0x04000000,
0x00000000, 0x00000000, 0x00000000, 0x78140001, 0x20000800, 0x00000000,
0x781e0001, 0x00000000, 0x00000000, 0x78050005, 0xe0040000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x78040001, 0x00000000,
0x00000000, 0x78240000, 0x00000240, 0x78230000, 0x00000260, 0x782f0000,
0x00000280, 0x781f000c, 0x00400810, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x78200006, 0x000002c0, 0x08080000,
0x00000000, 0x28000402, 0x00060000, 0x00000000, 0x00000000, 0x78090005,
0x02000000, 0x22220000, 0x02f60000, 0x11230000, 0x02f60004, 0x11230000,
0x78080003, 0x00006008, 0x00000340, 0xffffffff, 0x00000000, 0x782a0000,
0x00000360, 0x79000002, 0xffffffff, 0x00000000, 0x00000000, 0x7b000005,
0x0000000f, 0x00000003, 0x00000000, 0x00000001, 0x00000000, 0x00000000,
0x05000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000031,
0x00000003, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0xf99a130c,
0x799a130c, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000492,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x0080005a,
0x2e2077bd, 0x000000c0, 0x008d0040, 0x0080005a, 0x2e6077bd, 0x000000d0,
0x008d0040, 0x02800031, 0x21801fa9, 0x008d0e20, 0x08840001, 0x00800001,
0x2e2003bd, 0x008d0180, 0x00000000, 0x00800001, 0x2e6003bd, 0x008d01c0,
0x00000000, 0x00800001, 0x2ea003bd, 0x008d0200, 0x00000000, 0x00800001,
0x2ee003bd, 0x008d0240, 0x00000000, 0x05800031, 0x20001fa8, 0x008d0e20,
0x90031000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000380, 0x000003a0, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
0x00000000, 0x00000000
```
