# addrspace.rs - Espaços de endereço e alocador de frames

## Frente 1 — pool de frames 1 GB -> 2 GB (run11, 2026-12-11)
- O pool era 1 GB fixo (`FRAME_RAM_SIZE = 0x40000000`) e o QEMU do harness ja roda com `-m 2048` — a RAM existia, o kernel nao a usava. A run11 morreu no load do `WebProcess`: `[LOAD] map fail` no ultimo segmento + `[EXEC] load fail free_frames=0`.
- Contas: boot livre 864 MB; Surf ~160 MB + NetworkProcess ~170 MB + WebProcess ~180 MB + desktop, com o fork do `g_spawn` copiando o Surf inteiro (COPIA TOTAL, sem COW) = pico ~930 MB no load do WebProcess, no limite do pool.
- Mudanca: `FRAME_RAM_SIZE` `0x40000000` -> `0x80000000` (bitmap 4096 -> 8192 u64) e `physmap_init` ganha um 2o PD (1..2 GB, `PDP[1]`); o `frame_init` ja cortava em `FRAME_RAM_SIZE`, entao passa a marcar [1 MB, 2 GB). O mapa identidade do bootstrap continua 1 GB (imagem/heap/stacks < 1 GB); so o physmap cresce. Boot passou a reportar `frames livres: 483286 (1887 MB)`.
