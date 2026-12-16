# addrspace.rs - Espaços de endereço e alocador de frames

## Frente 1 — pool de frames 1 GB -> 2 GB (run11, 2026-12-11)
- O pool era 1 GB fixo (`FRAME_RAM_SIZE = 0x40000000`) e o QEMU do harness ja roda com `-m 2048` — a RAM existia, o kernel nao a usava. A run11 morreu no load do `WebProcess`: `[LOAD] map fail` no ultimo segmento + `[EXEC] load fail free_frames=0`.
- Contas: boot livre 864 MB; Surf ~160 MB + NetworkProcess ~170 MB + WebProcess ~180 MB + desktop, com o fork do `g_spawn` copiando o Surf inteiro (COPIA TOTAL, sem COW) = pico ~930 MB no load do WebProcess, no limite do pool.
- Mudanca: `FRAME_RAM_SIZE` `0x40000000` -> `0x80000000` (bitmap 4096 -> 8192 u64) e `physmap_init` ganha um 2o PD (1..2 GB, `PDP[1]`); o `frame_init` ja cortava em `FRAME_RAM_SIZE`, entao passa a marcar [1 MB, 2 GB). O mapa identidade do bootstrap continua 1 GB (imagem/heap/stacks < 1 GB); so o physmap cresce. Boot passou a reportar `frames livres: 483286 (1887 MB)`.

## Fase 11 — sync de janelas MMIO (2026-12-13)

- **Bug real:** o PID 1 nasce em `spawn_elf` ANTES de `vesa::init`/`xhci::init`
  instalarem as janelas MMIO no PD do bootstrap (`map_mmio_window_slot`),
  e o `addrspace_new` COPIA o PD do bootstrap no instante da criação.
  O PD do PID 1 guardava as entradas 508/509 IDENTIDADE (RAM,
  `0x3F800000 -> 0x3F800000`) em vez do BAR do xHCI — todo acesso MMIO
  sob o CR3 dele lia lixo da RAM e o doorbell ia p/ a RAM: o HC nunca
  processava o CBW do BOT e o mount de `/home` no pendrive morria em
  `bulk timeout` (o `dump_state` provou: `v2p(mmio) = 0x3f9b0000`,
  identidade; `out_trb[3]` correto; event ring vazio). A enumeração
  funcionava porque roda no kmain (CR3 do bootstrap, janela já
  instalada) e o `usbtest` porque o execve cria espaço novo DEPOIS do
  init — só o PID 1 (que nunca faz execve de novo) ficava com o
  snapshot velho.
- **`sync_mmio_windows()`:** re-sincroniza as entradas MMIO (PD
  508..512: xHCI 508/509, virtio-gpu 510/511) do PD do bootstrap em
  todos os espaços já criados (via `process::for_each_addrspace`),
  tirando o bit USER como o `addrspace_new`. Guardado por
  `physmap_ready()` (sem physmap não dá para alcançar os PDs dos
  processos). Sem travas: o boot é single-thread aqui (escalonador
  parado até `enter_userland`).
- **`map_mmio_window_slot` (paging.rs)** chama `sync_mmio_windows()`
  depois de escrever as entradas no PD do bootstrap, e dá `invlpg`
  nas 4 bases da janela (`0x3F800000, 0x3FA00000, 0x3FC00000,
  0x3FE00000`). Espaços criados depois já copiam o PD com a janela.
- O mesmo fix cobre a janela do virtio-gpu (510/511) para o PID 1 —
  relevante para a regressão do desktop (`tests/dbg-ext2.py`).
