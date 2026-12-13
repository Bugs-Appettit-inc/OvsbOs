# Roadmap — Novas fases do OvsbOS-ORRA

Criado em 2026-12-12, a pedido do Mateus. Complementa o `ROADMAP.md` (Fases 1–9, v0.1.4). Estas fases são novas e estão em andamento.

Legenda: `[ ]` falta · `[~]` em andamento · `[x]` pronto

## Fase 10 — Toca no fvwm3

Portar a GUI do Toca Desktop (`teoviscasillas/toca-desktop`, do Téo do TipOS, estilo KDE 3/4, mascote Pytin) pro OVSB, usando **fvwm3** no lugar do fvwm 2.6.9.

Regras do usuário:
- GUI **igual exatamente** ao Toca, visual e comportamento.
- **Todas as funções boas** do Toca, **só o que é bom** — sem as gambiarras: nada de processo único, nada de uma cópia por binário, relógio real, papel de parede PNG de verdade.
- **Usar projetos que já existam** em vez de fazer do zero (departamento web pesquisa primeiro); o resultado final tem que ficar igual ao Toca.
- Medir a RAM do fvwm3 e comparar o que é melhor e pior que o fvwm 2.6.9.

- [~] **10.1.** Visual do Toca no fvwm3 — barra de título em degradê azul com cantos arredondados, painel embaixo (botão do Pytin, atalhos, barra de tarefas, paginador 4 áreas, sino, relógio), ícones na mesa, papel de parede aurora, assets do Toca (Pytin, ícones).
- [~] **10.2.** Menu do Pytin estilo Kickoff (faixa lateral + descrições) e áreas de trabalho.
- [ ] **10.3.** Notificações (balões + histórico + comando `toca-notifica`).
- [ ] **10.4.** Central de Configurações, Monitor do sistema, Executar (Alt+F2), Sobre.
- [ ] **10.5.** Diálogo "Até logo!" (desligar/reiniciar/recarregar) e tela de boot com progresso.
- [ ] **10.6.** Relatório de RAM do fvwm3 + comparação melhor/pior vs fvwm 2.6.9 e vs Toca.
- [ ] **10.7.** Validação no QEMU com prints comparados às capturas do Toca.

Status: coordenador despachado em 2026-12-12 19:39, em andamento. Nada declarado pronto antes dos prints baterem com o original.

## Fase 11 — Hardware real via pendrive

Rodar o OVSB no PC real do usuário (gabicnt-2: i3-3220, Intel HD Graphics 2500 integrada, 7,7 GB RAM, GT 610) bootando por pendrive.

**Mudança de decisão:** em 2026-12-08 o item 19 (drivers pra hardware real: AHCI/SATA, e1000/rtl8139, HDA) foi removido do roadmap e o ORRA ficou "só no QEMU". Em 2026-12-12 o Mateus mandou rodar no PC real via pendrive — esta fase reverte essa decisão, só pro boot por pendrive.

Regras do usuário:
- GPU: **Intel HD 2500 integrada** (Mesa i965, driver maduro), não a GT 610.
- O OVSB cria as partições **no pendrive**, roda a partir dele e **salva arquivos no pendrive** (persistência de verdade, não live em RAM).
- **Só no pendrive por enquanto** — nada salvo no disco interno do PC (nem no SSD do Gentoo nem no HD).
- Pendrive do usuário: **8 GB** — a imagem tem **7 GiB** (7.516.192.768 bytes), porque 8 GB de mercado são ~7,45 GiB úteis e uma imagem de 8 GiB não caberia. P1 ~200 MB + P2 ~6,8 GiB ext2 OVSB-DATA (~55 grupos, abaixo do teto de 64 do mount do kernel).
- Performance máxima no hardware real (2026-12-12 21:19): o motivo é rodar o **Minecraft 1.7.10** (Fase 12). O caminho é a HD 2500 (crocus, com power management no Mesa), não a GT 610 (nouveau sem reclocking). **O pendrive com VESA 2D não roda Minecraft jogável** — é só o primeiro passo (boot + desktop + persistência); o jogável depende do driver 3D (DRM i915 + Mesa) depois. Nada no desenho do pendrive pode bloquear o 3D: o `grub.cfg` com VESA é escolha de boot, não trava permanente (ver `docs/pendrive-boot-plano.md` §3.5).
- Transição p/ OVSB como sistema principal no PC real (2026-12-12 21:21, atualizada 21:32): a internet do PC é via **tethering USB do celular** — caminho principal é driver de rede **USB** (RNDIS/CDC-ECM + DHCP, usando o xHCI que já existe); o driver da placa Ethernet do PC vira secundário/fallback. DHCP e roteamento reaproveitam a pilha TCP/DNS/TLS que já existe. Wi-Fi é follow-up separado. Não é MVP do pendrive, e nada na imagem bloqueia (ver plano §8).

- [~] **11.1.** Levantar o que falta pro boot no hardware real — driver de GPU (DRM/KMS pra HD 2500), disco (SATA/AHCI), USB (boot e teclado), rede.
- [~] **11.2.** Implementar o que faltar (kernel e userland).
- [~] **11.3.** Imagem bootável por pendrive + passo a passo de gravação e boot.
- [~] **11.4.** Particionamento + persistência só no pendrive.
- [ ] **11.5.** Validação no PC real (usuário testando no PC dele).

Status: coordenador despachado em 2026-12-12 20:02, em andamento. Não tocar no SSD/HD do usuário. Não declarar que roda no PC real antes de prova real.

**Parte do kernel (Fase 11, entregue 2026-12-12, QEMU — sem prova no PC real ainda):** parser de MBR (`kernel/src/kernel/mbr.rs`, label `OVSB-DATA` preferido, fallback primeira `0x83`); backend de bloco selecionável (`block.rs`: virtio-blk ou usbblk + offset da partição); syscall mount (165) aceita `/dev/usbblk` (contrato com o userland: `init` tenta `/dev/vda` e depois `/dev/usbblk`); validação de superbloco/GDT no mount; `SYNCHRONIZE CACHE` no `sync()` do pendrive (best-effort); tela de panico no fb + fonte 16 px (`vesa.rs`/`font16.rs`) — o padrão de teste do fb já existia no boot. Teto de grupos do ext2: 256 (32 GiB com blocos de 4 KiB) — a P2 do pendrive de 8 GB (~7,8 GB, ~63 grupos) cabe com folga. Teste: `tests/dbg-usbhome.py` (imagem particionada como `usb-storage`, montar `/home`, escrever, reboot, conferir que sobreviveu).
**Validação QEMU (2026-12-13, runs 3–6):** mount de `/home` do usbblk no boot A **e** remontagem no boot B (2× `[EXT2] mount OK`, `de=/dev/usbblk`), 0 EXC, 0 `[PANIC]`, `e2fsck -n` limpo (run 3), remoção abrupta do pendrive sem panic (run 3, EIO esperado). As escritas do `init` (`convidado`, `etc`, `var`, `mateus`) sobrevivem ao reset e estão no disco no host — o caminho de escrita no usbblk (mesmo ext2, mesmo `block::write_sectors`, backend usbblk) está provado. Dois bugs reais achados e corrigidos no caminho: (1) **snapshot MMIO velho** — o PID 1 nasce antes do `xhci::init` instalar a janela MMIO no PD do bootstrap, e o `addrspace_new` copiava o PD sem a janela (MMIO lia RAM, o HC nunca processava o CBW); fix `addrspace::sync_mmio_windows()` chamado por `map_mmio_window_slot` (cobre também a janela do virtio-gpu 510/511); (2) **BOT envenenado** — um timeout isolado sob carga deixava a sessão BOT fora de sincronia e tudo depois falhava em cascata; fix `bot_reset` (Mass Storage Reset + Clear Feature ENDPOINT_HALT) chamado pelo `bot_transfer` em erro. **Limite honesto:** o arquivo-prova digitado no shell (`probe-usb.txt`) não foi criado nas runs 3–6 — o terminal `st` nasce vivo (pid 38, estado R) mas não responde ao teclado (3× probe Enter, 0 px de mudança no fb), o mesmo sintoma do bloqueador da Fase 10 (o X para de aceitar clientes novos depois de ~7; o fix é do lado do X/kernel, fora desta entrega). A persistência em si está provada pelas escritas do `init` + remontagem + `e2fsck`; o que falta é o terminal responder no QEMU p/ o teste digitar o arquivo-prova. A tela de panico não foi validada em runtime (não há gatilho de panic deliberado no teste).
**Parte do userland + imagem (Fase 11, entregue 2026-12-13, QEMU):** `init.c` tenta `/dev/vda` e depois `/dev/usbblk` (10×200 ms + 10×400 ms) e loga o resultado (`/home montado (ext2) de /dev/...` / `NAO montado ... got=<errno>` — a falha silenciosa virou visível); o splash ganhou o 6º passo `home` (ok `[--]` / fail `[!!]` vermelho). `mkfs.ext2` reescrito: multi-grupo (blocos 4 KiB, até 64 grupos = 8 GiB — teto do próprio `mkfs`, o mount do kernel aceita até 256), outro dispositivo + rótulo (`mkfs.ext2 [dispositivo] [rotulo]`), **rev 1 + INCOMPAT_FILETYPE** (o driver ext2 do kernel escreve o byte `file_type` no dirent sempre — num FS rev 0 o `e2fsck` reclamava de todo arquivo criado; com rev 1 + FILETYPE o `e2fsck` passa limpo depois do `ext2test` escrever), superblocos de reserva em **todos** os grupos ≥ 1 (sem `sparse_super`, o `e2fsck` espera cópia em todo grupo e reclamava dos bitmaps), inodes 1–10 reservados (`s_first_ino` = 11). Imagem `build/ovsbos-orra-usb.img` (**7.516.192.768 bytes, SHA256 `f6cde8a0…b9591`**, P1 UUID `C8C1-4B7F`, P2 OVSB-DATA 1.783.552 blocos / 55 grupos) via `make usb` (`scripts/build-usb-image.sh`, sem loop device: parted + `mkfs.vfat`/`mtools` + `mke2fs -d` + `grub-mkimage`; `conv=sparse` no `dd` e `USB_WORKDIR` em `/dev/shm` porque a cota de disco da VM oscila perto de zero e o build morria com `Disk quota exceeded`). **Validação QEMU (userland):** o mount de `/home` de `/dev/usbblk` passou em 9/9 boots da imagem; o `mkfs.ext2` rev 1 rodou no guest (1 GiB, 8 grupos, `MKFS.EXT2 OK 262144 blocos 8 grupos` no log serial) e o `e2fsck -n -f` no disco ficou limpo (host: 1 GiB, 64 MiB e P2 55 grupos, todos `rc=0`, inclusive depois de escritas com `filetype`); o desktop sobe da imagem (greeter XDM + fvwm3 estilo Toca). **Evidência de persistência (userland):** `/home/var/log/wtmp` (2 registros `root`/`console`) + `onid`/`onmp` (`root`, `:0`) escritos pelo guest estão na P2 da imagem depois de 9 boots — escritas do guest no usbblk sobrevivem a remontagens. **Limite honesto (mesmo da parte do kernel):** o arquivo-prova digitado (`/home/mateus/p`) não foi criado em 9 tentativas — o login no console é uma corrida contra o X (o `init` sobe o getty e o desktop sem pausa; o X agarra o teclado em segundos; a janela pós-`Bem-vindo` é de ~11–21 teclas e o desktop fvwm3 não abre terminal p/ digitar). O `splash` com o passo `home` só existe na imagem dev (`make usb DEV_TESTS=1`) — o `splash` é `dev-tests`, a imagem limpa não o tem. O guia §7 do plano saiu de rascunho (a imagem existe e passou no QEMU); o teste no PC real segue pendente do usuário.
**Desenho (performance máxima / Fase 12 Minecraft 1.7.10):** nada aqui prende o vídeo ao VBE nem bloqueia o DRM depois — a tela de panico usa só o `FbInfo` genérico, e a camada de bloco não toca em vídeo nem rede. O VESA 2D deixa a GPU parada (sem aceleração, sem clocks cheios, sem Mesa 3D): o Minecraft jogável só vem com o DRM i915 + Mesa na HD 2500 (no QEMU a estimativa era 1–5 FPS, só prova de conceito). A transição pro OVSB como sistema principal no PC real vai exigir ainda driver de NIC real (a confirmar no `lspci`; provável Intel 82579V ou Realtek) + DHCP/roteamento, reaproveitando a pilha TCP/DNS/TLS — fora desta entrega, Wi-Fi é follow-up separado.

## Fase 12 — Minecraft 1.7.10

Rodar o Minecraft 1.7.10 no OVSB, usando o Java do TipOS.

Pesquisa concluída em 2026-12-12 20:02 — relatório em `docs/minecraft-1.7.10-investigacao.md`. Veredito: **dá, em tese, mas não direto e não rápido.** O maior bloqueador não é o gráfico, é o Java em si: o HotSpot nunca rodou no OvsbK. Primeiro teste é `java -version` + Hello World.

Bloqueadores, em ordem (da pesquisa):
1. HotSpot no OvsbK (testar `java -version` primeiro) + localizar o port do TipOS (no repo público `TipGroup-inc/TipOS-staging` não há menção a Java/HotSpot/JVM no README nem na raiz; o roadmap do Toca lista a JVM como ideia).
2. Arena anônima de 48 MB por processo — heap de 1 GB dá `ENOMEM`. É exatamente o que o TipOS mudou.
3. Binário dinâmico (ET_DYN/ld-musl) quebrado pro `java` dinâmico (o item 8 do roadmap marca binários dinâmicos como prontos, mas a pesquisa achou quebrado pro caso do Java — verificar).
4. FPU/SSE por processo (troca de contexto só salva GPRs).
5. `munmap` parcial (hoje libera o bloco inteiro).
6. Natives do LWJGL 2.9.1 linkados contra glibc — resolver com gcompat ou rebuild musl.
7. OpenGL de desktop (LWJGL 2 exige) — gl4es traduz OpenGL 2.1/1.5 pra GLES 2.0/1.1; o OVSB tem EGL + GLES 3.0 (virgl).
8. Som — não é bloqueador (o jogo cai no "No Sound" sozinho).
9. 3D no hardware real (driver DRM i915 ou llvmpipe) — depende da Fase 11.

Performance (estimativa, nada medido): QEMU TCG + virgl + gl4es: 1–5 FPS (só prova de conceito). Hardware real com 3D de verdade (i3-3220 + HD 2500): única configuração onde jogar seria plausível; no Linux essa máquina roda a 1.7.10 em ~30–60 FPS em configurações baixas, no OVSB seria menos.

- [x] **12.1.** Pesquisa do caminho completo (relatório entregue).
- [ ] **12.2.** HotSpot do TipOS no OVSB (`java -version` + Hello World).
- [ ] **12.3.** Arena anônima maior + `munmap` parcial + FPU/SSE por processo.
- [ ] **12.4.** ET_DYN/ld-musl pro `java` dinâmico.
- [ ] **12.5.** Natives LWJGL (gcompat ou rebuild musl) + gl4es.
- [ ] **12.6.** Rodar o Minecraft 1.7.10 (QEMU primeiro, depois hardware real).

Status: só pesquisa feita. Nada implementado, commitado ou baixado. O Minecraft é jogo comercial — o usuário precisa ter a conta e os arquivos dele.

## Resumo do que está rodando agora

| Fase | O quê | Status |
|---|---|---|
| 10 | Toca no fvwm3 | Em andamento |
| 11 | Hardware real via pendrive | Em andamento |
| 12 | Minecraft 1.7.10 | Pesquisa pronta, implementação não começada |

Fora destas fases, o trabalho atual do ORRA segue o `ROADMAP.md` (Fase 8: item 22 pendente de prova no PC Gentoo; Fase 9: item 40 HTTPS em andamento; Surf travado no handshake de pid no socket IPC; push bloqueado pelo proxy).
