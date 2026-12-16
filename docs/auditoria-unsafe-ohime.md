# Auditoria unsafe + st/pty — crítica da OHime (2026-12-14)

Crítica dela: unsafe em todas as structs, st abrindo com ponteiro nulo
(st+0xcec1), dívida técnica, "impossível rodar Java nesse negócio".
Java já foi respondido pelo OvsbOS-Jey. O resto, com números:

## Números

- Kernel: 57 arquivos .rs, 54.781 linhas.
- `unsafe` aparece 1.454 vezes: 1.344 blocos `unsafe {}`, 107
  `unsafe fn`, **1 único `unsafe impl`** (GlobalAlloc, obrigatório).
  Ou seja: não é unsafe nas structs — é unsafe no acesso ao estado.
- `static mut`: 277 globais mutáveis. Só 19 `Mutex::new` (spin) e
  37 usos de Atomic. 9 arquivos sem nenhum unsafe (klog, mouse,
  sysfs, mbr, font16, initramfs e os mod.rs) — justamente os que
  nasceram com Mutex.
- Comentários `// SAFETY:`: **1** em 1.344 blocos. Esse é o número
  mais feio da auditoria.
- Classificação aproximada dos blocos: ~528 acesso a `static mut`
  global, ~234 chamada a `unsafe fn` interna, ~190 ponteiro cru /
  ponteiro de usuário, ~46 asm, ~25 MMIO volatile, ~17 slice de
  ponteiro cru, resto misto.
- 74 das 106 `unsafe fn` não recebem ponteiro cru: são unsafe só
  porque mexem em global ou chamam outra unsafe. A marca se propaga
  por contágio, não por perigo local.
- Piores arquivos: compat/linux/syscalls.rs (339), kernel/syscall.rs
  (200), drivers/xhci.rs (111, com 63 `static mut`), process.rs (84),
  addrspace.rs (80), ext2.rs (60), tmpfs.rs (58).

## Necessário x preguiça

Necessário de verdade (kernel bare-metal, não tem como fugir):
asm (91), MMIO volatile (98), paginação/CR3, troca de contexto,
alocador, leitura de ponteiro de usuário **validada** — e aqui o
kernel está bem: `user_range_ok` é chamado 240 vezes e valida
página a página antes do deref. Ponteiro de usuário não é o buraco.

Preguiça / dívida:
1. **Tabela global `static mut` sem lock** (tmpfs TMP_NODES, ext2,
   xhci, virtio_*): cada acesso vira um bloco unsafe, dezenas por
   arquivo. O padrão certo já existe no próprio kernel (pty.rs,
   socket.rs, klog.rs usam `spin::Mutex` e quase não têm unsafe).
2. **`unsafe fn` por contágio**: função marcada unsafe porque o
   corpo toca global; quem chama precisa de outro bloco; a mancha
   cresce. Com Mutex na tabela, a maioria dessas marcas some.
3. **Sem SAFETY**: ninguém escreveu por que cada bloco é seguro.
   Sem isso, revisar é reler tudo.

Por que não explode hoje (mitigação real, não sorte): CPU única e
preempção só em ponto seguro — retorno de IRQ pra Ring 3 e entrada
de syscall (process.rs `maybe_resched`). Nunca troca de processo no
meio de uma mutação de tabela do kernel. O risco residual é IRQ
(timer/teclado/mouse) tocando global que o código interrompido
também usa, e o dia em que entrar SMP: aí `static mut` sem lock
vira corrida de verdade em 277 lugares de uma vez.

## st+0xcec1 e o ponteiro nulo

Não é o pty. Desmontando `userland/build/st` (estático, stripped):
a função em 0xcec1 lê o campo +0x968 da struct recebida, **testa
se é nulo** (`test rax,rax / je`) e só chama `*(rax)` se não for;
no fim chama `*0x8(rax)` com o mesmo teste. É o padrão lock/unlock
do Xlib: o campo é o `lock_fns` do `Display`, que nasce nulo e só
é preenchido se o programa chamar `XInitThreads`. O st é
single-thread, nunca chama, o ponteiro fica nulo pra sempre e o
Xlib pula o lock — comportamento documentado, não bug. Por isso
abre sem explodir: o nulo é esperado e testado antes de cada uso.

E pty o kernel tem: kernel/pty.rs (424 linhas, Mutex, quase sem
unsafe), openpty do musl via /dev/ptmx + TIOCGPTN/TIOCSPTLCK em
syscalls.rs. O st abre o shell por esse caminho no boot.

## Ordem de conserto (sem quebrar o boot)

1. SAFETY nos blocos de ponteiro de usuário e MMIO primeiro
   (documenta o invariante; zero mudança de comportamento).
2. Uma tabela por vez pra `spin::Mutex`, começando tmpfs e ext2
   (filesystem é onde corrupção silenciosa dói), depois xhci e
   virtio_*. Cada troca: build + boot + suíte, item fechado.
3. Desmarcar `unsafe fn` que ficar limpa após cada tabela;
   meta: unsafe concentrado em asm/MMIO/paginação/user-ptr.
4. Trava de regressão: contagem de unsafe no CI com teto que só
   desce. Sem refatorar tudo de uma vez, sem tocar no boot path
   (main.rs, paging, process) até o resto estar limpo.
5. Antes de qualquer SMP: zerar `static mut` compartilhado ou
   documentar um por um por que é seguro. SMP com o estado atual
   é o único cenário em que a crítica vira bug de verdade.
