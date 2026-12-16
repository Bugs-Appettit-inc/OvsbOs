# OvsbOS-ORRA no PC real (gabicnt-2) via pendrive — o que falta

- **Data:** 2026-12-12
- **Escopo:** só levantamento — nada foi implementado, nada commitado, nada buildado.
- **Método:** leitura do código-fonte do kernel (`kernel/src/`, branch `roadmap/fase1-addrspace`, HEAD `93eeb60`), do `Makefile`, do `ROADMAP.md` e do relatório irmão sobre Minecraft (`docs/minecraft-1.7.10-investigacao.md`, reaproveitado onde ele já tinha verificado algo).
- **Fase:** isto é o item **11.1** do `docs/ROADMAP-NOVAS-FASES.md` (Fase 11 — Hardware real via pendrive).

## Resumo curto

**Dá pra bootar no PC real, e o kernel já tem a maior parte das peças de baixo nível.** O que existe hoje foi feito pro QEMU, mas quase tudo que é "opcional" no boot (virtio-gpu, virtio-blk, virtio-net, AC97) falha de forma educada quando o dispositivo não existe — o boot continua. As peças que o PC real precisa e que **já existem**: VESA (tela via GRUB), xHCI (USB 3.0, com teclado, mouse e pendrive), PS/2 (teclado e mouse), PIT/PIC (relógio e interrupções), PCI.

**O que falta de verdade, em ordem de importância:**

1. **Provar que boota** — VESA via GRUB na HD 2500 e xHCI no chipset Panther Point nunca foram testados fora do QEMU. É o primeiro passo e não dá pra afirmar nada antes do teste real.
2. **Persistência no pendrive** — o driver de pendrive existe (`/dev/usbblk`), mas o ext2 só sabe ler do virtio-blk, não existe leitura de tabela de partições (MBR/GPT) e o `mount` só aceita `/dev/vda`. Hoje o sistema é **só live em RAM**: tudo que é salvo some ao reiniciar.
3. **Rede, som e desligar** — não existe driver pro NIC real, nem HDA (o som AC97 é só do QEMU), nem ACPI de verdade (o desligar usa endereço fixo do QEMU). Nada disso trava o boot nem o desktop — é extra.
4. **3D na HD 2500** — não existe e é trabalho **gigante** (driver DRM/KMS i915). O mínimo viável é o desktop 2D via VESA, que já existe.

**Regra de segurança (ordem do usuário):** persistência **só no pendrive**. Nada no SSD do Gentoo (`/dev/sda`) nem no HD (`/dev/sdb`). Hoje isso é garantido sozinho: **não existe nenhum driver de SATA/AHCI no kernel**, então o OVSB nem enxerga o disco interno. Quando a persistência for implementada, essa regra tem que continuar valendo (ver seção Persistência).

## O mínimo viável vs. o extra

**Mínimo viável (bootar + ver o desktop + salvar no pendrive):**

| # | Coisa | Status |
|---|---|---|
| 1 | GRUB boota do pendrive e programa o modo VESA | A verificar no PC real (código pronto) |
| 2 | Kernel sobe, vê o xHCI real, teclado/mouse funcionam | A verificar no PC real (código pronto) |
| 3 | Desktop (Xfbdev + fvwm) aparece na tela via `/dev/fb0` | Código pronto (só precisa do item 1) |
| 4 | Partição ext2 no pendrive, montada em `/home`, arquivos salvos sobrevivem ao reboot | **FALTA** — é o trabalho principal desta fase |

**Extra (não precisa pro mínimo viável):** rede no NIC real, som HDA, desligar por ACPI, relógio real (RTC), 3D na HD 2500, usar os 7,7 GB de RAM (hoje só 2 GB).

---

## 1. Vídeo

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| VESA via GRUB: o GRUB programa 1024x768x32 (`gfxmode`, `gfxpayload=keep`) e entrega o framebuffer na tag do Multiboot2; o kernel usa como `/dev/fb0` (`kernel/src/drivers/vesa.rs`) | Provar que o GRUB consegue programar o modo VBE na HD 2500 em BIOS legado | Bloqueia o boot (sem tela, o sistema sobe cego) | Pequeno (teste no PC real) |
| Xfbdev lê `/dev/fb0` — o X e o fvwm já rodam em cima disso no QEMU | Nada (se o fb existir, o desktop sobe) | Bloqueia o desktop | — |
| Driver DRM mínimo só pro virtio-gpu (`kernel/src/kernel/drm.rs`, sem KMS) | Driver DRM/KMS pra Intel Ivy Bridge (i915): modesetting, GEM, interrupções, gerenciamento de energia + build do Mesa crocus | Opcional (só pra 3D) | **Gigante** |
| Mesa buildado só com virgl (sem llvmpipe, sem crocus/i965) | Build do Mesa com crocus, ou llvmpipe (software) como paliativo | Opcional | Médio–grande (llvmpipe precisa de LLVM, build pesado) |

**Detalhes:**

- O caminho do framebuffer no kernel é: virtio-gpu primeiro; sem ele, tag VBE do Multiboot2; sem ela, Bochs DISPI (só existe na VGA do QEMU, `1234:1111`). **No PC real só existe o caminho VBE** — se o GRUB não entregar a tag gráfica (ex.: se entregar a tag de texto `0xb8000`), o kernel fica sem tela nenhuma.
- VESA em BIOS legado/CSM funciona em tese: o GRUB usa a VBIOS da placa pra programar o modo. A HD 2500 tem VBIOS em modo legado. Mas nunca foi testado com este GRUB — é o teste nº 1 no PC real.
- A troca de resolução em tempo de execução (item 39) só funciona no virtio-gpu. No VESA a resolução fica a que o GRUB programou no boot (1024x768). Dá pra mudar o `gfxmode` no `grub.cfg` antes de gravar o pendrive, mas não depois de bootado.
- A GT 610 não deve ser usada: o driver aberto (nouveau) em Fermi não tem reclocking e a placa fica presa nos clocks de boot; o driver 390 da NVIDIA é binário fechado e impossível no OvsbK. A integrada HD 2500 é a certa (ver relatório do Minecraft, seção 6).

## 2. Disco / USB

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| xHCI completo: acha o controlador por classe PCI `0x0C0330`, sobe o HC, enumera portas, BIOS handoff (Legacy Support) — o cabeçalho do driver cita explicitamente o Intel PCH `8086:1e31` (Panther Point, o chipset do i3-3220) | Provar no PCH real (nunca testado fora do QEMU) | Bloqueia o boot | Pequeno (teste + ajustes) |
| Mass storage BOT + SCSI: `TEST UNIT READY`, `INQUIRY`, `READ CAPACITY`, `READ(10)`/`WRITE(10)`; `/dev/usbblk` lê/escreve setores de 512 B (`kernel/src/drivers/xhci.rs`) | Ligar o `/dev/usbblk` na camada de bloco/ext2 (hoje o ext2 só lê do virtio-blk) — ver seção Persistência | Bloqueia a persistência | Médio |
| Hotplug de USB (evento de Port Status Change) | Nada | Opcional | — |
| — | Suporte a **hub USB**: hoje um hub (classe 9) é ignorado, e o que estiver atrás dele não enumera | Bloqueia o boot se teclado/pendrive estiver atrás de hub | Médio |
| — | EHCI/UHCI (USB 2.0): só existe xHCI | Bloqueia o boot se o pendrive/teclado estiver numa porta USB 2.0 que o BIOS roteia pro EHCI e não pro xHCI | Médio |
| — | Driver AHCI/SATA pro disco interno | **Fora do escopo por ordem do usuário** — o disco interno fica fora, e a ausência do driver é o que garante isso | — |

**Detalhes:**

- Limites atuais do xHCI: no máximo 4 slots / 4 dispositivos, só o **primeiro** pendrive é usado, buffer de bulk único de 4 KiB (I/O fatiado em 8 setores), polling puro (sem IRQ — funciona igual no hardware real, só gasta mais CPU).
- **Na prática: usar as portas USB 3.0 (azuis) do PC.** As portas USB 2.0 do Panther Point podem estar no EHCI, que o OVSB não tem. Teclado e pendrive de boot têm que estar nas portas do xHCI.
- O boot por pendrive em si não precisa de driver de disco: o GRUB lê o kernel do pendrive (via BIOS) e o kernel+initramfs já vem embutido num arquivo só (`kernel.elf`). O driver USB só passa a ser necessário **depois** do boot, pra montar a partição persistente.
- A ISO atual é feita com `grub-mkrescue` (El Torito, BIOS, sem UEFI). O PC boota em BIOS legado (o Debian dele usa GRUB i386-pc), então isso combina. Falta confirmar na prática se o `dd` da ISO no pendrive boota direto ou se precisa gerar imagem híbrida (`isohybrid`) — a verificar ao gravar o primeiro pendrive.

## 3. Teclado / mouse

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| Teclado PS/2 via i8042 (`kernel/src/kernel/keyboard.rs`, IRQ1) | Nada, se o PC tiver porta PS/2 (ou emulação da BIOS) | Bloqueia o boot | — |
| Mouse PS/2 via i8042 AUX (`kernel/src/drivers/ps2_mouse.rs`, IRQ12) | Nada, se houver porta PS/2 | Bloqueia o desktop | — |
| Teclado USB HID: endpoint interrupt IN, reports de 8 bytes injetados como scancodes no teclado do sistema (`/dev/usbhid` + injeção) | Nada | Bloqueia o boot | — |
| Mouse USB HID: reports injetados no mouse do sistema (evdev) | Nada (a roda é ignorada hoje — o caminho evdev só tem REL_X/REL_Y) | Bloqueia o desktop | Pequeno (roda do mouse, se quiser) |

**Detalhes:** teclado e mouse estão cobertos pelos dois caminhos (PS/2 e USB HID). O QEMU manda as teclas só pro USB quando há um teclado USB presente, e o kernel já trata isso. No PC real, teclado USB numa porta xHCI deve funcionar igual.

## 4. Rede

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| virtio-net (transporte legado) + stack TCP/IP própria + DHCP preguiçoso (`kernel/src/kernel/net.rs`) | Driver pro NIC real do PC | Opcional (nada do boot/desktop precisa de rede) | Médio |
| — | Descobrir qual é o NIC: **não verificado** — o SSH da VM pro PC foi bloqueado (`Operation not permitted`), então não deu pra rodar `lspci` no Gentoo. Placas H61/B75 dessa época costumam ter Realtek RTL8111/8168 ou Intel 82579V — confirmar no PC com `lspci` | — | Verificação no PC |

**Detalhes:** o driver a escrever seria e1000 (Intel) ou r8169 (Realtek), conforme o `lspci`. São drivers bem documentados, na casa de 1–3 mil linhas cada, e o resto (DHCP, sockets, DNS) já existe. Mas é trabalho que não trava nada do mínimo viável.

## 5. Boot

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| ISO Multiboot2 via `grub-mkrescue` (`Makefile`): GRUB carrega `/boot/kernel.elf`, que já contém kernel + initramfs embutido | Confirmar que a ISO boota de pendrive (El Torito + `dd`, ou `isohybrid`) | Bloqueia o boot | Pequeno (teste) |
| Boot em BIOS legado (sem UEFI) — combina com o PC, que boota o Debian em BIOS | Nada | — | — |
| Todos os drivers "de QEMU" são opcionais: sem virtio-gpu/blk/net e sem AC97 o `init` só registra "ausente" e segue | Nada | — | — |
| Alocador de frames lê o mapa de RAM do Multiboot2 (`addrspace.rs: frame_init`) | Nada (mas ver limite de RAM abaixo) | — | — |
| Logs do kernel na porta serial (COM1) | No PC real não há porta serial visível: os logs se perdem e um panic do kernel seria invisível. Algum dia, logar na tela ou num arquivo no pendrive | Opcional (debug) | Pequeno–médio |

**Detalhes:**

- O que é específico do QEMU e some no hardware real: virtio-gpu (vira VESA), virtio-blk (some — o disco some junto), virtio-net (some), AC97 (some), Bochs DISPI (some). Nenhum deles trava o boot — o `kmain` trata todos como opcionais. A única falha que aparece no log e continua é o framebuffer (`FALHA` sem panic), mas aí o sistema sobe cego.
- **RAM:** o alocador de frames só usa `[1 MB, 2 GB)` (`FRAME_RAM_SIZE = 0x8000_0000`, `addrspace.rs:121`) e o physmap cobre 0..2 GB. Dos 7,7 GB do PC, só 2 GB seriam usados. Não trava o boot nem o desktop; ampliar é trabalho médio (o bitmap de frames cresce junto).
- **Janelas MMIO:** só existem 2 (`paging.rs: map_mmio_window` p/ virtio-gpu e `map_mmio_window2` p/ xHCI), de 4 MB cada. No PC real só o xHCI precisa de uma (a BAR do xHCI é pequena) — suficiente pro mínimo viável. Se um dia vierem mais dispositivos MMIO (GPU Intel, NIC), precisa generalizar pra N janelas (pequeno).

## 6. Som

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| AC97 (Intel 82801AA, `8086:2415`): `/dev/dsp`, 48 kHz S16 stereo + daemon `audiod` em userspace | Nada no PC real: o PC tem **HD Audio** (Intel Panther Point HDA, `8086:1e20`), não AC97 — o driver atual não acha nada | Opcional | — |
| — | Driver HDA (CORB/RIRB + verbs de codec + streams com BDL) — era o item 19 do roadmap, removido em 2026-12-08 junto com AHCI/e1000 | Opcional | Grande |

**Detalhes:** som não trava boot nem desktop. O jogo (Minecraft) roda sem som sozinho. HDA é o driver mais pesado desta lista depois do i915.

## 7. Relógio, ACPI, timer

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| PIT 8254 a 1000 Hz + PIC 8259 (IRQ0 timer, IRQ1 teclado, IRQ12 mouse); resto tudo mascarado, drivers por polling | Nada — PIT/PIC existem no Ivy Bridge e funcionam igual | — | — |
| Sem RTC: `CLOCK_REALTIME == CLOCK_MONOTONIC` (segundos desde o boot) | Relógio real (CMOS/RTC, portas `0x70`/`0x71`): hora certa, timestamps de arquivo certos, validação de certificado TLS | Opcional | Pequeno |
| Reboot via 8042 (`outb 0x64, 0xFE`) — funciona no hardware real | Nada | — | — |
| Poweroff: ACPI S5 via PM1a com endereço fixo do QEMU (`0x4004`) + tentativa de ler o PMBA do PIIX4 (`8086:0x7113`, que não existe no PC real) | Parser de ACPI de verdade (ler FADT, PM1a e SLP_TYP) — era o item 18 do roadmap. Sem isso o desligar provavelmente falha e cai no halt | Opcional | Médio |

## 8. Persistência no pendrive (só no pendrive)

**Estado atual: o OVSB hoje é só live em RAM.** O sistema inteiro (kernel + initramfs) vai embutido no `kernel.elf`; o `/home` é montado do disco virtual ext2 (`disk/ovsbos-disk.img`, 64 MiB) no QEMU, e sem disco o sistema segue sem `/home` persistente. Tudo que o usuário salvar some ao reiniciar.

**Regra: só o pendrive.** As partições e os arquivos ficam no pendrive. Nunca no SSD do Gentoo nem no HD. Hoje isso é garantido por construção: não existe driver de SATA/AHCI, então o kernel nem enxerga o disco interno. Essa garantia tem que ser mantida quando a persistência for implementada — nada de "procurar disco em qualquer lugar": só dispositivos USB.

| O que já existe | O que falta | Prioridade | Tamanho |
|---|---|---|---|
| Driver de pendrive (mass storage BOT + `/dev/usbblk`, leitura e escrita de setores) | Ligar o pendrive na camada de bloco e no ext2 (ver abaixo) | Bloqueia a persistência | Médio |
| ext2 completo em kernel: mount, leitura/escrita, mkdir, sync (`kernel/src/kernel/ext2.rs`) | Fazer o ext2 ler do pendrive em vez de só do virtio-blk | Bloqueia a persistência | Médio |
| `mkfs.ext2` em userspace (`userland/mkfs.ext2.c`) | Aceitar outro dispositivo que não `/dev/vda` e discos maiores que 128 MiB | Bloqueia a persistência | Pequeno–médio |
| `mount(2)` (syscall 165) + `init` monta `/home` no boot com retry (`userland/init.c`) | Aceitar a origem do pendrive (ver abaixo) | Bloqueia a persistência | Pequeno |
| — | **Ler tabela de partições (MBR)** no pendrive: achar onde começa a partição de dados | Bloqueia a persistência | Pequeno |
| — | `FLUSH`/barreira de escrita pro pendrive (hoje o `sync` só descarrega o virtio-blk; o BOT não tem `SYNCHRONIZE CACHE` ligado) — sem isso, arquivo pode se perder se tirar o pendrive / desligar na hora errada | Bloqueia a persistência (de verdade, não só no papel) | Pequeno |
| — | Ferramenta/script pra preparar o pendrive: criar as partições + formatar (ou documentar o passo a passo no PC Gentoo com `fdisk` + `mkfs.ext2` do Linux) | Bloqueia a persistência | Pequeno |

**Detalhes (o que o código mostra hoje):**

- **A camada de bloco é só virtio-blk.** `kernel/src/kernel/block.rs` chama direto `virtio_blk::read_sectors/write_sectors`. O `/dev/usbblk` é um caminho separado no `syscall.rs` (`FD_USBBLK`): dá pra ler/escrever setores crus por `open/read/write`, mas o ext2 não passa por ele. Ligar os dois é o trabalho central: ou o `block.rs` ganha um "disco atual" (virtio-blk ou usbblk, com um offset de partição), ou o ext2 ganha um backend plugável.
- **O `mount` é todo travado.** A syscall 165 (`syscalls.rs:8292`) só aceita `fstype == "ext2"`, `target == "/home"` e `source == "/dev/vda"` — qualquer outra origem devolve `-ENODEV`. E o `ext2::mount()` lê o superbloco do setor 0 do disco (`block::read_sectors`), sem offset de partição. Pra montar o pendrive falta: aceitar a origem USB, somar o offset da partição em todo I/O do ext2, e o `init.c` tentar o pendrive quando não há `/dev/vda`.
- **Não existe leitura de partição em lugar nenhum do kernel.** Nenhum código MBR ou GPT. O `/proc/partitions` existe como entrada do procfs, mas não há parser por trás. O mínimo é um parser de MBR (ler o setor 0, achar a partição tipo `0x83`, pegar o LBA inicial). GPT é extra — o MBR basta pro pendrive.
- **Limites de tamanho:** o `mkfs.ext2` atual só formata até 128 MiB e 1 grupo; o `mount` do kernel aceita no máximo 64 grupos (com blocos de 4 KiB, ~8 GiB). Um pendrive de 8–32 GB precisa dos dois limites revistos — e o `mkfs` precisa aceitar o dispositivo como argumento em vez de ter `/dev/vda` fixo.
- **Ordem de boot do pendrive:** o GRUB boota do pendrive pela BIOS; o kernel depois tem que achar *o mesmo* pendrive no xHCI. Hoje só o primeiro pendrive enumerado vira `/dev/usbblk` — se houver outro pendrive espetado, a ordem pode trocar. Na prática: bootar com um só pendrive espetado.
- **Limite por arquivo:** o offset de fd é `u32` (`block.rs`) — arquivos até 4 GiB por fd. Não é problema pro uso (documentos, configs).
- **Segurança do disco interno, de novo:** além da ausência do driver SATA, o `mount` travado em `/dev/vda` e o `init` montando só `/dev/vda` são travas extras. Na implementação, manter a regra explícita: a origem persistente só pode ser um dispositivo USB (`/dev/usbblk*`); nunca aceitar um disco que não seja USB.

## 9. Térmica (Fase 11 — segurança térmica no PC real)

**Contexto (correção do usuário, 2026-12-12):** o aviso de
superaquecimento é sobre o OVSB no hardware real (gabicnt-2), NÃO
sobre o iDroid/celular. E o motivo da performance máxima é o
**Minecraft 1.7.10 (Fase 12)**: o usuário quer rodar o Minecraft no
OVSB, e a única config jogável é o hardware real com 3D (no QEMU a
estimativa era 1–5 FPS, só prova de conceito). O caminho de
performance é a **HD 2500 integrada** (crocus, com power management
no Mesa) — a GT 610 não dá performance máxima no OVSB (nouveau sem
reclocking, presa nos clocks de boot).

### 9.1. O que foi verificado (auditoria 2026-12-12)

**O OVSB NÃO lia temperatura nenhuma.** Grep por `msr`,
`thermal`, `throttle`, `temperature`, `IA32_THERM` no kernel só
achava os MSRs do STAR/syscall (FS_BASE, LSTAR) — nenhum código
térmico, nenhum limite, nenhum desligamento por calor em software.
Também não existe zona térmica ACPI, controle de ventoinha nem
driver de frequência (P-states).

**O que pode esquentar o hardware no OVSB hoje:**

| Fonte de calor | Por quê |
|---|---|
| Sem thread idle (o maior) | A `kpoll` gira em loop apertado e o escalonador volta p/ ela quando mais ninguém está Running — a CPU **nunca executa HLT** em operação normal (só nos caminhos de panic). No PC real isso é 100% de uso de um núcleo o tempo todo, sem C-states e sem P-states. Em idle no desktop, o chip trabalha como se estivesse em carga. |
| xHCI por polling puro | Sem IRQ: o `poll()` drena o event ring a cada ciclo da kpoll. Barato por chamada (uma leitura volátil do cycle bit sem eventos), mas somado ao giro da kpoll. |
| PIT a 1000 Hz | IRQ0 a cada 1 ms (quantum 10 ms). Custo pequeno, mas interrupção constante. |
| Processo user em loop (`hog`) | Um processo pode travar a CPU em 100% para sempre. O escalonador preempta (quantum 10 ms) e o desktop continua respondendo — mas o chip fica em carga máxima. O `hog` existe justamente p/ provar isso. |
| Driver travado em loop | Os polls do xHCI/keyboard/mouse têm teto (`max_spins`, deadlines), mas um bug de driver que gire sem ceder deixaria o núcleo em 100% sem sintoma no desktop (a preempção mascara). |
| VESA 2D (mínimo viável) | A GPU fica PARADA: o Xfbdev escreve direto na memória do framebuffer; não há engine 3D trabalhando. A carga térmica de hoje é só CPU. |

**O que protege o chip hoje (hardware, não OVSB):** i3-3220,
TjMax **105 °C** (lido do MSR `IA32_TEMPERATURE_TARGET` 0x1A2;
confirmado por HWiNFO/CPU-Z; Tcase 65,3 °C é outra coisa —
temperatura da tampa, não da junção). Em 105 °C o PROCHOT/TCC
reduz os clocks sozinho; ~20–25 °C acima (≈125–130 °C) o
THERMTRIP corta a energia sozinho, independente do SO. Isso impede
o dano físico — mas desliga o PC no meio do uso, sem aviso.

### 9.2. O que foi implementado (Fase 11)

| Peça | Arquivo | O quê |
|---|---|---|
| Leitura do DTS | `kernel/src/drivers/thermal.rs` (novo) | CPUID folha 6 EAX bit 0 (gate — sem ele, NÃO se lê MSR: no QEMU/TCG um `rdmsr` térmico daria #GP sem recuperação) → `IA32_THERM_STATUS` (0x19C, bits 22:16 = graus abaixo do TjMax, bit 31 = válido, bit 0 = PROCHOT, bit 4 = crítico) + `IA32_TEMPERATURE_TARGET` (0x1A2, TjMax; fallback 100 °C se zerado) + `IA32_PACKAGE_THERM_STATUS` (0x1B1, mesmo layout — cobre a GPU on-die) |
| Exposição | `/proc/thermal` (`kernel/src/kernel/procfs.rs`, PF_THERMAL) | `sensor/avail/tjmax_c/core_c/package_c/temperature_c/prochot/critical/warn_c/crit_c/level`. `temperature_c` = pior entre núcleo e pacote. Sem sensor (QEMU), `available: no` — não é erro |
| Comando | `/bin/temp` (`userland/temp.c`, ISO de dev) | Imprime o `/proc/thermal` + veredito: `TEMP OK/AVISO/CRITICO/SEM SENSOR` (exit 0/1/2/3) |
| Watchdog | `thermal::poll_tick()` | 1×/s, só registra transições de nível no serial (sem spam). Roda a cada leitura do `/proc` — sem hook no kmain/kpoll (follow-up: 1 linha no kpoll p/ ser automático; ver `thermal.rs`) |
| Teste | `userland/proctest.c` | Checagem `thermal`: o arquivo existe e responde (com ou sem sensor) |

**Limites (validados contra o TjMax 105 °C do i3-3220):** aviso
**85 °C** (~Tcontrol, TjMax − 20 °C) e crítico **95 °C** (TjMax −
10 °C). São **avisos, não limitadores**: nenhuma decisão térmica
desta fase reduz performance — não há throttle, clock cap,
desligamento nem downclock em software. O teto de performance
continua sendo o do hardware + do driver 3D.

### 9.3. Riscos térmicos

| # | Risco | Sintoma | Causa | Mitigação |
|---|---|---|---|---|
| T1 | CPU a 100% o tempo todo (sem idle) | Cooler sempre em rotação alta; temperatura alta mesmo com o desktop parado; no verão, aviso térmico sem nada rodando | Sem thread idle/HLT e sem P-states/C-states: a kpoll gira em loop e a CPU nunca descansa (ver §9.1) | Monitorar com `temp`; **fix estrutural (follow-up, fora desta fase)**: thread idle com `HLT` + P-states — é o que resolve de verdade, não o aviso |
| T2 | Carga sustentada: Minecraft 1.7.10 com 3D na HD 2500 (Fase 12) por horas | Temperatura sobe devagar durante o jogo até o aviso (85 °C) e o crítico (95 °C); se continuar, PROCHOT throttla CPU+GPU e o jogo engasga; no limite, THERMTRIP desliga o PC no meio da partida | HotSpot/Java + render 3D contínuo = CPU+GPU no mesmo die por horas (não pico curto). O VESA 2D atual nem chega perto dessa carga: a GPU fica parada e só a CPU esquenta | Sensor do **pacote** (0x1B1) + limites 85/95 °C + `temp` — os limites foram definidos p/ carga sustentada, não p/ o boot; validar no PC real com sessão longa de Minecraft quando o 3D chegar; ventilar o PC (cooler limpo, gabinete com fluxo de ar); **nunca** um cap silencioso de performance — se o cooler não aguentar, a troca é explícita (melhorar ventilação ou aceitar o throttling do chip) |
| T3 | Driver travado em loop / processo hog / llvmpipe | Desktop continua respondendo (preempção mascara), mas a temperatura sobe sem nada visível na tela; `temp` mostra o nível subindo | Loop infinito num driver (polling sem saída), `hog` em userspace, ou llvmpipe (rasterização por software = todos os núcleos a 100% — o pior caso térmico do OVSB se o Minecraft rodar sem 3D) | Watchdog térmico (log de transições no serial + `level` no `/proc/thermal`); `temp` p/ confirmar; no futuro, watchdog de driver / limite de tempo por poll. O llvmpipe como paliativo p/ o Minecraft deve ser tratado como carga máxima, não como "só um teste" |

**Ressalvas:**
- A **GT 610 não é o alvo térmico**: com nouveau sem reclocking ela fica presa nos clocks de boot (baixa e fria, mas lenta) e não dá performance máxima — o monitoramento cobre a HD 2500. Se um dia a GT 610 for usada com 3D, o OVSB não lê a temperatura dela (não há driver NVIDIA no OVSB) — fora de escopo.
- O `/proc/thermal` lê só o **núcleo 0** (kernel UP, 1 vCPU no QEMU). No PC real o i3-3220 tem 2 núcleos/4 threads; o sensor do pacote (0x1B1) cobre o die inteiro e é o que vale p/ o 3D — mas a leitura por núcleo é follow-up quando houver SMP.
- **Limitação do QEMU:** o QEMU/TCG não emula o DTS — `temp` responde `SEM SENSOR` e o `/proc/thermal` diz `available: no`. A leitura de MSR só é validável no PC real. Não declarar que funciona no PC real antes da prova real.

---

## Tabela geral

| Área | Já existe | Falta | Prioridade | Tamanho |
|---|---|---|---|---|
| Vídeo 2D (VESA) | GRUB programa o modo, kernel usa como `/dev/fb0`, Xfbdev + fvwm | Provar no PC real | Bloqueia o boot/desktop | Pequeno (teste) |
| Vídeo 3D (HD 2500) | DRM mínimo só pro virtio-gpu; Mesa só com virgl | Driver DRM/KMS i915 + Mesa crocus | Opcional | **Gigante** |
| USB xHCI | Controlador, HID teclado/mouse, mass storage BOT, `/dev/usbblk` | Provar no PCH real; hub USB; EHCI p/ portas USB 2.0 | Bloqueia o boot | Pequeno–médio |
| Disco interno | Nada (e é bom que seja assim) | Nada — fora do escopo por ordem do usuário | — | — |
| Teclado/mouse | PS/2 e USB HID | Nada (roda do mouse USB é detalhe) | Bloqueia o boot/desktop | — |
| Rede | virtio-net + TCP/IP + DHCP | Driver e1000 ou r8169 (NIC a confirmar com `lspci`) | Opcional | Médio |
| Boot | ISO BIOS/Multiboot2, initramfs embutido, drivers opcionais | Confirmar boot de pendrive (`dd`/isohybrid) | Bloqueia o boot | Pequeno (teste) |
| Som | AC97 (só QEMU) + `audiod` | Driver HDA | Opcional | Grande |
| Relógio/ACPI | PIT/PIC, reboot via 8042 | RTC (CMOS); ACPI de verdade p/ desligar | Opcional | Pequeno / Médio |
| RAM | Alocador lê o mapa do Multiboot2 | Usar mais que 2 GB (hoje o teto é 2 GB) | Opcional | Médio |
| MMIO | 2 janelas de 4 MB | Generalizar p/ N janelas (só se vierem mais dispositivos) | Opcional | Pequeno |
| **Persistência (pendrive)** | `/dev/usbblk` (setores crus) + ext2 + `mount` + `init` + `mkfs.ext2` | Parser MBR; ext2 no usbblk; `mount` aceitar origem USB; `init` montar o pendrive; `mkfs` maior; flush do pendrive; preparar o pendrive | **Bloqueia a persistência** | **Médio (o trabalho principal da fase)** |
| **Térmica (PC real)** | Nada (o OVSB não lia temperatura) | Leitura DTS (0x19C/0x1A2/0x1B1) + `/proc/thermal` + `temp` + limites 85/95 °C (Fase 11, ver §9) | Protege o hardware real; sem ela, o primeiro sinal de calor seria o PROCHOT/THERMTRIP do chip | Pequeno (leitura + aviso; o fix estrutural — idle com HLT — é follow-up) |

## O que verificar no PC real antes de escrever código

1. `lspci -nn` no Gentoo: NIC (ethernet), áudio (HDA `8086:1e20`?), controlador USB (xHCI `8086:1e31`?), VGA (HD 2500 `8086:0152`?).
2. A ISO atual boota do pendrive? (gravar com `dd` e tentar; se não bootar, testar `isohybrid`).
3. Com a ISO bootada: o GRUB programa o modo VBE na HD 2500? (a tela mostra alguma coisa — o padrão de teste do framebuffer aparece?).
4. O xHCI é achado e o teclado USB responde? (digitar no shell).
5. O pendrive aparece como `/dev/usbblk`? (rodar o `usbtest`).
6. As portas USB 2.0 (não-azuis) funcionam ou só as USB 3.0 (azuis)?
7. Temperatura no PC real: rodar o `temp` (ou `cat /proc/thermal`) com o desktop parado e em carga — confirmar que o DTS lê (TjMax 105 °C no i3-3220) e que a temperatura em idle fica abaixo dos 85 °C do aviso. Se passar de 85 °C parado, o cooler precisa de atenção antes de qualquer carga pesada (ver §9, T1).

## Notas

- O item 19 do roadmap (AHCI/SATA, e1000/rtl8139, HDA) foi **removido em 2026-12-08** ("ORRA só no QEMU"). Esta fase (Fase 11) reverte essa decisão **só pro boot por pendrive** — o disco interno continua fora.
- Reaproveitado do relatório do Minecraft: HD 2500 melhor que GT 610; Mesa só com virgl; ISO El Torito + MBR; teclado USB HID existe; sem driver de disco o boot vive do initramfs em RAM.
- Sem promessa de data: os tamanhos acima são estimativas de esforço relativo (pequeno = dias, médio = 1–2 semanas, grande/gigante = semanas a meses), não prazos.
