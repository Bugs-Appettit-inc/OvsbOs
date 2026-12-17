// OvsbOS ORRA - Framebuffer /dev/fb0 (Fase 4).
//
// Unifica as duas fontes de framebuffer do projeto:
//   1. **virtio-gpu** (preferido, quando o dispositivo existe): o
//      scanout e o buffer `SCANOUT_PIXELS` do driver (BSS,
//      identity-mapped); o flush e TRANSFER_TO_HOST_2D + FLUSH.
//   2. **VBE via Multiboot2** (fallback, QEMU com VGA padrao e PC
//      real): o GRUB programa o modo 1024x768x32 e entrega a tag
//      framebuffer (tipo 8) com o endereco fisico; o fb fisico e
//      mapeado na janela fixa VA 0xC0000000
//      (`paging::map_framebuffer`, PDP[3] compartilhado por todos
//      os processos) e o flush e no-op (escrever na memoria do fb
//      JA e o scanout). `FbInfo.addr` e essa VA, nao o endereco
//      fisico — o offset dentro da pagina e o mesmo.
//
// O userland abre `/dev/fb0` (syscall open), faz `mmap` (o kernel
// devolve o endereco do fb) e `ioctl(FB_FLUSH)` quando a tela muda.
// `fb_info` (via ioctl FB_INFO) devolve largura/altura/pitch/tamanho.
//
// **Caminho do Codigo:** `src/drivers/vesa.rs`
// **Depende de:** [virtio_gpu.rs](virtio_gpu.rs), [../kernel/paging.rs](../kernel/paging.rs)
// **E dependencia de:** [../kernel/syscall.rs](../kernel/syscall.rs)
//   (do_mmap/do_ioctl de /dev/fb0), [../kernel/main.rs](../kernel/main.rs)

use crate::drivers::virtio_gpu;
use crate::paging;
use crate::{serial_write_num, serial_write_str};

/// ioctl para ler as informacoes do framebuffer (ver syscall.rs).
pub const FB_INFO: usize = 0x4600;

/// ioctl para trocar a resolucao do display (Fase 9 item 39, ver
/// fb_set_resolution): arg = ponteiro p/ struct { u32 w, h }.
/// ORRA-privado, como 0x4607/0x4609/0x460A (0x460B nao existe no
/// fb.h do Linux; 0x460A e o FB_OWNER_QUERY da correcao gb/gbx).
pub const FB_SET_RESOLUTION: usize = 0x460B;

/// Informacoes do framebuffer, lidas pelo userland via ioctl FB_INFO.
/// Layout estavel (repr(C)): addr u64, width/height/pitch/size u32.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FbInfo {
    pub addr: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub size: u32,
}

static mut FB: FbInfo = FbInfo {
    addr: 0,
    width: 0,
    height: 0,
    pitch: 0,
    size: 0,
};
static mut FB_READY: bool = false;
static mut FB_IS_VIRTIO: bool = false;

// Fase 6 item 35 — dono do display (semantica de VT no kernel).
// Enquanto o X roda, o /dev/fb0 tem UM dono: o servidor X. O
// supervisor do desktop (/bin/xstart) reivindica o display p/ o X
// (ioctl FB_CLAIM_DISPLAY, arg = pid do X) assim que o X nasce, e
// libera quando ele morre (FB_RELEASE_DISPLAY, ou automaticamente
// quando o reivindicador morre — ver fb_clear_on_exit, chamado do
// do_exit). Com o display reivindicado, so o dono pode mapear o fb0
// ou pedir flush: qualquer outro userspace que tente desenhar direto
// no fb (o /bin/gb em tela cheia, o /bin/wallpaper, o servidor X
// interino) e barrado com -EBUSY. Sem reivindicacao (FB_OWNER == 0),
// o comportamento e o antigo — qualquer um mapeia (modo sem X, ou
// antes do X subir). Os ioctls sao ORRA-privados: 0x4607/0x4609 nao
// existem no fb.h do Linux (0x4608 e FBIO_CURSOR; 0x4607 e 0x4609
// estao livres).
pub const FB_CLAIM_DISPLAY: usize = 0x4607;
pub const FB_RELEASE_DISPLAY: usize = 0x4609;
// Correcao gb/gbx (2026-12-08): consulta do dono do display — o
// shell despacha `gb` -> gbx/gb perguntando ao kernel, nao ao flag
// /tmp/.desktop-up (corrida no restart do X: o X ja reivindicou e o
// flag ainda nao existe, ou o flag ainda existe e o X ja morreu).
// Devolve o pid do dono no RETORNO do ioctl (0 = livre, sem dono);
// nao usa o arg. ORRA-privado: 0x460A esta livre no fb.h do Linux
// (0x4608 e FBIO_CURSOR, 0x4607/0x4609 ja sao CLAIM/RELEASE).
pub const FB_OWNER_QUERY: usize = 0x460A;
static mut FB_OWNER: u32 = 0; // pid do servidor X (0 = livre)
static mut FB_CLAIMER: u32 = 0; // pid de quem reivindicou (xstart)

/// Reivindica o display p/ o pid `owner` (o X), em nome de
/// `claimer` (o xstart). Devolve 0 ou -EBUSY (-16) se outro
/// supervisor ja reivindicou. Reivindicar de novo pelo mesmo
/// claimer troca o dono (o X respawnado tem outro pid).
pub fn fb_claim(owner: u32, claimer: u32) -> i32 {
    unsafe {
        if FB_CLAIMER != 0 && FB_CLAIMER != claimer {
            return -16; // EBUSY
        }
        FB_OWNER = owner;
        FB_CLAIMER = claimer;
        serial_write_str("[VESA] display reivindicado: dono pid=");
        serial_write_num(owner as usize);
        serial_write_str(" (claimer pid=");
        serial_write_num(claimer as usize);
        serial_write_str(")\n");
        0
    }
}

/// Libera o display, se quem chama e o reivindicador atual.
pub fn fb_release(claimer: u32) {
    unsafe {
        if FB_CLAIMER != 0 && FB_CLAIMER == claimer {
            FB_OWNER = 0;
            FB_CLAIMER = 0;
            serial_write_str("[VESA] display liberado\n");
        }
    }
}

/// Gancho do do_exit: se o processo que morre e o reivindicador, o
/// display e liberado — senao um xstart morto deixaria o fb0
/// bloqueado p/ sempre e o proximo X nao conseguiria mapear.
pub fn fb_clear_on_exit(pid: u32) {
    unsafe {
        if FB_CLAIMER != 0 && FB_CLAIMER == pid {
            FB_OWNER = 0;
            FB_CLAIMER = 0;
            serial_write_str("[VESA] display liberado (claimer pid=");
            serial_write_num(pid as usize);
            serial_write_str(" morreu)\n");
        }
    }
}

/// O pid pode mapear o fb0 / pedir flush? Livre sem reivindicacao,
/// ou o proprio dono com ela ativa. (Mapeamentos ja existentes nao
// sao revogados — a barreira vale p/ mmap/flush novos; o unico
// mapeamento pre-existente e o console do shell, que ja se suspende
// em userspace quando o desktop sobe — ver shell/main.c.)
pub fn fb_allowed(pid: u32) -> bool {
    unsafe { FB_OWNER == 0 || FB_OWNER == pid }
}

/// Pid do dono atual do display (0 = livre). Usado pelo ioctl
/// FB_OWNER_QUERY — o despacho gb/gbx do shell pergunta ao kernel
/// quem e o dono em vez de ler o flag /tmp/.desktop-up.
pub fn fb_owner() -> u32 {
    unsafe { FB_OWNER }
}

/// O display esta livre (ninguem reivindicou)? A troca de modo so
/// vale com o X fora do ar (ver fb_set_resolution).
pub fn fb_free() -> bool {
    unsafe { FB_OWNER == 0 }
}

/// Troca a resolucao do framebuffer (Fase 9 item 39): so no
/// virtio-gpu — o fallback VBE nao tem troca de modo em tempo de
/// execucao (devolve -ENOSYS). Atualiza o FbInfo, entao o X que
/// subir depois le o tamanho novo via FBIOGET_VSCREENINFO (e o
/// mmap do fb continua valendo: a janela e o teto 1920x1080).
/// Devolve 0 ou o erro do driver (-EINVAL/-ENODEV/-EBUSY/-EIO).
pub fn fb_set_resolution(w: u32, h: u32) -> i32 {
    unsafe {
        if !FB_READY {
            return -19; // ENODEV
        }
        if !FB_IS_VIRTIO {
            return -38; // ENOSYS
        }
    }
    let r = virtio_gpu::set_display_size(w, h);
    if r != 0 {
        return r;
    }
    unsafe {
        FB.width = virtio_gpu::display_width();
        FB.height = virtio_gpu::display_height();
        FB.pitch = FB.width * 4;
        FB.size = FB.width * FB.height * 4;
    }
    serial_write_str("[VESA] fb ");
    serial_write_num(info().width as usize);
    serial_write_str("x");
    serial_write_num(info().height as usize);
    serial_write_str("\n");
    0
}

pub fn ready() -> bool {
    unsafe { FB_READY }
}

pub fn is_virtio() -> bool {
    unsafe { FB_IS_VIRTIO }
}

pub fn info() -> FbInfo {
    unsafe { FB }
}

fn log_hex(mut v: u64) {
    let mut buf = [0u8; 16];
    let mut i = 16;
    if v == 0 {
        serial_write_str("0");
        return;
    }
    while v != 0 {
        i -= 1;
        let n = (v & 0xF) as u8;
        buf[i] = if n < 10 { b'0' + n } else { b'a' + (n - 10) };
        v >>= 4;
    }
    for b in &buf[i..] {
        crate::serial_putchar(*b);
    }
}

/// Le a tag framebuffer (tipo 8) da lista Multiboot2.
/// Retorna (addr, pitch, width, height, bpp) ou None.
fn multiboot_fb(mb_info: usize) -> Option<(u64, u32, u32, u32, u8)> {
    if mb_info < 4096 {
        return None;
    }
    unsafe {
        let total = *(mb_info as *const u32) as usize;
        serial_write_str("[VESA] mb_info=0x");
        log_hex(mb_info as u64);
        serial_write_str(" total=");
        serial_write_num(total);
        serial_write_str("\n");
        if total < 8 || total > 65536 {
            return None;
        }
        let mut off = 8usize;
        while off + 8 <= total {
            let ty = *(mb_info as *const u32).add(off / 4);
            let size = *(mb_info as *const u32).add(off / 4 + 1) as usize;
            if ty == 0 || size < 8 {
                break;
            }
            if ty == 8 && size >= 32 {
                let base = mb_info + off;
                let addr = *(base as *const u64).add(1);
                let pitch = *(base as *const u32).add(4);
                let width = *(base as *const u32).add(5);
                let height = *(base as *const u32).add(6);
                let bpp = *((base + 28) as *const u8);
                // framebuffer_type: 0=indexado, 1=RGB direto, 2=texto
                // EGA (0xB8000 80x25 — GRUB sem modo grafico). So o
                // RGB serve de fb; texto cai no DISPI/sem fb.
                let fb_type = *((base + 29) as *const u8);
                serial_write_str("[VESA] fb tag addr=0x");
                log_hex(addr);
                serial_write_str(" pitch=");
                serial_write_num(pitch as usize);
                serial_write_str(" ");
                serial_write_num(width as usize);
                serial_write_str("x");
                serial_write_num(height as usize);
                serial_write_str(" bpp=");
                serial_write_num(bpp as usize);
                serial_write_str(" type=");
                serial_write_num(fb_type as usize);
                serial_write_str("\n");
                if fb_type != 1 {
                    return None;
                }
                return Some((addr, pitch, width, height, bpp));
            }
            off += (size + 7) & !7;
        }
    }
    None
}

/// Fallback Bochs VBE (DISPI): o QEMU com VGA padrao (1234:1111)
/// aceita programar o modo grafico pelas portas 0x01CE (indice) /
/// 0x01CF (dados), sem precisar de modo real. O LFB e a BAR0 do
/// dispositivo VGA. Usado quando o GRUB nao entrega tag VBE (neste
/// ambiente ele entrega a tag de texto 0xb8000 mesmo com gfxterm).
fn bochs_dispi(width: u32, height: u32) -> i32 {
    use core::arch::asm;
    const DISPI_INDEX: u16 = 0x01CE;
    const DISPI_DATA: u16 = 0x01CF;
    const IDX_XRES: u16 = 1;
    const IDX_YRES: u16 = 2;
    const IDX_BPP: u16 = 3;
    const IDX_ENABLE: u16 = 4;
    fn outw(port: u16, value: u16) {
        unsafe {
            asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
        }
    }
    fn inw(port: u16) -> u16 {
        let v: u16;
        unsafe {
            asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack, preserves_flags));
        }
        v
    }
    // VGA padrao do QEMU: vendor 1234, device 1111, BAR0 = LFB.
    let (bus, dev, func) = match crate::drivers::pci::find(0x1234, 0x1111) {
        Some(t) => t,
        None => return -1,
    };
    let lfb = crate::drivers::pci::bar_address(bus, dev, func, 0) as usize;
    if lfb == 0 {
        return -1;
    }
    // Le o ID (0xB0C0..0xB0C5): se nao for Bochs VBE, aborta.
    outw(DISPI_INDEX, 0);
    let id = inw(DISPI_DATA);
    if !(0xB0C0..=0xB0C5).contains(&id) {
        serial_write_str("[VESA] DISPI id invalido
");
        return -1;
    }
    outw(DISPI_INDEX, IDX_ENABLE);
    outw(DISPI_DATA, 0); // desliga antes de trocar o modo
    outw(DISPI_INDEX, IDX_XRES);
    outw(DISPI_DATA, width as u16);
    outw(DISPI_INDEX, IDX_YRES);
    outw(DISPI_DATA, height as u16);
    outw(DISPI_INDEX, IDX_BPP);
    outw(DISPI_DATA, 32);
    outw(DISPI_INDEX, IDX_ENABLE);
    outw(DISPI_DATA, 0x41); // ENABLE | LFB
    let pitch = (width as usize) * 4;
    let size = pitch * (height as usize);
    let va = match paging::map_framebuffer(lfb as u64, size) {
        Some(va) => va,
        None => {
            serial_write_str("[VESA] DISPI map falhou\n");
            return -1;
        }
    };
    unsafe {
        FB = FbInfo {
            addr: va as u64,
            width,
            height,
            pitch: pitch as u32,
            size: size as u32,
        };
        FB_READY = true;
        FB_IS_VIRTIO = false;
    }
    serial_write_str("[VESA] fb Bochs DISPI ");
    serial_write_num(width as usize);
    serial_write_str("x");
    serial_write_num(height as usize);
    serial_write_str(" phys=0x");
    log_hex(lfb as u64);
    serial_write_str(" va=0x");
    log_hex(va as u64);
    serial_write_str("\n");
    0
}

/// Inicializa o framebuffer. Ordem: tenta o virtio-gpu primeiro
/// (scanout em BSS); sem ele, usa a tag VBE do Multiboot2; sem ela,
/// programa o modo via Bochs DISPI (QEMU VGA padrao).
/// Retorna 0 em sucesso, -1 sem nenhuma fonte de fb.
pub fn init(mb_info: usize) -> i32 {
    // 1. virtio-gpu (scanout em BSS, ate 1920x1080 — o driver limita
    // o display do host a esse teto).
    if virtio_gpu::init(640, 400) == 0 {
        unsafe {
            FB = FbInfo {
                addr: virtio_gpu::scanout_addr(),
                width: virtio_gpu::display_width(),
                height: virtio_gpu::display_height(),
                pitch: virtio_gpu::display_width() * 4,
                size: virtio_gpu::display_width() * virtio_gpu::display_height() * 4,
            };
            FB_READY = true;
            FB_IS_VIRTIO = true;
        }
        serial_write_str("[VESA] fb virtio-gpu ");
        serial_write_num(info().width as usize);
        serial_write_str("x");
        serial_write_num(info().height as usize);
        serial_write_str(" buf=0x");
        log_hex(info().addr);
        serial_write_str("\n");
        return 0;
    }
    // 2. VBE via Multiboot2.
    match multiboot_fb(mb_info) {
        Some((addr, pitch, width, height, bpp))
            if addr != 0
                && bpp == 32
                && width > 0
                && height > 0
                && width <= 4096
                && height <= 4096
                && pitch >= width * 4 =>
        {
            let size = (pitch as usize) * (height as usize);
            let va = match paging::map_framebuffer(addr, size) {
                Some(va) => va,
                None => {
                    serial_write_str("[VESA] map_framebuffer falhou\n");
                    return -1;
                }
            };
            unsafe {
                FB = FbInfo {
                    addr: va as u64,
                    width,
                    height,
                    pitch,
                    size: size as u32,
                };
                FB_READY = true;
                FB_IS_VIRTIO = false;
            }
            serial_write_str("[VESA] fb VBE ");
            serial_write_num(width as usize);
            serial_write_str("x");
            serial_write_num(height as usize);
            serial_write_str(" pitch=");
            serial_write_num(pitch as usize);
            serial_write_str(" phys=0x");
            log_hex(addr);
            serial_write_str(" va=0x");
            log_hex(va as u64);
            serial_write_str("\n");
            0
        }
        _ => {
            // 3. Bochs DISPI direto (QEMU VGA padrao).
            if bochs_dispi(1024, 768) == 0 {
                return 0;
            }
            serial_write_str("[VESA] no framebuffer (sem virtio-gpu, sem tag VBE e sem DISPI)\n");
            -1
        }
    }
}

/// mmap de /dev/fb0: devolve `fb.addr + offset` se o intervalo couber
/// na janela do fb (o teto do virtio-gpu, 1920x1080x4 = 8.294.400 —
/// antes era 4 MB, o que barrava o mmap do X em 1920x1080).
/// Retorna 0 em falha (o userland trata 0 como falha).
pub fn mmap(offset: usize, size: usize) -> usize {
    unsafe {
        // Teto: janela mapeada de verdade. No virtio e o buffer
        // MAX_FB_BYTES; no VBE e a janela de 32 MiB do
        // map_framebuffer — limitar o VBE ao teto do virtio
        // barrava o mmap do X em modo com pitch grande
        // (stride > width*4 estourava 1920x1080x4 mesmo cabendo).
        let window = if FB_IS_VIRTIO {
            crate::drivers::virtio_gpu::MAX_FB_BYTES
        } else {
            32 * 1024 * 1024
        };
        if !FB_READY || FB.addr == 0 || size == 0 || offset > window || size > window - offset {
            return 0;
        }
        // O tamanho real do fb pode ser menor que a janela; nao entregar
        // alem do fim do buffer.
        if offset + size > FB.size as usize {
            return 0;
        }
        // Item 7 do roadmap (conserto "certo" do item 5): como o Linux,
        // o mmap devolve a BASE DA PAGINA que contem o framebuffer, e
        // o usuario soma (smem_start % pagesize) p/ chegar no fb real.
        // Antes devolvia o endereco exato (FB.addr + off) e o driver
        // fbdev do X — que soma smem_start % pagesize por padrao —
        // desenhava 154 px deslocado. O `map_fb_user` ja mapeia a
        // partir da base da pagina, entao o range devolvido continua
        // mapeado (a redzone de 1 MB cobre os 616 bytes do offset).
        (FB.addr as usize & !0xFFF) + offset
    }
}

/// Publica o scanout no host. VBE: no-op (a memoria do fb ja e o
/// scanout). virtio-gpu: TRANSFER_TO_HOST_2D + RESOURCE_FLUSH.
/// Retorna 0 em sucesso, -1 sem fb / com falha no flush.
pub fn flush() -> i32 {
    unsafe {
        if !FB_READY {
            return -1;
        }
        if FB_IS_VIRTIO {
            return virtio_gpu::scanout_flush();
        }
        0
    }
}

/// Desenha um padrao de teste no fb (barras de cor + retangulo branco),
/// para provar no screendump do QEMU que o fb esta vivo. So em kernel.
pub fn draw_test_pattern() {
    unsafe {
        if !FB_READY || FB.addr == 0 {
            return;
        }
        let fb = FB.addr as *mut u32;
        let w = FB.width as usize;
        let h = FB.height as usize;
        let pitch = (FB.pitch as usize) / 4;
        let bars: [u32; 8] = [
            0xFF20_2028, 0xFF00_4080, 0xFF00_8000, 0xFF80_8000,
            0xFF80_0000, 0xFF00_4040, 0xFF40_2080, 0xFFC0_C0C0,
        ];
        for y in 0..h {
            for x in 0..w {
                let bar = (x * 8) / w;
                let c = bars[bar];
                // Faixa superior: barras; inferior: gradiente azul.
                let px = if y < h / 2 {
                    c
                } else {
                    0xFF00_0000 | (((x * 255) / w) as u32) << 16 | (((y * 255) / h) as u32)
                };
                *fb.add(y * pitch + x) = px;
            }
        }
        // Retangulo branco no centro (alvo do screendump).
        for y in (h / 2 - 40)..(h / 2 + 40) {
            for x in (w / 2 - 160)..(w / 2 + 160) {
                *fb.add(y * pitch + x) = 0xFFFF_FFFF;
            }
        }
    }
    let _ = flush();
}

// --- Tela de panico (Fase 11, riscos R3/R6) ---
//
// No PC real nao ha serial: o log de boot e o panico se perderiam.
// A tela de panico desenha a mensagem no fb (fundo vermelho escuro,
// titulo + mensagem com a fonte 16 px do kernel) e da flush — e o
// unico registro visivel de um panico sem serial. Best-effort, sem
// alocacao e sem travas: se nao ha fb, nao faz nada; se a mensagem
// tiver bytes fora do ASCII imprimivel, eles viram '?'.
//
// (Fase 11, performance maxima / Fase 12 Minecraft: isto NAO prende
// o video ao VBE. O desenho usa so o FbInfo generico (addr/pitch/
// width/height) — vale p/ qualquer fonte de fb que o vesa::init
// selecionar (virtio-gpu, VBE, DISPI) e p/ um futuro driver DRM/i915
// que publicar o scanout pelo mesmo FbInfo. O VBE e fallback de
// boot, nao o caminho final: o 3D (DRM i915 + Mesa, HD 2500) e o que
// vai destravar o Minecraft jogavel, e nada aqui impede essa troca.)

/// Desenha um caractere da fonte 16 px em (x, y) com `color`.
/// Devolve o avanco em pixels (0 se fora do fb / char invalido).
fn draw_char(x: usize, y: usize, c: u8, color: u32) -> usize {
    if !(0x20..=0x7E).contains(&c) {
        return 0;
    }
    let (fb_w, fb_h, pitch, fb) = unsafe {
        (
            FB.width as usize,
            FB.height as usize,
            (FB.pitch as usize) / 4,
            FB.addr as *mut u32,
        )
    };
    if fb.is_null() || x >= fb_w || y >= fb_h {
        return 0;
    }
    let idx = (c - 0x20) as usize;
    let w = crate::font16::WIDTHS[idx] as usize;
    for row in 0..16usize {
        if y + row >= fb_h {
            break;
        }
        let bits = crate::font16::BITS[idx][row];
        for col in 0..16usize {
            if col >= w {
                break;
            }
            if bits & (0x8000u16 >> col) != 0 && x + col < fb_w {
                unsafe {
                    *fb.add((y + row) * pitch + x + col) = color;
                }
            }
        }
    }
    w + 1
}

/// Desenha `text` com quebra de linha automatica na largura do fb,
/// a partir de (x, y). Devolve o y da proxima linha livre.
pub fn draw_text(x: usize, y: usize, text: &str, color: u32) -> usize {
    if unsafe { !FB_READY || FB.addr == 0 } {
        return y;
    }
    let fb_w = unsafe { FB.width as usize };
    let mut cx = x;
    let mut cy = y;
    for &b in text.as_bytes() {
        if b == b'\n' {
            cx = x;
            cy += 18;
            continue;
        }
        let c = if (0x20..=0x7E).contains(&b) { b } else { b'?' };
        // Quebra antes de desenhar se nao couber o glifo.
        if cx + 16 > fb_w {
            cx = x;
            cy += 18;
        }
        cx += draw_char(cx, cy, c, color);
    }
    cy + 18
}

/// Tela de panico: pinta o fb de vermelho escuro, desenha o titulo
/// e a mensagem, e da flush (no virtio-gpu, sem flush o host nao ve
/// nada). Nao faz nada sem fb. Nunca aloca, nunca trava.
pub fn panic_screen(msg: &str) {
    unsafe {
        if !FB_READY || FB.addr == 0 {
            return;
        }
        let fb = FB.addr as *mut u32;
        let w = FB.width as usize;
        let h = FB.height as usize;
        let pitch = (FB.pitch as usize) / 4;
        for yy in 0..h {
            for xx in 0..w {
                *fb.add(yy * pitch + xx) = 0xFF60_0000;
            }
        }
        // Borda branca (4 px).
        for yy in 0..h {
            for xx in 0..4 {
                *fb.add(yy * pitch + xx) = 0xFFFF_FFFF;
                *fb.add(yy * pitch + (w - 1 - xx)) = 0xFFFF_FFFF;
            }
        }
        for xx in 0..w {
            for yy in 0..4 {
                *fb.add(yy * pitch + xx) = 0xFFFF_FFFF;
                *fb.add((h - 1 - yy) * pitch + xx) = 0xFFFF_FFFF;
            }
        }
    }
    draw_text(24, 24, "KERNEL PANIC", 0xFFFF_FFFF);
    draw_text(24, 48, msg, 0xFFFF_FFFF);
    draw_text(
        24,
        72,
        "Sem serial no PC real: esta tela e o registro do panico.",
        0xFFFF_FFFF,
    );
    let _ = flush();
}

/// Etapa atual do boot (PC real 2026-12-16): a foto das barras de
/// cor era o padrao de teste da Fase 4 — o boot nao tinha chegado
/// ao splash do userspace e nada na tela dizia onde parou. Agora o
/// kernel desenha um splash proprio com a etapa, e cada execve
/// atualiza a etapa (init/splash/xstart/Xfbdev/...). Se travar, a
/// foto mostra a ultima etapa alcancada.
static mut BOOT_STAGE: [u8; 64] = [0; 64];
static mut BOOT_STAGE_LEN: usize = 0;

pub fn set_boot_stage(stage: &str) {
    // So repinta se a etapa mudou: todo execve chama isto e a
    // repintura cheia no fb real (UC/stolen) custa dezenas de ms
    // em syscall sem preempcao, atrasando X/XDM no boot.
    let changed = unsafe {
        let b = stage.as_bytes();
        let n = core::cmp::min(b.len(), 63);
        let same = BOOT_STAGE_LEN == n && BOOT_STAGE[..n] == b[..n];
        BOOT_STAGE[..n].copy_from_slice(&b[..n]);
        BOOT_STAGE_LEN = n;
        !same
    };
    if changed {
        boot_splash();
    }
}

pub fn boot_stage_str(buf: &mut [u8; 64]) -> usize {
    unsafe {
        let n = BOOT_STAGE_LEN;
        buf[..n].copy_from_slice(&BOOT_STAGE[..n]);
        n
    }
}

/// Splash do kernel: fundo escuro + titulo + etapa. So desenha
/// enquanto o X nao reivindicou o fb (FB_OWNER == 0); depois quem
/// manda na tela e o X e a etapa vai na faixa DIAG.
pub fn boot_splash() {
    unsafe {
        if !FB_READY || FB.addr == 0 || FB_OWNER != 0 {
            return;
        }
        let fb = FB.addr as *mut u32;
        let w = FB.width as usize;
        let h = FB.height as usize;
        let pitch = (FB.pitch as usize) / 4;
        for y in 0..h {
            for x in 0..w {
                *fb.add(y * pitch + x) = 0xFF10_1826;
            }
        }
    }
    draw_text(40, 60, "OvsbOS ORRA", 0xFFFF_FFFF);
    draw_text(40, 84, "carregando... (mouse/teclado so no login)", 0xFFC0_C0C0);
    let mut buf = [0u8; 64];
    let n = boot_stage_str(&mut buf);
    if let Ok(stage) = core::str::from_utf8(&buf[..n]) {
        draw_text(40, 120, "etapa:", 0xFF80_C0FF);
        draw_text(110, 120, stage, 0xFFFF_FFFF);
    }
    let _ = flush();
}

/// Faixa de diagnostico no topo do fb (build de diagnostico do PC
/// real, 2026-12-16): fundo preto + texto branco, redesenhada
/// 1x/s pela kpoll com IRQ0/relogio/entrada. Escreve direto no fb
/// mesmo com o X dono do display — e de proposito: se o X travar
/// no stipple, a faixa continua viva e a foto mostra onde parou.
pub fn diag_strip(text: &str) {
    unsafe {
        if !FB_READY || FB.addr == 0 {
            return;
        }
        let fb = FB.addr as *mut u32;
        let w = FB.width as usize;
        let h = FB.height as usize;
        let pitch = (FB.pitch as usize) / 4;
        let strip_h = core::cmp::min(22, h);
        for y in 0..strip_h {
            for x in 0..w {
                *fb.add(y * pitch + x) = 0xFF00_0000;
            }
        }
    }
    draw_text(6, 3, text, 0xFFFF_FFFF);
    let _ = flush();
}

/// Escreve um pixel (usado pelo cursor do mouse em software, quando
/// nao ha cursor de hardware). Sem clip fora do fb.
pub fn put_pixel(x: i32, y: i32, color: u32) {    unsafe {
        if !FB_READY || FB.addr == 0 {
            return;
        }
        if x < 0 || y < 0 || x as usize >= FB.width as usize || y as usize >= FB.height as usize {
            return;
        }
        let fb = FB.addr as *mut u32;
        let pitch = (FB.pitch as usize) / 4;
        *fb.add((y as usize) * pitch + (x as usize)) = color;
    }
}

/// Move o cursor: hardware (virtio-gpu) quando disponivel, senao
/// desenha um pixel branco no fb (software, sem apagar o anterior —
/// o servidor X redesenha a tela a cada frame).
pub fn cursor_move(x: i32, y: i32) {
    if unsafe { FB_IS_VIRTIO } {
        let _ = virtio_gpu::cursor_move(x, y);
    } else {
        put_pixel(x, y, 0xFFFF_FFFF);
    }
}
