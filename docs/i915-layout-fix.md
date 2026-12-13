# Fix de layout do kernel — arena de stacks 0x18000000 (2026-12-13)

## O problema

O boot da árvore com rede (parte B) + driver i915 morria no QEMU com:

```
KSTACK-CANARY pid=1 ... canary=0xffc0c0c0ffc0c0c0 (esperado 0x4b535441434b5f47)
```

Mecanismo: o `SCANOUT_PIXELS` (BSS, `[u32; 1920*1080 + 262144]` =
9.342.976 bytes) começava em `0xDE3F030` e ia até `0xE6C8030`, cobrindo
a arena fixa de stacks de kernel (`0xE000000–0xE200000`, `process.rs`).
O canário do PID 1 fica em `0xE001000`, dentro do buffer do
framebuffer. O padrão de teste do VESA (a cor `0xFFC0C0C0` é `bars[7]`
em `vesa.rs:475`) escrevia por cima do canário. Não é bug do i915 — é
o crescimento da imagem do kernel empurrando o BSS pra cima de
`0xE000000`. A/B com árvore limpa `f1554a1`: `SCANOUT_PIXELS` em
`0xD34000C` (termina `0xDC2900C`, sem sobreposição) — o boot passa do
canário. Detalhes e prova A/B em `docs/i915-passos-1-4.md`.

## O fix

**Arena de kstacks movida de `0x0E000000–0x0E200000` para
`0x18000000–0x18200000` (PD idx 112 → 192), + assert de link-time.**

Alternativas descartadas: tirar o `SCANOUT_PIXELS` do BSS pra alocação
em runtime (mais invasivo e deixava só ~2 MB de folga); arena dinâmica
após `__heap_end` (exigiria converter consts em statics com ordem de
init no boot — mais invasivo).

`0x18000000` fica ~57 MB acima do fim atual do heap (`~0x14700000`),
abaixo da base do interpretador ET_DYN (`0x20000000`), dentro do mapa
identidade de 1 GB e da RAM do QEMU (`-m 1024`) e do PC real (7,7 GB).
Mínimo de RAM sobe de ~226 MB pra ~386 MB (aceitável; a imagem do
kernel já tem ~108 MB). O heap (96 MB após o BSS) pode cobrir a arena
sem quebrar nada: o init do heap divide o bloco ao redor dela
(`memory.rs`) e o alocador de frames corta a arena (`addrspace.rs`).

## Arquivos mudados (só layout)

- `kernel/src/kernel/process.rs` — `KERNEL_STACK_ARENA`
  `0x0E00_0000` → `0x1800_0000`, `KERNEL_STACK_ARENA_END`
  `0x0E20_0000` → `0x1820_0000`.
- `kernel/src/kernel/addrspace.rs` — `mark_free_except` STACK_LO/HI e
  `KSTACK_PD_IDX` 112 → 192.
- `kernel/src/kernel/memory.rs` — comentário do init do heap (arena
  agora fica ACIMA do heap).
- `kernel/src/compat/linux/elf.rs` — `vaddr_ok` exclui
  `0x1800_0000..0x1820_0000`; guarda de zero-fill do BSS movida de
  `0x0E000000..0x0E080000` pra `0x18000000..0x18080000` (mesma janela
  de 512 KB); **`dyn_slot_alloc` pula o slot ET_DYN 4
  (`0x18000000`)** — ver "Regressão encontrada e corrigida" abaixo.
- `kernel/src/kernel/syscall.rs`, `kernel/src/drivers/virtio_gpu.rs` —
  só comentários com o endereço antigo.
- `kernel/src/boot/linker.ld` — `ASSERT(__bss_end <= 0x18000000, ...)`
  **fora** do bloco `SECTIONS` (no fim do arquivo): o rust-lld rejeita
  `ASSERT` dentro de `SECTIONS` (a forma de 1 argumento pede vírgula
  e a de 2 argumentos quebra o `/DISCARD/` seguinte). O assert foi
  provado no link: com ele dentro de `SECTIONS` o build falha;
  fora, o link passa.

Referências restantes a `0x0E000000` no código são só citações
históricas (crashes de 2026-12-04/2026-12-06) e dados de bitmap em
`font16.rs` — deixadas de propósito.

Não tocados (frente de rede parte B): `src/drivers/mod.rs`,
`src/kernel/main.rs`, `src/kernel/initramfs.rs` (conteúdo),
`userland/Makefile`.

## Regressão encontrada e corrigida (slot ET_DYN 4)

Mover a arena pra `0x18000000` colidiu com o alocador de slots
ET_DYN (`elf.rs`: 24 slots de 32 MB a partir de `0x10000000`). O
slot 4 tem base `0x18000000` — um ET_DYN carregado ali teria o 1º
PT_LOAD em cima da arena, e o `vaddr_ok` (que a exclui, certo)
falhava o load. No 1º boot com o fix, o `/bin/busybox` morreu:

```
[LOAD] vaddr fail vaddr=0x18000000 memsz=0x1383f4
[EXEC] load fail path=/bin/busybox free_frames=146150
```

Fix: `dyn_slot_alloc` pula o slot 4 (base ==
`crate::process::KERNEL_STACK_ARENA`), igual ao slot 8, que já era
pulado pro interpretador (`0x20000000`). Restam 23 slots úteis. O
`vaddr_ok` continua excluindo a arena como defesa em profundidade.

## Prova

Build com o fix (kernel 96.819.856 bytes, `SCANOUT_PIXELS` 0xDD94030,
`__bss_end` 0xE6CF000 < 0x18000000, `__heap_end` 0x146CF000,
`i915test` embutido). ISO construída pelo `grub-mkrescue`
(`iso-fix2.iso`, SHA `625c8389…`, kernel SHA `4227f54e…`). Boot no
QEMU durável (`-m 1024 -vga virtio -display none`, ISO + kernel
copiados pra `~/workspace/i915-layout-fix/` porque o `build/` é
reescrito por outras frentes):

- **Sem `KSTACK-CANARY`, sem `KSTACK-OVERFLOW`, sem panic/EXC**
  (0 ocorrências no log serial, 335 linhas).
- `Fase 4 - fb test pattern OK` — o padrão VESA que corrompia o
  canário rodou e o boot seguiu.
- `Fase 12 - i915: ausente` — o driver desliga limpo sem `8086:0152`.
- **Sem `[LOAD] vaddr fail`** (0 ocorrências; no 1º boot com o fix
  era 1) — o `/bin/busybox` carrega (4 menções no log, sem
  `load fail`).
- Login no greeter OK, **`desktop iniciado`** (dock azul, wallpaper,
  balão de boas-vindas, pager 1–4 — print
  `boot-fix2-i915test-screen.png.png`).
- `/bin/i915test` rodado no `st` do desktop:
  `i915test: sem i915 (VERSION=virtio_gpu, esperado no QEMU)`,
  **`RC=3`** — o esperado no QEMU.

O 1º boot com o fix (sem o pulo do slot 4, ISO remendada
`iso-fix.iso` a partir da ISO do repro) já provava o fim do
KSTACK-CANARY e o desktop subindo, mas o busybox falhava no load
(ver "Regressão" acima). O 2º boot (ISO do `grub-mkrescue` com o
fix completo) prova os dois.

Artefatos da verificação em `~/workspace/i915-layout-fix/`:
`iso-repro-bug.iso` (SHA `8a95374d…`), `iso-fix.iso`,
`iso-fix2.iso`, `kernel-fix2.elf`, `boot-fix2-serial.log`,
`boot-fix2-i915test-screen.png(.png)`, `verify-fix.py`,
`patch-iso.py`, logs `build*-fix.log`.
