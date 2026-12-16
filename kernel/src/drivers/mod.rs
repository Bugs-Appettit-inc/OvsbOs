// OvsbOS ORRA - Drivers (Fase 4).
//
// Modulos de hardware do kernel, em Rust puro:
//   - pic: PIC 8259 (remap + EOI + despacho de IRQ);
//   - ps2_mouse: mouse PS/2 via i8042 (a logica pura vive em kernel/mouse.rs);
//   - pci: espaco de configuracao PCI (0xCF8/0xCFC);
//   - virtio_gpu: GPU VirtIO-PCI moderna (scanout + cursor de hardware);
//   - vesa: framebuffer /dev/fb0 (virtio-gpu ou VBE do Multiboot2).

pub mod ac97; // Fase 4 item 16: som AC97 (Intel 82801AA)
pub mod apic; // LAPIC virtual-wire: IRQ do PIC no PC real (2026-12-16)
pub mod pci;
pub mod pic;
pub mod pit;
pub mod ps2_mouse;
pub mod thermal; // Fase 11: temperatura da CPU via DTS (MSR 0x19C/0x1A2)
pub mod vesa;
pub mod virtio_blk; // Fase 3 item 11: disco virtio-blk (transporte legado)
pub mod virtio_gpu;
pub mod virtio_net; // Fase 4 item 15: rede virtio-net (transporte legado)
pub mod xhci; // Fase 5 item 17: USB xHCI (qemu-xhci)
