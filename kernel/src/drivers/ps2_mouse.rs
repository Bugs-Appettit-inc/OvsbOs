// OvsbOS ORRA - Driver de mouse PS/2, I/O do i8042 (Fase 4).
//
// Porte de `mouse.zig` do Redondo (parte de I/O) para Rust puro. A
// logica pura (decodificador de pacotes de 3 bytes, clamp, buffer cru)
// ja existe em `src/kernel/mouse.rs` (`MOUSE.process_byte`); este
// modulo e so o hardware: controlador i8042, porta AUX, reset e polling.
//
// Protocolo (igual ao Redondo):
//   - habilita a 2a porta do i8042 (0xA8) e o bit de IRQ do mouse no
//     config byte (0x02), preservando os outros bits (o teclado usa 0x01);
//   - reset AUX (0xFF): espera ACK (0xFA), self-test (0xAA) e ID;
//   - valores de fabrica (0xF6) e inicio do stream (0xF4);
//   - `poll_hw()` drena os bytes AUX ja disponiveis e alimenta o
//     decodificador. So consome bytes com bit AUX (0x20) ligado: nunca
//     rouba bytes do teclado (o teclado faz o inverso em keyboard_poll).
//   - O IRQ12 nao drena nada (ver pic.rs): ele so marca MOUSE_IRQ_PENDING
//     e o polling e feito em contexto de thread, sem deadlock de lock.
//   - Polling robusto (2026-12-17): o drain e UNIFICADO — quem
//     polla (teclado ou mouse) consome o byte da cabeca da fila do
//     i8042 e roteia pelo bit AUX, em vez de parar atras de um byte
//     do outro dispositivo (um byte AUX orfao travava o teclado p/
//     sempre, e vice-versa). Bytes com erro (parity/timeout,
//     status 0xC0) sao descartados com ressincronizacao do pacote.
//     Padrao do atkbdc/psm do FreeBSD (BSD-2-Clause); nenhum codigo
//     copiado verbatim — creditos em NOTICE.md na raiz.
//
// **Caminho do Codigo:** `src/drivers/ps2_mouse.rs`
// **Depende de:** [../kernel/mouse.rs](../kernel/mouse.rs) (decodificador),
//   [pic.rs](pic.rs) (flag de IRQ12)
// **E dependencia de:** [../kernel/main.rs](../kernel/main.rs) (init),
//   [../kernel/syscall.rs](../kernel/syscall.rs) (read de /dev/input/mice)

use crate::drivers::pic;
use crate::mouse::MOUSE;
use core::arch::asm;

const CMD_PORT: u16 = 0x64;
const DATA_PORT: u16 = 0x60;

const STATUS_OUTPUT: u8 = 0x01;
const STATUS_INPUT_BUSY: u8 = 0x02;
const STATUS_AUX: u8 = 0x20;
const STATUS_ERROR: u8 = 0xC0; // parity (0x80) | timeout (0x40)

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

// Orcamento de espera dos waits abaixo. Boot: 1M (margem KVM).
// Re-init periodico sem mouse PS/2 (PC real, mouse USB): 20k —
// 1M de inb no LPC real congela a kpoll ~0,5-1,5s sem scheduler,
// a cada 5s, e o greeter nunca desenha (stipple cinza).
static mut WAIT_BUDGET: u32 = 1_000_000;

fn wait_input_empty() -> bool {
    // Teto em tentativas (antes 100 mil): sob KVM o guest roda a
    // velocidade real e 100 mil inb (~1 ms) podem expirar antes de
    // o QEMU responder ao comando — o init do mouse falhava e o
    // mouse nunca funcionava no PC, enquanto sob TCG (lento) o mesmo
    // teto durava milissegundos a mais e passava. 1 milhao da ~10 ms
    // de margem sob KVM sem custar nada no caminho feliz (o loop sai
    // assim que o status muda).
    let mut attempts: u32 = unsafe { WAIT_BUDGET };
    while attempts > 0 {
        attempts -= 1;
        if inb(CMD_PORT) & STATUS_INPUT_BUSY == 0 {
            return true;
        }
    }
    false
}

fn wait_output() -> Option<u8> {
    let mut attempts: u32 = unsafe { WAIT_BUDGET };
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

/// Le um byte do controlador que NAO seja AUX (resposta de comando).
fn controller_read() -> Option<u8> {
    // Teto de descartes AUX (flood nao prende o init — ver keyboard.rs).
    for _ in 0..64 {
        let Some(status) = wait_output() else { break };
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

/// Envia um comando para o dispositivo AUX (via 0xD4).
fn aux_write(command: u8) -> bool {
    if !controller_write(0xD4) {
        return false;
    }
    if !wait_input_empty() {
        return false;
    }
    outb(DATA_PORT, command);
    true
}

/// Le um byte AUX (bit 0x20 ligado).
fn aux_read() -> Option<u8> {
    // Teto de descartes nao-AUX (flood nao prende o init).
    for _ in 0..64 {
        let Some(status) = wait_output() else { break };
        let value = inb(DATA_PORT);
        if status & STATUS_ERROR != 0 {
            continue;
        }
        if status & STATUS_AUX != 0 {
            return Some(value);
        }
    }
    None
}

fn aux_expect_ack() -> bool {
    aux_read() == Some(0xFA)
}

fn aux_expect_value(expected: u8) -> bool {
    aux_read() == Some(expected)
}

fn drain_aux() {
    for _ in 0..64 {
        let status = inb(CMD_PORT);
        if status & (STATUS_OUTPUT | STATUS_AUX) != (STATUS_OUTPUT | STATUS_AUX) {
            break;
        }
        let _ = inb(DATA_PORT);
    }
}

/// Inicializa o mouse PS/2. Retorna true se o dispositivo respondeu ao
/// reset (ACK + self-test 0xAA) e entrou em streaming. No QEMU sem mouse
/// PS/2 (ex.: `-display none` sem dispositivo) retorna false e o kernel
/// segue so com a logica pura ja validada.
/// Tenta a sequencia ate 3 vezes: sob KVM um passo pode falhar por
/// timing (o QEMU responde depois do teto de espera) e a proxima
/// tentativa passa — sem o retry, uma falha transitória deixava o
/// mouse morto p/ sempre.
pub fn mouse_init() -> bool {
    for _ in 0..3 {
        if mouse_init_once() {
            return true;
        }
    }
    false
}

fn mouse_init_once() -> bool {
    MOUSE.reset();
    // Liga a 2a porta do i8042 e habilita a IRQ do mouse no config byte.
    if !controller_write(0xA8) {
        return false;
    }
    if !controller_write(0x20) {
        return false;
    }
    let config = match controller_read() {
        Some(c) => c,
        None => return false,
    };
    if !controller_write(0x60) {
        return false;
    }
    if !wait_input_empty() {
        return false;
    }
    // |0x42 = IRQ12 + traducao set2->set1; &!0x30 limpa
    // disable-clock (bits 4/5) — ver keyboard_init. Sem isso, AUX
    // com clock desligado = sem mouse; sem traducao, o teclado
    // entrega scancode set 2 e o decodificador set 1 nao entende.
    outb(DATA_PORT, (config | 0x42) & !0x30);

    drain_aux();

    // Reset do mouse: ACK (0xFA), self-test (0xAA) e ID do dispositivo.
    if !aux_write(0xFF) {
        return false;
    }
    if !aux_expect_ack() {
        return false;
    }
    if !aux_expect_value(0xAA) {
        return false;
    }
    let _ = aux_read(); // ID do dispositivo (0x00 = mouse padrao)

    // Valores de fabrica e inicio do stream de pacotes.
    if !aux_write(0xF6) {
        return false;
    }
    if !aux_expect_ack() {
        return false;
    }
    if !aux_write(0xF4) {
        return false;
    }
    if !aux_expect_ack() {
        return false;
    }

    drain_aux();
    MOUSE.set_present(true);
    true
}

/// Alimenta UM byte AUX no decodificador e empurra o pacote
/// completo (se fechar) p/ o evdev. Sem mouse presente, descarta
/// (o byte nao pode ficar bloqueando a fila do i8042). Usado pelo
/// poll_hw e pelo keyboard_poll (drain unificado).
pub fn feed_aux_byte(byte: u8) {
    if !MOUSE.get_state().present {
        return;
    }
    if let Some(pkt) = MOUSE.process_byte(byte) {
        crate::input::push_mouse_packet(pkt.dx, pkt.dy, pkt.old, pkt.new);
    }
}

/// Erro do controlador num byte AUX: ressincroniza o pacote e
/// solta botoes presos.
pub fn aux_error_resync() {
    if let Some(pkt) = MOUSE.resync() {
        crate::input::push_mouse_packet(pkt.dx, pkt.dy, pkt.old, pkt.new);
    }
}

/// Drena os bytes ja disponiveis no controlador, roteando pelo
/// bit AUX: AUX vai p/ o decodificador do mouse, o resto vai p/
/// o teclado (keyboard_inject_scancode). Antes cada driver parava
/// atras do byte do outro e um byte orfao (mouse ausente, legacy
/// USB emulation) travava o outro dispositivo p/ sempre.
/// Sem mouse presente, tenta re-inicializar no maximo a cada ~5 s
/// (emulacao legada que aparece depois do boot; PS/2 de verdade
/// nao e hotplug, mas a tentativa e barata e com teto).
/// Retorna o numero de bytes consumidos.
pub fn poll_hw() -> usize {
    if !MOUSE.get_state().present {
        static mut LAST_REINIT_MS: u64 = 0;
        static mut POLLS_SINCE_REINIT: u64 = 0;
        static mut REINIT_TRIES: u32 = 0;
        let now = crate::drivers::pit::now_ms();
        let due = unsafe {
            POLLS_SINCE_REINIT += 1;
            if crate::drivers::pit::tsc_hz() > 0 {
                now.wrapping_sub(LAST_REINIT_MS) >= 30_000
            } else {
                POLLS_SINCE_REINIT >= 1024
            }
        };
        if due && unsafe { REINIT_TRIES } < 3 {
            unsafe {
                LAST_REINIT_MS = now;
                POLLS_SINCE_REINIT = 0;
                REINIT_TRIES += 1;
                WAIT_BUDGET = 20_000;
            }
            let ok = mouse_init_once();
            unsafe { WAIT_BUDGET = 1_000_000; }
            if ok {
                crate::serial_write_str("[PS2] mouse PS/2 (re)init OK\n");
            }
        }
    }
    let mut n = 0;
    // Teto por chamada (flood nao prende a kpoll — ver keyboard.rs).
    while n < 256 {
        let status = inb(CMD_PORT);
        if status & STATUS_OUTPUT == 0 {
            break;
        }
        let data = inb(DATA_PORT);
        if status & STATUS_ERROR != 0 {
            if status & STATUS_AUX != 0 {
                aux_error_resync();
            } else {
                crate::keyboard::keyboard_error_resync();
            }
        } else if status & STATUS_AUX != 0 {
            feed_aux_byte(data);
        } else {
            crate::keyboard::keyboard_inject_scancode(data);
        }
        n += 1;
    }
    if n > 0 {
        pic::MOUSE_IRQ_PENDING.store(false, core::sync::atomic::Ordering::Relaxed);
    }
    n
}

/// Status cru do controlador (debug, igual a mouse.zig).
pub fn status() -> u8 {
    inb(CMD_PORT)
}
