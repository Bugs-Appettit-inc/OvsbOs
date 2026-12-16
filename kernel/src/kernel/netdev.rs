// OvsbOS ORRA - Fachada de dispositivo de rede (Fase 11 parte A).
//
// Antes, `net.rs` chamava `virtio_net::` direto — nao havia um
// "dispositivo de rede". A fachada guarda qual backend esta ativo
// e expoe o mesmo contrato da §2 de docs/rede-pc-real.md
// (`ready() / mac() / send_frame() / poll_rx()`); `net.rs` passa
// a chamar `netdev::` e nao sabe mais qual driver esta por baixo.
//
// Ordem de tentativa no `init()` (PC real, depois da correcao de
// 2026-12-12): **rede USB (RNDIS, depois NCM) -> NIC Ethernet
// (fallback) -> virtio-net (so existe no QEMU)**. Cada `init()`
// devolve -1 se o hardware nao existir e o boot segue — a ordem
// importa porque os dois podem existir ao mesmo tempo no PC real
// (celular espetado + placa Ethernet com cabo) e o caminho
// principal tem que ser o do celular.
//
// Estado nesta parte B: o RNDIS existe como backend real
// (drivers/rndis.rs — INITIALIZE -> QUERY do MAC -> SET do filtro
// + TX/RX por bulk). O NIC entra no R5 (e1000e/r8169, conforme o
// `lspci` — sem driver ainda, o passo 2 e so um comentario).
// O `init()` tem que ser chamado DEPOIS do `xhci::init()` (ver
// main.rs): a rede USB so e detectada na enumeracao. Alem disso,
// `ready()`/`poll_rx()` tentam subir a rede USB quando nenhum
// backend esta ativo (hotplug — o tethering pode ter sido ligado
// depois do boot; ver rndis::ready()).
//
// Modelo de execucao (vale p/ qualquer backend): polling puro,
// sem IRQ — o `poll_rx()` e chamado por `net::net_poll()` dentro
// dos loops de espera das syscalls.
//
// **Caminho do Codigo:** `src/kernel/netdev.rs`
// **Depende de:** [../drivers/rndis.rs](../drivers/rndis.rs)
//   (stub na parte A), [../drivers/virtio_net.rs](../drivers/virtio_net.rs)
// **E dependencia de:** [net.rs](net.rs) (toda a pilha TCP/IP)

use crate::drivers::{rndis, virtio_net};

/// Backend ativo: 0 = nenhum, 1 = rede USB, 2 = NIC, 3 = virtio-net.
static mut ACTIVE: u8 = 0;

/// Nome do backend ativo (p/ o log do boot).
pub fn backend_name() -> &'static str {
    unsafe {
        match ACTIVE {
            1 => "usbnet",
            2 => "nic",
            3 => "virtio-net",
            _ => "nenhum",
        }
    }
}

/// Inicializa os backends em ordem (rede USB -> NIC -> virtio-net).
/// 0 = algum backend subiu, -1 = nenhum (o boot segue sem rede;
/// o DHCP roda preguicoso e devolve ENETUNREACH).
pub fn init() -> i32 {
    // 1. Rede USB (tethering do celular — caminho principal no PC
    //    real). Parte B: driver RNDIS completo.
    if rndis::init() == 0 {
        unsafe {
            ACTIVE = 1;
        }
        crate::serial_write_str("[NET] backend ativo: usbnet\n");
        return 0;
    }
    // 2. NIC Ethernet (fallback — driver e1000e/r8169, R5 de
    //    docs/rede-pc-real.md; sem driver ainda, nada a tentar).
    // 3. virtio-net (QEMU).
    if virtio_net::init() == 0 {
        unsafe {
            ACTIVE = 3;
        }
        crate::serial_write_str("[NET] backend ativo: virtio-net\n");
        return 0;
    }
    unsafe {
        ACTIVE = 0;
    }
    -1
}

/// O backend ativo esta pronto?
///
/// Hotplug (Fase 11 parte B): o tethering pode ter sido ligado
/// depois do boot — se nenhum backend esta ativo, tenta subir a
/// rede USB aqui (o rndis::init() tem throttle proprio, entao
/// chamar a cada ready() nao custa um handshake por vez). Sem
/// isso, a netdev ficaria em ACTIVE=0 p/ sempre e o rndis::ready()
/// nunca seria chamado.
pub fn ready() -> bool {
    unsafe {
        if ACTIVE == 0 && rndis::init() == 0 {
            ACTIVE = 1;
            crate::serial_write_str("[NET] backend ativo: usbnet\n");
        }
        match ACTIVE {
            1 => rndis::ready(),
            3 => virtio_net::ready(),
            _ => false,
        }
    }
}

/// MAC da interface ativa (zeros sem backend).
pub fn mac() -> [u8; 6] {
    unsafe {
        match ACTIVE {
            1 => rndis::mac(),
            3 => virtio_net::mac(),
            _ => [0; 6],
        }
    }
}

/// Envia um quadro Ethernet completo pelo backend ativo.
/// 0 ou -1 (sem backend).
pub fn send_frame(frame: &[u8]) -> i32 {
    unsafe {
        match ACTIVE {
            1 => rndis::send_frame(frame),
            3 => virtio_net::send_frame(frame),
            _ => -1,
        }
    }
}

/// Drena o RX do backend ativo (-> `net::rx_frame` por quadro).
/// Mesmo gancho de hotplug do ready(): sem backend ativo, tenta
/// subir a rede USB (o celular pode ter aparecido depois do boot).
pub fn poll_rx() {
    unsafe {
        if ACTIVE == 0 && rndis::init() == 0 {
            ACTIVE = 1;
            crate::serial_write_str("[NET] backend ativo: usbnet\n");
        }
        match ACTIVE {
            1 => rndis::poll_rx(),
            3 => virtio_net::poll_rx(),
            _ => {}
        }
    }
}
