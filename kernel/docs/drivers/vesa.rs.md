# VESA / Framebuffer /dev/fb0 (Fase 4)

**Caminho do Código:** `src/drivers/vesa.rs`
**Linguagem:** Rust
**Depende de:** [virtio_gpu.rs](virtio_gpu.rs), [../kernel/paging.rs](../kernel/paging.rs) (`map_2mb_range`), [pci.rs](pci.rs) (VGA p/ DISPI)
**É dependência de:** [../kernel/syscall.rs](../kernel/syscall.rs.md) (`do_mmap`/`do_ioctl` de /dev/fb0)

## 📌 Responsabilidade
- Unificar as fontes de framebuffer do kernel e expo-las como /dev/fb0: (1) virtio-gpu, (2) tag VBE do Multiboot2, (3) Bochs DISPI.
- `mmap` devolve `fb.addr + offset` se o intervalo couber na janela do fb (o teto do virtio-gpu, `MAX_FB_BYTES` = 1920x1080x4 = 8.294.400 — antes era 4 MB, o que barrava o mmap do X em 1920x1080) e no tamanho real do fb; `flush` publica o scanout; `FB_INFO` (ioctl 0x4600) devolve `FbInfo`; `fb_set_resolution(w, h)` (Fase 9 item 39, ioctl ORRA-privado `FB_SET_RESOLUTION` 0x460B) troca o modo do display em tempo de execucao (so virtio-gpu; VBE devolve -ENOSYS) e atualiza o `FbInfo` — o X que subir depois le o tamanho novo via `FBIOGET_VSCREENINFO`.

## ⚙️ Detalhes de Implementação
- `init(mb_info)`: tenta virtio-gpu; sem ele, parseia a tag fb (tipo 8) do Multiboot2 e mapeia com `map_2mb_range` (o fb vive acima de 1 GB); sem ela, programa o modo 1024x768x32 via DISPI (portas 0x01CE/0x01CF) e usa a BAR0 da VGA (0xFD000000 no QEMU).
- `draw_test_pattern()`: barras de cor + retangulo branco central (prova visual no screendump).
- `cursor_move`: hardware (virtio) ou pixel de software (VBE).
- **Dono do display (Fase 6 item 35 + correcao gb/gbx 2026-12-08):** `FB_OWNER` (pid do X, 0 = livre) + `FB_CLAIMER` (pid do supervisor). `fb_claim(owner, claimer)` / `fb_release(claimer)` / `fb_clear_on_exit(pid)` (o do_exit libera se o reivindicador morrer) / `fb_allowed(pid)` (barreira do mmap/flush). `FB_OWNER_QUERY` (ioctl 0x460A, ORRA-privado) + `fb_owner()` devolvem o pid do dono no retorno do ioctl — e o que o despacho `gb` do shell pergunta em vez do flag `/tmp/.desktop-up` (corrida no restart do X).

## 🔗 Interligações
- **Conexão com Kernel:** `kmain` chama `vesa::init(mb_info)`; o `mmap`/`ioctl` de /dev/fb0 delegam para ca.
- **Conexão com Userland:** o shell e o servidor X desenham no fb via `mmap` + `ioctl(FB_FLUSH)`.

## 💡 Notas e Débitos Técnicos
- O GRUB 2.12 neste ambiente entrega a tag fb de TEXTO (0xb8000, 80x25) mesmo com `gfxterm` + `gfxmode=1024x768x32` (o menu e grafico, mas a tag passada ao kernel e de texto) e 1280x800 nao e modo VBE padrao do QEMU — por isso o DISPI existe e o modo pedido no header e 1024x768x32.
- O `grub.cfg` (Makefile) ativa `gfxterm`/`gfxmode` mesmo assim, para hardware real.

## Fase 11 — tela de panico (riscos R3/R6)
- **`panic_screen(msg)`** (novo): sem serial no PC real, o panico tem que aparecer na tela — fundo vermelho escuro, borda branca, titulo `KERNEL PANIC` + mensagem com a fonte 16 px do kernel (`kernel/font16.rs`, gerada de `userland/apps/font16.h`) + `flush()`. Best-effort, sem alocacao e sem travas; sem fb, nao faz nada. O `#[panic_handler]` em `main.rs` monta a mensagem (`arquivo:linha: mensagem`, 256 bytes) e chama.
- **`draw_text(x, y, text, color)`** (novo): texto com quebra de linha automatica na largura do fb (fonte proporcional 16 px).
- **Nao prende o video ao VBE:** o desenho usa so o `FbInfo` generico (addr/pitch/width/height) — vale pra qualquer fonte de fb que o `init` selecionar (virtio-gpu, VBE, DISPI) e pra um futuro driver DRM/i915 que publicar o scanout pelo mesmo `FbInfo`. O VBE e fallback de boot, nao o caminho final: o 3D (DRM i915 + Mesa, HD 2500) e o que vai destravar o Minecraft jogavel (Fase 12), e nada aqui impede essa troca.
