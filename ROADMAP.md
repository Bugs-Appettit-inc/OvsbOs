# Roadmap OvsbOS-ORRA

Objetivo: um sistema funcional no QEMU, como um Linux convencional — desktop X real com barra de tarefas, menu e todos os apps em janelas. Ordem: kernel → userland → apps → sistema completo → polimento → hardware real.
Princípio: usuário é usuário, sistema é sistema. Estabilidade antes de apps. Testes são para o Dev — nada é dado como funcionando antes da suite passar.

Estado: v0.1.4 publicada. Fases 1–7 prontas (item 20 parcial — WebKit aberto). Fase 8: 30, 31, 33, 23, 34 e 21 prontos; item 22 RETOMADO 2026-12-10 — hang do tar/dpkg-deb CORRIGIDO 2026-12-12 (waitpid WNOHANG/ECHILD) + pacote real provado no QEMU (Debian busybox-static 1.37.0, rc=0) + pkgtest 8/8; falta a prova no PC Gentoo. WebKitGTK com build 100% (MiniBrowser linkado); Surf LINKADO; loader com streaming MERGEADO — print BLOQUEADO: Miro achou a causa raiz do EBADF do launch (mmap anônimo: glibc passa fd -1 em 32 bits; fix cherry-pickado p/ a principal, kernel c9396d2) + klogd busy-loop (89b4649); o Surf segue travado num 2º ponto — thread principal em RunLoop::create → BinarySemaphore::wait() (futex sem timeout) esperando uma thread que nunca sinaliza; Miro na 2ª leva. Surf no Gentoo: perms/fontconfig/menu corrigidos no disco novo (3 partes, expira 12/12 ~15:13 -03); GModule é ruído do libsoup (não TLS, não afeta HTTP); janela travada — WEBKIT_EXEC_PATH é ignorado (DEVELOPER_MODE off), fix com symlinks na próxima ISO (não validado). Item 38 FECHADO [x] com ressalva: handoff login→shell corrigido (TIOCSCTTY no filho do login), suite 25/27 (tools só com o flake cp -p, gcc SKIP). Item 40 (HTTPS) em andamento (Lia).
Detalhes de cada item concluído: ver PROGRESS.md.

Legenda: `[ ]` falta · `[~]` em andamento · `[x]` pronto

## Feito

- [x] **1.** Espaços de endereço por processo (CR3 por processo; COW futuro)
- [x] **2.** Falhas de userspace com diagnóstico (SIGSEGV real)
- [x] **3.** Escalonador preemptivo
- [x] **4.** Memória: vazamentos e limites (reaper, brk)
- [x] **5.** Framebuffer alinhado (base do fb, sem overrun do X)
- [x] **6.** dup2 para fd alto
- [x] **7.** Robustez do kernel (guards, heap, pânico com relatório)
- [x] **8.** Binários dinâmicos (ET_DYN / static-PIE + ld-musl)
- [x] **9.** Camada Linux §8 ampliada (sinais, eventfd/timerfd, preadv)
- [x] **10.** Dívidas do desktop (job control do ash, DSR)
- [x] **11.** Driver virtio-blk
- [x] **12.** ext2 gravável + mount (/home persistente)
- [x] **13.** tmpfs
- [x] **15.** virtio-net + TCP/IP (DHCP, TCP/UDP)
- [x] **16.** Som AC97 (/dev/dsp)
- [x] **17.** USB xHCI (teclado/mouse HID, pendrive /dev/usbblk, hotplug)
- [~] **20.** Apps — fm, imgview, web (texto), vidplay, wavplay prontos; Surf/WebKitGTK aberto (abaixo)
- [x] **28.** Init de verdade + serviços (PID 1, respawn, poweroff/reboot)
- [x] **29.** /proc completo, /sys e /dev dinâmico
- [x] **32.** Ferramentas de terminal (coreutils, bash, nano, git, tmux, man)
- [x] **35.** Tudo em janelas (Game Boy virou cliente X)

### WebKitGTK (depois da Fase 8)

- [ ] **WebKitGTK** — portar o motor WebKit (base do Surf). Travado por: mprotect stub, ~12 libs, sem D-Bus, sem DNS no ORRA. Decisão do usuário: manter a ordem, fazer depois da Fase 8.

## Fase 8 — Sistema completo

- [x] **30.** Log de sistema + login e sessão (syslog/journal, login, senhas, sudo)
- [x] **31.** D-Bus + serviços do desktop (notificações, configurações, bloqueador de tela)
- [x] **33.** Áudio em userspace (mixer, PipeWire/PulseAudio)
- [~] **22.** Gerenciador de pacotes — download estilo curl (HTTP primeiro) + comando de instalar + repositório. Pré-requisito: DNS de verdade (abaixo). **Fix do hang mergeado na principal (kernel `55af647`, 2026-12-13) e revalidado no QEMU (bateria dpkgtest toda rc=0, busybox Debian rodando); harness `pkg` PASS na suíte (690,5 s). Pendente: prova do pacote real no PC Gentoo (roteiro em `docs/item22-prova-gentoo.md`, ver PROGRESS.md, item 22).**
- [x] **23.** Multiusuário + tela de login
- [x] **34.** Segurança e isolamento (namespaces, seccomp, capabilities)
- [x] **21.** GCC dentro do sistema — GCC 13.3.0 compilado fora (cross) e rodando dentro do ORRA; hello world compilado no guest. LLVM/Clang fica p/ depois

## Correções do teste manual (2026-12-07, Gentoo)

- [x] **DNS de verdade** — web/stack usarem DNS real (via DHCP ou 8.8.8.8) em vez do stub hardcoded 10.0.2.2:15353. Pré-requisito do item 22.
- [x] **Menu Programs do fvwm** — colocar os apps do ORRA (fm, imgview, web, vidplay, wavplay, gb) no menu; hoje ele só lista apps que não existem no ORRA.
- [x] **virtio-gpu: limitar em vez de rejeitar** — display maior que 1280x800 hoje é rejeitado (sem framebuffer, X morre); limitar para 1920x1080 (teto do seletor de resolução, item 39).
- [x] **Despacho gb/gbx** — perguntar ao kernel quem é o dono do display em vez do flag /tmp/.desktop-up (corrida no restart do X).

## Fase 9 — Experiência final

- [x] **37.** Tela de boot (splash) — módulos carregando, direto para o desktop
- [x] **36.** ISO limpa — testes fora do initramfs final (só em build de dev)
- [x] **39.** Seletor de resolução do display — escolher a resolução (640x480 até 1920x1080) nas configurações; o desktop reinicia com o novo modo. Pré-requisito: correção do virtio-gpu (aceitar até 1080p).
- [~] **38.** Suite de testes automatizada — um runner único com todos os harnesses. **Rodada completa registrada em 2026-12-13 (campanha de 14 runs, 4 restarts da VM): 25/28 PASS, 1 SKIP (gcc, stage ausente), 2 FAIL — login (syslog2: anel do kernel perde o banner) e tools (spdiag6 race + `cp -p` por /tmp cheio). Ver PROGRESS.md, item 22. Não fechada até os FAILs serem resolvidos.**
- [~] **40.** HTTPS e protocolos modernos no navegador — TLS (libsoup + certificados CA) e HTTP/2 (nghttp2); meta: Google e YouTube carregando no Surf. Reprodução de vídeo no YouTube é follow-up separado (GStreamer/MSE)

## Depois — Hardware real

- [ ] **18.** ACPI (desligar/reiniciar/suspender de verdade)

## Fora do escopo

Wine/Proton (itens 24–27), instalador e TCC — não vão ser feitos. Drivers para hardware real (item 19: AHCI/SATA, e1000/rtl8139, HDA) — removido do roadmap em 2026-12-08: o ORRA roda só no QEMU, que já tem virtio-blk, virtio-net, virtio-gpu, AC97 e xHCI.
