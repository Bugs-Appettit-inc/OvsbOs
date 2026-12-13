# Arena escalável — resposta à crítica da OHime

## A crítica

OHime (Discord, 2026-12-13 11:44): "sua arena de 36mb não é boa porque não é
escalavel, em benchmark ela pode ser mais eficiente e rapida mas em uso real
é inutil". E depois: "menos de 100mb ele n plota jvm nem compilador moderno".

## Veredito

**A crítica procede — no essencial.** O número dela (36 MB) não existe no
código do OVSB, mas o ponto central está certo: a arena era de tamanho fixo
e pequeno demais para uso real.

## O que foi verificado no código

### Qual arena e qual o tamanho real

- A arena é a **arena anônima por processo** (`AddrSpace::arena_alloc`,
  `kernel/src/kernel/addrspace.rs`): VA `[0x05000000, 0x08000000)`,
  **48 MB por processo** (`USER_ARENA_BASE` / `USER_ARENA_SIZE`).
- **Não há nenhum "36 MB" no código do OVSB** (nem no relatório do PR #86).
  O TipOS media 40,6 MB → 20,2 MB de uso (não de teto). Ela provavelmente
  confundiu o número (ou fala da arena do TipOS) — mas o tamanho exato não
  muda o veredito: 48 MB também é pouco.
- O que a frente do PR #86 documentou existe mesmo e foi conferido:
  `arena_alloc` reusa primeiro o bloco livre grande o bastante (first-fit),
  `arena_free` libera os frames (`unmap_range_free`), `arena_free_range`
  faz munmap parcial, e o reaper (`reaper_run`, em `process.rs`) destrói o
  `AddrSpace` na saída. Não há vazamento de arena no OVSB.
- O que isso **não** resolve: o teto. Quando o bump chega ao fim da
  janela, `arena_alloc` devolve 0 e o `mmap` anônimo devolve **ENOMEM**
  (`do_mmap`, `syscall.rs`) — mesmo com RAM livre. O `brk` ainda é
  limitado a 4 MB por processo (`BRK_MAX`), com o musl caindo para
  `mmap` nos blocos grandes — ou seja, todo heap acima de 4 MB passa
  pela arena de 48 MB.

### Por que a arena não podia crescer: o VA < 1 GB está lotado

O espaço de usuário é limitado a 1 GB (`IDENTITY_SIZE`, `lookup_va` só
anda PDP[0], `vaddr_ok` do loader rejeita VA >= 1 GB), e cada faixa dele
já tem dono:

| Faixa | Dono |
|---|---|
| `[0, 0x04000000)` | binários / segmentos ELF |
| `[0x04000000, 0x04800000)` | stack de usuário (8 MB) |
| `[0x05000000, 0x08000000)` | **arena (48 MB)** |
| `[0x08000000, ~0x0E84C000)` | imagem do kernel (supervisor) |
| `[0x10000000, 0x40000000)` | 24 slots ET_DYN de 32 MB |
| `[0x18000000, 0x18200000)` | arena de kstacks (slot ET_DYN 4 pulado) |
| `[0x3F800000, 0x40000000)` | janelas MMIO (xHCI, virtio-gpu) |

Só restam vãos de 8 MB e ~22 MB (este coberto por páginas supervisor de
2 MB — inutilizável). **Não há como crescer a arena sem subir para 2 GB.**

### Onde ela quebra em uso real

- **JVM/HotSpot:** precisa de mais de 100 MB de heap/metaspace via
  `mmap`/`brk` — morre com ENOMEM. É o bloqueador documentado do
  Minecraft 1.7.10 (arena de 48 MB/processo).
- **Compilador moderno (GCC/Clang):** compilar uma unidade grande
  precisa de 100+ MB de heap — morre com ENOMEM.
- **Processo pequeno não desperdiça RAM:** os frames só são
  comprometidos por página tocada (`map_anon`); a reserva é só VA.
  O desperdício real é o teto, não o consumo. (Cada processo reserva
  4 MB de VA de `brk` logo de cara — 7 processos do desktop reservam
  28 MB de VA, não de RAM.)

## A correção: arena de duas janelas, até 2 GB de VA

Desenho escolhido (em vez de só aumentar o número fixo, que só moveria
o teto): a arena vira **multi-janela**, com o bump pulando de janela
quando a atual esgota:

- W0 `[0x05000000, 0x08000000)` — 48 MB, a janela histórica (todos os
  VAs atuais continuam iguais).
- W1 `[0x40000000, 0x80000000)` — 1 GB, segundo PD do espaço (PDP[1]).
- Total: **1072 MB de VA por processo**; o limite prático passa a ser
  a RAM (pool de 2 GB), não o VA. Processo pequeno continua sem
  desperdiçar nada (frames sob demanda).

Mudanças (`kernel/src/kernel/addrspace.rs`, salvo `syscall.rs`):

- `AddrSpace` ganha `pd2_pa` (PD da faixa [1 GB, 2 GB)); `addrspace_new`
  aloca e instala `PDP[1]`; `addrspace_destroy` / `addrspace_fork_copy`
  tratam os dois PDs (o fork copia as páginas do segundo PD com a base
  de VA certa).
- `pt_for` passa a receber o VA e escolhe o PD (`pd_for`); `is_page_mapped`
  / `is_user_page_mapped` usam o mesmo seletor; `lookup_va` anda PDP[1].
- `arena_bump_next` avança o bump pulando de janela; `arena_alloc` e
  `arena_reserve` usam ele. Em falha de mapa, o cursor volta ao valor
  antigo (o bump pode ter pulado de janela — `bump - size` cairia no
  vão entre elas).
- `user_range_ok` (`syscall.rs`): o teto sobe de 1 GB para
  `USER_VA_LIMIT` (2 GB). O `range_mapped` continua conferindo página
  a página se o VA está mapeado para o usuário, então o teto maior não
  abre buraco. O loader de ELF continua limitado a < 1 GB (`vaddr_ok`
  não mudou): nenhum segmento pode cair dentro da janela W1.

## Medição antes/depois

Teste novo `arena_big` em `userland/proctest.c` (mesmo estilo dos
outros): mmap anônimo de 128 MB, toca todas as 32768 páginas, verifica
3 pontos, munmap, e confere que o MemFree volta. Stretch de 256 MB
só registrado (não é gate). Resultado em `/home/arena-big.txt`.

Critério de sucesso (pedido da OHime): um processo alocar bem mais de
100 MB — 128 MB é o gate.

Critério de sucesso (pedido da OHime): um processo alocar bem mais de
100 MB — 128 MB é o gate.

### Antes (arena de 48 MB) — 2026-12-13 ~16:03

ISO `build/ovsbos-orra-arena-baseline.iso` (146.489.344 B, SHA
`433736e4041d1bbd…`), QEMU 1 GiB (`ORRA_MEM_MB=1024`), desktop subiu,
0 panic. `proctest` 23/25 (a outra falha é 1 check pré-existente não
identificado, o mesmo da run do MLFQ, 23/24 — fora da tela, não é da
arena):

```
PROCTEST arena_big big128=0 touched=0 verify=0 ok256=0 free0=565304 free1=565296 free2=565296 free3=565296
PROCTEST FAIL arena_big got=-12
```

`got=-12` é ENOMEM: o mmap de 128 MB morre no teto da arena **com
565 MB livres** (`free0=565304` KB). O mmap pequeno de 4 KB funciona
(`free1` cai 8 KB). **O ponto da OHime está provado no hardware
virtual: RAM sobrando, processo travado no teto.**

(Nota: a primeira tentativa de baseline deu `got=-14` — bug MEU no
teste, não do kernel: usei os números de syscall nativos (mmap=5,
munmap=16) em vez dos da tabela Linux-compat (mmap=9, munmap=11), e
a syscall 5 no Linux é fstat. Corrigido em `proctest.c` e a baseline
foi refeita do zero.)

### Depois (arena multi-janela) — 2026-12-13 ~16:21

ISO `build/ovsbos-orra-arena.iso` (146.528.256 B, SHA
`f8e4efae5ad77483…`), QEMU 1 GiB, desktop subiu, 0 panic. `proctest`
**24/25** (só o mesmo check pré-existente falha):

```
PROCTEST arena_big big128=1 touched=32768 verify=1 ok256=1 free0=566956 free1=566948 free2=443608 free3=574680
PROCTEST arena_big PASS
```

- `big128=1`: mmap de **128 MB** OK; `touched=32768`: todas as páginas
  tocadas; `verify=1`: conteúdo conferido em 3 pontos.
- `ok256=1`: o stretch de **256 MB** também alocou (só registrado,
  não era gate).
- `free2=443608` durante o hold de 128 MB: ~120 MB consumidos
  (566948−443608 KB), como esperado; `free3=574680` depois do munmap:
  a memória **voltou** (até acima do `free0`, sem vazamento).
- Processo pequeno: o mmap de 4 KB continua funcionando e o MemFree
  quase não se move (`free0→free1`: 8 KB) — **nada de desperdício**.

(O driver foi interrompido por um restart do runtime na amostra 11/14
da fase de fotos — o resultado já estava gravado na tela e em
`/home/arena-big.txt` no disco; a run não precisou ser refeita.)

### Conclusão

**A crítica procede e está corrigida.** Antes: 48 MB de teto, JVM e
compilador moderno mortos com ENOMEM mesmo com RAM livre. Depois:
um processo aloca 128 MB e 256 MB, verifica o conteúdo, devolve tudo,
e o processo pequeno continua sem desperdiçar nada. O limite prático
passou a ser a RAM (pool de 2 GB), não o VA.

Ressalva honesta: 128/256 MB provam que a arena escala; JVM/HotSpot e
GCC de verdade ainda não rodaram no OVSB (dependem do ELF dinâmico,
que é outra frente — a do MATE/Geany).
