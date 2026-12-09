# Virtio-GPU - Transporte VirtIO-PCI moderno (Fase 4)

**Caminho do Código:** `src/drivers/virtio_gpu.rs`
**Linguagem:** Rust
**Depende de:** [pci.rs](pci.rs), [../kernel/paging.rs](../kernel/paging.rs) (janela MMIO 0x3FC00000)
**É dependência de:** [vesa.rs](vesa.rs) (scanout -> /dev/fb0, flush, cursor)

## 📌 Responsabilidade
- Subir o virtio-gpu (PCI 1AF4:1050) no transporte moderno: common/notify via capabilities, 2 virtqueues (controle e cursor), recurso 2D de scanout B8G8R8A8 com backing no buffer `SCANOUT_PIXELS` (BSS), SET_SCANOUT, cursor de hardware 64x64. O tamanho do scanout segue o display do host, LIMITADO ao teto `MAX_DISPLAY_W/H` (1920x1080, 2026-12-08): o host pode pedir mais (ex.: 2560x1440) e o driver limita em vez de rejeitar — antes, tudo acima de 1280x800 dava -1 no `init` e o X ficava sem framebuffer.
- Sem o dispositivo, `init` retorna -1 e o vesa usa o fallback VBE/DISPI. Display com w/h zero (scanout desligado no host) tambem da -1 (nao ha tamanho p/ limitar).

## ⚙️ Detalhes de Implementação
- `init(x, y)`: PCI find, command register | 7, caps (tipo 1 common, tipo 2 notify), `map_mmio_window`, reset + features (aceita todas), `vq_init` das 2 filas, DRIVER_OK, GET_DISPLAY_INFO, clamp do display ao teto 1920x1080 + `mouse::set_screen_size` (o rastreador de mouse segue o display real), CREATE_2D rid=1, ATTACH_BACKING, SET_SCANOUT, TRANSFER, `cursor_setup`.
- `vg_cmd`/`vg_cmd_checked`: descritores encadeados (cmd + resp), fence checado; `vq_fire`: comandos sem resposta (cursor).
- `scanout_flush()`: TRANSFER_TO_HOST_2D + RESOURCE_FLUSH do scanout inteiro; a defesa de `DISPLAY_W/H` corrompido limita ao teto 1920x1080 (antes 1280x800). Usa o recurso atual do scanout (`SCANOUT_RES`), nao mais o 1 fixo.
- `set_display_size(w, h)` (Fase 9 item 39): troca o modo em tempo de execucao — cria um recurso 2D novo (com clamp ao teto 1920x1080), anexa o mesmo backing (`SCANOUT_PIXELS`), SET_SCANOUT p/ o recurso novo, TRANSFER, UNREF do antigo; atualiza `DISPLAY_W/H`, `SCANOUT_RES` e o teto do mouse. Serializa com o flush pela `FlushGuard` (o flush nao pode rodar no meio da troca). So vale com o display livre (o ioctl garante); erros: -EINVAL (0), -ENODEV (GPU nao pronta), -EBUSY (flush em andamento), -EIO (falha num comando — antes do SET_SCANOUT o modo antigo segue intacto). Ids de recurso 2D: 1 scanout, 2 cursor, 3+ modeset (`NEXT_RES_ID`, comeca em 3 — comecar em 2 colidia com o cursor e o QEMU rejeitava o CREATE_2D com ERR_UNSPEC; 3D/DRM usa 1000+).
- `cursor_move(x, y)`: MOVE_CURSOR pela fila do cursor (sem log por movimento).

## 🔗 Interligações
- **Conexão com Kernel:** `vesa::init` chama `virtio_gpu::init` primeiro; `scanout_addr` e o endereco do fb para o `mmap` de /dev/fb0.
- **Conexão com Userland:** indireta, via /dev/fb0 e ioctl FB_FLUSH.

## 💡 Notas e Débitos Técnicos
- Porte fiel de `virtio_gpu.c` do Redondo (859 linhas). Validado no QEMU com `-vga virtio`: display 1280x800, cursor HW ok, screendump com o padrao de teste.
- Teto 1920x1080 (2026-12-08, `MAX_DISPLAY_W/H`, `MAX_FB_BYTES`): o buffer `SCANOUT_PIXELS` em BSS tem 1920x1080 + redzone de 1 MB; `scanout_range()` (usado pelo addrspace p/ montar as PTs do fb) acompanha o teto. Subir o teto exige subir o buffer junto e a janela de mmap do `vesa.rs`.
- Validacao do clamp (2026-12-08, `tests/dbg-virtio-clamp.py`): 1920x1080, 640x480 e 2560x1440 (limitado a 1920x1080, com `[VG] display clamped to 1920x1080` no serial) — X no ar com framebuffer nos tres; cursor do X chega a borda direita em 1920x1080 (ver `tests/dbg-virtio-mouseprobe.py`). O login pelo greeter XDM nao foi validado aqui (item 23, regressao em curso na base: `libXdmGreet.so` nao carrega).
