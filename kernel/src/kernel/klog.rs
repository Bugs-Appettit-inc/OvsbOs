// OvsbOS ORRA - Anel de log do kernel (Fase 8 item 30).
//
// O `dmesg` do Linux le o anel de printk via syslog(2) (klogctl).
// Aqui o anel e alimentado por `serial_write_byte` / `serial_putchar`
// (main.rs): TODO byte que o kernel imprime no serial entra no anel.
// A saida de userspace (write em fd 1/2, eco de teclado) NAO entra —
// ela usa `serial_outb_raw` (main.rs) e nao passa por aqui, como no
// Linux (printk != stdout de processo).
//
// Anel de 64 KiB, overwrite-oldest: quando enche, o byte mais antigo
// sai. `read_pos` marca ate onde o syslog(2) acao 2 (READ) ja
// consumiu; a acao 3 (READ_ALL) ignora o `read_pos` e devolve os
// ultimos N bytes do anel (como o Linux).
//
// **Caminho do Codigo:** `src/kernel/klog.rs`
// **Depende de:** [main.rs](main.rs.md) (serial_write_byte/serial_putchar)
// **E dependencia de:** [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md) (syscall 103)

use spin::Mutex;

pub const KLOG_SIZE: usize = 65536;

struct Klog {
    buf: [u8; KLOG_SIZE],
    /// Proximo slot a escrever (total de bytes ja escritos, sem teto).
    head: u64,
    /// Ate onde a acao READ (2) ja consumiu (total de bytes).
    read_pos: u64,
}

static KLOG: Mutex<Klog> = Mutex::new(Klog {
    buf: [0; KLOG_SIZE],
    head: 0,
    read_pos: 0,
});

/// Empurra um byte no anel (chamado pelo serial do kernel).
pub fn push_byte(b: u8) {
    let mut k = KLOG.lock();
    let slot = (k.head % KLOG_SIZE as u64) as usize;
    k.buf[slot] = b;
    k.head += 1;
}

/// Bytes ainda nao consumidos pela acao READ (2).
pub fn unread_len() -> usize {
    let k = KLOG.lock();
    // O anel so guarda os ultimos KLOG_SIZE bytes: nao prometer
    // mais que isso (nem estourar se read_pos ficou p/ tras).
    core::cmp::min(k.head.saturating_sub(k.read_pos), KLOG_SIZE as u64) as usize
}

/// Tamanho total do buffer (acao SIZE_BUFFER = 10).
pub fn total_len() -> usize {
    KLOG_SIZE
}

/// Le ate `max` bytes NAO consumidos e avanca o `read_pos` (acao 2,
/// READ — destrutiva, como o Linux). Devolve os bytes lidos.
pub fn read_unread(out: &mut [u8]) -> usize {
    let mut k = KLOG.lock();
    // O anel so guarda os ultimos 64 KiB: se o leitor ficou muito
    // para tras, o `read_pos` aponta p/ bytes ja sobrescritos — pula
    // p/ o inicio do que ainda existe ANTES de medir o disponivel.
    // (Antes: avail era medido pre-clamp e n podia passar do head,
    // lendo bytes velhos do anel e empurrando read_pos p/ alem do
    // head — o proximo head-read_pos estourava.)
    let oldest = k.head.saturating_sub(KLOG_SIZE as u64);
    if k.read_pos < oldest {
        k.read_pos = oldest;
    }
    let avail = (k.head - k.read_pos) as usize;
    let n = core::cmp::min(out.len(), avail);
    let start = k.read_pos;
    for i in 0..n {
        let slot = ((start + i as u64) % KLOG_SIZE as u64) as usize;
        out[i] = k.buf[slot];
    }
    k.read_pos += n as u64;
    n
}

/// Le ate `max` bytes do fim do anel SEM consumir (acao 3, READ_ALL,
/// e 4, READ_CLEAR — a 4 limpa depois, ver `clear`). Devolve os bytes.
pub fn read_all(out: &mut [u8]) -> usize {
    let k = KLOG.lock();
    let total = core::cmp::min(k.head as usize, KLOG_SIZE);
    let n = core::cmp::min(out.len(), total);
    let start = k.head - n as u64;
    for i in 0..n {
        let slot = ((start + i as u64) % KLOG_SIZE as u64) as usize;
        out[i] = k.buf[slot];
    }
    n
}

/// Limpa o anel (acoes 4 e 5): tudo ja lido.
pub fn clear() {
    let mut k = KLOG.lock();
    k.read_pos = k.head;
}
