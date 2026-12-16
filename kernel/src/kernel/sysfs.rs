//! /sys dinamico (Fase 6 item 29 do roadmap): arvore de dispositivos.
//!
//! Antes o /sys era so o minimo p/ o libdrm (/sys/dev/char/226:0 e
//! 226:128, estaticos em syscalls.rs — INTACTOS aqui). Agora ha uma
//! arvore de verdade, varrida do hardware a cada acesso:
//!
//! - /sys/devices/pci0000:00/0000:00:DD.F/ — um diretorio por
//!   dispositivo PCI presente (bus 0, funcao 0), com vendor, device,
//!   class e uevent (com o slot real e o DRIVER, quando conhecido),
//!   mais os subdiretorios por classe: drm/card0 (GPU), block/vda
//!   (virtio-blk), net/eth0 (virtio-net), usb1/1-<porta> (xHCI +
//!   dispositivos USB presentes, com idVendor/idProduct).
//! - /sys/dev/block/8:0 e 8:16 (vda/sdb), /sys/block/vda e sdb,
//!   /sys/class/block/vda e sdb (dev, size, uevent, removable),
//!   /sys/class/net/eth0 (address, mtu, operstate, uevent).
//!
//! Os arquivos sao gerados na leitura (como o /proc) e tem st_size
//! 4096 (convencao do sysfs do Linux — o conteudo real e menor).
//!
//! Limitacoes honestas:
//! - /sys/class/* sao diretorios de verdade, nao symlinks como no
//!   Linux (que aponta p/ ../../devices/...). O conteudo e o mesmo;
//!   uma ferramenta que exija symlink (readlink) vera um diretorio.
//! - /sys/block/vda nao tem o subdiretorio `device` (symlink p/ o
//!   PCI no Linux); o caminho do device esta no uevent.
//! - So o barramento 0, funcao 0, e varrido (os dispositivos do
//!   QEMU sao funcao unica); multifuncao e outros barramentos nao
//!   aparecem.
//! - `operstate` e up quando ha IP (DHCP feito), down caso contrario
//!   (o kernel nao ve o link fisico do virtio-net).
//!
//! **Caminho do Codigo:** `src/kernel/sysfs.rs`
//! **Depende de:** [pci.rs](../drivers/pci.rs) (scan),
//!   [xhci.rs](../drivers/xhci.rs) (dispositivos USB e pendrive),
//!   [block.rs](block.rs) (capacidade do vda),
//!   [net.rs](net.rs) (MAC/IP da eth0).
//! **E dependencia de:** [syscalls.rs](../compat/linux/syscalls.rs)
//!   (resolve_path/stat/read/getdents/open do /sys dinamico) e
//!   [syscall.rs](syscall.rs) (do_read/do_lseek/fd_stat/poll do
//!   FD_SYSDYN).

use core::fmt::Write as _;

use crate::drivers::pci::{self, PciDev};
use crate::drivers::xhci::{self, UsbDevInfo};

// --- Ids de arquivo (vau no `sock` do FD_SYSDYN) ---
//
// bits 0..7 = a (devfn | minor | porta), bits 8..11 = filekind,
// bits 12..13 = area. O `a` cabe em 8 bits: devfn (dev<<3|func,
// dev < 32), minor (0/16), porta USB (< 8).

/// Areas (bits 12..13 do id).
pub const SYS_AREA_PCI: u8 = 0;
pub const SYS_AREA_BLOCK: u8 = 1;
pub const SYS_AREA_NET: u8 = 2;
pub const SYS_AREA_USB: u8 = 3;

/// Filekinds PCI: 0 vendor, 1 device, 2 class, 3 uevent,
/// 4 dev do drm/card0.
pub const PCI_VENDOR: u8 = 0;
pub const PCI_DEVICE: u8 = 1;
pub const PCI_CLASS: u8 = 2;
pub const PCI_UEVENT: u8 = 3;
pub const PCI_DRM_DEV: u8 = 4;

/// Filekinds bloco: 0 dev, 1 size, 2 uevent, 3 removable.
pub const BLK_DEV: u8 = 0;
pub const BLK_SIZE: u8 = 1;
pub const BLK_UEVENT: u8 = 2;
pub const BLK_REMOVABLE: u8 = 3;

/// Filekinds rede: 0 address, 1 mtu, 2 operstate, 3 uevent.
pub const NET_ADDRESS: u8 = 0;
pub const NET_MTU: u8 = 1;
pub const NET_OPERSTATE: u8 = 2;
pub const NET_UEVENT: u8 = 3;

/// Filekinds USB: 0 idVendor, 1 idProduct, 2 bDeviceClass, 3 uevent.
pub const USB_VENDOR: u8 = 0;
pub const USB_PRODUCT: u8 = 1;
pub const USB_CLASS: u8 = 2;
pub const USB_UEVENT: u8 = 3;

pub fn sys_file_id(area: u8, a: u16, filekind: u8) -> u16 {
    ((area as u16) << 12) | ((filekind as u16) << 8) | (a & 0xFF)
}

pub fn sys_file_decode(id: u16) -> (u8, u16, u8) {
    (
        ((id >> 12) & 0x3) as u8,
        (id & 0xFF) as u16,
        ((id >> 8) & 0xF) as u8,
    )
}

// --- Kinds de diretorio dinamico (vau no VfsNode::SysDynDir) ---

/// Diretorio de um dispositivo PCI (a = devfn).
pub const SD_PCI_DEV: u8 = 0;
/// .../drm (a = devfn da GPU).
pub const SD_PCI_DRM: u8 = 1;
/// .../drm/card0 (a = devfn da GPU).
pub const SD_PCI_DRM_CARD: u8 = 2;
/// .../block (a = devfn do virtio-blk).
pub const SD_PCI_BLOCK: u8 = 3;
/// .../net (a = devfn do virtio-net).
pub const SD_PCI_NET: u8 = 4;
/// .../usb1 (a = devfn do xHCI).
pub const SD_PCI_USB: u8 = 5;
/// Diretorio de um disco (a = minor: 0 vda, 16 sdb). Serve p/
/// /sys/block/vda, /sys/dev/block/8:0, /sys/class/block/vda e
/// .../block/vda (mesmo conteudo, varios caminhos).
pub const SD_BLOCK: u8 = 6;
/// Diretorio da eth0 (a = 0). Serve p/ /sys/class/net/eth0 e
/// .../net/eth0.
pub const SD_NET: u8 = 7;
/// Diretorio de um dispositivo USB (a = porta). Filhos: 1-<porta>
pub const SD_USB_CHILD: u8 = 8;

/// Inodes do /sys dinamico.
pub fn sys_dir_ino(kind: u8, a: u16) -> u64 {
    50000 + kind as u64 * 256 + a as u64
}
pub fn sys_file_ino(id: u16) -> u64 {
    60000 + id as u64
}

/// FD_DIR `sock` de um diretorio dinamico do /sys (3000 + kind*256
/// + a) — o inverso e dir_sock_decode().
pub fn dir_sock(kind: u8, a: u16) -> u16 {
    3000 + kind as u16 * 256 + (a & 0xFF)
}

pub fn dir_sock_decode(sock: u16) -> Option<(u8, u16)> {
    if sock < 3000 {
        return None;
    }
    let v = sock - 3000;
    Some(((v / 256) as u8, (v % 256) as u16))
}

/// Caminho absoluto canonico de um diretorio dinamico do /sys
/// (kind, a) — p/ o openat relativo a um dirfd (syscalls.rs
/// dir_key_path) e p/ o alvo de fd do /proc. Escreve em `out` e
/// devolve o tamanho (0 = diretorio invalido/inexistente).
pub fn dir_path(kind: u8, a: u16, out: &mut [u8; 256]) -> usize {
    // Prefixo comum dos diretorios sob um dispositivo PCI.
    let pci_prefix = |devfn: u16, out: &mut [u8; 256]| -> usize {
        let mut devs = [PciDev { bus: 0, dev: 0, func: 0, vendor: 0, device: 0, class: 0 }; 32];
        let d = match find_devfn(devfn, &mut devs) {
            Some(d) => d,
            None => return 0,
        };
        let mut slot = [0u8; 16];
        let slen = slot_str(&d, &mut slot);
        let pre = b"/sys/devices/pci0000:00/";
        let mut n = 0usize;
        out[..pre.len()].copy_from_slice(pre);
        n += pre.len();
        out[n..n + slen].copy_from_slice(&slot[..slen]);
        n += slen;
        n
    };
    let mut n: usize;
    match kind {
        SD_PCI_DEV => {
            n = pci_prefix(a, out);
        }
        SD_PCI_DRM => {
            n = pci_prefix(a, out);
            if n > 0 {
                out[n..n + 4].copy_from_slice(b"/drm");
                n += 4;
            }
        }
        SD_PCI_DRM_CARD => {
            n = pci_prefix(a, out);
            if n > 0 {
                out[n..n + 10].copy_from_slice(b"/drm/card0");
                n += 10;
            }
        }
        SD_PCI_BLOCK => {
            n = pci_prefix(a, out);
            if n > 0 {
                out[n..n + 6].copy_from_slice(b"/block");
                n += 6;
            }
        }
        SD_PCI_NET => {
            n = pci_prefix(a, out);
            if n > 0 {
                out[n..n + 4].copy_from_slice(b"/net");
                n += 4;
            }
        }
        SD_PCI_USB => {
            n = pci_prefix(a, out);
            if n > 0 {
                out[n..n + 5].copy_from_slice(b"/usb1");
                n += 5;
            }
        }
        SD_BLOCK => {
            let p = match a {
                0 => "/sys/block/vda",
                16 => "/sys/block/sdb",
                _ => return 0,
            };
            out[..p.len()].copy_from_slice(p.as_bytes());
            n = p.len();
        }
        SD_NET => {
            let p = "/sys/class/net/eth0";
            out[..p.len()].copy_from_slice(p.as_bytes());
            n = p.len();
        }
        SD_USB_CHILD => {
            // O xHCI e achado por classe (o slot nao esta no `a`).
            let slot = match pci::find_by_class(0x0c, 0x03, 0x30) {
                Some((_, dev, func)) => ((dev as u16) << 3) | (func as u16),
                None => return 0,
            };
            n = pci_prefix(slot, out);
            if n == 0 {
                return 0;
            }
            out[n..n + 5].copy_from_slice(b"/usb1");
            n += 5;
            let (port_s, plen) = format_port(a as u32);
            out[n] = b'/';
            n += 1;
            out[n..n + plen].copy_from_slice(&port_s[..plen]);
            n += plen;
        }
        _ => return 0,
    }
    n
}

// --- Scan PCI (cache por chamada — o scan e barato) ---

fn scan(out: &mut [PciDev; 32]) -> usize {
    pci::scan_bus0(out)
}

fn find_devfn(devfn: u16, out: &mut [PciDev; 32]) -> Option<PciDev> {
    let n = scan(out);
    for d in out.iter().take(n) {
        if ((d.dev as u16) << 3 | (d.func as u16)) == devfn {
            return Some(*d);
        }
    }
    None
}

fn class_base(class: u32) -> u8 {
    ((class >> 24) & 0xFF) as u8
}

fn class_sub(class: u32) -> u8 {
    ((class >> 16) & 0xFF) as u8
}

/// Nome do driver p/ o uevent (so os que o kernel conhece).
fn driver_name(d: &PciDev) -> Option<&'static str> {
    if d.vendor == 0x1af4 {
        return Some("virtio-pci");
    }
    if d.vendor == 0x8086 && d.device == 0x2415 {
        return Some("snd_intel8x0");
    }
    if class_base(d.class) == 0x0c && class_sub(d.class) == 0x03 {
        return Some("xhci_hcd");
    }
    None
}

/// Slot "0000:00:DD.F" num buffer (sempre 13 bytes + NUL nao incluso).
fn slot_str(d: &PciDev, out: &mut [u8; 16]) -> usize {
    let hex = b"0123456789abcdef";
    let s = b"0000:00:";
    out[..8].copy_from_slice(s);
    out[8] = hex[(d.dev >> 4) as usize];
    out[9] = hex[(d.dev & 15) as usize];
    out[10] = b'.';
    out[11] = hex[(d.func & 15) as usize];
    out[12] = 0;
    12
}

// --- Resolucao de caminhos ---

/// No resolvido do /sys dinamico.
pub enum SysNode {
    Dir(u8),
    DynDir(u8, u16),
    DynFile(u16),
}

/// Resolve um caminho absoluto sob /sys (dinamico). None = nao
/// existe aqui (o chamador tenta o VFS estatico ou da NotFound).
/// Caminhos estaticos (/sys, /sys/dev, /sys/dev/char/...) NAO passam
/// por aqui — ficam no match de syscalls.rs.
pub fn resolve(path: &str) -> Option<SysNode> {
    // /sys/devices
    if path == "/sys/devices" {
        return Some(SysNode::Dir(29));
    }
    if path == "/sys/devices/pci0000:00" {
        return Some(SysNode::Dir(30));
    }
    // /sys/devices/pci0000:00/0000:00:DD.F[/...]
    if let Some(rest) = path.strip_prefix("/sys/devices/pci0000:00/0000:00:") {
        return resolve_pci(rest);
    }
    // /sys/dev/block[/8:0[/...]]
    if path == "/sys/dev/block" {
        return Some(SysNode::Dir(31));
    }
    if let Some(rest) = path.strip_prefix("/sys/dev/block/") {
        return resolve_block_dev(rest);
    }
    // /sys/block[/vda|/sdb[/...]]
    if path == "/sys/block" {
        return Some(SysNode::Dir(32));
    }
    if let Some(rest) = path.strip_prefix("/sys/block/") {
        return resolve_block(rest);
    }
    // /sys/class[/block|/net[/...]]
    if path == "/sys/class" {
        return Some(SysNode::Dir(33));
    }
    if path == "/sys/class/block" {
        return Some(SysNode::Dir(34));
    }
    if let Some(rest) = path.strip_prefix("/sys/class/block/") {
        return resolve_block(rest);
    }
    if path == "/sys/class/net" {
        return Some(SysNode::Dir(35));
    }
    if let Some(rest) = path.strip_prefix("/sys/class/net/") {
        return resolve_net(rest);
    }
    None
}

/// "DD.F" + resto ("" | "/vendor" | "/drm/..." | ...).
fn resolve_pci(rest: &str) -> Option<SysNode> {
    let b = rest.as_bytes();
    if b.len() < 4 || b[2] != b'.' {
        return None;
    }
    let dev = hex2(b[0], b[1])?;
    let func = hex1(b[3])?;
    let devfn = ((dev as u16) << 3) | (func as u16);
    let mut devs = [PciDev { bus: 0, dev: 0, func: 0, vendor: 0, device: 0, class: 0 }; 32];
    let d = find_devfn(devfn, &mut devs)?;
    let tail = &rest[4..];
    match tail {
        "" => Some(SysNode::DynDir(SD_PCI_DEV, devfn)),
        "/vendor" => Some(SysNode::DynFile(sys_file_id(
            SYS_AREA_PCI,
            devfn,
            PCI_VENDOR,
        ))),
        "/device" => Some(SysNode::DynFile(sys_file_id(
            SYS_AREA_PCI,
            devfn,
            PCI_DEVICE,
        ))),
        "/class" => Some(SysNode::DynFile(sys_file_id(
            SYS_AREA_PCI,
            devfn,
            PCI_CLASS,
        ))),
        "/uevent" => Some(SysNode::DynFile(sys_file_id(
            SYS_AREA_PCI,
            devfn,
            PCI_UEVENT,
        ))),
        "/drm" if class_base(d.class) == 0x03 => {
            Some(SysNode::DynDir(SD_PCI_DRM, devfn))
        }
        "/drm/card0" if class_base(d.class) == 0x03 => {
            Some(SysNode::DynDir(SD_PCI_DRM_CARD, devfn))
        }
        "/drm/card0/dev" if class_base(d.class) == 0x03 => {
            Some(SysNode::DynFile(sys_file_id(
                SYS_AREA_PCI,
                devfn,
                PCI_DRM_DEV,
            )))
        }
        "/block" if class_base(d.class) == 0x01 => {
            Some(SysNode::DynDir(SD_PCI_BLOCK, devfn))
        }
        "/block/vda" if class_base(d.class) == 0x01 => {
            Some(SysNode::DynDir(SD_BLOCK, 0))
        }
        "/net" if class_base(d.class) == 0x02 => {
            Some(SysNode::DynDir(SD_PCI_NET, devfn))
        }
        "/net/eth0" if class_base(d.class) == 0x02 => {
            Some(SysNode::DynDir(SD_NET, 0))
        }
        "/usb1" if class_base(d.class) == 0x0c && class_sub(d.class) == 0x03 => {
            Some(SysNode::DynDir(SD_PCI_USB, devfn))
        }
        _ => {
            // Arquivos sob os subdiretorios: /block/vda/<f>,
            // /net/eth0/<f>, /usb1/1-<porta>[/<f>].
            if let Some(f) = tail.strip_prefix("/block/vda/") {
                if class_base(d.class) != 0x01 {
                    return None;
                }
                return block_file(f, 0);
            }
            if let Some(f) = tail.strip_prefix("/net/eth0/") {
                if class_base(d.class) != 0x02 {
                    return None;
                }
                return net_file(f);
            }
            if let Some(u) = tail.strip_prefix("/usb1/1-") {
                if class_base(d.class) != 0x0c || class_sub(d.class) != 0x03 {
                    return None;
                }
                return resolve_usb_child(u);
            }
            None
        }
    }
}

/// "8:0" | "8:16" [+ "/<arquivo>"] sob /sys/dev/block/.
fn resolve_block_dev(rest: &str) -> Option<SysNode> {
    let (minor, tail) = match rest {
        "8:0" => (0u16, ""),
        "8:0/dev" | "8:0/size" | "8:0/uevent" | "8:0/removable" => (0u16, &rest[4..]),
        "8:16" => (16u16, ""),
        "8:16/dev" | "8:16/size" | "8:16/uevent" | "8:16/removable" => (16u16, &rest[5..]),
        _ => return None,
    };
    if minor == 16 && !xhci::usbblk_ready() {
        return None;
    }
    match tail {
        "" => Some(SysNode::DynDir(SD_BLOCK, minor)),
        f => block_file(f.strip_prefix('/')?, minor),
    }
}

/// "vda" | "sdb" [+ "/<arquivo>"] sob /sys/block/ ou
/// /sys/class/block/.
fn resolve_block(rest: &str) -> Option<SysNode> {
    let (minor, tail) = match rest {
        "vda" => (0u16, ""),
        "sdb" => (16u16, ""),
        _ => {
            let (name, f) = rest.split_once('/')?;
            let minor = match name {
                "vda" => 0u16,
                "sdb" => 16u16,
                _ => return None,
            };
            (minor, f)
        }
    };
    if minor == 16 && !xhci::usbblk_ready() {
        return None;
    }
    match tail {
        "" => Some(SysNode::DynDir(SD_BLOCK, minor)),
        f => block_file(f, minor),
    }
}

fn block_file(f: &str, minor: u16) -> Option<SysNode> {
    let fk = match f {
        "dev" => BLK_DEV,
        "size" => BLK_SIZE,
        "uevent" => BLK_UEVENT,
        "removable" => BLK_REMOVABLE,
        _ => return None,
    };
    Some(SysNode::DynFile(sys_file_id(SYS_AREA_BLOCK, minor, fk)))
}

/// "eth0" [+ "/<arquivo>"] sob /sys/class/net/.
fn resolve_net(rest: &str) -> Option<SysNode> {
    if !crate::drivers::virtio_net::ready() {
        return None;
    }
    match rest {
        "eth0" => Some(SysNode::DynDir(SD_NET, 0)),
        _ => {
            let f = rest.strip_prefix("eth0/")?;
            net_file(f)
        }
    }
}

fn net_file(f: &str) -> Option<SysNode> {
    let fk = match f {
        "address" => NET_ADDRESS,
        "mtu" => NET_MTU,
        "operstate" => NET_OPERSTATE,
        "uevent" => NET_UEVENT,
        _ => return None,
    };
    Some(SysNode::DynFile(sys_file_id(SYS_AREA_NET, 0, fk)))
}

/// "1-<porta>" [+ "/<arquivo>"] sob .../usb1/.
fn resolve_usb_child(u: &str) -> Option<SysNode> {
    let (port_s, tail) = match u.split_once('/') {
        Some((p, f)) => (p, Some(f)),
        None => (u, None),
    };
    if port_s.is_empty() || !port_s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u32 = port_s.parse().ok()?;
    let mut devs = [UsbDevInfo {
        port: 0,
        speed: 0,
        vid: 0,
        pid: 0,
        class: 0,
        subclass: 0,
        protocol: 0,
        hid: false,
        hid_mouse: false,
        mass_storage: false,
        usbnet: false,
        usbnet_proto: 0,
        comm_iface: 0,
        data_iface: 0,
        bulk_out_ep: 0,
        bulk_in_ep: 0,
        int_ep_addr: 0,
    }; 8];
    let n = xhci::dev_snapshot(&mut devs);
    if !devs[..n].iter().any(|d| d.port == port) {
        return None;
    }
    match tail {
        None => Some(SysNode::DynDir(SD_USB_CHILD, port as u16)),
        Some(f) => {
            let fk = match f {
                "idVendor" => USB_VENDOR,
                "idProduct" => USB_PRODUCT,
                "bDeviceClass" => USB_CLASS,
                "uevent" => USB_UEVENT,
                _ => return None,
            };
            Some(SysNode::DynFile(sys_file_id(
                SYS_AREA_USB,
                port as u16,
                fk,
            )))
        }
    }
}

fn hex1(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn hex2(a: u8, b: u8) -> Option<u8> {
    Some((hex1(a)? << 4) | hex1(b)?)
}

// --- Conteudo dos arquivos ---

/// Conteudo de um arquivo do /sys dinamico (id do FD_SYSDYN).
/// Devolve o tamanho (0 = id desconhecido/invalido).
pub fn file_content(id: u16, out: &mut [u8; 512]) -> usize {
    let (area, a, fk) = sys_file_decode(id);
    let mut w = Bw::new(out);
    match area {
        SYS_AREA_PCI => {
            let mut devs = [PciDev { bus: 0, dev: 0, func: 0, vendor: 0, device: 0, class: 0 }; 32];
            let d = match find_devfn(a, &mut devs) {
                Some(d) => d,
                None => return 0,
            };
            match fk {
                PCI_VENDOR => {
                    let _ = write!(w, "0x{:04x}\n", d.vendor);
                }
                PCI_DEVICE => {
                    let _ = write!(w, "0x{:04x}\n", d.device);
                }
                PCI_CLASS => {
                    let _ = write!(w, "0x{:06x}\n", d.class >> 8);
                }
                PCI_UEVENT => {
                    let mut slot = [0u8; 16];
                    let n = slot_str(&d, &mut slot);
                    let slot = core::str::from_utf8(&slot[..n]).unwrap_or("?");
                    let _ = write!(w, "PCI_SLOT_NAME=0000:00:{}\n", &slot[8..]);
                    if let Some(drv) = driver_name(&d) {
                        let _ = write!(w, "DRIVER={}\n", drv);
                    }
                }
                PCI_DRM_DEV => {
                    // .../drm/card0/dev: o no DRM e 226:0 (o render
                    // e 226:128 e nao tem entrada propria aqui).
                    w.push_str("226:0\n");
                }
                _ => return 0,
            }
        }
        SYS_AREA_BLOCK => {
            // a = minor (0 vda, 16 sdb). O sdb some com o pendrive
            // (usbblk_ready); se sumiu depois do open, o conteudo
            // sai com os valores do ultimo estado conhecido — o
            // resolve ja barra o caminho novo.
            let (name, sectors) = match a {
                0 => ("vda", crate::block::capacity_bytes() / 512),
                16 => (
                    "sdb",
                    crate::drivers::xhci::usbblk_capacity_bytes() / 512,
                ),
                _ => return 0,
            };
            match fk {
                BLK_DEV => {
                    let _ = write!(w, "8:{}\n", a);
                }
                BLK_SIZE => {
                    let _ = write!(w, "{}\n", sectors);
                }
                BLK_UEVENT => {
                    let _ = write!(
                        w,
                        "DEVNAME={}\nDEVTYPE=disk\nMAJOR=8\nMINOR={}\n",
                        name, a
                    );
                }
                BLK_REMOVABLE => {
                    w.push_str("0\n");
                }
                _ => return 0,
            }
        }
        SYS_AREA_NET => {
            if !crate::drivers::virtio_net::ready() {
                return 0;
            }
            match fk {
                NET_ADDRESS => {
                    let mac = crate::net::our_mac();
                    let _ = write!(
                        w,
                        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}\n",
                        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
                    );
                }
                NET_MTU => {
                    w.push_str("1500\n");
                }
                NET_OPERSTATE => {
                    // Up quando ha IP (DHCP feito); o kernel nao ve
                    // o link fisico do virtio-net.
                    if crate::net::our_ip() != 0 {
                        w.push_str("up\n");
                    } else {
                        w.push_str("down\n");
                    }
                }
                NET_UEVENT => {
                    w.push_str("INTERFACE=eth0\n");
                }
                _ => return 0,
            }
        }
        SYS_AREA_USB => {
            let mut devs = [UsbDevInfo {
                port: 0,
                speed: 0,
                vid: 0,
                pid: 0,
                class: 0,
                subclass: 0,
                protocol: 0,
                hid: false,
                hid_mouse: false,
                mass_storage: false,
                usbnet: false,
                usbnet_proto: 0,
                comm_iface: 0,
                data_iface: 0,
                bulk_out_ep: 0,
                bulk_in_ep: 0,
                int_ep_addr: 0,
            }; 8];
            let n = xhci::dev_snapshot(&mut devs);
            let d = match devs[..n].iter().find(|d| d.port as u16 == a) {
                Some(d) => *d,
                None => return 0,
            };
            match fk {
                USB_VENDOR => {
                    let _ = write!(w, "0x{:04x}\n", d.vid);
                }
                USB_PRODUCT => {
                    let _ = write!(w, "0x{:04x}\n", d.pid);
                }
                USB_CLASS => {
                    let _ = write!(w, "0x{:02x}\n", d.class);
                }
                USB_UEVENT => {
                    let _ = write!(
                        w,
                        "PRODUCT={:04x}/{:04x}/0000\nTYPE={}/{}/{}\nBUSNUM=1\nDEVNUM={}\n",
                        d.vid,
                        d.pid,
                        d.class,
                        d.subclass,
                        d.protocol,
                        d.port, // DEVNUM: o xhci numera os slots na
                                // ordem de enumeracao; a porta e o
                                // identificador estavel que temos.
                    );
                }
                _ => return 0,
            }
        }
        _ => return 0,
    }
    w.n
}

/// Escritor num buffer fixo (mesmo modelo do procfs).
struct Bw<'a> {
    b: &'a mut [u8],
    n: usize,
}

impl<'a> Bw<'a> {
    fn new(b: &'a mut [u8]) -> Self {
        Bw { b, n: 0 }
    }
    fn push_str(&mut self, s: &str) {
        let t = s.as_bytes();
        let m = core::cmp::min(t.len(), self.b.len().saturating_sub(self.n));
        self.b[self.n..self.n + m].copy_from_slice(&t[..m]);
        self.n += m;
    }
}

impl core::fmt::Write for Bw<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.push_str(s);
        Ok(())
    }
}

// --- Listagem (getdents64) ---

/// d_type do getdents64.
pub const DT_DIR: u8 = 4;
pub const DT_REG: u8 = 8;

/// Entrada `idx` de /sys/devices/pci0000:00: um diretorio por
/// dispositivo PCI presente ("0000:00:DD.F"). None = fim.
pub fn pci_slot_entry_at(idx: usize, name: &mut [u8; 16]) -> Option<(u8, u64)> {
    let mut devs = [PciDev { bus: 0, dev: 0, func: 0, vendor: 0, device: 0, class: 0 }; 32];
    let n = scan(&mut devs);
    if idx >= n {
        return None;
    }
    let d = devs[idx];
    let mut slot = [0u8; 16];
    let len = slot_str(&d, &mut slot);
    name[..len].copy_from_slice(&slot[..len]);
    let devfn = ((d.dev as u16) << 3) | (d.func as u16);
    Some((DT_DIR, sys_dir_ino(SD_PCI_DEV, devfn)))
}

/// Entrada `idx` de /sys/dev/block: "8:0" (sempre) e "8:16" (com
/// pendrive). None = fim.
pub fn block_dev_entry_at(idx: usize, name: &mut [u8; 16]) -> Option<(u8, u64)> {
    match idx {
        0 => {
            name[..3].copy_from_slice(b"8:0");
            Some((DT_DIR, sys_dir_ino(SD_BLOCK, 0)))
        }
        1 if xhci::usbblk_ready() => {
            name[..4].copy_from_slice(b"8:16");
            Some((DT_DIR, sys_dir_ino(SD_BLOCK, 16)))
        }
        _ => None,
    }
}

/// Entrada `idx` de /sys/block e /sys/class/block: "vda" (sempre)
/// e "sdb" (com pendrive). None = fim.
pub fn block_entry_at(idx: usize, name: &mut [u8; 16]) -> Option<(u8, u64)> {
    match idx {
        0 => {
            name[..3].copy_from_slice(b"vda");
            Some((DT_DIR, sys_dir_ino(SD_BLOCK, 0)))
        }
        1 if xhci::usbblk_ready() => {
            name[..3].copy_from_slice(b"sdb");
            Some((DT_DIR, sys_dir_ino(SD_BLOCK, 16)))
        }
        _ => None,
    }
}

/// Entrada `idx` de um diretorio dinamico do /sys (kind, a).
/// Escreve o nome em `name` e devolve (d_type, d_ino). None = fim
/// (ou diretorio invalido).
pub fn sysdir_entry_at(kind: u8, a: u16, idx: usize, name: &mut [u8; 16]) -> Option<(u8, u64)> {
    match kind {
        SD_PCI_DEV => {
            // Filhos do dispositivo PCI: arquivos fixos + subdir
            // por classe (drm p/ display, block p/ storage, net p/
            // rede, usb1 p/ xHCI).
            let mut devs = [PciDev { bus: 0, dev: 0, func: 0, vendor: 0, device: 0, class: 0 }; 32];
            let d = find_devfn(a, &mut devs)?;
            let base = class_base(d.class);
            let sub = class_sub(d.class);
            let files: [&str; 4] = ["vendor", "device", "class", "uevent"];
            if idx < 4 {
                let n = files[idx];
                name[..n.len()].copy_from_slice(n.as_bytes());
                let fk = match idx {
                    0 => PCI_VENDOR,
                    1 => PCI_DEVICE,
                    2 => PCI_CLASS,
                    _ => PCI_UEVENT,
                };
                return Some((DT_REG, sys_file_ino(sys_file_id(SYS_AREA_PCI, a, fk))));
            }
            let idx = idx - 4;
            let subdir: Option<(&str, u8)> = if base == 0x03 {
                Some(("drm", SD_PCI_DRM))
            } else if base == 0x01 {
                Some(("block", SD_PCI_BLOCK))
            } else if base == 0x02 {
                Some(("net", SD_PCI_NET))
            } else if base == 0x0c && sub == 0x03 {
                Some(("usb1", SD_PCI_USB))
            } else {
                None
            };
            let (n, k) = subdir?;
            if idx == 0 {
                name[..n.len()].copy_from_slice(n.as_bytes());
                return Some((DT_DIR, sys_dir_ino(k, a)));
            }
            None
        }
        SD_PCI_DRM => {
            if idx == 0 {
                name[..5].copy_from_slice(b"card0");
                return Some((DT_DIR, sys_dir_ino(SD_PCI_DRM_CARD, a)));
            }
            None
        }
        SD_PCI_DRM_CARD => {
            if idx == 0 {
                name[..3].copy_from_slice(b"dev");
                return Some((
                    DT_REG,
                    sys_file_ino(sys_file_id(SYS_AREA_PCI, a, PCI_DRM_DEV)),
                ));
            }
            None
        }
        SD_PCI_BLOCK => {
            if idx == 0 {
                name[..3].copy_from_slice(b"vda");
                return Some((DT_DIR, sys_dir_ino(SD_BLOCK, 0)));
            }
            None
        }
        SD_PCI_NET => {
            if idx == 0 {
                name[..4].copy_from_slice(b"eth0");
                return Some((DT_DIR, sys_dir_ino(SD_NET, 0)));
            }
            None
        }
        SD_PCI_USB => {
            // Um diretorio "1-<porta>" por dispositivo USB presente.
            let mut devs = [UsbDevInfo {
                port: 0,
                speed: 0,
                vid: 0,
                pid: 0,
                class: 0,
                subclass: 0,
                protocol: 0,
                hid: false,
                hid_mouse: false,
                mass_storage: false,
                usbnet: false,
                usbnet_proto: 0,
                comm_iface: 0,
                data_iface: 0,
                bulk_out_ep: 0,
                bulk_in_ep: 0,
                int_ep_addr: 0,
            }; 8];
            let n = xhci::dev_snapshot(&mut devs);
            if idx >= n {
                return None;
            }
            let port = devs[idx].port;
            let (s, len) = format_port(port);
            name[..len].copy_from_slice(&s[..len]);
            Some((DT_DIR, sys_dir_ino(SD_USB_CHILD, port as u16)))
        }
        SD_BLOCK => {
            let files: [&str; 4] = ["dev", "size", "uevent", "removable"];
            if idx >= 4 {
                return None;
            }
            let n = files[idx];
            name[..n.len()].copy_from_slice(n.as_bytes());
            let fk = match idx {
                0 => BLK_DEV,
                1 => BLK_SIZE,
                2 => BLK_UEVENT,
                _ => BLK_REMOVABLE,
            };
            Some((DT_REG, sys_file_ino(sys_file_id(SYS_AREA_BLOCK, a, fk))))
        }
        SD_NET => {
            let files: [&str; 4] = ["address", "mtu", "operstate", "uevent"];
            if idx >= 4 {
                return None;
            }
            let n = files[idx];
            name[..n.len()].copy_from_slice(n.as_bytes());
            let fk = match idx {
                0 => NET_ADDRESS,
                1 => NET_MTU,
                2 => NET_OPERSTATE,
                _ => NET_UEVENT,
            };
            Some((DT_REG, sys_file_ino(sys_file_id(SYS_AREA_NET, 0, fk))))
        }
        SD_USB_CHILD => {
            let files: [&str; 4] = ["idVendor", "idProduct", "bDeviceClass", "uevent"];
            if idx >= 4 {
                return None;
            }
            let n = files[idx];
            name[..n.len()].copy_from_slice(n.as_bytes());
            let fk = match idx {
                0 => USB_VENDOR,
                1 => USB_PRODUCT,
                2 => USB_CLASS,
                _ => USB_UEVENT,
            };
            Some((DT_REG, sys_file_ino(sys_file_id(SYS_AREA_USB, a, fk))))
        }
        _ => None,
    }
}

/// "1-<porta>" (porta <= 2 digitos). Devolve (bytes, tamanho).
fn format_port(port: u32) -> ([u8; 4], usize) {
    let mut out = [0u8; 4];
    out[0] = b'1';
    out[1] = b'-';
    if port < 10 {
        out[2] = b'0' + port as u8;
        (out, 3)
    } else {
        out[2] = b'0' + (port / 10) as u8;
        out[3] = b'0' + (port % 10) as u8;
        (out, 4)
    }
}
