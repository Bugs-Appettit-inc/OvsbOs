// OvsbOS ORRA - Driver de rede USB RNDIS (Fase 11, tethering USB).
//
// Parte B: driver completo em cima do transporte da parte A
// (xhci::usb_control / usb_bulk_out / usb_bulk_in_enqueue /
// usb_bulk_in_poll + buffers NET_RX_BUF 16 KiB / NET_TX_BUF 2 KiB).
// Sequencia, ver docs/rede-usb-pesquisa.md §1: INITIALIZE (1.0,
// MaxTransferSize 16384) -> QUERY OID_GEN_PHYSICAL_MEDIUM
// (opcional) -> QUERY OID_802_3_PERMANENT_ADDRESS (in_len 48) ->
// SET OID_GEN_CURRENT_PACKET_FILTER = 0x2D; TX embrulha cada quadro
// num RNDIS_PACKET_MSG (44 B); RX desembrulha todos os pacotes
// concatenados do transfer. CDC-NCM e a 2a etapa (mesmo transporte
// + set_interface).
//
// Contrato (o mesmo do virtio_net.rs, ver rede-pc-real.md §2):
// init() -> 0 / -1, ready(), mac(), send_frame(), poll_rx().
// init() e opcional como os outros drivers: -1 nao trava o boot
// e a fachada netdev tenta o proximo backend.
//
// Hotplug (minimo): o celular re-enumera ao ligar o tethering, e
// pode aparecer depois do boot. `ready()` invalida o READY se o
// slot de rede sumiu/mudou e tenta o init de novo (com throttle)
// quando um slot de rede aparece; a netdev tambem tenta o
// rndis::init() quando nenhum backend esta ativo (ver netdev.rs).
// O DHCP so consome a tentativa dele quando ha link (ver
// ensure_configured em net.rs), entao ligar o tethering depois do
// boot e rodar o nettest funciona sem rebootar.
//
// Nao validado no QEMU: nao ha celular em tethering emulado — o
// primeiro teste do RNDIS e no PC real (R4, docs/
// rede-teste-pc-real.md). No QEMU o driver so prova que nao
// atrapalha nada sem celular (init -1, boot segue).

use crate::drivers::xhci;
use crate::{serial_write_byte, serial_write_num, serial_write_str};

/// Protocolo de rede USB (o mesmo codigo do xhci::UsbDevInfo).
pub const PROTO_RNDIS: u8 = 1;
pub const PROTO_NCM: u8 = 2;

// --- Mensagens RNDIS ([MS-RNDIS]; valores da pesquisa §1) ---
const MSG_PACKET: u32 = 0x0000_0001;
const MSG_INIT: u32 = 0x0000_0002;
const MSG_QUERY: u32 = 0x0000_0004;
const MSG_SET: u32 = 0x0000_0005;
const MSG_INDICATE: u32 = 0x0000_0007;
const MSG_KEEPALIVE: u32 = 0x0000_0008;
const MSG_KEEPALIVE_C: u32 = 0x8000_0008;
const STATUS_SUCCESS: u32 = 0x0000_0000;
const STATUS_MEDIA_CONNECT: u32 = 0x4001_000B;
const STATUS_MEDIA_DISCONNECT: u32 = 0x4001_000C;

// --- OIDs ---
const OID_GEN_PHYSICAL_MEDIUM: u32 = 0x0001_0202;
const OID_802_3_PERMANENT_ADDRESS: u32 = 0x0101_0101;
const OID_GEN_CURRENT_PACKET_FILTER: u32 = 0x0001_010E;

// --- Filtro padrao do Linux (DIRECTED + ALL_MULTICAST +
// --- BROADCAST + PROMISCUOUS). Zero desliga o recebimento.
const FILTER_DEFAULT: u32 = 0x0000_002D;

// --- RPC de controle (§1.1): ate 10 GETs, 40 ms entre eles.
const CTRL_BUF_LEN: usize = 1025;
const GET_RETRIES: usize = 10;
const MAX_TRANSFER_SIZE: u32 = 16384;
const MIN_DEV_TRANSFER_SIZE: u32 = 1558; // quadro cheio + 44 B
const REINIT_THROTTLE_MS: u64 = 2000;

/// Buffer de controle RNDIS (1025 B, a spec exige >= 1024 p/ as
/// respostas; o CTRL_BUF do xhci tem so 256 B — nao serve).
/// Estatico, VA == PA, como os demais buffers do kernel.
static mut RNDIS_CTRL_BUF: [u8; CTRL_BUF_LEN] = [0; CTRL_BUF_LEN];

/// Estado do driver.
static mut READY: bool = false;
static mut SLOT: u32 = 0;
static mut COMM_IFACE: u8 = 0;
static mut BULK_OUT_EP: u8 = 0;
static mut BULK_IN_EP: u8 = 0;
static mut MAC: [u8; 6] = [0; 6];
/// Proximo request_id (comeca em 1, nunca 0; incrementa a cada
/// comando — HALT/RESET nao usam, e nao os enviamos).
static mut XID: u32 = 1;
/// Ha um bulk IN assincrono enfileirado no NET_RX_BUF.
static mut RX_IN_FLIGHT: bool = false;
/// Throttle de re-tentativa do init (ver init()).
static mut LAST_ATTEMPT_MS: u64 = 0;
static mut LAST_ATTEMPT_SLOT: u32 = 0;

// --- Acesso ao RNDIS_CTRL_BUF (volatile, como o xhci faz) ---

fn ctrl_ptr() -> *mut u8 {
    core::ptr::addr_of_mut!(RNDIS_CTRL_BUF).cast::<u8>()
}

fn ctrl_pa() -> u64 {
    core::ptr::addr_of!(RNDIS_CTRL_BUF) as u64
}

fn cb_rd32(off: usize) -> u32 {
    let p = core::ptr::addr_of!(RNDIS_CTRL_BUF).cast::<u8>();
    let mut b = [0u8; 4];
    for i in 0..4 {
        b[i] = unsafe { core::ptr::read_volatile(p.add(off + i)) };
    }
    u32::from_le_bytes(b)
}

fn cb_wr32(off: usize, v: u32) {
    let p = ctrl_ptr();
    for (i, byte) in v.to_le_bytes().iter().enumerate() {
        unsafe { core::ptr::write_volatile(p.add(off + i), *byte) };
    }
}

fn cb_zero(len: usize) {
    unsafe { core::ptr::write_bytes(ctrl_ptr(), 0, len) };
}

fn log_mac(mac: &[u8; 6]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, b) in mac.iter().enumerate() {
        if i > 0 {
            serial_write_byte(b':');
        }
        serial_write_byte(HEX[(b >> 4) as usize]);
        serial_write_byte(HEX[(b & 0x0F) as usize]);
    }
}

/// Espera ~40 ms entre tentativas do GET: usa o PIT quando ele
/// anda (runtime) e um teto de spins quando esta congelado (init —
/// ver wait_for no xhci.rs: no kmain as interrupcoes estao
/// desligadas e o now_ms() nao avanca). E pacing, nao
/// temporizacao exata — o dispositivo so responde STALL quando
/// nao ha resposta, entao errar o intervalo nao quebra nada.
fn delay_40ms() {
    let start = crate::drivers::pit::now_ms();
    let mut spins = 0u32;
    while crate::drivers::pit::now_ms().wrapping_sub(start) < 40 {
        core::hint::spin_loop();
        spins += 1;
        if spins >= 200_000 {
            break;
        }
    }
}

/// RPC de controle RNDIS (§1.1 da pesquisa): a mensagem ja esta
/// montada no RNDIS_CTRL_BUF (`msg_len` bytes, tipo `msg_type` —
/// o RequestID no offset 8 e preenchido aqui com o xid). Envia
/// por SEND_ENCAPSULATED_COMMAND e faz ate 10
/// GET_ENCAPSULATED_RESPONSE (40 ms entre tentativas). STALL ou
/// outro erro no GET = "sem resposta ainda" (tenta de novo);
/// timeout de controle (-110) aborta na hora — dispositivo morto.
/// Mensagens nao solicitadas no polling: INDICATE (so loga o
/// connect/disconnect) e KEEPALIVE do dispositivo (responde
/// KEEPALIVE_C na hora). Devolve o MessageLength da resposta (que
/// fica no RNDIS_CTRL_BUF) ou -errno.
fn rndis_command(msg_type: u32, msg_len: usize) -> Result<usize, i32> {
    let slot = unsafe { SLOT };
    let comm = unsafe { COMM_IFACE };
    let xid = unsafe { XID };
    unsafe {
        XID = XID.wrapping_add(1);
        if XID == 0 {
            XID = 1;
        }
    }
    cb_wr32(8, xid);
    // SEND_ENCAPSULATED_COMMAND (0x00): OUT, class, interface.
    let setup_send: [u8; 8] = [
        0x21,
        0x00,
        0,
        0,
        comm,
        0,
        (msg_len & 0xFF) as u8,
        (msg_len >> 8) as u8,
    ];
    xhci::usb_control(slot, setup_send, ctrl_pa(), msg_len, false)?;
    let expect = msg_type | 0x8000_0000;
    for attempt in 0..GET_RETRIES {
        if attempt > 0 {
            delay_40ms();
        }
        // GET_ENCAPSULATED_RESPONSE (0x01): IN, class, interface,
        // wLength 1025.
        let setup_get: [u8; 8] = [0xA1, 0x01, 0, 0, comm, 0, 0x01, 0x04];
        match xhci::usb_control(slot, setup_get, ctrl_pa(), CTRL_BUF_LEN, true) {
            Err(e) => {
                if e == -110 {
                    // Timeout de controle: o dispositivo nao
                    // responde mais — nao adianta repetir o GET.
                    return Err(-110);
                }
                // STALL e afins: sem resposta ainda (ver §1.1).
                continue;
            }
            Ok(n) => {
                if n < 8 {
                    // Menos que um cabecalho: trata como o Linux
                    // ("provavelmente protocol stall, ignorar").
                    continue;
                }
                let rtype = cb_rd32(0);
                let rlen = cb_rd32(4) as usize;
                if rlen < 8 || rlen > n || rlen > CTRL_BUF_LEN {
                    continue;
                }
                if rtype == MSG_INDICATE {
                    let st = cb_rd32(12);
                    if st == STATUS_MEDIA_CONNECT {
                        serial_write_str("[NET] rndis: media connect\n");
                    } else if st == STATUS_MEDIA_DISCONNECT {
                        serial_write_str("[NET] rndis: media disconnect\n");
                    }
                    continue;
                }
                if rtype == MSG_KEEPALIVE {
                    // O gadget nunca inicia KEEPALIVE sozinho, mas
                    // se mandar um, responder e obrigatorio.
                    let rid = cb_rd32(8);
                    cb_wr32(0, MSG_KEEPALIVE_C);
                    cb_wr32(4, 16);
                    cb_wr32(8, rid);
                    cb_wr32(12, STATUS_SUCCESS);
                    let setup: [u8; 8] = [0x21, 0x00, 0, 0, comm, 0, 16, 0];
                    let _ = xhci::usb_control(slot, setup, ctrl_pa(), 16, false);
                    continue;
                }
                if rtype != expect || cb_rd32(8) != xid {
                    continue;
                }
                let status = cb_rd32(12);
                if status != STATUS_SUCCESS {
                    serial_write_str("[NET] rndis: comando status=0x");
                    serial_write_num(status as usize);
                    serial_write_str("\n");
                    return Err(-5); // EIO
                }
                return Ok(rlen);
            }
        }
    }
    serial_write_str("[NET] rndis: sem resposta ao comando\n");
    Err(-110) // ETIMEDOUT
}

/// INITIALIZE (1.0, MaxTransferSize 16384). Devolve o
/// MaxTransferSize do dispositivo (o maximo que o host pode enviar
/// num unico bulk OUT) ou -errno.
fn rndis_initialize() -> Result<u32, i32> {
    cb_zero(24);
    cb_wr32(0, MSG_INIT);
    cb_wr32(4, 24);
    cb_wr32(12, 1); // MajorVersion 1.0
    cb_wr32(16, 0); // MinorVersion
    cb_wr32(20, MAX_TRANSFER_SIZE);
    let rlen = rndis_command(MSG_INIT, 24)?;
    if rlen < 52 {
        return Err(-5);
    }
    Ok(cb_rd32(36))
}

/// QUERY de um OID: monta a mensagem com `in_len` bytes de payload
/// de entrada (zerados) e copia o payload da resposta p/ `out`.
/// Devolve o tamanho do payload ou -errno. O payload da resposta
/// esta em 8 + InformationBufferOffset, com
/// InformationBufferLength bytes.
fn rndis_query(oid: u32, in_len: usize, out: &mut [u8]) -> Result<usize, i32> {
    let msg_len = 28 + in_len;
    cb_zero(msg_len);
    cb_wr32(0, MSG_QUERY);
    cb_wr32(4, msg_len as u32);
    cb_wr32(12, oid);
    cb_wr32(16, in_len as u32);
    cb_wr32(20, 20); // payload no byte 28 = 8 + 20
    cb_wr32(24, 0); // DeviceVcHandle
    let rlen = rndis_command(MSG_QUERY, msg_len)?;
    if rlen < 24 {
        return Err(-5);
    }
    let ilen = cb_rd32(16) as usize;
    let ioff = cb_rd32(20) as usize;
    // offset + len + 8 dentro da resposta, sem overflow de u32.
    let end = match ioff
        .checked_add(ilen)
        .and_then(|s| s.checked_add(8))
    {
        Some(e) => e,
        None => return Err(-5),
    };
    if end > rlen || ilen > out.len() {
        return Err(-5);
    }
    let src = core::ptr::addr_of!(RNDIS_CTRL_BUF).cast::<u8>();
    for i in 0..ilen {
        out[i] = unsafe { core::ptr::read_volatile(src.add(8 + ioff + i)) };
    }
    Ok(ilen)
}

/// SET OID_GEN_CURRENT_PACKET_FILTER = `filter` (liga o
/// recebimento quando != 0).
fn rndis_set_filter(filter: u32) -> Result<(), i32> {
    cb_zero(32);
    cb_wr32(0, MSG_SET);
    cb_wr32(4, 32);
    cb_wr32(12, OID_GEN_CURRENT_PACKET_FILTER);
    cb_wr32(16, 4);
    cb_wr32(20, 20); // payload no byte 28
    cb_wr32(24, 0);
    cb_wr32(28, filter);
    let rlen = rndis_command(MSG_SET, 32)?;
    if rlen < 16 {
        return Err(-5);
    }
    Ok(())
}

/// Tenta subir a rede USB (tethering do celular). 0 = OK, -1 = sem
/// celular/falha (o boot segue e a netdev tenta o proximo backend).
/// Idempotente: com READY, devolve 0 sem refazer o handshake.
pub fn init() -> i32 {
    if unsafe { READY } {
        return 0;
    }
    let slot = xhci::usbnet_slot();
    if slot == 0 {
        return -1; // sem celular/rede USB — o boot segue
    }
    // Throttle de re-tentativa: no maximo 1 tentativa a cada 2 s
    // por slot. O init e chamado de novo pelo ready()/poll_rx()
    // (gancho de hotplug) — sem throttle, cada poll_rx tentaria o
    // handshake inteiro num celular que nao responde. Troca de
    // slot (re-enumeracao) tenta na hora, sem esperar o throttle.
    let now = crate::drivers::pit::now_ms();
    unsafe {
        if slot == LAST_ATTEMPT_SLOT && now.wrapping_sub(LAST_ATTEMPT_MS) < REINIT_THROTTLE_MS {
            return -1;
        }
        LAST_ATTEMPT_SLOT = slot;
        LAST_ATTEMPT_MS = now;
    }
    let (proto, comm, out_ep, in_ep) = match xhci::usbnet_info(slot) {
        Some(v) => v,
        None => return -1,
    };
    if proto != PROTO_RNDIS {
        // CDC-NCM (proto 2): detectado na enumeracao, mas o driver
        // e a 2a etapa — a netdev tenta o proximo backend.
        serial_write_str("[NET] rndis: slot=");
        serial_write_num(slot as usize);
        serial_write_str(" e NCM (proto=2) — sem driver ainda\n");
        return -1;
    }
    if out_ep == 0 || in_ep == 0 {
        return -1;
    }
    unsafe {
        SLOT = slot;
        COMM_IFACE = comm;
        BULK_OUT_EP = out_ep;
        BULK_IN_EP = in_ep;
    }
    serial_write_str("[NET] rndis: init slot=");
    serial_write_num(slot as usize);
    serial_write_str(" comm=");
    serial_write_num(comm as usize);
    serial_write_str(" out=0x");
    serial_write_num(out_ep as usize);
    serial_write_str(" in=0x");
    serial_write_num(in_ep as usize);
    serial_write_str("\n");
    // 1. INITIALIZE (1.0, MaxTransferSize 16384).
    let dev_max = match rndis_initialize() {
        Ok(m) => m,
        Err(e) => {
            serial_write_str("[NET] rndis: INITIALIZE falhou err=");
            serial_write_num((-e) as usize);
            serial_write_str("\n");
            return -1;
        }
    };
    serial_write_str("[NET] rndis: dev MaxTransferSize=");
    serial_write_num(dev_max as usize);
    serial_write_str("\n");
    if dev_max < MIN_DEV_TRANSFER_SIZE {
        // Um quadro Ethernet cheio (1514 B) + 44 B nao caberia num
        // unico bulk OUT — sem TX util, falhar o init.
        serial_write_str("[NET] rndis: MaxTransferSize < 1558\n");
        return -1;
    }
    // 2. QUERY do meio fisico (opcional — tolerar falha).
    let mut medium = [0u8; 4];
    match rndis_query(OID_GEN_PHYSICAL_MEDIUM, 4, &mut medium) {
        Ok(_) => {
            serial_write_str("[NET] rndis: meio fisico=");
            serial_write_num(u32::from_le_bytes(medium) as usize);
            serial_write_str("\n");
        }
        Err(_) => {
            serial_write_str("[NET] rndis: QUERY meio fisico falhou (tolerado)\n");
        }
    }
    // 3. QUERY do MAC (obrigatorio — in_len 48, ver §1.4).
    let mut mac = [0u8; 6];
    match rndis_query(OID_802_3_PERMANENT_ADDRESS, 48, &mut mac) {
        Ok(n) if n == 6 => {
            unsafe { MAC = mac };
        }
        _ => {
            serial_write_str("[NET] rndis: QUERY MAC falhou\n");
            return -1;
        }
    }
    // 4. SET do packet filter (liga o recebimento).
    if rndis_set_filter(FILTER_DEFAULT).is_err() {
        serial_write_str("[NET] rndis: SET packet filter falhou\n");
        return -1;
    }
    // 5. Enfileira o primeiro bulk IN assincrono (RX).
    match xhci::usb_bulk_in_enqueue(slot, in_ep, xhci::net_rx_buf_pa(), xhci::NET_RX_BUF_LEN) {
        Ok(_) => unsafe { RX_IN_FLIGHT = true },
        Err(e) => {
            serial_write_str("[NET] rndis: bulk IN inicial falhou err=");
            serial_write_num((-e) as usize);
            serial_write_str("\n");
            return -1;
        }
    }
    unsafe { READY = true };
    serial_write_str("[NET] rndis pronto mac=");
    let mac = unsafe { MAC };
    log_mac(&mac);
    serial_write_str("\n");
    0
}

/// A interface esta pronta (init OK + link)? Se o slot de rede
/// sumiu ou mudou (o celular re-enumera ao ligar/desligar o
/// tethering), invalida o READY; se ha um slot de rede e nao
/// estamos prontos, tenta o init (lazy, com throttle).
pub fn ready() -> bool {
    unsafe {
        if READY {
            let cur = xhci::usbnet_slot();
            if cur == 0 || cur != SLOT {
                READY = false;
                RX_IN_FLIGHT = false;
            } else {
                return true;
            }
        }
    }
    if xhci::usbnet_slot() != 0 {
        return init() == 0;
    }
    false
}

/// MAC da interface (via QUERY OID_802_3_PERMANENT_ADDRESS).
/// Zeros antes do init.
pub fn mac() -> [u8; 6] {
    unsafe { MAC }
}

/// Envia um quadro Ethernet completo: embrulha num
/// RNDIS_PACKET_MSG (44 B) no NET_TX_BUF e manda por bulk OUT
/// sincrono. 0 ou -1.
pub fn send_frame(frame: &[u8]) -> i32 {
    if !ready() {
        return -1;
    }
    if frame.is_empty() || frame.len() > 1514 {
        return -1;
    }
    let (slot, out_ep) = unsafe { (SLOT, BULK_OUT_EP) };
    let total = 44 + frame.len();
    let tx = xhci::net_tx_buf_ptr();
    unsafe {
        core::ptr::write_bytes(tx, 0, 44);
        let w32 = |off: usize, v: u32| {
            for (i, b) in v.to_le_bytes().iter().enumerate() {
                core::ptr::write_volatile(tx.add(off + i), *b);
            }
        };
        w32(0, MSG_PACKET);
        w32(4, total as u32);
        w32(8, 36); // DataOffset: quadro em 8 + 36 = byte 44
        w32(12, frame.len() as u32);
        // OOBData*, PerPacketInfo*, VcHandle, Reserved ficam 0.
        core::ptr::copy_nonoverlapping(frame.as_ptr(), tx.add(44), frame.len());
    }
    // Sem ZLP: o dispositivo sabe o fim do transfer pelo msg_len.
    match xhci::usb_bulk_out(slot, out_ep, xhci::net_tx_buf_pa(), total) {
        Ok(_) => 0,
        Err(e) => {
            serial_write_str("[NET] rndis: bulk OUT falhou err=");
            serial_write_num((-e) as usize);
            serial_write_str("\n");
            -1
        }
    }
}

/// Desembrulha os pacotes de um transfer bulk IN (§1.8): loop por
/// todos os RNDIS_PACKET_MSG concatenados, com as validacoes do
/// Linux (msg_type PACKET, msg_len dentro do transfer, data_offset
/// + data_len + 8 <= msg_len sem overflow). Pacote invalido:
/// conta o erro e descarta o resto do transfer. Cada quadro valido
/// vai p/ net::rx_frame.
fn rndis_rx(buf: *const u8, len: usize) {
    let mut off = 0usize;
    while len - off >= 8 {
        let rd32 = |o: usize| -> u32 {
            let mut b = [0u8; 4];
            for i in 0..4 {
                b[i] = unsafe { core::ptr::read_volatile(buf.add(o + i)) };
            }
            u32::from_le_bytes(b)
        };
        let msg_type = rd32(off);
        let msg_len = rd32(off + 4) as usize;
        if msg_type != MSG_PACKET {
            serial_write_str("[NET] rndis: RX msg_type != PACKET, descartando resto\n");
            return;
        }
        if msg_len < 44 || msg_len > len - off {
            serial_write_str("[NET] rndis: RX msg_len invalido, descartando resto\n");
            return;
        }
        let data_off = rd32(off + 8) as usize;
        let data_len = rd32(off + 12) as usize;
        let end = match data_off
            .checked_add(data_len)
            .and_then(|s| s.checked_add(8))
        {
            Some(e) => e,
            None => {
                serial_write_str("[NET] rndis: RX data offset/len com overflow\n");
                return;
            }
        };
        if end > msg_len || data_len < 14 || data_len > 1514 {
            serial_write_str("[NET] rndis: RX data invalido, descartando resto\n");
            return;
        }
        // rx_frame copia/processa o quadro na hora — o ponteiro
        // p/ dentro do NET_RX_BUF e valido ate o re-enfileirar.
        crate::net::rx_frame(unsafe { buf.add(off + 8 + data_off) }, data_len);
        off += msg_len;
    }
}

/// Drena o bulk IN assincrono -> desembrulha -> net::rx_frame.
/// Nunca bloqueia: se nao ha bulk IN em voo, enfileira um; se o
/// em voo completou, processa e re-enfileira em seguida. Se o
/// slot sumiu, invalida o READY (o proximo ready() tenta o init
/// de novo quando o celular reaparecer).
pub fn poll_rx() {
    if !ready() {
        return;
    }
    let (slot, in_ep) = unsafe { (SLOT, BULK_IN_EP) };
    if !unsafe { RX_IN_FLIGHT } {
        match xhci::usb_bulk_in_enqueue(slot, in_ep, xhci::net_rx_buf_pa(), xhci::NET_RX_BUF_LEN) {
            Ok(_) => unsafe { RX_IN_FLIGHT = true },
            Err(_) => {} // tenta de novo no proximo poll_rx
        }
        return;
    }
    match xhci::usb_bulk_in_poll(slot) {
        None => {} // ainda em voo
        Some(Ok(n)) => {
            unsafe { RX_IN_FLIGHT = false };
            if n > 0 {
                rndis_rx(xhci::net_rx_buf_ptr(), n);
            }
            // Re-enfileira em seguida (so se o slot continua o
            // mesmo — ready() revalida e invalida se mudou).
            if ready() {
                let (slot2, in_ep2) = unsafe { (SLOT, BULK_IN_EP) };
                match xhci::usb_bulk_in_enqueue(
                    slot2,
                    in_ep2,
                    xhci::net_rx_buf_pa(),
                    xhci::NET_RX_BUF_LEN,
                ) {
                    Ok(_) => unsafe { RX_IN_FLIGHT = true },
                    Err(_) => {} // proximo poll_rx tenta de novo
                }
            }
        }
        Some(Err(e)) => {
            unsafe { RX_IN_FLIGHT = false };
            serial_write_str("[NET] rndis: bulk IN falhou err=");
            serial_write_num((-e) as usize);
            serial_write_str("\n");
            // Nao re-enfileirar agora: se o slot sumiu, o proximo
            // ready() invalida o READY; se foi erro transitorio, o
            // proximo poll_rx enfileira de novo.
        }
    }
}
