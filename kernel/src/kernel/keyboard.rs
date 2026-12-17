// OvsbOS ORRA - Driver de teclado PS/2 (Fase 3).
// Porte de keyboard.zig do Redondo para Rust puro.
//
// Responsabilidade:
//   Ler bytes de teclado no controlador i8042 sem IRQ (polling) e expor
//   caracteres ASCII para o SYS_read do kernel.
//
// Notas do i8042:
//   - bit 0 do status: ha saida
//   - bit 5 do status: saida do mouse (AUX).
//   - Polling robusto (2026-12-17): drain UNIFICADO — o poll
//     consome o byte da cabeca da fila e roteia pelo bit AUX (AUX
//     vai p/ o mouse), em vez de parar atras dele. Antes, um byte
//     AUX orfao (mouse ausente/emulacao legada) bloqueava o teclado
//     p/ sempre. Bytes com parity/timeout (status 0xC0) sao
//     descartados e os modificadores presos sao soltos. Padrao do
//     atkbdc/atkbd do FreeBSD (BSD-2-Clause), sem copia verbatim —
//     creditos em NOTICE.md na raiz.

use core::arch::asm;

const CMD_PORT: u16 = 0x64;
const DATA_PORT: u16 = 0x60;

const STATUS_OUTPUT: u8 = 0x01;
const STATUS_INPUT_BUSY: u8 = 0x02;
const STATUS_AUX: u8 = 0x20;
const STATUS_ERROR: u8 = 0xC0; // parity (0x80) | timeout (0x40)

const BUFFER_SIZE: usize = 256;

// Tabelas de scancode set 1 (128 entradas; o tipo [u8; 128] impoe a contagem).
const NORM: [u8; 128] = [
    0, 27, b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', b'0', b'-', b'=', 8, 9,
    b'q', b'w', b'e', b'r', b't', b'y', b'u', b'i', b'o', b'p', b'[', b']', 10, 0, b'a', b's',
    b'd', b'f', b'g', b'h', b'j', b'k', b'l', b';', 39, b'`', 0, 92, b'z', b'x', b'c', b'v',
    b'b', b'n', b'm', b',', b'.', b'/', 0, b'*', 0, b' ', 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

const SHF: [u8; 128] = [
    0, 27, b'!', b'@', b'#', b'$', b'%', b'^', b'&', b'*', b'(', b')', b'_', b'+', 8, 9,
    b'Q', b'W', b'E', b'R', b'T', b'Y', b'U', b'I', b'O', b'P', b'{', b'}', 10, 0, b'A', b'S',
    b'D', b'F', b'G', b'H', b'J', b'K', b'L', b':', b'"', b'~', 0, b'|', b'Z', b'X', b'C', b'V',
    b'B', b'N', b'M', b'<', b'>', b'?', 0, b'*', 0, b' ', 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

static mut BUFFER: [u8; BUFFER_SIZE] = [0; BUFFER_SIZE];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;

static mut RAW_BUFFER: [u8; BUFFER_SIZE] = [0; BUFFER_SIZE];
static mut RAW_HEAD: usize = 0;
static mut RAW_TAIL: usize = 0;

static mut SHIFT_PRESSED: bool = false;
static mut CTRL_PRESSED: bool = false;
static mut EXTENDED_PENDING: bool = false;
/// Estado da sequencia Pause (E1 1D 45 / E1 9D C5): 0 = ocioso,
/// 1 = viu E1, 2 = press (viu 1D), 3 = release (viu 9D).
static mut E1_STATE: u8 = 0;

/// Scancode set 1 -> keycode Linux (input-event-codes.h).
/// Os codigos base sao identidade na maioria (KEY_A = 0x1E,
/// KEY_ENTER = 0x1C, KEY_F1 = 0x3B...); os estendidos (0xE0 xx)
/// vao por tabela. Retorna 0 se o scancode nao tem tecla (ex.:
/// 0xE0 0x12, o shift falso do PrintScreen — engolido).
pub fn scancode_to_keycode(code: u8, extended: bool) -> u16 {
    if !extended {
        let c = code as u16;
        // 0x01..=0x53, 0x57 (F11) e 0x58 (F12); 0x54..0x56 e 0x59+
        // nao tem tecla no set 1 — EXCETO 0x56, que e a tecla 102
        // (less/greater, entre o Shift esquerdo e o Z nos teclados
        // ISO/pc105 — o QEMU usa pc105). Sem ela, o "<" nunca chega
        // ao X (o QMP send-key "less" gera o scancode 0x56, que era
        // descartado aqui e o ash nao conseguia digitar "<" p/ o
        // redirect do hog). KEY_102ND = 86 (evdev), X keycode 94.
        if (1..=0x53).contains(&c) || c == 0x56 || c == 0x57 || c == 0x58 {
            return c;
        }
        return 0;
    }
    match code {
        0x10 => 165, // KEY_PREVIOUSSONG
        0x19 => 163, // KEY_NEXTSONG
        0x1C => 96,  // KEY_KPENTER
        0x1D => 97,  // KEY_RIGHTCTRL
        0x20 => 113, // KEY_MUTE
        0x21 => 140, // KEY_CALC
        0x22 => 164, // KEY_PLAYPAUSE
        0x24 => 128, // KEY_STOP
        0x2E => 114, // KEY_VOLUMEDOWN
        0x30 => 115, // KEY_VOLUMEUP
        0x32 => 172, // KEY_HOMEPAGE
        0x35 => 98,  // KEY_KPSLASH
        0x37 => 99,  // KEY_SYSRQ
        0x38 => 100, // KEY_RIGHTALT
        0x47 => 102, // KEY_HOME
        0x48 => 103, // KEY_UP
        0x49 => 104, // KEY_PAGEUP
        0x4B => 105, // KEY_LEFT
        0x4D => 106, // KEY_RIGHT
        0x4F => 107, // KEY_END
        0x50 => 108, // KEY_DOWN
        0x51 => 109, // KEY_PAGEDOWN
        0x52 => 110, // KEY_INSERT
        0x53 => 111, // KEY_DELETE
        0x5B => 125, // KEY_LEFTMETA
        0x5C => 126, // KEY_RIGHTMETA
        0x5D => 127, // KEY_COMPOSE
        0x5E => 116, // KEY_POWER
        0x5F => 142, // KEY_SLEEP
        0x63 => 143, // KEY_WAKEUP
        0x65 => 217, // KEY_SEARCH
        0x67 => 173, // KEY_REFRESH
        0x68 => 159, // KEY_FORWARD
        0x69 => 158, // KEY_BACK
        0x7C => 99,  // KEY_SYSRQ (PrintScreen: E0 12 E0 7C)
        _ => 0,
    }
}

fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags));
    }
    value
}

fn outb(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}

fn wait_input_empty() -> bool {
    // 1M como no ps2_mouse: sob KVM, 100k inb expiram antes de o
    // controlador responder e o init falhava em silencio.
    let mut attempts: u32 = 1_000_000;
    while attempts > 0 {
        attempts -= 1;
        if inb(CMD_PORT) & STATUS_INPUT_BUSY == 0 {
            return true;
        }
    }
    false
}

fn wait_output() -> Option<u8> {
    let mut attempts: u32 = 1_000_000;
    while attempts > 0 {
        attempts -= 1;
        let status = inb(CMD_PORT);
        if status & STATUS_OUTPUT != 0 {
            return Some(status);
        }
    }
    None
}

fn controller_write(command: u8) -> bool {
    if !wait_input_empty() {
        return false;
    }
    outb(CMD_PORT, command);
    true
}

unsafe fn push(ch: u8) {
    let next = (HEAD + 1) % BUFFER_SIZE;
    if next == TAIL {
        return;
    }
    BUFFER[HEAD] = ch;
    HEAD = next;
}

unsafe fn push_raw(byte: u8) {
    let next = (RAW_HEAD + 1) % BUFFER_SIZE;
    if next == RAW_TAIL {
        return;
    }
    RAW_BUFFER[RAW_HEAD] = byte;
    RAW_HEAD = next;
}

unsafe fn process_scancode(scancode: u8) {
    push_raw(scancode);
    // Pause (sequencia E1 1D 45 / E1 9D C5): nao e um scancode
    // normal — o 0x1D/0x45 da sequencia nao pode virar tecla sozinho.
    if scancode == 0xE1 {
        E1_STATE = 1;
        return;
    }
    if E1_STATE == 1 {
        if scancode == 0x1D {
            E1_STATE = 2;
        } else if scancode == 0x9D {
            E1_STATE = 3;
        } else {
            E1_STATE = 0;
        }
        return;
    }
    if E1_STATE == 2 {
        if scancode == 0x45 {
            crate::input::push_key(119, true); // KEY_PAUSE
        }
        E1_STATE = 0;
        return;
    }
    if E1_STATE == 3 {
        if scancode == 0xC5 {
            crate::input::push_key(119, false);
        }
        E1_STATE = 0;
        return;
    }
    if scancode == 0xE0 {
        EXTENDED_PENDING = true;
        return;
    }

    let released = (scancode & 0x80) != 0;
    let code = (scancode & 0x7F) as usize;
    let extended = EXTENDED_PENDING;
    if extended {
        EXTENDED_PENDING = false;
    }

    // evdev: todo scancode vira EV_KEY + EV_SYN no event0 — o X
    // precisa ate dos modificadores, que o caminho cozido engole.
    // (Antes dos early returns abaixo, p/ nao perder nenhum.)
    let keycode = scancode_to_keycode(code as u8, extended);
    if keycode != 0 {
        crate::input::push_key(keycode, !released);
    }

    if extended {
        if code == 0x1D {
            CTRL_PRESSED = !released;
        }
        return;
    }

    if released {
        match code {
            0x2A | 0x36 => SHIFT_PRESSED = false,
            0x1D => CTRL_PRESSED = false,
            _ => {}
        }
        return;
    }

    match code {
        0x2A | 0x36 => {
            SHIFT_PRESSED = true;
            return;
        }
        0x1D => {
            CTRL_PRESSED = true;
            return;
        }
        _ => {}
    }

    if code >= NORM.len() {
        return;
    }
    // Com o event0 agarrado pelo X (EVIOCGRAB), o teclado cozido
    // (fd 0, o console) nao recebe nada — igual ao Linux (o VT
    // inativo nao recebe input). O grab ja era checado no POP, mas
    // o PUSH nao era: as teclas digitadas no desktop iam p/ o
    // buffer do console e o shell as lia quando o X morria (o
    // `multitest` do harness aparecia no console depois da morte
    // do X — bug 2026-12-08, item 23, RERUN2f). O evdev (push_key
    // acima) nao e afetado: o X continua recebendo as teclas. A
    // tecla que acorda o shell do estacionamento continua
    // funcionando: ela chega depois do grab solto (X morto).
    if crate::input::kbd_grabbed() {
        return;
    }
    let table = if SHIFT_PRESSED { &SHF } else { &NORM };
    let ch = table[code];
    if ch == 0 {
        return;
    }
    if CTRL_PRESSED && ch == b'c' {
        push(3);
    } else {
        push(ch);
    }
}

/// Le um byte nao-AUX (resposta de comando), descartando bytes
/// AUX e de erro com teto (flood nao prende o init).
fn controller_read() -> Option<u8> {
    for _ in 0..64 {
        let status = wait_output()?;
        let value = inb(DATA_PORT);
        if status & STATUS_ERROR != 0 {
            continue;
        }
        if status & STATUS_AUX == 0 {
            return Some(value);
        }
    }
    None
}

/// Descarta bytes pendentes (com teto) p/ comecar limpo.
fn flush_output() {
    for _ in 0..64 {
        if inb(CMD_PORT) & STATUS_OUTPUT == 0 {
            break;
        }
        let _ = inb(DATA_PORT);
    }
}

/// Envia um comando ao teclado (porta de dados, sem 0xD4) e espera
/// o ACK (0xFA), com um retry em RESEND (0xFE). Bytes AUX/de erro
/// no caminho sao descartados com teto.
fn kbd_command(cmd: u8) -> bool {
    for _ in 0..2 {
        if !wait_input_empty() {
            return false;
        }
        outb(DATA_PORT, cmd);
        match controller_read() {
            Some(0xFA) => return true,
            Some(0xFE) => continue, // RESEND
            _ => return false,
        }
    }
    false
}

/// Inicializa o controlador i8042 p/ teclado+mouse (polling).
/// Sequencia (padrao atkbdc): desabilita as duas portas, flush,
/// self-test do controlador, config (IRQ1+IRQ12, traducao
/// set2->set1, clocks ligados), teste da interface do teclado,
/// habilita as portas e liga o scanning do teclado (0xF4).
/// Cada passo tem teto de espera e falha nao trava o boot: o
/// polling continua e o mouse tem o proprio init/retry depois.
pub fn keyboard_init() {
    unsafe {
        HEAD = 0;
        TAIL = 0;
        RAW_HEAD = 0;
        RAW_TAIL = 0;
        SHIFT_PRESSED = false;
        CTRL_PRESSED = false;
        EXTENDED_PENDING = false;
        E1_STATE = 0;
    }
    // Desabilita teclado (0xAD) e AUX (0xA7) e limpa a fila: byte
    // velho da BIOS nao pode virar scancode fantasma.
    let _ = controller_write(0xAD);
    let _ = controller_write(0xA7);
    flush_output();
    // Self-test do controlador (0xAA -> 0x55). Pode resetar o
    // config em alguns controladores, por isso vem antes dele.
    // Falha nao e fatal (emulacao legada as vezes nao responde).
    if controller_write(0xAA) {
        match controller_read() {
            Some(0x55) => {}
            other => {
                crate::serial_write_str("[PS2] i8042 self-test resp=");
                crate::serial_write_num(other.unwrap_or(0xFF) as usize);
                crate::serial_write_str(" (seguindo)\n");
            }
        }
    }
    flush_output();
    // Config byte: le, ajusta, escreve de volta.
    if controller_write(0x20) {
        if let Some(config) = controller_read() {
            if controller_write(0x60) && wait_input_empty() {
                // |0x43 = IRQ1+IRQ12+traducao set2->set1 (bit 6:
                // sem ele o teclado entrega set 2 e este
                // decodificador, que e set 1, nao entende nada);
                // &!0x30 limpa disable-clock do teclado (bit 4) e
                // do AUX (bit 5) que a BIOS pode ter deixado.
                outb(DATA_PORT, (config | 0x43) & !0x30);
            }
        }
    }
    // Teste da interface do teclado (0xAB -> 0x00 = OK). A resposta
    // TEM que ser lida: antes ela ficava na fila e virava o
    // primeiro "scancode" do poll.
    if controller_write(0xAB) {
        match controller_read() {
            Some(0x00) | None => {}
            Some(code) => {
                crate::serial_write_str("[PS2] teste interface teclado code=");
                crate::serial_write_num(code as usize);
                crate::serial_write_str("\n");
            }
        }
    }
    flush_output();
    // Habilita as duas portas (o mouse_init refaz a parte dele).
    let _ = controller_write(0xAE); // teclado
    let _ = controller_write(0xA8); // AUX
    // Liga o scanning do teclado: BIOS/emulacao pode ter deixado o
    // teclado mudo (scanning desligado) mesmo com a porta ligada.
    if !kbd_command(0xF4) {
        crate::serial_write_str("[PS2] teclado sem ACK no 0xF4 (seguindo)\n");
    }
    flush_output();
}

/// Erro do controlador num byte de teclado: descarta a sequencia
/// parcial (E0/E1) e solta modificadores que ficariam presos.
pub fn keyboard_error_resync() {
    unsafe {
        EXTENDED_PENDING = false;
        E1_STATE = 0;
        if SHIFT_PRESSED {
            SHIFT_PRESSED = false;
            crate::input::push_key(42, false); // KEY_LEFTSHIFT
            crate::input::push_key(54, false); // KEY_RIGHTSHIFT
        }
        if CTRL_PRESSED {
            CTRL_PRESSED = false;
            crate::input::push_key(29, false); // KEY_LEFTCTRL
            crate::input::push_key(97, false); // KEY_RIGHTCTRL
        }
    }
}

/// Drena os bytes pendentes do i8042 roteando pelo bit AUX:
/// teclado vai p/ process_scancode, AUX vai p/ o mouse
/// (feed_aux_byte). Nunca para atras do byte do outro dispositivo.
/// Teto por chamada: controlador inundando bytes (legacy USB
/// emulation ruidosa / status preso) nao prende a kpoll — o resto
/// drena na proxima volta.
pub fn keyboard_poll() {
    for _ in 0..256 {
        let status = inb(CMD_PORT);
        if status & STATUS_OUTPUT == 0 {
            break;
        }
        let data = inb(DATA_PORT);
        if status & STATUS_ERROR != 0 {
            if status & STATUS_AUX != 0 {
                crate::drivers::ps2_mouse::aux_error_resync();
            } else {
                keyboard_error_resync();
            }
        } else if status & STATUS_AUX != 0 {
            crate::drivers::ps2_mouse::feed_aux_byte(data);
        } else {
            unsafe {
                process_scancode(data);
            }
        }
    }
}

/// Ha caractere disponivel no buffer?
/// Com o event0 agarrado pelo X (EVIOCGRAB), o shell nao recebe
/// nada — o teclado e exclusivo do X, como no Linux.
pub fn keyboard_available() -> bool {
    if crate::input::kbd_grabbed() {
        return false;
    }
    unsafe { HEAD != TAIL }
}

/// Ha scancode cru no buffer?
pub fn keyboard_raw_available() -> bool {
    unsafe { RAW_HEAD != RAW_TAIL }
}

/// Retira um caractere do buffer (ou None se vazio).
/// Com o event0 agarrado pelo X, nao entrega nada (ver acima).
pub fn keyboard_pop() -> Option<u8> {
    if crate::input::kbd_grabbed() {
        return None;
    }
    unsafe {
        if HEAD == TAIL {
            return None;
        }
        let ch = BUFFER[TAIL];
        TAIL = (TAIL + 1) % BUFFER_SIZE;
        Some(ch)
    }
}

/// Retira um scancode cru do buffer (ou None se vazio).
pub fn keyboard_pop_raw() -> Option<u8> {
    unsafe {
        if RAW_HEAD == RAW_TAIL {
            return None;
        }
        let b = RAW_BUFFER[RAW_TAIL];
        RAW_TAIL = (RAW_TAIL + 1) % BUFFER_SIZE;
        Some(b)
    }
}

/// Injeta um scancode set 1 como se tivesse vindo do i8042.
/// Usado pelo teclado USB HID (item 17): o report HID vira
/// scancodes make/break e entra no mesmo caminho do PS/2
/// (RAW_BUFFER + evdev + ASCII), entao o X e o shell recebem
/// as teclas do USB como se fossem do teclado PS/2.
pub fn keyboard_inject_scancode(scancode: u8) {
    unsafe {
        process_scancode(scancode);
    }
}

/// HID usage (pagina Keyboard/Keypad, 0x07) -> scancode set 1.
/// Retorna (make code, extended). None se o usage nao tem tecla
/// (ex.: 0x00, Pause 0x48, usages fora da tabela).
/// Modificadores (0xE0..0xE7) tambem entram aqui.
pub fn hid_usage_to_scancode(usage: u8) -> Option<(u8, bool)> {
    let (code, ext) = match usage {
        0x04 => (0x1E, false), // a
        0x05 => (0x30, false), // b
        0x06 => (0x2E, false), // c
        0x07 => (0x20, false), // d
        0x08 => (0x12, false), // e
        0x09 => (0x21, false), // f
        0x0A => (0x22, false), // g
        0x0B => (0x23, false), // h
        0x0C => (0x17, false), // i
        0x0D => (0x24, false), // j
        0x0E => (0x25, false), // k
        0x0F => (0x26, false), // l
        0x10 => (0x32, false), // m
        0x11 => (0x31, false), // n
        0x12 => (0x18, false), // o
        0x13 => (0x19, false), // p
        0x14 => (0x10, false), // q
        0x15 => (0x13, false), // r
        0x16 => (0x1F, false), // s
        0x17 => (0x14, false), // t
        0x18 => (0x16, false), // u
        0x19 => (0x2F, false), // v
        0x1A => (0x11, false), // w
        0x1B => (0x2D, false), // x
        0x1C => (0x15, false), // y
        0x1D => (0x2C, false), // z
        0x1E => (0x02, false), // 1
        0x1F => (0x03, false), // 2
        0x20 => (0x04, false), // 3
        0x21 => (0x05, false), // 4
        0x22 => (0x06, false), // 5
        0x23 => (0x07, false), // 6
        0x24 => (0x08, false), // 7
        0x25 => (0x09, false), // 8
        0x26 => (0x0A, false), // 9
        0x27 => (0x0B, false), // 0
        0x28 => (0x1C, false), // Enter
        0x29 => (0x01, false), // Escape
        0x2A => (0x0E, false), // Backspace
        0x2B => (0x0F, false), // Tab
        0x2C => (0x39, false), // Space
        0x2D => (0x0C, false), // -
        0x2E => (0x0D, false), // =
        0x2F => (0x1A, false), // [
        0x30 => (0x1B, false), // ]
        0x31 => (0x2B, false), // backslash
        0x32 => (0x2B, false), // # (ISO, mesmo scancode)
        0x33 => (0x27, false), // ;
        0x34 => (0x28, false), // '
        0x35 => (0x29, false), // `
        0x36 => (0x33, false), // ,
        0x37 => (0x34, false), // .
        0x38 => (0x35, false), // /
        0x39 => (0x3A, false), // CapsLock
        0x3A => (0x3B, false), // F1
        0x3B => (0x3C, false), // F2
        0x3C => (0x3D, false), // F3
        0x3D => (0x3E, false), // F4
        0x3E => (0x3F, false), // F5
        0x3F => (0x40, false), // F6
        0x40 => (0x41, false), // F7
        0x41 => (0x42, false), // F8
        0x42 => (0x43, false), // F9
        0x43 => (0x44, false), // F10
        0x44 => (0x57, false), // F11
        0x45 => (0x58, false), // F12
        0x46 => (0x37, true),  // PrintScreen (E0 37)
        0x47 => (0x46, false), // ScrollLock
        0x49 => (0x52, true),  // Insert
        0x4A => (0x47, true),  // Home
        0x4B => (0x49, true),  // PageUp
        0x4C => (0x53, true),  // Delete
        0x4D => (0x4F, true),  // End
        0x4E => (0x51, true),  // PageDown
        0x4F => (0x4D, true),  // Right
        0x50 => (0x4B, true),  // Left
        0x51 => (0x50, true),  // Down
        0x52 => (0x48, true),  // Up
        0x53 => (0x45, false), // NumLock
        0x54 => (0x35, true),  // KP /
        0x55 => (0x37, false), // KP *
        0x56 => (0x4A, false), // KP -
        0x57 => (0x4E, false), // KP +
        0x58 => (0x1C, true),  // KP Enter
        0x59 => (0x4F, false), // KP 1
        0x5A => (0x50, false), // KP 2
        0x5B => (0x51, false), // KP 3
        0x5C => (0x4B, false), // KP 4
        0x5D => (0x4C, false), // KP 5
        0x5E => (0x4D, false), // KP 6
        0x5F => (0x47, false), // KP 7
        0x60 => (0x48, false), // KP 8
        0x61 => (0x49, false), // KP 9
        0x62 => (0x52, false), // KP 0
        0x63 => (0x53, false), // KP .
        0x64 => (0x56, false), // backslash (non-US)
        0x65 => (0x5D, true),  // Menu
        0xE0 => (0x1D, false), // Left Ctrl
        0xE1 => (0x2A, false), // Left Shift
        0xE2 => (0x38, false), // Left Alt
        0xE3 => (0x5B, true),  // Left Meta
        0xE4 => (0x1D, true),  // Right Ctrl
        0xE5 => (0x36, false), // Right Shift
        0xE6 => (0x38, true),  // Right Alt
        0xE7 => (0x5C, true),  // Right Meta
        _ => return None,
    };
    Some((code, ext))
}

/// Status cru do controlador (debug).
pub fn keyboard_status() -> u8 {
    inb(CMD_PORT)
}
