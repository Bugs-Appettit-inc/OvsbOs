// OvsbOS ORRA - Kernel Rust (base: Hello World no serial + idle).
// Reescrita do kernel OvsbMk (Zig/C) em Rust puro, mantendo boot, ABI e
// contratos de syscall do userland.
//
// Entry point: o bootstrap assembly (src/boot/boot.asm) monta o cabecalho
// Multiboot2, sobe para o Long Mode, zera o .bss e faz `call kmain` com
// (magic Multiboot2, ponteiro da info) - System V ABI (edi, esi).
// ATENCAO: o simbolo `_start` pertence ao boot.asm; nao pode ser duplicado.
// O boot.asm tambem chama `serial_putchar` (markers 'B'/'K') antes de kmain.

#![no_std]
#![no_main]
// dead_code liberado no crate: estes modulos expoem a API do kernel
// (constantes de FD, helpers de teclado, estados de processo) que as
// Fases 4-5 usam — o Redondo tem os mesmos itens, usados nas fases seguintes.
#![allow(dead_code)]

extern crate alloc;

use core::arch::asm;
use core::panic::PanicInfo;

mod memory;
mod mouse;
mod paging;
mod addrspace; // Fase 1 (roadmap): espacos de endereco por processo

#[path = "../drivers/mod.rs"]
mod drivers;

// Fase 3: processos, IDT/TSS, syscalls, teclado, teste Ring 3.
#[path = "../compat/mod.rs"]
mod compat;
mod anon;
mod block; // Fase 3 item 11: camada de bloco (/dev/vda)
mod caps; // Fase 8 item 34: capabilities POSIX
mod ext2; // Fase 3 item 12: ext2 gravavel (/home)
mod font16; // Fase 11: fonte bitmap 16 px p/ a tela de panico
mod mbr; // Fase 11: parser de MBR (particao de dados do pendrive)
mod net; // Fase 4 item 15: pilha TCP/IP (virtio-net)
mod drm; // Fase 7: DRM minimo (/dev/dri/card0, virgl)
mod epoll;
mod fdobj; // Fase 2 item 9: objetos de fd (eventfd/timerfd/signalfd/inotify)
mod idt;
mod initramfs;
mod input; // evdev (struct input_event) p/ o X: event0/event1
mod keyboard;
mod klog; // Fase 8 item 30: anel de log do kernel (syslog(2)/dmesg)
mod kernelimg; // Instalador §2.2: /dev/kernel exporta a propria imagem
mod namespaces; // Fase 8 item 34: namespaces UTS e de montagem
mod process;
mod pty;
mod procfs; // Fase 6 item 29: /proc (processos, memoria, devices)
mod sysfs; // Fase 6 item 29: /sys dinamico (arvore de dispositivos)
mod reboot; // Fase 6 item 28: reboot/poweroff (syscall Linux 169)
mod seccomp; // Fase 8 item 34: seccomp strict + filter (cBPF)
mod socket;
mod syscall;
mod tss;
mod tty;
mod tmpfs;
mod user_test;

use alloc::boxed::Box;

/// Base da UART 16550 COM1 (portas 0x3F8..0x3FF).
const COM1: u16 = 0x3F8;

/// Escreve um byte na porta de I/O `port` (instrucao `out`, ring 0).
///
/// # Safety
/// Apenas `out` para portas de I/O; nao ha risco de memoria. O caller garante
/// que a porta existe (COM1 e mapeada pela UART/QEMU).
#[inline]
unsafe fn outb(port: u16, value: u8) {
    // unsafe: `out` e privilegiada (ring 0); options sem mem/stack.
    asm!(
        "out dx, al",
        in("dx") port,
        in("al") value,
        options(nomem, nostack, preserves_flags)
    );
}

/// Inicializa a COM1 em 38400 8N1, FIFO ligado, polling (sem IRQ).
fn serial_init() {
    unsafe {
        outb(COM1 + 1, 0x00); // IER=0: sem interrupcoes
        outb(COM1 + 3, 0x80); // DLAB=1: proximo write = divisor
        outb(COM1 + 0, 0x03); // divisor baixo = 3 -> 38400 baud
        outb(COM1 + 1, 0x00); // divisor alto = 0
        outb(COM1 + 3, 0x03); // DLAB=0, 8N1
        outb(COM1 + 2, 0xC7); // FIFO on + clear + threshold 14
        outb(COM1 + 4, 0x0B); // DTR | RTS | OUT2
    }
}

/// Escreve um byte no COM1 com polling do LSR bit 5 (THRE).
/// Todo byte do kernel entra tambem no anel de log (klog.rs, Fase 8
/// item 30) — e o que o `dmesg` le via syslog(2).
/// COM1 morta/ausente (PC real sem UART: o LSR pode ler 0x00 p/
/// sempre). Sem teto, o primeiro print do kmain travava o boot
/// inteiro antes de qualquer diagnostico — no QEMU a UART sempre
/// existe, entao nunca aparecia. Com teto + trava: o primeiro byte
/// que estoura marca a serial como morta e os proximos so entram
/// no anel klog (dmesg continua funcionando).
static SERIAL_DEAD: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

pub(crate) fn serial_write_byte(byte: u8) {
    crate::klog::push_byte(byte);
    if SERIAL_DEAD.load(core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    unsafe {
        // Aguarda a UART aceitar o byte (transmitter holding empty),
        // com teto generoso (mesmo 1M de tentativas do PS/2: a
        // 38400 baud um byte leva ~260 us; o FIFO de 16 drena muito
        // antes do teto num UART vivo).
        let mut attempts: u32 = 1_000_000;
        loop {
            let mut status: u8;
            asm!(
                "in al, dx",
                out("al") status,
                in("dx") (COM1 + 5),
                options(nomem, nostack, preserves_flags)
            );
            if status & 0x20 != 0 {
                break;
            }
            attempts -= 1;
            if attempts == 0 {
                SERIAL_DEAD.store(true, core::sync::atomic::Ordering::Relaxed);
                return; // byte descartado; klog ja guardou
            }
            core::hint::spin_loop();
        }
        outb(COM1, byte);
    }
}

/// Escreve uma string no COM1, convertendo `\n` em `\r\n`.
pub(crate) fn serial_write_str(s: &str) {
    for byte in s.bytes() {
        if byte == b'\n' {
            serial_write_byte(b'\r');
        }
        serial_write_byte(byte);
    }
}

/// Escreve um `usize` em hexadecimal minúsculo (16 dígitos em x86_64, sem
/// zeros à esquerda), para logs de endereço legíveis.
fn serial_write_hex(mut value: usize) {
    let mut buf = [0u8; 16];
    let mut i = buf.len();
    loop {
        i -= 1;
        let nibble = (value & 0xF) as u8;
        buf[i] = if nibble < 10 { b'0' + nibble } else { b'a' + (nibble - 10) };
        value >>= 4;
        if value == 0 {
            break;
        }
    }
    for byte in &buf[i..] {
        serial_write_byte(*byte);
    }
}

/// Escreve um `usize` em decimal (sem alocar), para logs de estado.
pub(crate) fn serial_write_num(mut value: usize) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for byte in &buf[i..] {
        serial_write_byte(*byte);
    }
}

/// Escreve um `i32` em decimal (com sinal), para logs de estado.
fn serial_write_i32(value: i32) {
    if value < 0 {
        serial_write_byte(b'-');
        serial_write_num((-(value as i64)) as usize);
    } else {
        serial_write_num(value as usize);
    }
}

/// Abre a COM1 para o protocolo interno do boot.asm (`extern serial_putchar`).
/// Chamado com o byte ASCII em `edi` antes de kmain (markers 'B'/'K').
/// Outb puro (sem init): funciona tambem em modo 32-bit, antes do Long Mode.
///
/// ATENCAO (bug de raiz, Fase 8 item 30, 2026-12-07): esta funcao NAO
/// pode alimentar o anel de log (`klog::push_byte`) — o boot.asm a
/// chama ainda em modo 32-bit, e o codigo 64-bit do push (atomics do
/// spin::Mutex + acesso ao estatico de 64 KiB) executado em 32-bit
/// trava: o boot imprimia so o 'B' e nunca chegava no 'K'/kmain.
/// O anel e alimentado so por `serial_write_byte` (modo 64-bit, a
/// partir do kmain); os markers 'B'/'K' ficam fora do dmesg — sao
/// marcadores de boot, nao conteudo de log.
#[no_mangle]
pub extern "C" fn serial_putchar(c: u8) {
    unsafe { outb(COM1, c) };
}

/// Escreve um byte cru no COM1, SEM alimentar o anel de log.
/// Uso: saida de userspace (stdout/stderr do processo, eco do
/// teclado) — no Linux isso nao e printk e nao aparece no dmesg.
pub(crate) fn serial_outb_raw(c: u8) {
    unsafe { outb(COM1, c) };
}

/// Entry point em Rust chamado pelo boot.asm apos o Long Mode.
///
/// # Argumentos (Multiboot2 / System V ABI)
/// - `magic`: magic do GRUB (esperado `0x36d76289`);
/// - `mb_info`: endereco fisico da tag-list Multiboot2.
#[no_mangle]
pub extern "C" fn kmain(_magic: u32, mb_info: u32) -> ! {
    // Instalador (§2.2): backup da .data pristina ANTES de qualquer
    // init — a primeira coisa do kmain (o boot.asm so zerou o .bss;
    // a .data aqui ainda e a que o GRUB carregou do arquivo).
    crate::kernelimg::backup_data();

    serial_init();
    serial_write_str("Hello World - OvsbOS ORRA (Rust kernel)\n");

    // Instalador (§2.2): monta o ELF sintetizado do /dev/kernel
    // (header + program headers; log vai p/ o serial).
    crate::kernelimg::init();

    // ── Fase 2: verifica a paginação do bootstrap e inicia o heap ──
    // O boot.asm montou PML4->PDP->PD (identidade de 1 GB, páginas de 2 MB)
    // e ativou CR3 + CR0.PG. Aqui não se recarrega o CR3: apenas confere a
    // cadeia e garante que o heap está coberto pelo mapeamento identidade.
    let tables_ok = paging::verify_page_tables();
    let hs = core::ptr::addr_of!(memory::__heap_start) as usize;
    let he = core::ptr::addr_of!(memory::__heap_end) as usize;
    let heap_mapped = paging::range_is_mapped(hs, he);
    serial_write_str("Fase 2 - paginas: ");
    serial_write_str(if tables_ok { "OK" } else { "FALHA" });
    serial_write_str(", heap mapeado: ");
    serial_write_str(if heap_mapped { "OK" } else { "FALHA" });
    serial_write_str("\n");

    memory::GLOBAL_ALLOCATOR.init(hs, he);

    // Teste básico do alocador (Box). A memória é devolvida à lista livre
    // quando `x` sai do escopo (seu destrutor roda; o `Box` não tem).
    let x: usize = Box::into_raw(Box::new(42)) as usize;
    serial_write_str("Fase 2 OK - heap OK (Box::new(42) @ 0x");
    serial_write_hex(x);
    serial_write_str(")\n");

    // Auto-teste do heap (item 7 do roadmap): aloca/libera padroes e
    // valida tiling + free-list. Panico aqui, no boot, com a causa na
    // cara — melhor que corrupcao silenciosa no meio do desktop.
    memory::GLOBAL_ALLOCATOR.heap_selftest();

    // ── Fase 2 (lógica pura): decodificador de pacotes PS/2 do mouse ──
    mouse::MOUSE.selftest();

    // ── Fase 3: processos, TSS, IDT, syscalls (nativo + Linux) ──
    unsafe {
        process::process_init();
        // Fase 8 item 34: namespaces (o slot 0 nasce com o init).
        namespaces::init();

        // Fase 1 do roadmap (espacos de endereco por processo): o
        // alocador de frames le o mapa de RAM do Multiboot2 e o
        // physmap mapeia a RAM 0..1 GB em 0xFFFF800000000000 em TODOS
        // os espacos — e como o kernel acessa frames arbitrarios
        // (copia no fork, carga de ELF, backing de memfd/BO). Tem de
        // vir ANTES do primeiro spawn_elf (o AddrSpace novo copia o
        // PML4 do bootstrap, que ja tem o physmap) e antes do
        // user_test (que usa o espaco legado).
        crate::addrspace::frame_init(mb_info as usize);
        crate::addrspace::physmap_init();

        // Fase 6 item 28: o PID 1 agora e o /bin/init em userspace
        // (spawn_elf), nao mais uma thread do kernel. Ele sobe os
        // servicos (shell + xstart) e reapa os orfaos. Tem de ser o
        // PRIMEIRO processo criado (pid 1) e vir antes da thread do
        // kernel. Panico se falhar — sem init nao ha sistema.
        let init_pid = compat::linux::elf::spawn_elf("/bin/init", &[b"/bin/init"]);
        if init_pid == 0 {
            panic!("/bin/init falhou (initramfs/ELF) — sem PID 1");
        }
        serial_write_str("Fase 6 - init userspace: OK pid=");
        serial_write_num(init_pid);
        serial_write_str("\n");

        // Thread do kernel "kpoll" (PID 2): cede a CPU, faz poll do
        // teclado/mouse/USB e flush periodico do display (o flush era
        // da antiga init_thread, removida — o PID 1 e o init userspace
        // agora). Nao ha mais thread "child".
        let kpoll_p = process::create_process();
        if kpoll_p.is_null() {
            panic!("sem PCB p/ kpoll");
        }
        (*kpoll_p).regs.rip = kpoll_thread as *const () as usize;
        core::ptr::copy_nonoverlapping(
            b"kpoll".as_ptr(),
            core::ptr::addr_of_mut!((*kpoll_p).name).cast::<u8>(),
            5,
        );
        process::set_current_pid((*kpoll_p).pid);

        tss::init();
        idt::init();
        compat::linux::star::init();
        keyboard::keyboard_init();
        serial_write_str("Fase 3 - IDT/TSS/syscall OK\n");

        // ── Fase 4: drivers — PIC/IRQ, mouse PS/2, virtio-gpu/VESA ──
        drivers::pic::init();
        // PC real (2026-12-16): firmware em modo IOAPIC deixa o
        // LINT0 mascarado e nenhum IRQ do PIC chega (X no stipple
        // cinza, sem greeter, relogio congelado). Virtual-wire do
        // LAPIC (LINT0=ExtINT) restaura a entrega; o TSC calibrado
        // abaixo mantem o relogio andando mesmo se o IRQ0 falhar.
        let apic_ok = drivers::apic::init_virtual_wire();
        serial_write_str("Fase 4 - LAPIC virtual-wire: ");
        serial_write_str(if apic_ok { "OK" } else { "ausente" });
        serial_write_str(" lint0_antes=0x");
        serial_write_hex(drivers::apic::LINT0_BEFORE.load(core::sync::atomic::Ordering::Relaxed) as usize);
        serial_write_str(" ioapic_mascaradas=");
        serial_write_num(drivers::apic::IOAPIC_MASKED.load(core::sync::atomic::Ordering::Relaxed) as usize);
        serial_write_str("\n");
        // Relogio real (PIT 1000 Hz + IRQ0): sem ele o X carimba os
        // eventos com time=0 e o Openbox trava em next_time() sem
        // nunca virar WM (2026-12-04). Programa o PIT e so depois
        // abre o IRQ0.
        drivers::pit::init();
        drivers::pic::unmask_timer();
        let tsc_hz = drivers::pit::calibrate_tsc();
        serial_write_str("Fase 4 - TSC: ");
        if tsc_hz > 0 {
            serial_write_num((tsc_hz / 1_000_000) as usize);
            serial_write_str(" MHz (relogio por TSC)\n");
        } else {
            serial_write_str("sem calibracao (relogio por IRQ0)\n");
        }
        let mouse_ok = drivers::ps2_mouse::mouse_init();
        serial_write_str("Fase 4 - mouse PS/2: ");
        serial_write_str(if mouse_ok { "OK" } else { "ausente" });
        serial_write_str("\n");
        let vesa_rc = drivers::vesa::init(mb_info as usize);
        serial_write_str("Fase 4 - framebuffer: ");
        serial_write_str(if vesa_rc == 0 { "OK" } else { "FALHA" });
        serial_write_str("\n");
        if vesa_rc == 0 {
            drivers::vesa::set_boot_stage("kernel: framebuffer ok");
            serial_write_str("Fase 4 - fb test pattern OK\n");
        }
        // Fase 3 item 11: disco virtio-blk (opcional — sem `-drive
        // if=virtio` nao ha dispositivo e /dev/vda nao existe).
        drivers::vesa::set_boot_stage("kernel: virtio-blk");
        let blk_rc = drivers::virtio_blk::init();
        serial_write_str("Fase 3 - virtio-blk: ");
        if blk_rc == 0 {
            serial_write_str("OK setores=");
            serial_write_num(drivers::virtio_blk::capacity_sectors() as usize);
        } else {
            serial_write_str("ausente");
        }
        serial_write_str("\n");

        // Fase 4 item 15: rede virtio-net (opcional — sem `-device
        // virtio-net-pci` nao ha dispositivo; o DHCP roda preguicoso
        // na primeira operacao AF_INET que precisa de IP).
        drivers::vesa::set_boot_stage("kernel: virtio-net");
        let net_rc = drivers::virtio_net::init();
        serial_write_str("Fase 4 - virtio-net: ");
        serial_write_str(if net_rc == 0 { "OK" } else { "ausente" });
        serial_write_str("\n");

        // Fase 4 item 16: som AC97 (opcional — sem `-device AC97`
        // nao ha dispositivo e /dev/dsp nao existe).
        drivers::vesa::set_boot_stage("kernel: som AC97");
        let snd_rc = drivers::ac97::init();
        serial_write_str("Fase 4 - AC97: ");
        serial_write_str(if snd_rc == 0 { "OK" } else { "ausente" });
        serial_write_str("\n");

        // Fase 5 item 17: USB xHCI (opcional — sem `-device
        // qemu-xhci` nao ha controlador e /dev/usbhid nao existe).
        drivers::vesa::set_boot_stage("kernel: USB xHCI (pode demorar)");
        let usb_rc = drivers::xhci::init();
        serial_write_str("Fase 5 - xHCI: ");
        serial_write_str(if usb_rc == 0 { "OK" } else { "ausente" });
        serial_write_str("\n");

        // Processo de teste em Ring 3 (write + EFAULT + yield + syscall Linux + exit).
        let test_p =
            process::create_user_process(user_test::user_test_entry as *const () as usize, "user_test");
        if test_p.is_null() {
            panic!("sem PCB p/ user_test");
        }
        // ── Fase 6 item 28: o shell NAO sobe mais daqui. O PID 1
        // (/bin/init, userspace) sobe o shell e o xstart como
        // servicos quando o escalonador chegar nele. O user_test
        // roda primeiro; quando sair, o escalonador chega ao init
        // (round-robin: init, kpoll, user_test).
        process::set_current_pid((*test_p).pid);
        process::enter_userland(test_p);
    }
}

/// Thread "kpoll" (PID 2): cede a CPU e faz poll do teclado/mouse.
/// Os prints de heartbeat ("I1"/"C2" + contador) foram removidos em
/// 2026-12-03: giravam a cada 100 mil iteracoes e inundavam o serial
/// (311 mil linhas num teste do BusyBox), escondendo a saida util.
/// O contador continua como throttle do scheduler/poll (a cada 100k).
/// (Fase 6 item 28: a antiga init_thread (PID 1) foi removida — o PID 1
/// e o /bin/init userspace agora — e o flush periodico do display, que
/// era dela, veio p/ ca; a antiga child_thread virou esta kpoll.)
fn kpoll_thread() -> ! {
    // Throttle por mascara de bits (2026-12-04): o `i % 100_000` era
    // uma divisao de 64 bits por iteracao e, sob TCG (sem KVM), cada
    // divisao custa ~500 ns — os dois threads de kernel queimavam todo
    // o tempo nisso e o round-robin caia para ~9 ciclos/s, de modo que
    // o sleep_yield(5000) do xstart levava ~10 min e o desktop nunca
    // subia no tempo do teste. Com mascara (potencia de 2) nao ha
    // divisao e o ciclo volta a milhares por segundo.
    let mut n: u32 = 0;
    // Flush periodico do display POR TEMPO (2026-12-05): o flush do
    // tick_hook so dispara a cada 200k syscalls, e com o desktop parado
    // o sistema faz pouquissimas syscalls (X bloqueado em poll, shell
    // estacionado em read) — medido: 5 flushes no boot inteiro e ZERO
    // em 60 s parado + entrada; a tela congelava no padrao da Fase 4
    // mesmo com o fb contendo o desktop (PC sob KVM e screendump
    // local). O flush aqui e por tempo (PIT, 100 ms = 10 Hz),
    // independente da taxa de syscalls. O try_lock em scanout_flush
    // serializa com o flush do tick_hook (um desiste, nao gira).
    // (O flush tinha sido removido daqui em 2026-12-04 por "nao
    // atualizar o display" — na epoca o flush usava buffers na stack
    // do chamador, que travavam o TRANSFER, e nao havia try_lock: dois
    // contextos flushando corrompiam a fila. Ambos estao corrigidos
    // desde entao — buffers estaticos em BSS + FlushGuard/CtrlqGuard.)
    let mut last_flush_ms: u64 = 0;
    let mut last_poll_ms: u64 = 0;
    let mut poll_chunks: u64 = 0;
    let mut last_thermal_ms: u64 = 0;
    let mut last_diag_ms: u64 = 0;
    loop {
        n = n.wrapping_add(1);
        if n & 0xFFFF == 0 {
            unsafe {
                process::scheduler();
            }
            // Gate de tempo do poll (PC real): sem ele, kpoll tenta
            // pollar 10-25 milx/s (inb LPC + MMIO PCIe) e, em prio
            // alta, mata X/XDM de fome — greeter preso no stipple.
            // 4 ms << report HID (8-10 ms). Sem TSC, contador.
            let now_ms = drivers::pit::now_ms();
            poll_chunks = poll_chunks.wrapping_add(1);
            let poll_due = if drivers::pit::tsc_hz() > 0 {
                now_ms.wrapping_sub(last_poll_ms) >= 4
            } else {
                poll_chunks % 64 == 0
            };
            if poll_due {
                last_poll_ms = now_ms;
                keyboard::keyboard_poll();
                drivers::ps2_mouse::poll_hw();
                drivers::xhci::poll();
            }
            // Watchdog termico (follow-up documentado em thermal.rs,
            // nunca ligado): 1x/s, so com o relogio andando — se o
            // IRQ0 nao chega no PC real, now_ms congela e chamar
            // poll_tick a cada volta viraria CPUID/MSR em loop.
            if now_ms != 0 && now_ms.wrapping_sub(last_thermal_ms) >= 1000 {
                last_thermal_ms = now_ms;
                drivers::thermal::poll_tick();
            }
            if now_ms.wrapping_sub(last_flush_ms) >= 100
                && drivers::vesa::is_virtio()
            {
                last_flush_ms = now_ms;
                let _ = drivers::vesa::flush();
            }
            // Faixa de diagnostico (PC real, 2026-12-16): 1x/s nos
            // primeiros 5 min, direto no fb. Mostra se o IRQ0 esta
            // vivo (irq0= avancando ~1000/s), se o relogio anda
            // (t= em segundos, via TSC) e se teclado/mouse geram
            // IRQ. Se travar no stipple do X, a foto da faixa diz
            // qual peca morreu.
            if now_ms < 300_000 && now_ms.wrapping_sub(last_diag_ms) >= 1000 {
                last_diag_ms = now_ms;
                use core::sync::atomic::Ordering::Relaxed;
                let mut buf = [0u8; 128];
                let mut i = 0usize;
                let mut push = |s: &str, buf: &mut [u8; 128], i: &mut usize| {
                    for &b in s.as_bytes() {
                        if *i < buf.len() {
                            buf[*i] = b;
                            *i += 1;
                        }
                    }
                };
                let mut num = |mut v: u64, buf: &mut [u8; 128], i: &mut usize| {
                    let mut tmp = [0u8; 20];
                    let mut t = 0usize;
                    if v == 0 {
                        tmp[t] = b'0';
                        t += 1;
                    }
                    while v > 0 {
                        tmp[t] = b'0' + (v % 10) as u8;
                        t += 1;
                        v /= 10;
                    }
                    while t > 0 {
                        t -= 1;
                        if *i < buf.len() {
                            buf[*i] = tmp[t];
                            *i += 1;
                        }
                    }
                };
                push("DIAG t=", &mut buf, &mut i);
                num(now_ms / 1000, &mut buf, &mut i);
                push("s irq0=", &mut buf, &mut i);
                num(drivers::pic::IRQ_TICKS.load(Relaxed), &mut buf, &mut i);
                push(" kbd=", &mut buf, &mut i);
                num(drivers::pic::IRQ_KBD_COUNT.load(Relaxed), &mut buf, &mut i);
                push(" mouse=", &mut buf, &mut i);
                num(drivers::pic::IRQ_MOUSE_COUNT.load(Relaxed), &mut buf, &mut i);
                push(" apic=", &mut buf, &mut i);
                num(drivers::apic::APIC_STATE.load(Relaxed) as u64, &mut buf, &mut i);
                push(" tsc=", &mut buf, &mut i);
                num(drivers::pit::tsc_hz() / 1_000_000, &mut buf, &mut i);
                push("MHz etapa=", &mut buf, &mut i);
                {
                    let mut sb = [0u8; 64];
                    let sn = drivers::vesa::boot_stage_str(&mut sb);
                    for &b in &sb[..sn] {
                        if i < buf.len() { buf[i] = b; i += 1; }
                    }
                }
                if let Ok(s) = core::str::from_utf8(&buf[..i]) {
                    drivers::vesa::diag_strip(s);
                }
            }
        }
    }
}

/// Panic do kernel: melhor esforco no serial, depois idle eterno.
///
/// Relatorio util (item 7 do roadmap), nao so a mensagem: quem estava
/// rodando (pid/nome/RIP do contexto salvo), as ultimas trocas do
/// scheduler, os ultimos syscalls e o estado do heap. Tudo best-effort
/// e sem alocacao: o heap pode estar corrompido (o diagnostico dele usa
/// try_lock — se o lock estiver ocupado, imprime "lock ocupado" e segue;
/// nunca bloqueia aqui). Sem spam em operacao normal: isto so roda no
/// panico.
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // Quem estava rodando: sem isso o panico nao diz se foi o X, o
    // shell ou um filho do popen.
    serial_write_str("\n[PANIC] pid=");
    serial_write_num(crate::process::current_pid());
    unsafe {
        let pcb = crate::process::current_pcb_pub();
        if !pcb.is_null() {
            serial_write_str(" name=");
            let n = (*pcb).name;
            let mut i = 0;
            while i < 64 && n[i] != 0 {
                crate::serial_write_byte(n[i]);
                i += 1;
            }
            serial_write_str(" rip=0x");
            crate::serial_write_hex((*pcb).regs.rip);
            serial_write_str(" rsp=0x");
            crate::serial_write_hex((*pcb).regs.rsp);
            serial_write_str(" kstack_top=0x");
            crate::serial_write_hex((*pcb).kernel_stack_top);
        }
    }
    serial_write_str("\n[PANIC] ");
    if let Some(location) = info.location() {
        serial_write_str(location.file());
        serial_write_str(":");
        serial_write_num(location.line() as usize);
        serial_write_str(" ");
    }
    // Mensagem do panic (ex.: "index out of bounds: the len is 16 but the index is 16").
    // Escrita byte a byte via Display, sem allocacao.
    struct W;
    impl core::fmt::Write for W {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            serial_write_str(s);
            Ok(())
        }
    }
    let _ = core::fmt::write(&mut W, format_args!("{}", info.message()));
    serial_write_str("\n");
    // Tela de panico (Fase 11, riscos R3/R6): no PC real nao ha
    // serial — a mensagem tem que aparecer na tela. Best-effort, sem
    // alocacao: "arquivo:linha: mensagem", truncado em 256 bytes.
    {
        struct BufW<'a> {
            buf: &'a mut [u8],
            len: usize,
        }
        impl core::fmt::Write for BufW<'_> {
            fn write_str(&mut self, s: &str) -> core::fmt::Result {
                for &b in s.as_bytes() {
                    if self.len < self.buf.len() {
                        self.buf[self.len] = b;
                        self.len += 1;
                    }
                }
                Ok(())
            }
        }
        let mut msgbuf = [0u8; 256];
        let msglen = {
            let mut w = BufW {
                buf: &mut msgbuf,
                len: 0,
            };
            if let Some(location) = info.location() {
                let _ = core::fmt::write(
                    &mut w,
                    format_args!("{}:{}: ", location.file(), location.line()),
                );
            }
            let _ = core::fmt::write(&mut w, format_args!("{}", info.message()));
            w.len
        };
        let msg = core::str::from_utf8(&msgbuf[..msglen]).unwrap_or("panic");
        crate::drivers::vesa::panic_screen(msg);
    }
    // Diagnostico do que estava acontecendo (best-effort, sem lock que
    // bloqueie): ultimas trocas do scheduler, ultimos syscalls e o
    // estado do heap. Sem isso, um panico no meio do desktop nao diz
    // quem chamou o que antes de morrer.
    crate::process::sched_trace_dump();
    crate::compat::linux::syscalls::dump_syscall_ring();
    match crate::memory::GLOBAL_ALLOCATOR.heap_stats_try() {
        Some((used, free_bytes, free_blocks)) => {
            serial_write_str("HEAP used=");
            serial_write_num(used);
            serial_write_str(" free=");
            serial_write_num(free_bytes);
            serial_write_str(" blocks=");
            serial_write_num(free_blocks);
            match crate::memory::GLOBAL_ALLOCATOR.heap_check_try() {
                Some(true) => serial_write_str(" check=OK\n"),
                Some(false) => serial_write_str(" check=FAIL\n"),
                None => serial_write_str(" check=?\n"),
            }
        }
        None => serial_write_str("HEAP lock ocupado (panico dentro de alloc/free?)\n"),
    }
    loop {
        unsafe {
            asm!("cli; hlt", options(nomem, nostack, preserves_flags));
        }
    }
}
