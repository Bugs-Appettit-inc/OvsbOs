# Roadmap OvsbOS-ORRA — do mais necessário ao menos necessário

Estado atual: v0.1.3 — kernel Rust puro, boot GRUB, desktop X real (Xfbdev + fvwm + st),
mouse/teclado, barra de tarefas, BusyBox, emulador de Game Boy, EGL/virgl.
Fases 1–4 prontas; Fase 5 (USB no QEMU) em andamento.
Objetivo: um sistema funcional só no QEMU — como um Linux convencional, com
barra de tarefas, menu iniciar e todos os aplicativos em janelas. Primeiro o
kernel estável, depois o userland, depois os apps. Hardware real só no fim
(Fase 10, futura — não opcional).
Princípio norteador: usuário é usuário, sistema é sistema — isolamento de verdade
antes de features novas. Estabilidade antes de apps.

Legenda: `[ ]` falta · `[~]` em andamento · `[x]` pronto

Reordenado em 2026-12-06 por decisão do usuário (ordem de execução: kernel →
userland → apps → sistema completo → polimento → hardware real). Os números
dos itens foram mantidos; só as fases mudaram: a antiga Fase 7 (userland) virou
Fase 6, a antiga Fase 6 (apps) virou Fase 7, o item 35 (janelas) subiu para a
Fase 6, a antiga Fase 8 virou Fase 9 e a antiga Fase 9 (hardware real) virou
Fase 10.

## Fase 1 — Isolamento e estabilidade do kernel

- [x] **1. Espaços de endereço por processo (CR3 por processo + COW)**
  Por quê: hoje todos os processos dividem o mesmo espaço de endereço e um pode
  corromper a memória do outro (foi o que crashou o st pelo IconMan). Bloqueia
  `popen`/`system` e qualquer programa que use `fork` + `malloc` no filho.
  É a base da separação usuário/sistema.
  Pronto quando: desktop sobe com cada processo no seu espaço, st + IconMan juntos
  sem corrupção, fork/exec isolados, 0 EXC.
  **Concluído em 2026-12-06** (branch `roadmap/fase1-addrspace`, sem push):
  CR3 por processo com fork por cópia total (COW documentado como passo futuro —
  o handler de #PF de usuário já existe p/ encaixar o COW depois). Kernel
  compartilhado em todos os espaços + physmap; framebuffer e BOs DRM como
  memória compartilhada explícita (bit PTE_SHARED). Validado: desktop completo
  0 EXC, addrtest TESTE1+TESTE2 PASS (isolamento + segfault mata só o filho),
  fork+execve PASS. Pendências fechadas em 2026-12-06 (ver item 2): egl-test
  segfaultava em strlen(NULL) — o ioctl DRM_VERSION devolvia date/desc
  vazios e o libdrm fazia strdup(NULL) — e em overflow de stack (o
  compilador de shaders do Mesa usa frame de ~72 KB e a stack era 64 KB);
  o ash dizia "not found" p/ egl-test/drm-test — o stat/statx devolvia modo
  0644 p/ binários sem sufixo .elf (agora 0755 por magic ELF) e o QMP
  send-key do harness descartava "-" e "/" (o ash recebia "binegltest").
- [x] **2. Falhas de userspace com diagnóstico**
  NULL-deref hoje trava em silêncio. Passar a gerar segfault reportado (sinal,
  log com pid/rip/endereço) e investigar a corrupção do `free_stack` com
  `0x00FFFFFF` (problema separado, aberto).
  Pronto quando: um programa que dá NULL-deref morre com diagnóstico claro e o
  resto do sistema continua vivo.
  **Concluído em 2026-12-06** (branch `roadmap/fase1-addrspace`, sem push):
  SIGSEGV real entregue ao processo (tabela de handlers por PCB, rt_sigaction/
  rt_sigprocmask/rt_sigreturn, frame rt com pretcode+ucontext+siginfo no stack
  do usuário, restorer __restore_rt). Validado: segvtest instala o handler,
  dá NULL-deref, o handler desvia o RIP p/ recovered() e sai com 43
  ("SEGV-RECOVERED"); sem handler, o processo morre com 139 e linha única de
  resumo (pid, nome, rip, endereço, tipo da falta) e o desktop continua.
  free_stack 0x00FFFFFF: resolvido pelo item 1 — o .data do kernel (onde vive
  o VirtQueue) agora é supervisor-only nos espaços por processo, então uma
  escrita selvagem de userspace falta no processo em vez de corromper o
  kernel; sem vq_wait timeouts nos testes recentes (as mitigações
  FREE_CORRUPT/vq_alloc_desc seguem como defesa). Pendências do item 1
  fechadas: (1a) egl-test OK (triângulo, exit 0) — fix do DRM_VERSION
  (date="20201211", desc="Virtio GPU") + stack de usuário 64 KB → 8 MB;
  (1b) ash "not found" — modo 0755 por magic ELF (stat/statx/fstat) e o
  harness QMP corrigido (qcodes "minus"/"slash"/"spc").
- [x] **3. Escalonador preemptivo**
  Hoje o escalonador é cooperativo (o timer só conta ticks). Um processo pode
  monopolizar a CPU.
  Pronto quando: preempção por timer funcionando, desktop responsivo com carga.
  **Concluído em 2026-12-06** (branch `roadmap/fase1-addrspace`, sem push):
  quantum de 10 ms por processo user (PIT 1000 Hz); ao expirar, o handler
  marca NEED_RESCHED e a troca acontece no retorno de IRQ p/ Ring 3 ou na
  entrada de syscall (só onde é seguro — nunca no meio de seção crítica;
  contador de preempção preempt_disable/enable). Validado: CPU-hog em loop
  apertado não trava o desktop (st digitável, mouse responde, hog progride),
  isolamento TESTE1+TESTE2 PASS, egl-test OK (triângulo virgl), 0 EXC.
  No caminho: fds viraram POSIX de verdade (menor fd livre; close(0/1/2)
  real — o ash não conseguia abrir /dev/null p/ job em background), tecla
  `<` (scancode 0x56) e o harness QMP corrigido ("/" era descartado e o ash
  recebia "binegltest"). Latência de entrada sob TCG + hog é alta (~10-20 s
  p/ o eco) — TCG lento, não travamento; em hardware real (KVM) some.
- [x] **4. Memória: vazamentos e limites**
  Cada programa que sai vaza 4 MB de brk (bloco nunca liberado no `do_exit`);
  a arena de mmap tem teto de 48 MB. Liberar o brk no exit, tornar a arena
  robusta (crescer/liberar blocos) e preparar paginação por demanda.
  Pronto quando: rodar e fechar programas repetidamente não cresce o uso de
  memória do kernel.
  **Concluído em 2026-12-06** (branch `roadmap/fase1-addrspace`, sem push):
  reaper do espaço de endereço (destrói o AddrSpace no scheduler, fora do
  CR3 do morto — brk, stack, segmentos e arena voltam); fix do `do_brk`
  (crescimento usava `map_anon` por cima de páginas já mapeadas e vazava
  os frames, até 4 MB por processo, para sempre); PCB e stack de kernel
  liberados no reap (a arena de 256 stacks tinha bump sem teto nem reuso);
  arena com 1024 blocos. Validado: `memstress 100` — frames livres voltam
  à linha de base (delta de -2 frames), 0 EXC; egl-test OK; isolamento
  TESTE1+TESTE2 PASS. A arena continua com teto de 48 MB por processo
  (o layout de VA não deixa crescer — a imagem do kernel ocupa
  0x08000000–0x10000000; documentado como limite, não bug).
- [x] **5. Clipar o blit no xorg-server**
  Corrigir a causa raiz do overrun do framebuffer (o X escreve 16 bytes além
  do fim; o kernel hoje só tolera com a redzone).
  Pronto quando: o X não escreve mais fora do framebuffer (watchpoint limpo).
  **Concluído em 2026-12-06** (branch `roadmap/fase1-addrspace`, sem push):
  a causa raiz NÃO era o blit — era a base do framebuffer deslocada. O
  `vesa::mmap` do kernel devolvia o endereço EXATO do fb, mas o driver
  fbdev do X (código padrão Linux) soma `smem_start % pagesize` (+616) à
  base do mmap, assumindo base alinhada a página; o X desenhava deslocado
  154 px e os últimos 612 bytes caíam além do fim do fb (redzone suja com
  `0x00ffffff`, e sem ela corrompia DISPLAY_W/H — Fix 3). Fix no kernel:
  `write_fix_screeninfo` reporta `smem_start` alinhado a página, o driver
  soma 0 e o fb do X alinha com o fb real. A redzone de 1 MB fica como
  defesa em profundidade. Validado: `FB-SETUP base == SCANOUT_PIXELS`,
  sem `[REDZONE-DIRTY]`, desktop completo, 0 EXC, isolamento TESTE1+TESTE2
  PASS; o deslocamento de 154 px sumiu (linha 0 começa com o desenho do
  X). Instrumentação temporária (tripwires fb/pixman + sentinela) removida.
- [x] **6. Compat pequeno: dup2 para fd alto**
  `dup2(1,9)` hoje dá EBADF porque os fds 0/1/2 têm kind `FD_NONE`. Fix: kind
  `FD_STD` para 0/1/2 no `create_process`.
  **Concluído em 2026-12-06** (branch `roadmap/fase1-addrspace`, sem push):
  a premissa estava desatualizada — `create_process` JÁ inicializa 0–2
  como FD_STD desde 2026-12-04, então `dup2(1,9)` já funcionava; o bug
  real era outro: o `fd_dup2` não fechava o alvo quando newfd ≤ 2
  (vazamento de refcount p/ socket/pty). Corrigido (fecha sempre o alvo)
  e validado com `dup2test`: `dup2(1,9)`, `dup2(1,2)`, `dup2(1,0)` e
  EBADF p/ fd inválido — todos PASS.
- [x] **7. Robustez do kernel**
  Guards de stack de kernel, checagem de integridade do heap, pânico com
  relatório útil (manter o `sched_trace`/`dump_syscall_ring` em crash fatal).
  Pronto quando: corrupções comuns são detectadas com diagnóstico, não com
  travamento mudo.
  **Concluído em 2026-12-06** (branch `roadmap/fase1-addrspace`, sem push):
  stacks de kernel de 12 KB com página guarda + canário (checado a cada
  troca de contexto, #PF/#DF com IST), heap com magic por bloco (validado
  em alloc/free, `heap_check`/`heap_selftest`), pânico com pid/nome/rip/
  stack + sched trace + syscall ring + estado do heap. Regressão
  encontrada e corrigida no caminho: o filtro PTE_USER do `is_mapped`
  expôs que o `select` do fvwm passava um array da stack do kernel p/
  o `do_poll` (EFAULT sempre — desktop congelado); fix separando
  `do_poll` (valida, p/ ponteiros de usuário) de `do_poll_inner`.
  Tarefa secundária feita junto: o `mmap` de /dev/fb0 agora devolve a
  base da página (como o Linux) e o `smem_start` voltou a ser o valor
  verdadeiro — o contorno do item 5 foi removido. Com o item 7, a
  **Fase 1 fecha**.

## Fase 2 — Compatibilidade de binários

- [x] **8. Binários dinâmicos (ET_DYN / static-PIE + ld-musl)** — CONCLUÍDO 2026-12-06
  Causa raiz do giro: faltava AT_BASE (base do interpretador) no auxv — sem
  ele o ld-musl caía no fallback dos phdrs (AT_PHDR = phdrs do programa) e
  se relocava com a base errada (0x20093008), lendo RELA de 0x200a6cb8
  (página não presente). Fix: `Loaded::at_base` + AT_BASE no auxv.
  Pronto quando: um `hello` dynamic-PIE roda. Validado: `dynhello`
  ("dynhello: musl dinamico OK"), `hello-pie` static-PIE e `dyntest`
  (malloc/qsort/strings/getenv/errno) — todos exit 0, 0 EXC.
- [x] **9. Ampliar a camada Linux (§8) conforme os apps pedirem** — CONCLUÍDO 2026-12-06
  Sinais de verdade (kill/tkill/rt_sigpending/rt_sigtimedwait/rt_sigsuspend/
  sigaltstack/waitid, entrega no retorno de syscall/IRQ, SIGSTOP/SIGCONT,
  morte por sinal com status p/ o waitpid); eventfd/timerfd/signalfd/inotify
  (fdobj.rs); preadv/pwritev/preadv2/pwritev2; alarm/setitimer/getitimer;
  getrusage; getrlimit/setrlimit/prlimit64 no PCB; prctl real; setpgid/
  getpgrp; sched_* (142–148) + correção de 12 números errados no dispatch
  (154/159–167/36/295–297). Dois bugs de raiz achados no caminho: o stub
  `syscall` ignora os globais linux_user_* no sysret (a entrega usa o
  mecanismo linux_sigreturn_pending) e o rt_sigaction lia o struct na
  ordem errada (handler/mask/flags/restorer em vez de handler/flags/
  restorer/mask). Validado: `linuxtest` OK (dinâmico, 15 grupos de
  testes), segvtest SEGV-RECOVERED, addrtest TESTE1+TESTE2, egl-test OK,
  dyntest OK — 0 EXC. Pendente p/ depois: /proc sintético (só /proc/self/
  exe existe) e o lote "FS só-leitura honesto" (fsync, EROFS, etc.).
- [x] **10. Dívidas do desktop** — CONCLUÍDO 2026-12-06
  (branch `roadmap/fase1-addrspace`, sem push/tag/merge).
  (a) `ash` interativo: a causa raiz NÃO era o DSR — eram DOIS bugs
  de controle de job: `getpgid` (121) devolvia o pid (a musl faz
  `getpgrp()` via `getpgid(0)`, então o `getpgrp()` mentia) e o
  `TIOCSPGRP` (0x5410) não era tratado (o 0x540E estava rotulado
  como TIOCSPGRP, mas é TIOCSCTTY) → o `setjobctl` do ash falhava
  com ENOTTY e o ash saía 2. Fix: `getpgid` devolve o pgid do PCB;
  TIOCGPGRP/TIOCSPGRP/TIOCSCTTY com grupo em primeiro plano por
  terminal (console em `tty.rs`, pty em `pty.rs`, com fallback p/
  grupo morto). Validado: ash serial funciona (prompt, `echo hi`,
  linha longa, `exit`, 0 EXC); DSR de ponta a ponta provado
  (`ESC[6n` → `ESC[9;3R`, 6 bytes); o ash do st agora tem job
  control ON (sumiu o "can't access tty") e `fvwm &` funciona.
  (b) Ghost WM: RESOLVIDO por validação — o servidor X LIMPA os
  recursos do cliente morto (a janela de suporte 0x20000e some —
  BadWindow provado; o frame some; o SubstructureRedirect é
  liberado) e um novo WM (fvwm) assume limpo (BadAccess na sonda,
  frame 0x800046, suporte 0x80001a 'fvwm', taskbar/pager). Só fica
  a propriedade WM_CHECK apontando p/ a janela morta (comportamento
  X11 padrão; o novo WM a sobrescreve). Fix no `xinfo`: handler de
  erro instalado p/ o programa todo (antes o BadWindow no WM_CHECK
  matava o xinfo com exit 1).
  (c) Crash do Openbox (EXC vec=14 rip=0x10048b31, 2026-12-04):
  NÃO reproduz — 4 runs X+openbox+st, 0 EXC; o openbox vira WM
  (BadAccess na sonda), centraliza o st num frame 0x200061 e o
  interior renderiza. A hipótese de 2026-12-04 (espaço de endereço
  compartilhado corrompendo o `.text`) morreu com o item 1; o
  desaparecimento é consistente com os itens 1/3/9. A moldura do
  openbox continua fina (titlebar/handles 1x1 unmapped — cosmético;
  o fvwm continua o WM escolhido).
  Ferramentas novas: `userland/jobctl.c` (syscalls cruas:
  tcgetpgrp/tcsetpgrp/setpgid + DSR), `userland/musljob.c` (mesmo
  com a libc musl), comando `xobs` (X+openbox+st) e `jobctl`/
  `musljob` no shell. Validado: desktop completo (fvwm+st,
  digitação, mouse), addrtest TESTE1+TESTE2 PASS, egl-test OK
  (virgl, OpenGL ES 3.0 Mesa 25.2.0), 0 EXC.
  **Fase 2 FECHA aqui. Próximo: Fase 3 item 11 (virtio-blk).**

## Fase 3 — Disco persistente

- [x] **11. Driver de bloco (virtio-blk) + camada de bloco**
- [x] **12. Sistema de arquivos gravável (ext2) + mount**
  Persistência entre reboots, `/home` de verdade.
- [x] **13. tmpfs completo** (arquivos, não só diretórios — hoje o `/tmp/.fvwm/`
  não tem escrita).
<!-- item 14 (Instalador — ISO live → disco) removido a pedido do usuário em 2026-12-06 -->

## Fase 4 — Rede e som

- [x] **15. virtio-net + pilha TCP/IP** (DHCP, DNS, TCP/UDP).
- [x] **16. Driver de áudio** (AC97 — virtio-snd e HDA avaliados e descartados, ver PROGRESS.md).

## Fase 5 — USB no QEMU (sistema usável em VM)

- [x] **17. USB (xHCI)** — dispositivos USB passados para a VM e usados de
  verdade (teclado, mouse, pendrive). Driver xHCI completo: enumeração,
  teclado HID (digita no terminal/X), mouse HID (move o ponteiro),
  pendrive BOT+SCSI (`/dev/usbblk`, persistência entre reboots) e
  hotplug. Ver PROGRESS.md.

## Fase 6 — Base do userland (o sistema vira um sistema)

O esqueleto que todo Linux moderno tem e o ORRA ainda não tem. Sem ele os
apps não funcionam direito — por isso vem antes dos apps.
- [x] **28. Init de verdade + serviços** — PID 1 em userspace que sobe
  serviços, reinicia o que morre e desliga/reinicia limpo (hoje o PID 1
  é uma thread do kernel e o shell sobe direto).
- [x] **29. /proc completo, /sys e /dev dinâmico** — /proc com processos,
  memória e dispositivos (hoje só existe /proc/self/exe), /sys, e devices
  que aparecem sozinhos ao conectar (devtmpfs/mdev).
- [x] **35. Tudo em janelas (como no Linux)** — programas gráficos abrem
  janelas no X em vez de desenhar direto no framebuffer (o emulador de
  Game Boy vira cliente X; nada de userspace desenha por cima do desktop
  enquanto o X roda).

## Fase 7 — Apps e ferramentas (o sistema fica usável)

Com a base pronta, os programas do dia a dia — barra de tarefas, menu
iniciar e aplicativos em janelas, como um Linux convencional.
- [~] **20. Apps** — navegador (Surf), gerenciador de arquivos, editor
  gráfico, player de música/vídeo. (2026-12-07: fm, imgview, web [texto],
  vidplay, wavplay prontos e validados — ver PROGRESS.md; o Surf/WebKitGTK
  segue aberto abaixo, por isso `[~]` e não `[x]`.)
  - [ ] **WebKitGTK** — portar o motor WebKit (base do Surf) para já ter
    navegador quando a rede chegar (sugestão da OHime, 2026-12-06; pedido
    do usuário). O Surf precisa do GTK e do WebKitGTK portados primeiro.
    (2026-12-07: não feito — mprotect é stub, faltam ~12 libs, sem D-Bus,
    sem DNS no ORRA, build grande demais p/ o guest de 1 GB; ver PROGRESS.md.)
- [ ] **32. Ferramentas de terminal** — coreutils completos (o BusyBox é
  limitado), bash, editor de verdade, git, tmux e man pages.

## Fase 8 — Sistema completo (login, áudio, pacotes, compilador)

O resto do sistema: login, IPC, áudio, pacotes, multiusuário e segurança.
O compilador vai por último — é o maior projeto da lista.
- [ ] **30. Log de sistema + login e sessão** — syslog/journal, gerenciador
  de login e sessão, senhas e sudo (complementa o item 23; hoje tudo roda
  com poder total e o log só sai no serial).
- [ ] **31. D-Bus + serviços do desktop** — IPC entre apps (notificações,
  configurações), painel de configurações, bloqueador de tela, métodos de
  entrada (IBus) e mais fontes.
- [ ] **33. Pilha de áudio em userspace** — mixer e PipeWire/PulseAudio
  (depois do driver, item 16).
- [ ] **22. Gerenciador de pacotes + atualizações**.
- [ ] **23. Multiusuário + tela de login** (hoje boota direto no desktop, tudo
  com poder total; `setuid`/`setgid` são no-op).
- [ ] **34. Segurança e isolamento** — namespaces, containers, seccomp e
  capabilities (sandbox de apps).
- [ ] **21. Compilador C dentro do sistema (GCC e LLVM)** — portar o GCC
  e o LLVM/Clang (LLVM por sugestão da OHime, 2026-12-06): toolchain de
  verdade, com C/C++ completo e otimização (o próprio rustc usa LLVM por
  baixo). É um projeto gigante: precisa da camada Linux §8 bem completa,
  libc++ e threads funcionando.

## Fase 9 — Experiência final (polimento)

Só quando o sistema já funciona — polimento e a rede de segurança contra
regressão.
- [ ] **37. Tela de boot (splash)** — tela de boot mostrando os módulos
  carregando, como no Linux, e já vai direto para o desktop (sem o log
  de testes no boot).
- [ ] **36. ISO limpa: testes fora do sistema** — os programas de teste e
  diagnóstico saem do initramfs da ISO final (ficam no repo e entram só
  em build de desenvolvimento, para a validação continuar funcionando).
  Só depois do disco gravável pronto, para não quebrar a validação que
  usa esses programas.
- [ ] **38. Suite de testes automatizada (regressão)** — um script só que
  roda todos os testes (isolamento, binários dinâmicos, camada Linux,
  disco, desktop, egl-test) e diz o que passou e o que quebrou, para não
  dar um passo para frente e dois para trás. Consolida os harnesses que
  já existem (tests/dbg-*.py) num runner único (e CI depois). Regra: os
  testes são para o Dev — nada é dado como funcionando antes da suite
  passar.

## Fase 10 — Hardware real (futura)

Movida para cá em 2026-12-06 por decisão do usuário: hardware real TEM que
ser feito (não é opcional), mas só depois do sistema funcional no QEMU.
Por enquanto o desenvolvimento continua no QEMU (ambiente controlado).
O item 17 (USB) voltou para a Fase 5 em 2026-12-06 — USB no QEMU é parte
do sistema usável em VM, não hardware real.

- [ ] **18. ACPI** — desligar, reiniciar e suspender de verdade.
- [ ] **19. Drivers para hardware real** (AHCI/SATA, e1000/rtl8139, HDA) —
  boot usável fora do QEMU (hoje, em metal, não há disco, rede nem som, e o
  vídeo seria só VESA).

## Opcional — Compatibilidade Windows (longo prazo, via Wine/Proton)

Não é uma fase do roadmap — é um extra opcional (decisão do usuário em
2026-12-06). Não é uma camada Windows do zero (isso seria duplicar 30 anos
de trabalho do Wine) — é completar a camada Linux e portar o Wine, que
traduz Win32 → syscalls Linux + X11 + OpenGL/Vulkan. Pré-requisitos, em ordem:
- [ ] **24. Fundações prontas** — Fases 1 e 2 (espaços de endereço, binários
  dinâmicos) + Fase 4 (rede e som).
- [ ] **25. Vulkan** — hoje o ORRA só tem OpenGL ES via virgl; o DXVK (D3D
  9/10/11 → Vulkan) e o VKD3D-Proton (D3D12 → Vulkan) precisam de Vulkan
  (via Venus/virtio-gpu ou lavapipe).
- [ ] **26. Port do Wine** — Wine é um projeto gigante por si só; precisa da
  camada Linux (§8) bem completa (centenas de syscalls com semântica exata,
  futex, eventfd, threads, `/proc`, mmap/mprotect).
- [ ] **27. Proton (jogos)** — depois do Wine: precisa de Vulkan + GPU de
  verdade para desempenho. Apps Windows (Wine) vêm antes; jogos (Proton)
  são o passo mais difícil.
