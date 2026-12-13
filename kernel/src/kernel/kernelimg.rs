// OvsbOS ORRA - /dev/kernel: o kernel exporta a propria imagem
// (instalador, docs/instalador-ovsb.md §2.2).
//
// O instalador precisa copiar o `kernel.elf` p/ a particao de boot
// do pendrive, mas o kernel em execucao nao existe como arquivo: o
// initramfs nao pode embutir o kernel nele mesmo e nao ha driver
// ISO9660/ATAPI p/ reler o kernel do CD. Solucao: ler de
// /dev/kernel devolve um ELF64 sintetizado — cabecalho ELF64 +
// program headers (um PT_LOAD por segmento, a partir dos simbolos
// do linker script) + os bytes dos segmentos copiados da memoria.
// O GRUB (multiboot2) so precisa do ELF valido + segmentos + o
// magic multiboot2 nos primeiros 32 KiB — tudo presente na imagem
// sintetizada (o .multiboot e o primeiro segmento, em offset de
// arquivo 0x1000).
//
// Ressalva (.data mutado, §2.2): a .data em memoria ja foi mutada
// pela sessao live (globais, flags, contadores). No inicio do
// `kmain`, antes de qualquer init, `backup_data()` copia a regiao
// gravavel [.data.rel.ro .. .data] p/ um buffer de backup em .bss
// e o /dev/kernel serve o backup nesse range — o kernel instalado
// boota com a .data pristina. Se a regiao nao couber no buffer, o
// backup e marcado como indisponivel e a leitura desses ranges
// devolve EIO (nunca serve .data suja em silencio).
//
// Concorrencia: o header (HDR) e os segmentos sao construidos uma
// vez no `init()`, antes do primeiro processo userspace; o backup
// e copiado uma vez no `backup_data()`, antes de qualquer init.
// Depois disso tudo aqui e so leitura — sem trava.
//
// **Caminho do Codigo:** `src/kernel/kernelimg.rs`
// **Depende de:** [../boot/linker.ld](../boot/linker.ld) (simbolos
//   de limite de secao)
// **E dependencia de:** [syscall.rs](syscall.rs) (/dev/kernel)

// Simbolos do linker script (limites de secao). O padrao e o mesmo
// de `memory.rs` (`__heap_start`/`__heap_end`).
extern "C" {
    static __kimg_start: u8;
    static __kimg_mb_end: u8;
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __relro_start: u8;
    static __data_start: u8;
    static __data_end: u8;
    static __paging_start: u8;
    static __eh_end: u8;
    static __bss_start: u8;
    static __bss_real_end: u8;
}

fn sym(s: &u8) -> usize {
    s as *const u8 as usize
}

/// Capacidade do buffer de backup da regiao gravavel
/// ([.data.rel.ro .. .data]). Medido no build 2026-12-13: ~587 KiB
/// (.data.rel.ro + .got ~0,3 KiB + .data ~586 KiB). 4 MiB da ~7x
/// de folga; se a regiao crescer alem disso, o `backup_data()`
/// marca o backup como indisponivel (ver o comentario no topo).
const BACKUP_CAP: usize = 4 * 1024 * 1024;

/// Buffer de backup da .data pristina (em .bss — o segmento .bss
/// da imagem sintetizada e NOBITS, entao o backup nao infla o
/// arquivo exportado).
static mut BACKUP: [u8; BACKUP_CAP] = [0; BACKUP_CAP];
/// Tamanho valido do backup (0 = indisponivel).
static mut BACKUP_LEN: usize = 0;

/// Offset de arquivo onde comeca o primeiro segmento (o header ELF
/// + phdrs ocupam [0, 0x1000); os segmentos sao alinhados a pagina
/// a partir dai — o magic multiboot2 fica em 0x1000, dentro dos
/// primeiros 32 KiB exigidos pelo Multiboot2).
const HDR_LEN: u64 = 0x1000;

/// Cabecalho ELF + program headers materializados (o resto de
/// [0, 0x1000) e zero — padding).
static mut HDR: [u8; HDR_LEN as usize] = [0; HDR_LEN as usize];

/// Tamanho total do arquivo sintetizado (fim do ultimo segmento
/// com file bytes; 0 = `init()` ainda nao rodou).
static mut TOTAL_SIZE: u64 = 0;

/// Fonte dos bytes de um segmento.
#[derive(Clone, Copy)]
enum Src {
    /// Bytes vivos na memoria do kernel, em `addr`.
    Live(usize),
    /// Bytes do buffer de backup, em `BACKUP[off..]`.
    Backup(usize),
    /// Sem bytes no arquivo (NOBITS).
    None,
}

/// Um segmento PT_LOAD da imagem sintetizada.
#[derive(Clone, Copy)]
struct Seg {
    vaddr: u64,
    filesz: u64,
    memsz: u64,
    flags: u32,
    file_off: u64,
    src: Src,
}

/// Segmentos (ordem de arquivo = ordem de vaddr). Preenchido pelo
/// `init()`; o .bss e o ultimo e nao tem bytes no arquivo.
static mut SEGS: [Seg; 7] = [Seg {
    vaddr: 0,
    filesz: 0,
    memsz: 0,
    flags: 0,
    file_off: 0,
    src: Src::None,
}; 7];

/// Copia a regiao gravavel [.data.rel.ro .. .data] p/ o backup.
/// Chamar como PRIMEIRA coisa do `kmain`, antes de qualquer init:
/// nesse ponto a .data ainda e a que o GRUB carregou do arquivo
/// (o boot.asm so zera o .bss). Nao usa heap nem serial — so
/// ponteiros crus.
pub fn backup_data() {
    unsafe {
        let start = sym(&__relro_start);
        let end = sym(&__data_end);
        let len = end - start;
        if len == 0 || len > BACKUP_CAP {
            // Sem backup: o read dos ranges gravaveis devolve EIO
            // (ver `read_at`) em vez de servir .data suja.
            BACKUP_LEN = 0;
            return;
        }
        core::ptr::copy_nonoverlapping(
            start as *const u8,
            BACKUP.as_mut_ptr(),
            len,
        );
        BACKUP_LEN = len;
    }
}

/// Monta o cabecalho ELF + program headers em HDR e calcula o
/// tamanho total. Chamar no `kmain` depois do `serial_init()` (o
/// log do resultado vai p/ o serial) e antes do primeiro processo
/// userspace.
pub fn init() {
    unsafe {
        let mb_start = sym(&__kimg_start) as u64;
        let mb_end = sym(&__kimg_mb_end) as u64;
        let text_start = sym(&__text_start) as u64;
        let text_end = sym(&__text_end) as u64;
        let rodata_start = sym(&__rodata_start) as u64;
        let rodata_end = sym(&__rodata_end) as u64;
        let relro_start = sym(&__relro_start) as u64;
        let data_start = sym(&__data_start) as u64;
        let data_end = sym(&__data_end) as u64;
        let paging_start = sym(&__paging_start) as u64;
        let eh_end = sym(&__eh_end) as u64;
        let bss_start = sym(&__bss_start) as u64;
        // memsz exato do segmento .bss (sem o alinhamento de pagina
        // do __bss_end) — igual ao do kernel.elf do host.
        let bss_end = sym(&__bss_real_end) as u64;

        // filesz/memsz dos segmentos (o .bss e NOBITS: filesz 0).
        // A regiao gravavel e servida do backup, em dois segmentos
        // (relro+.got e .data), como no kernel.elf do host.
        let relro_len = data_start - relro_start;
        let data_len = data_end - data_start;
        let mut off = HDR_LEN;
        let mut mk = |vaddr: u64, filesz: u64, memsz: u64, flags: u32, src: Src| {
            let s = Seg {
                vaddr,
                filesz,
                memsz,
                flags,
                file_off: off,
                src,
            };
            off += filesz.next_multiple_of(0x1000);
            s
        };
        SEGS[0] = mk(mb_start, mb_end - mb_start, mb_end - mb_start, 4, Src::Live(mb_start as usize));
        SEGS[1] = mk(text_start, text_end - text_start, text_end - text_start, 5, Src::Live(text_start as usize));
        SEGS[2] = mk(rodata_start, rodata_end - rodata_start, rodata_end - rodata_start, 4, Src::Live(rodata_start as usize));
        SEGS[3] = mk(relro_start, relro_len, relro_len, 6, Src::Backup(0));
        SEGS[4] = mk(data_start, data_len, data_len, 6, Src::Backup(relro_len as usize));
        SEGS[5] = mk(paging_start, eh_end - paging_start, eh_end - paging_start, 4, Src::Live(paging_start as usize));
        // .bss: NOBITS — nao ocupa bytes no arquivo nem avanca `off`.
        SEGS[6] = Seg {
            vaddr: bss_start,
            filesz: 0,
            memsz: bss_end - bss_start,
            flags: 6,
            file_off: off,
            src: Src::None,
        };
        TOTAL_SIZE = off;

        // --- Cabecalho ELF64 (64 B) + 7 program headers (56 B) ---
        let h = HDR.as_mut_ptr();
        let w8 = |o: usize, v: u8| unsafe { *h.add(o) = v };
        let w16 = |o: usize, v: u16| unsafe { *(h.add(o) as *mut u16) = v.to_le() };
        let w32 = |o: usize, v: u32| unsafe { *(h.add(o) as *mut u32) = v.to_le() };
        let w64 = |o: usize, v: u64| unsafe { *(h.add(o) as *mut u64) = v.to_le() };
        // e_ident: 0x7F 'E' 'L' 'F', ELFCLASS64, LSB, v1, SysV.
        w8(0, 0x7f);
        w8(1, b'E');
        w8(2, b'L');
        w8(3, b'F');
        w8(4, 2);
        w8(5, 1);
        w8(6, 1);
        w8(7, 0);
        w16(16, 2); // e_type = ET_EXEC
        w16(18, 62); // e_machine = EM_X86_64
        w32(20, 1); // e_version
        w64(24, text_start); // e_entry = _start (inicio do .text)
        w64(32, 64); // e_phoff
        w64(40, 0); // e_shoff (sem section headers)
        w32(48, 0); // e_flags
        w16(52, 64); // e_ehsize
        w16(54, 56); // e_phentsize
        w16(56, 7); // e_phnum
        w16(58, 0); // e_shentsize
        w16(60, 0); // e_shnum
        w16(62, 0); // e_shstrndx
        // Program headers.
        for (i, s) in SEGS.iter().enumerate() {
            let p = 64 + i * 56;
            w32(p, 1); // p_type = PT_LOAD
            w32(p + 4, s.flags); // p_flags
            w64(p + 8, s.file_off); // p_offset
            w64(p + 16, s.vaddr); // p_vaddr
            w64(p + 24, s.vaddr); // p_paddr (= vaddr, como no host)
            w64(p + 32, s.filesz); // p_filesz
            w64(p + 40, s.memsz); // p_memsz
            w64(p + 48, 0x1000); // p_align
        }

        crate::serial_write_str("[KERNELIMG] /dev/kernel: ");
        crate::serial_write_num(TOTAL_SIZE as usize);
        crate::serial_write_str(" bytes, .data backup ");
        if BACKUP_LEN > 0 {
            crate::serial_write_num(BACKUP_LEN);
            crate::serial_write_str(" B OK\n");
        } else {
            crate::serial_write_str("INDISPONIVEL (leitura da .data = EIO)\n");
        }
    }
}

/// Tamanho total do arquivo sintetizado (0 antes do `init()`).
pub fn total_size() -> u64 {
    unsafe { TOTAL_SIZE }
}

/// O backup da .data esta disponivel?
pub fn backup_ok() -> bool {
    unsafe { BACKUP_LEN > 0 }
}

/// Le `len` bytes do arquivo sintetizado em `off` p/ `dst`
/// (buffer do kernel — o chamador copia p/ o usuario). Devolve
/// Ok(bytes) — curto no EOF — ou Err(-errno). EIO se o range toca
/// a regiao gravavel e o backup esta indisponivel.
pub fn read_at(off: u64, dst: *mut u8, len: usize) -> Result<usize, i32> {
    unsafe {
        let total = TOTAL_SIZE;
        if total == 0 {
            return Err(-5); // EIO: init() ainda nao rodou
        }
        if off >= total {
            return Ok(0); // EOF
        }
        let mut n = core::cmp::min(len as u64, total - off) as usize;
        let mut cur = off;
        let mut out = dst;
        let mut left = n;
        while left > 0 {
            if cur < HDR_LEN {
                // Cabecalho (header + padding de zeros ate 0x1000).
                let take = core::cmp::min(left as u64, HDR_LEN - cur) as usize;
                core::ptr::copy_nonoverlapping(HDR.as_ptr().add(cur as usize), out, take);
                cur += take as u64;
                out = out.add(take);
                left -= take;
                continue;
            }
            // Acha o segmento que contem `cur` (ou o proximo).
            let mut done = false;
            for s in SEGS.iter() {
                let send = s.file_off + s.filesz;
                if cur >= s.file_off && cur < send {
                    let take = core::cmp::min(left as u64, send - cur) as usize;
                    match s.src {
                        Src::Live(addr) => {
                            core::ptr::copy_nonoverlapping(
                                (addr + (cur - s.file_off) as usize) as *const u8,
                                out,
                                take,
                            );
                        }
                        Src::Backup(boff) => {
                            if BACKUP_LEN == 0 {
                                return Err(-5); // EIO: sem backup
                            }
                            core::ptr::copy_nonoverlapping(
                                BACKUP.as_ptr().add(boff + (cur - s.file_off) as usize),
                                out,
                                take,
                            );
                        }
                        Src::None => {
                            core::ptr::write_bytes(out, 0, take);
                        }
                    }
                    cur += take as u64;
                    out = out.add(take);
                    left -= take;
                    done = true;
                    break;
                }
                if cur < s.file_off {
                    // Gap de alinhamento entre segmentos: zeros.
                    let take = core::cmp::min(left as u64, s.file_off - cur) as usize;
                    core::ptr::write_bytes(out, 0, take);
                    cur += take as u64;
                    out = out.add(take);
                    left -= take;
                    done = true;
                    break;
                }
            }
            if !done {
                // Apos o ultimo segmento com bytes: nao deveria
                // acontecer (total = fim dele) — evita loop infinito.
                break;
            }
        }
        n = (cur - off) as usize;
        Ok(n)
    }
}
