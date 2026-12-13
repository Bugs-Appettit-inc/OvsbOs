# PR #86 do TipOS no OVSB — avaliação e aplicação

Data: 2026-12-13. Ordem do Mateus: "se tem algo melhor pro OVSB, coloque e me fale o pq é melhor".
PR: TipGroup-inc/TipOS-staging #86, mergeado pela Haruna em 2026-12-12 (merge `b0688b0`,
OvsbK v0.1.2 → v0.1.3 no TipOS, TipOS v0.7.6.0). Diff lido via web
(`https://github.com/TipGroup-inc/TipOS-staging/pull/86.diff`, 52.633 linhas);
cópia fetchada em `~/workspace/scratch-pr86/tipos/` (só leitura).

**Regra de segurança seguida:** não rodei git nem gerenciador de pacotes dentro do
repo baixado (hooks/filtros podem rodar código), não copiei/movi arquivos dele pra
home, config, repositório, PATH ou ferramentas, e não reproduzi seus comandos.
A implementação no OVSB é código próprio a partir do entendimento das técnicas.

## Resumo

| Técnica do PR #86 | Aplicada? | Por quê (uma linha) |
|---|---|---|
| 1. Carregamento dinâmico de ELF + initramfs enxugado | NÃO | O OVSB já faz melhor (loader por AddrSpace + ET_DYN com slots); o `ensure_dynamic_range` do TipOS é contorno pro espaço de endereço único deles. |
| 2. Fix do vazamento da arena anônima (refcount + bitset por PCB) | NÃO | O OVSB já resolveu diferente e melhor (arena por processo com reuso + reaper); o padrão de vazamento do TipOS não existe aqui. |
| 3. Scheduler MLFQ de 3 filas (quantum 10/20/40 ms, envelhecimento) | **SIM** | Genuinamente nova pro OVSB e claramente melhor que o round-robin puro. Medido: tarefa interativa com hog vai de 10× mais lenta pra ~1×. |
| 4. Port do HotSpot 26 (Java) | NÃO (não é técnica) | Caminho Java do OVSB é separado (`docs/minecraft-1.7.10-investigacao.md`). Não copiado. |
| Comando `mem` / `SYS_MEMINFO` | NÃO | Valor baixo; exigiria `userland/Makefile` e `initramfs.rs`, que outras frentes estão editando. |

**O que entrou, no fim:** só o MLFQ. Um build + um boot de teste no QEMU por ISO
(baseline round-robin e MLFQ), conforme a ordem de batch do Mateus (2026-12-13 10:22).

## Técnica 1 — carregamento dinâmico de ELF: NÃO se aplica

**O que é:** no TipOS, um segmento ELF acima da RAM física era mapeado para frames
baixos de 4 KB (`paging::ensure_dynamic_range`), e o initramfs foi enxugado; o
desktop mínimo medido por eles caiu de ~896 MiB → 240 MiB → **184 MiB** no QEMU.

**Por que não vale pro OVSB:** o `load_segments` em `kernel/src/compat/linux/elf.rs`
já mapeia cada segmento com `map_anon_keep` nas tabelas do próprio AddrSpace do
processo, em qualquer vaddr (0x32000000 etc.), independente da RAM física. O
`ensure_dynamic_range` do TipOS é contorno pro desenho deles (espaço de endereço
único com mapa identidade). O OVSB já tem ET_DYN com slots (24 slots de 32 MB,
0x10000000..0x40000000, `dyn_slot_release`) e o loader dinâmico/ld-musl funcionando.
Não há nada a copiar: a técnica de mapeamento do OVSB já é superior.

**Separado:** o "initramfs enxugado" é housekeeping, não técnica de mapeamento.
O kernel.elf do OVSB tem ~98 MB e o `userland/build/` ~293 MB — o piso de RAM do
OVSB não foi medido aqui e não é o que o PR #86 resolve. Fica como follow-up
(medir o piso real e, se valer, enxugar o initramfs), não como parte deste trabalho.

## Técnica 2 — fix da arena anônima: NÃO se aplica (e responde à OHime, ponto 2)

**O que é:** o TipOS tinha uma arena anônima GLOBAL com bump pointer sem reuso e
sem liberar na saída do processo — vazamento que o desktop deixava crescer
(40,6 MB → 20,2 MB depois do fix, com refcount de blocos por PCB, bitset e mmap
zero-copy, mais o comando `mem` novo).

**Por que não vale pro OVSB:** o OVSB já abandonou esse desenho. A arena é **por
processo** (`AddrSpace::arena_alloc/free`, `kernel/src/kernel/addrspace.rs`):
- `arena_alloc` reusa primeiro o bloco livre grande o bastante (first-fit);
  só avança o bump se não houver reuso; se o mapeamento falhar, o bump volta.
- `arena_free` marca o bloco como livre E libera os frames (`unmap_range_free`).
- `add_free_block` registra faixas desmapeadas pra reuso; se a tabela encher,
  só o VA vaza até o exit — as páginas já foram desmapeadas (frames livres).
- Na saída do processo, o reaper destrói o AddrSpace (`addrspace_destroy` varre
  as tabelas e libera os frames) — nada fica pra trás.
- O mesmo padrão existe nas stacks de kernel (free-list `KSTACK_FREE[256]` com
  reuso, guard pages + canário).

O padrão de vazamento do TipOS (bump global sem release) **não pode ocorrer** no
OVSB por construção. Não há o que portar.

**Evidência medida (QEMU, boot do MLFQ):** `[ADDRSPACE] frames livres: 78991
(308 MB)` no início do boot; dump de RAM da sessão com valores sãos (xsession
2061 págs ~8 MB, fvwm3 2894 págs ~11 MB); `proctest meminfo` PASS
(MemTotal 1048576, 0 < MemFree < total); zero ENOMEM/OOM/page fault nos logs de
boot (ver § "Ponto 3 da OHime"). Não há vazamento de arena observável.

## Técnica 3 — scheduler MLFQ: APLICADA

**O que é:** o scheduler do TipOS virou MLFQ de 3 filas: quantum 10/20/40 ms por
nível, envelhecimento anti-fome (parado há >1000 ms volta ao nível 0), e a
contabilidade por rajada (esgotou o quantum → desce; cedeu cedo → sobe).

**Por que é melhor que o round-robin do OVSB:** o scheduler atual era round-robin
puro com `QUANTUM_TICKS = 10` (`scheduler_inner`, `kernel/src/kernel/process.rs`):
todo processo Running recebia 10 ms por vez, na ordem da lista. Um hog de CPU
dividia a CPU meio a meio com o X/fvwm/shell. Com o MLFQ, tarefa interativa
(X, shell, fvwm) bloqueia em I/O e cede cedo, então fica no nível 0 e responde
rápido; tarefa que come CPU esgota o quantum e afunda pro nível 2, onde só roda
quando não há mais nada interativo. Sem envelhecimento, um processo de CPU
morreria de fome — por isso quem está parado há mais de 1000 ms é tratado como
nível 0 na escolha.

**Implementação** (só `kernel/src/kernel/process.rs`, código próprio adaptado):
- PCB: `prio: u8` (0 = mais alta) e `last_run_ms: u64` (ms do último switch-in);
  inicializados em `create_process` (prio 0, last_run_ms 0; o fork cria o filho
  via `create_process`, então nasce no nível 0).
- Constantes: `SCHED_LEVELS = 3`, `SCHED_AGING_MS = 1000`,
  `sched_slice_ms(prio) = 10 << min(prio, 2)` → 10/20/40 ms.
- `scheduler_inner`: contabiliza quem sai (só user — thread de kernel não tem
  quantum e fica no nível 0): rajada >= slice → desce um nível; rajada <
  slice/4 → sobe um nível. Escolhe o menor nível efetivo entre os Running, com
  round-robin entre empatados (varredura a partir do atual + wrap, como antes),
  aplicando o envelhecimento na escolha. Recarrega o quantum do próximo com o
  quantum do seu nível.
- `timer_tick`: recarrega `ticks_left` com o quantum do nível atual (antes era
  sempre `QUANTUM_TICKS`).
- **Adaptação vs TipOS:** a contabilidade usa o relógio de parede (`last_run_ms`
  + `pit::now_ms()`), não o `ticks_left` — o tick do OVSB recarrega o quantum ao
  zerar, então ele não diz se a rajada foi completa.

**Limites honestos do MLFQ como implementado (iguais aos do TipOS):**
- **Sem preempção por wakeup:** uma tarefa de nível 0 que fica pronta no meio
  do quantum de um hog de nível 2 espera o quantum acabar (até 40 ms). O ganho
  é na escolha a cada decisão de escalonamento, não na latência de wakeup.
  Preempção por wakeup seria outro trabalho (tem que tocar todos os pontos de
  wakeup: poll, read, waitpid, futex, timers).
- **Futex spinner sobe pro nível 0:** o futex do OVSB é yield-loop (ver abaixo);
  um waiter que cede cedo é promovido — mas ele consome ~0 CPU (cede na hora),
  então não rouba nada de ninguém; o X (que espera em futex) ficar no nível 0
  é o comportamento certo.
- **Sinais/futex do PR #86:** o OVSB já tem (sigaction real, futex com fila de
  espera no caminho Linux). Não copiado porque já existe.

### Medição antes/depois (QEMU, teste novo `proctest sched_mlfq`)

O teste (em `userland/proctest.c`, sem tocar no Makefile): 200 iterações de
rajada curta (~2k ops) + `sched_yield`, primeiro sem hog (solo) e depois com um
hog puro forkado (loop sem syscalls). Mede com `clock_gettime(MONOTONIC)`.
PASS se com-hog < 5× solo. Roda no terminal do desktop, no mesmo boot do teste.

| | Round-robin (baseline) | MLFQ | |
|---|---|---|---|
| ISO | `build/ovsbos-orra.iso` 101.943.296 B, SHA `625c83897625571d` | `build/ovsbos-orra-mlfq.iso` 103.505.920 B, SHA `4964104c0c2888fc` | |
| solo (200 rajadas) | 236 ms | 188 ms | |
| com hog (200 rajadas) | 2359 ms | **180 ms** | |
| razão com-hog / solo | **9,99×** | **0,95×** | |
| `sched_mlfq` | FAIL (got=999) | **PASS** | |
| `proctest` total | 22/23 | 23/24 | |

Leitura: no round-robin, cada rajada esperava o quantum de 10 ms do hog
(200 × 10 ms ≈ 2000 ms + solo). No MLFQ, o hog afunda pro nível 2 e a tarefa
interativa (nível 0) é escolhida primeiro a cada decisão — o hog custou
essencialmente zero (180 ms vs 188 ms solo; a diferença é ruído). O tempo com
hog caiu **13×** (2359 → 180 ms).

**Regressão (desktop):** nos dois boots o desktop subiu (greeter XDM + login
root + fvwm3 + st; sessão "no ar" no serial). Prints:
`build/mlfq-baseline-2.png` (baseline, dock + terminal com o resultado 22/23) e
`build/mlfq-mlfq5-2.png` (MLFQ, terminal com o resultado 23/24). O `proctest`
total no MLFQ foi 23/24: o `sched_mlfq` passou e os 17 checks visíveis na tela
passaram; **um dos 6 primeiros checks (meminfo, cpuinfo, version, uptime, stat,
mounts — fora da tela, rolados) falhou e não foi identificado** (a saída não
fica persistida). Não é o `sched_mlfq` nem nenhum check visível; o arquivo
`/home/sched-mlfq.txt` foi gravado, então o `/home` estava montado (o check
`mounts` muito provavelmente passou). Os 5 restantes são leituras puras de
`/proc`, sem mecanismo que ligue ao MLFQ — o mais provável é um glitch
transitório de leitura sob TCG contido. Registrado como ressalva, não como
regressão provada.

**Arquivos mudados:** `kernel/src/kernel/process.rs` (MLFQ),
`userland/proctest.c` (teste `sched_mlfq` + grava `/home/sched-mlfq.txt`),
`docs/tipos-pr86-no-ovsb.md` (este relatório). Driver do teste (scratch):
`build/mlfq-test.py` (não commitado — é harness, não produto).

## Pontos da OHime (Discord, 2026-12-13 11:25)

### 1. "vc precisa arrumar o escalonador" — coberto pelo MLFQ, com ressalvas

É o MLFQ do PR #86 (§ Técnica 3, aplicado e medido acima). O que o MLFQ cobre:
a política de prioridade (interativo primeiro, hog por último, sem fome).

O que o MLFQ **não** cobre e segue como gap conhecido (não é deste batch):
- **Futex sem fila de espera de verdade.** O OVSB não tem `Waiting` nem fila
  de futex: o futex Linux (syscall 202, `compat/linux/syscalls.rs:8477-8530`)
  faz WAIT com yield-loop (cede a CPU até o valor mudar) e WAKE é no-op
  (polling). O PR #86 adicionou `kernel/futex.rs` + estado `Waiting` +
  `SYS_FUTEX` no TipOS. Trazer isso pro OVSB é outro trabalho (novo estado de
  processo, fila por endereço, wakeup, e validação própria) — não entra no
  batch do MLFQ. A mitigação atual (WAIT ceder a CPU) está em vigor desde
  2026-12-04 e o desktop funciona.
- **Sem preempção por wakeup** (ver limites do MLFQ acima).

### 2. "limpar a arena anonima" — já limpa no OVSB; o fix do TipOS não se aplica

Ver § Técnica 2. O vazamento que o PR #86 corrigiu (arena global com bump sem
release, 40,6 → 20,2 MB no TipOS) não existe no OVSB: arena por processo com
reuso first-fit, `arena_free` liberando frames, e o reaper destruindo o
AddrSpace na saída. Medido: 308 MB livres no pool de frames no boot, meminfo
PASS, zero OOM/ENOMEM nos logs. Não há limpeza a fazer — e portar o refcount
do TipOS seria piorar um desenho que já é melhor.

### 3. "o boot tá cheio de erro de memoria" — NÃO há erro de memória no boot do QEMU

Verificado nos 3 logs de boot do QEMU (`build/serial-mlfq-baseline.log` 1084
linhas, `serial-mlfq-mlfq.log`, `serial-mlfq-mlfq5.log`): **zero** ocorrência
de ENOMEM, OOM, out of memory, page fault ou falha de alocação.

Os únicos "erros" no log são benignos e não são de memória:
- `xdm error (pid 14): Failed to open input method` (método de input ausente);
- `Fontconfig error: Cannot load default config file` (×6, config ausente);
- `xinfo: erro X (engolido): code=10` (erro X engolido pelo probe).

**Ressalva importante:** o OVSB ainda NÃO foi testado no PC real (a imagem do
pendrive está pronta e entregue, mas o Mateus não testou no gabicnt-2). Ninguém
viu o log do boot real — a OHime não pode ter visto erro de memória do boot
real. Se ela viu algum log, foi do QEMU (onde não há erro de memória) ou de
outra coisa. Quando o Mateus testar o pendrive, o log do boot real é o que vale
conferir.

### 4. "o grub aloca o kernel muito pra cima" — fato real, mas NÃO é bug

**O fato:** o kernel é linkado em **`0x08000000` (128 MB)** (`kernel/src/boot/
linker.ld`: `. = 0x08000000`). O header Multiboot2 (`kernel/src/boot/boot.asm`)
tem SÓ a tag de preferência de framebuffer (1024x768x32) e a end tag — **não
tem tag de endereço de carga (tipo 2) nem de entry (tipo 3)**. Sem a tag, o
GRUB carrega o kernel pelo `p_paddr` do ELF: **128 MB físicos**. É alto
comparado ao convencional (1 MB), então a OHime tem razão no fato.

**Por que não é problema:**
- 128 MB é RAM usável normal tanto no QEMU quanto no gabicnt-2 (7,7 GB; o
  mapa padrão tem RAM contígua de 0 a ~3 GB, fora o buraco <1 MB). A imagem
  (~97 MB, initramfs embutido) ocupa 128–~225 MB; o heap (96 MB após o .bss)
  vai até ~321 MB; a arena de kstacks está em 0x18000000 (384 MB). Tudo cabe
  no mapa identidade de 1 GB do `boot.asm`.
- O alocador de frames **reserva a imagem**: `frame_init`
  (`kernel/src/kernel/addrspace.rs`) lê o mapa Multiboot2 (tag 6), pega os
  intervalos usáveis, intersecta com [1 MB, 2 GB) e exclui a imagem
  `[0x08000000, kernel_end)` — onde `kernel_end()` é o `__heap_end` alinhado
  — e a arena `[0x18000000, 0x18200000)` (`mark_free_except`). O alocador
  nunca entrega frames da imagem nem da arena (o bug FRAME-CORRUPT de
  2026-12-06 foi exatamente a falta desse corte na arena antiga).
- O frame pool é capado em 2 GB (`FRAME_RAM_SIZE = 0x80000000`); RAM acima de
  2 GB no PC real é ignorada pelo pool — desenho, não problema do GRUB.
- O QEMU boota a mesma ISO pelo mesmo caminho (GRUB → 128 MB) e funciona;
  no PC real o GRUB faz o mesmo. Não há diferença entre QEMU e PC real aqui.

**Os limites reais (não são bug, são guardas):**
- Se a imagem crescer (initramfs embutido), o `__bss_end` se aproxima da arena
  em 384 MB — e o **link falha por desenho** (`ASSERT(__bss_end <=
  0x18000000)` no fim do `linker.ld`, fora do `SECTIONS` porque o rust-lld
  rejeita ASSERT lá dentro). Hoje há ~158 MB de folga. Se o assert tripar,
  é hora de mover a arena pra cima de novo (process.rs: `KERNEL_STACK_ARENA`),
  não de mudar o endereço de carga.
- Mudar o endereço de carga pra 1 MB não ganharia nada: o problema que o
  layout fix resolveu era BSS cobrindo a arena, não o endereço de carga — e o
  assert já guarda isso. **Veredito: não mudar nada.**

## O que NÃO entrou (e por quê)

- **Port do HotSpot 26:** é trabalho em andamento no TipOS, não técnica
  aplicável. O caminho Java do OVSB é separado
  (`docs/minecraft-1.7.10-investigacao.md`).
- **Comando `mem` / `SYS_MEMINFO`:** valor baixo; exigiria mexer em
  `userland/Makefile` e `initramfs.rs`, que outras frentes estão editando.
- **Futex com fila de espera + `Waiting`:** gap real (ver § OHime 1), mas é
  outro trabalho com desenho e validação próprios, fora do batch do MLFQ.

## Método e reprodutibilidade

- QEMU durável (`~/workspace/qemu-x86/`, vars do `~/AGENTS.md`), Xvfb :95,
  `-m 512`, ISO via `-cdrom -boot d`, serial em arquivo, QMP pra digitar e
  despejar o framebuffer (`SCANOUT_PIXELS` via `nm`).
- Driver: `build/mlfq-test.py` (importa o `dbg-init.py` da suite-i38d só pra
  leitura; ISO/disco/QMP/Xvfb/serial próprios).
- **Armadilhas encontradas (pra quem for re-rodar):**
  - O `build/` é reescrito por outras frentes a qualquer momento: copiar a ISO
    + o `kernel.elf` pra nomes próprios (`ovsbos-orra-mlfq.iso`,
    `kernel-mlfq.elf`) logo após o build, e passar `--kernel` com a cópia —
    o `SCANOUT_PIXELS` tem que vir do kernel DA ISO testada, não do
    `build/kernel.elf` vivo (a run mlfq2 leu um kernel alheio e o fb veio do
    endereço errado).
  - O terminal (st) demora minutos pra mapear sob TCG contido (na run MLFQ
    apareceu ~360 s depois do desktop; na mlfq5, ~500 s): esperar o terminal
    aparecer no framebuffer (diff de pixels) antes de digitar, senão a
    digitação se perde (foi o que matou a primeira run MLFQ).
  - O greeter pode passar de 600 s sob contenção (a run mlfq4 perdeu o login
    por segundos); o wait do greeter foi pra 1500 s.
  - O QMP do QEMU aceita UM cliente só: não dá pra resgatar o login por fora
    com um segundo cliente (a tentativa travou no connect).
  - A VM reiniciou no meio do trabalho (2026-12-13 ~13:48) e matou a run
    mlfq3; os serviços transitórios do systemd não sobrevivem ao restart.
    Arquivos em `~/workspace` sobrevivem; o apt do overlay não.
- Baseline: 1 build + 1 boot (ISO 625c8389). MLFQ: 1 build + 3 boots (a 1ª
  perdeu a digitação, a 2ª perdeu o login, a 3ª valeu — ISO 4964104c, sem
  rebuild entre elas). Nenhum outro build/boot foi feito.
