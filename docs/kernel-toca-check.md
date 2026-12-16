# Checagem das 5 correções do Toca no OvsbK atual

Verificação somente-leitura em 2026-12-12, contra o patch
`~/workspace/toca-desktop/integracao/kernel-correcoes.patch`.
Kernel: `~/workspace/ovsbk-orra/kernel/` (OvsbK; o OvsbOS fica na raiz).

## 1. FPU/SSE por processo — FALTA

- Nenhum `fxsave`/`fxrstor`/`fpu` no kernel: `grep -ri fxsave|fxrstor src/`
  só acha `fpu` na tabela de flags da CPU em `src/kernel/procfs.rs:510`.
- `src/kernel/process.rs:366` (`struct PCB`): sem campo `fpu`/`fpu_ok`.
- `src/kernel/context_switch.asm`: salva/restaura só GPRs (rax–r15, rip,
  rsp, rflags) — nenhum XMM.
- SSE está habilitado no boot (`src/boot/boot.asm:56`, CR4 com OSFXSR +
  OSXMMEXCPT), então instruções SSE executam — só não têm o estado
  preservado por processo.

## 2. Envelhecimento MLFQ 1000 ms → 20 ms — NÃO SE APLICA

- O OvsbK **não tem MLFQ**: não existe `SCHED_LEVELS`, `SCHED_AGING_MS`,
  `prio` nem envelhecimento em `src/kernel/process.rs`.
- O escalonador é round-robin puro (`scheduler_inner`,
  `src/kernel/process.rs:2514`): percorre a lista de RUNNING e dá a cada
  processo um quantum de 10 ms (`QUANTUM_TICKS`, `process.rs:656`,
  recarregado em `process.rs:2564`).
- O cenário do Toca (X rebaixado de nível ficando 1 s parado atrás de
  processos de E/S) não existe aqui, porque não há níveis para rebaixar.
  Nada a mudar.

## 3. `munmap` parcial — FALTA

- `src/kernel/syscall.rs:1418`: `do_munmap(addr, _len)` — o `len` é
  ignorado e chama `anon::free(addr)`, que libera o bloco inteiro.
- `src/kernel/addrspace.rs:941` (`arena_free`): acha o bloco por `addr` e
  faz `b.used = false` + `unmap_range_free(a, s)` do bloco todo, sem
  olhar tamanho pedido.
- Não existe campo `req` no bloco, nem `free_range`/`block_covered` em
  `anon.rs` (hoje `anon.rs` só delega p/ `AddrSpace::arena_alloc/free`).
- Bug latente real: um `munmap` parcial libera memória ainda em uso
  (o caso do Toca era o malloc do Zig devolvendo pedaço p/ alinhar).

## 4. Socket de 32 KB — FALTA (ainda 4 KB)

- `src/kernel/socket.rs:25`: `const BUF_SIZE: usize = 4096;`
- `src/kernel/syscall.rs:651` (`do_read`): `max` limitado a 4096.
- `src/kernel/syscall.rs:313` (write em `FD_SOCKET`): `min(count, 4096)`.
- Não existe `SOCK_IO_MAX`.
- Detalhe: o outro ajuste do mesmo hunk do patch **já existe** —
  `MAX_PENDING = 16` em `src/kernel/socket.rs:30` (fila de accept).
- É performance, não correção: com 4 KB o desktop atual funciona; o
  Toca media ~130 KB/s e 24 s p/ subir papel de parede 1024x768.

## 5. `reboot(2)` — EXISTE (e melhor que o patch)

- `src/compat/linux/syscalls.rs:8360`: syscall 169 valida as magics
  (inclui a magic2 do musl `0x28121969`) e despacha p/
  `crate::reboot::reboot_hw`.
- `src/kernel/reboot.rs:110` (`reboot_hw`): `RB_AUTOBOOT` faz reset 8042
  (`outb(0x64, 0xFE)`, linha 125); `RB_POWER_OFF` faz ACPI S5 via
  PM1a_CNT_BLK lido do PCI PIIX4 (`pm1a_cnt_blk()`, linha 93) + fallback
  `0x4004` + porta Bochs `0xB004` (linhas 131–150); `RB_HALT_SYSTEM`
  para a CPU. Dá `sync()` no ext2 antes.
- Única diferença p/ o patch do Toca: ele tenta também a porta QEMU
  `0x604` (isa-debugcon). Desnecessária aqui — o S5 já funciona no QEMU
  (provado empiricamente em 2026-12-07; o `0xB004` é que foi ignorado).

## Veredito p/ o fvwm3

**Nenhuma das 5 é bloqueadora p/ o fvwm3.** O fvwm3 é um cliente X
normal, mesmo perfil do fvwm 2.6.9 que já roda com Xfbdev + st no QEMU —
o que já está provado funcionando não precisa de correção:

- (1) FPU e (3) munmap parcial são bugs latentes reais, mas o desktop
  atual (mesmo alocador musl, mesmo uso de XMM via memcpy) roda sem
  bater neles; o fvwm3 não traz nada novo nesse aspecto. Se um dia um
  cliente fizer `munmap` parcial ou pesar em XMM entre trocas de
  contexto, (3) é o mais provável de morder primeiro — mas não há
  evidência de que o fvwm3 faça isso.
- (2) não se aplica (sem MLFQ); (4) é só performance p/ imagens
  grandes, que o fvwm3 não move; (5) já existe.
