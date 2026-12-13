// OvsbOS ORRA - Carregador ELF64 (binfmt) + pilha de userland (Fase 5).
//
// Carrega ELFs estaticos (e, com PT_INTERP, o interpretador) do
// initramfs — ou, se o caminho nao estiver la, da VFS gravavel
// (/home ext2, /tmp tmpfs; Fase 8 item 22, p/ executar um binario
// instalado pelo `pkg`) — para a memoria identity-mapped e monta a
// pilha System V (argc/argv/envp/auxv). Sem isso, um binario Linux
// nem comeca (Reboot.md §8.2). Loader com streaming (2026-12-10):
// o arquivo e lido por partes, direto da fonte (`ElfSource`), sem
// buffer do arquivo inteiro no heap do kernel — o execve de um
// binario maior que o heap (o Surf, ~161 MB) passava a falhar no
// teto `VFS_EXEC_MAX` de 48 MiB; agora o limite e o espaco de
// endereco (`vaddr_ok`), nao o heap.
//
// Regras:
//   - so PT_LOAD e carregado (filesz copiado, resto zerado = .bss);
//   - p_vaddr precisa estar em RAM livre: >= 0x00400000 (binarios
//     Linux nao-PIE carregam em 0x400000), < 0x40000000, fora do
//     kernel (0x08000000..0x09000000) e fora das arenas
//     (0x04000000..0x08000000: stacks de usuario, mmap, stacks de kernel);
//   - `execve` REUTILIZA o PCB atual (mesmo pid, como no POSIX): o
//     frame de interrupcao da syscall e reescrito para o entry point
//     novo (ver syscall.rs `do_execve`);
//   - `spawn_elf` cria um processo NOVO (usado pelo kmain para o shell
//     e pelo servidor X para lancar clientes, via fork+execve).
//
// **Caminho do Codigo:** `src/compat/linux/elf.rs`
// **Depende de:** [../../kernel/initramfs.rs](../../kernel/initramfs.rs),
//   [../../kernel/process.rs](../../kernel/process.rs.md)
// **E dependencia de:** [../../kernel/syscall.rs](../../kernel/syscall.rs.md)
//   (execve nativo), [star.rs](star.rs.md) (execve Linux)

use alloc::vec::Vec;

use crate::initramfs;
use crate::process;
use crate::syscall::user_cstr_copy;

const EI_MAG0: usize = 0;
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
const EM_X86_64: u16 = 62;
const PT_LOAD: u32 = 1;
const PT_INTERP: u32 = 3;

const AT_NULL: u64 = 0;
const AT_PHDR: u64 = 3;
const AT_PHENT: u64 = 4;
const AT_PHNUM: u64 = 5;
const AT_PAGESZ: u64 = 6;
const AT_BASE: u64 = 7;
const AT_HWCAP: u64 = 16;
const AT_ENTRY: u64 = 9;
const AT_UID: u64 = 11;
const AT_EUID: u64 = 12;
const AT_GID: u64 = 13;
const AT_EGID: u64 = 14;
const AT_RANDOM: u64 = 25;

pub struct Loaded {
    pub entry: u64,
    /// Entry do programa (quando ha interpretador, AT_ENTRY).
    pub at_entry: u64,
    /// Endereco dos program headers do PROGRAMA (base + e_phoff).
    /// O musl (PIE/static-pie e ld-musl) precisa de AT_PHDR/AT_PHNUM
    /// para se relocar; sem eles o programa trava antes da 1a syscall
    /// (bug encontrado 2026-12-04: Xfbdev e dynhello nao faziam nenhuma
    /// syscall Linux apos o execve).
    pub phdr: u64,
    /// Numero de program headers do programa.
    pub phnum: u64,
    /// Base de carga do interpretador (AT_BASE, 0 sem interpretador).
    /// O ld-musl usa AT_BASE como load bias na auto-relocacao; sem
    /// ele ele cai no fallback dos phdrs (AT_PHDR = phdrs do PROGRAMA)
    /// e acha o PT_DYNAMIC do programa (p_vaddr 0x200e18) em vez do
    /// dele (0x293e20): base = 0x20293e20-0x200e18 = 0x20093008, e o
    /// loop de RELA le de DT_RELA+base = 0x200a6cb8 — pagina nao
    /// presente no gap entre os LOADs do ld-musl -> segfault 139.
    /// Causa raiz do giro do ET_DYN (item 8, 2026-12-06).
    pub at_base: u64,
    /// Fim dos segmentos carregados (base do brk).
    pub brk_base: usize,
    /// Base do slot ET_DYN (0 p/ ET_EXEC). O PCB guarda e libera no
    /// exit; o fork compartilha (+1 ref).
    pub dyn_base: u64,
    /// Segmentos PT_LOAD do programa (p/ o /proc/<pid>/maps, Fase 6
    /// item 29): ate 8, na ordem do ELF.
    pub segs: [SegInfo; 8],
    pub nsegs: usize,
    /// Segmentos PT_LOAD do interpretador (ld-musl); vazio se estatico.
    pub isegs: [SegInfo; 8],
    pub nisegs: usize,
    /// Caminho do interpretador (PT_INTERP), vazio se estatico.
    pub interp_path: [u8; 64],
    pub interp_len: usize,
}

/// Um segmento PT_LOAD (p/ o /proc/<pid>/maps, Fase 6 item 29):
/// inicio/fim virtual (fim = vaddr+memsz, sem arredondar — igual ao
/// Linux, que mostra o fim exato do mapeamento), p_flags (PF_X=1,
/// PF_W=2, PF_R=4) e offset no arquivo (alinhado a pagina p/ baixo).
#[derive(Clone, Copy)]
pub struct SegInfo {
    pub start: u64,
    pub end: u64,
    pub flags: u8,
    pub offset: u64,
}

impl SegInfo {
    const fn empty() -> Self {
        SegInfo { start: 0, end: 0, flags: 0, offset: 0 }
    }
}

/// Resultado do load_segments: entry/brk/prog_entry/ibase (como
/// antes) + os segmentos PT_LOAD carregados (p/ o maps). O campo
/// `isegs`/`interp_path` so e preenchido pela chamada externa (a
/// que achou o PT_INTERP); a recursao do interpretador devolve os
/// segmentos DELE em `segs` (a externa os move p/ `isegs`).
struct SegLoad {
    entry: u64,
    brk_base: usize,
    prog_entry: u64,
    ibase: u64,
    /// AT_PHDR do programa (base_de_carga + e_phoff) e AT_PHNUM.
    /// Calculados aqui: o `load()` antigo re-lia os phdrs do
    /// buffer inteiro p/ achar o 1o PT_LOAD — com o loader de
    /// streaming nao ha buffer p/ re-ler, entao quem tem os
    /// phdrs na mao (este `load_segments`) ja devolve os dois.
    phdr: u64,
    phnum: u64,
    segs: [SegInfo; 8],
    nsegs: usize,
    isegs: [SegInfo; 8],
    nisegs: usize,
    interp_path: [u8; 64],
    interp_len: usize,
}

fn rd16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn rd32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn rd64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

fn vaddr_ok(va: u64) -> bool {
    // Binarios Linux nao-PIE carregam em 0x400000 (BusyBox musl
    // estatico); os ELFs do ORRA usam 0x02000000+. Abaixo de 4 MB
    // fica o legado/BIOS (0..1 MB) — nunca carregar la. Exclui as
    // arenas (stacks/mmap 0x04000000..0x08000000) e o kernel INTEIRO
    // (0x08000000..kernel_end: imagem + heap; a arena de stacks de
    // kernel 0x18000000 tem exclusao propria abaixo — o limite antigo,
    // 0x09000000, deixava a arena carregavel por um ELF e o `map_page`
    // a sobrescrevia; item 7). A arena era 0x0E000000 ate 2026-12-13
    // (ver docs/i915-layout-fix.md). O teto do kernel era fixo
    // (0x10000000) e quebrou com o Geany: a imagem+heap foi p/
    // ~0x1713f000 e um ET_DYN no slot 0 mapeava por cima do heap —
    // o teto agora segue o kernel_end() (addrspace.rs).
    // Exclui tambem as janelas MMIO 0x3F800000..0x40000000 (xHCI idx
    // 508/509, virtio-gpu idx 510/511 — ver `is_kernel_pd_index` em
    // addrspace.rs): um PT_LOAD la nao falha no `map_page` — o
    // `map_anon_keep` o preservava como "ja mapeado" e o loader
    // copiava o segmento POR CIMA do MMIO, e o processo morria em
    // `__init_libc` com #PF de protecao no .bss (spdiag4 0x3f805f70,
    // item 32, 2026-12-09). Com a exclusao o execve falha limpo.
    va >= 0x0040_0000
        && va < 0x4000_0000
        && !(0x0400_0000..0x0800_0000).contains(&va)
        && !(0x0800_0000..crate::addrspace::kernel_end() as u64).contains(&va)
        && !(0x1800_0000..0x1820_0000).contains(&va)
        && !(0x3F80_0000..0x4000_0000).contains(&va)
}

/// Carrega os segmentos PT_LOAD de uma `ElfSource` na memoria.
/// Retorna (entry, brk_base) ou None (ELF invalido / fora da RAM
/// livre). Streaming (2026-12-10): le o cabecalho, os phdrs e os
/// segmentos por partes, direto da fonte — sem o arquivo inteiro
/// em memoria (ver `ElfSource`).
// Bases de carga p/ ELFs ET_DYN (PIE / shared object, ex.: ld-musl e
// binarios dinamicos). ET_EXEC carrega no p_vaddr absoluto (base 0);
// ET_DYN carrega em base + p_vaddr. Regioes livres no espaco user
// (< 1 GB, acima do kernel 0x08000000..0x09000000 e das arenas).
// Programa dinamico em 0x10000000, interpretador em 0x20000000.
// Sem isso, o ld-musl (LOAD em vaddr 0) falhava o vaddr_ok e nenhum
// binario dinamico (Xorg, Openbox dinamico, etc.) rodava.
// Implementado 2026-12-04 (Fase 6, Xorg real).
const ET_DYN_PROG_BASE: u64 = 0x1000_0000;
const ET_DYN_INTERP_BASE: u64 = 0x2000_0000;

/// Slots p/ ET_DYN (2026-12-04): o espaco de endereco e COMPARTILHADO
/// (um unico pml4 global — ver PROGRESS.md). Dois ET_DYN na mesma base
/// se sobrescrevem, como dois ET_EXEC em 0x400000. Cada carga ET_DYN
/// pega um slot proprio de 32 MB (0x10000000..0x40000000 = 24 slots),
/// com refcount: o fork compartilha o slot do pai (+1) e o exit libera
/// (-1); o execve libera o slot antigo depois de carregar o novo.
/// Sem isso, o Xfbdev (ET_EXEC 0x400000) morria assim que um filho
/// execveava outro ET_EXEC — e o static-PIE era a unica saida.
/// Causa raiz do spin do ET_DYN (2026-12-04): 0x10000000 = 256 MB,
/// EXATAMENTE o fim da RAM com `-m 256` — os segmentos eram "copiados"
/// para fora da RAM (buraco PCI) e a CPU executava zeros. Com `-m 1024`
/// o `hello static-pie OK` apareceu. O Makefile e o qemu-test.py usam
/// `-m 1024` por isso; com `-m 256` o ET_DYN volta a falhar.
/// O slot 8 (0x20000000) e reservado p/ o interpretador (ld-musl).
pub const ET_DYN_SLOT_SIZE: u64 = 0x200_0000;
pub const ET_DYN_SLOT_COUNT: usize = 24;
static mut ET_DYN_SLOTS: [u32; ET_DYN_SLOT_COUNT] = [0; ET_DYN_SLOT_COUNT];

/// Aloca um slot livre p/ um ET_DYN (refcount 1). None se esgotado.
pub fn dyn_slot_alloc() -> Option<u64> {
    unsafe {
        for i in 0..ET_DYN_SLOT_COUNT {
            let base = ET_DYN_PROG_BASE + (i as u64) * ET_DYN_SLOT_SIZE;
            if base == ET_DYN_INTERP_BASE {
                continue;
            }
            // Slot 4 (0x18000000) e a arena de stacks de kernel
            // (crate::process::KERNEL_STACK_ARENA, movida de
            // 0x0E000000 em 2026-12-13 — docs/i915-layout-fix.md).
            // Um ET_DYN carregado aqui teria o 1o PT_LOAD em cima
            // da arena e o `vaddr_ok` (que a exclui) falhava o load
            // — o /bin/busybox morria em `[LOAD] vaddr fail
            // vaddr=0x18000000` no 1o boot com o fix. Pular o slot
            // inteiro (23 slots uteis): a arena ocupa so os
            // primeiros 2 MB dele, mas o loader mapeia o binario a
            // partir da base do slot. O `vaddr_ok` continua
            // excluindo a arena como defesa em profundidade.
            if base == crate::process::KERNEL_STACK_ARENA as u64 {
                continue;
            }
            // Slots sobrepostos a imagem+heap do kernel
            // (0x08000000..kernel_end): um ET_DYN carregado aqui
            // teria o 1o PT_LOAD em cima do heap e o `vaddr_ok`
            // falhava o load. Com o Geany o kernel termina em
            // ~0x1713f000 (slots 0..3); sem ele, menos. O teto
            // segue o kernel_end() — sem isso, qualquer crescimento
            // do kernel come os slots baixos. O `vaddr_ok`
            // continua excluindo o kernel como defesa em
            // profundidade.
            if base < crate::addrspace::kernel_end() as u64 {
                continue;
            }
            if ET_DYN_SLOTS[i] == 0 {
                ET_DYN_SLOTS[i] = 1;
                return Some(base);
            }
        }
    }
    None
}

/// fork: o filho compartilha o slot do pai (+1 ref).
pub fn dyn_slot_share(base: u64) {
    if base == 0 {
        return;
    }
    unsafe {
        let i = ((base - ET_DYN_PROG_BASE) / ET_DYN_SLOT_SIZE) as usize;
        if i < ET_DYN_SLOT_COUNT {
            ET_DYN_SLOTS[i] = ET_DYN_SLOTS[i].saturating_add(1);
        }
    }
}

/// exit/execve: libera uma referencia ao slot (saturado em 0).
pub fn dyn_slot_release(base: u64) {
    if base == 0 {
        return;
    }
    unsafe {
        let i = ((base - ET_DYN_PROG_BASE) / ET_DYN_SLOT_SIZE) as usize;
        if i < ET_DYN_SLOT_COUNT {
            ET_DYN_SLOTS[i] = ET_DYN_SLOTS[i].saturating_sub(1);
        }
    }
}

/// Tamanho maximo de uma fatia de leitura de segmento (ver
/// `ElfSource::read_at` / `load_segments`): 1 MiB. A fatia solta o
/// `Ext2Guard` entre as chamadas — um segmento de 100 MB lido
/// numa so chamada seguraria o FS por minutos.
const SEG_READ_CHUNK: usize = 1024 * 1024;

/// Fonte de bytes de um ELF — o loader com streaming (2026-12-10).
///
/// Antes o `load()` lia o arquivo INTEIRO para um `Vec` no heap do
/// kernel (`read_vfs_file`, teto `VFS_EXEC_MAX` de 48 MiB) e o
/// `load_segments` copiava os PT_LOAD desse buffer. Um binario
/// maior que o teto — o Surf, ~161 MB stripado — morria no execve
/// com ENOENT (`/home/surf: not found`), e subir o teto nao
/// adianta: o heap do kernel tem 96 MiB (item 21). Agora o loader
/// LE POR PARTES, direto da fonte, sem materializar o arquivo: o
/// cabecalho (64 B) e cada phdr (56 B) vao para buffers pequenos
/// na stack de kernel, e cada PT_LOAD e copiado em fatias de ate
/// 1 MiB DIRETO para o VA de destino (ja mapeado no espaco novo)
/// — `ext2::read` e `tmpfs::tmp_read` escrevem no endereco dado,
/// e o initramfs copia da fatia estatica. O heap do kernel nao
/// entra no caminho: o unico limite que resta e o espaco de
/// endereco (`vaddr_ok`: < 1 GB, fora de arenas/kernel/MMIO) + a
/// RAM p/ as paginas mapeadas (`map_anon_keep` falha sem frames).
/// Por isso o `VFS_EXEC_MAX` sumiu: o teto era do heap, e o heap
/// nao e mais o gargalo.
///
/// Stack de kernel: o caminho do execve ja soma ~8,9 KB numa
/// stack util de 16 KB (item 34/KSTACK-OVERFLOW) — por isso NAO
/// ha buffer de chunk na stack: a leitura vai direto p/ o
/// destino. Os unicos buffers novos sao o cabecalho (64 B), um
/// phdr (56 B) e o caminho do PT_INTERP (256 B, que ja existia).
enum ElfSource {
    /// Fatia estatica do initramfs (`initramfs::find`).
    Mem(&'static [u8]),
    /// Arquivo regular do /home (ext2).
    Ext2 { ino: u32, size: usize },
    /// Arquivo do /tmp (tmpfs).
    Tmpfs { idx: usize, size: usize },
}

impl ElfSource {
    /// Abre `path` como fonte de ELF: initramfs primeiro, depois
    /// a VFS gravavel (/home ext2, /tmp tmpfs). None = nao existe,
    /// nao e arquivo regular ou esta vazio. Sem teto de tamanho.
    fn open(path: &str) -> Option<ElfSource> {
        if let Some(b) = initramfs::find(path) {
            return Some(ElfSource::Mem(b));
        }
        if let Some(rest) = path.strip_prefix("/home/") {
            if rest.is_empty() || !crate::ext2::mounted() {
                return None;
            }
            let ino = crate::ext2::lookup_path(path).ok()?;
            let inode = crate::ext2::stat_ino(ino).ok()?;
            // So arquivo regular (S_IFMT 0o170000, S_IFREG
            // 0o100000): diretorio lido aqui viraria lixo no
            // load_segments.
            if inode.mode & 0o170000 != 0o100000 {
                return None;
            }
            let size = inode.size as usize;
            if size == 0 {
                return None;
            }
            return Some(ElfSource::Ext2 { ino, size });
        }
        if let Some(rest) = path.strip_prefix("/tmp/") {
            if rest.is_empty() {
                return None;
            }
            let idx = crate::tmpfs::tmp_lookup(rest.as_bytes(), false)?;
            let size = crate::tmpfs::tmp_len(idx);
            if size == 0 {
                return None;
            }
            return Some(ElfSource::Tmpfs { idx, size });
        }
        None
    }

    fn size(&self) -> usize {
        match self {
            ElfSource::Mem(b) => b.len(),
            ElfSource::Ext2 { size, .. } => *size,
            ElfSource::Tmpfs { size, .. } => *size,
        }
    }

    /// Tipo do ELF (e_type, offset 16) — p/ o `load()` decidir o
    /// slot ET_DYN antes de chamar o `load_segments`. None =
    /// curto demais p/ ter cabecalho. (O `load()` antigo fazia
    /// `rd16(bytes, 16)` sem checar o tamanho — um arquivo de
    /// initramfs com < 16 bytes dava panico de indice aqui.)
    fn elf_type(&self) -> Option<u16> {
        let mut b = [0u8; 2];
        if self.read_at(16, b.as_mut_ptr(), 2)? != 2 {
            return None;
        }
        Some(u16::from_le_bytes(b))
    }

    /// Le ate `len` bytes a partir de `off` para `dst` (endereco
    /// cru: buffer de kernel ou VA de usuario ja mapeada no
    /// espaco atual — o chamador garante que `dst..dst+len` e
    /// gravavel). Devolve os bytes lidos; None = erro de leitura.
    /// Short read (Some(n), n < len) so acontece no fim do
    /// arquivo.
    fn read_at(&self, off: usize, dst: *mut u8, len: usize) -> Option<usize> {
        if len == 0 {
            return Some(0);
        }
        match self {
            ElfSource::Mem(b) => {
                if off >= b.len() {
                    return Some(0);
                }
                let n = core::cmp::min(len, b.len() - off);
                unsafe {
                    core::ptr::copy_nonoverlapping(b.as_ptr().add(off), dst, n);
                }
                Some(n)
            }
            ElfSource::Ext2 { ino, size } => {
                if off >= *size {
                    return Some(0);
                }
                let n = core::cmp::min(len, *size - off);
                crate::ext2::read(*ino, off, dst as usize, n).ok()
            }
            ElfSource::Tmpfs { idx, size } => {
                if off >= *size {
                    return Some(0);
                }
                let n = core::cmp::min(len, *size - off);
                let buf = unsafe { core::slice::from_raw_parts_mut(dst, n) };
                let r = crate::tmpfs::tmp_read(*idx, off, buf);
                if r == 0 {
                    return None;
                }
                Some(r)
            }
        }
    }
}

/// Carrega os segmentos PT_LOAD de um ELF no espaco `space` (o do
/// processo sendo criado/carregado — o chamador ja trocou o CR3).
/// Retorna (entry, brk_base, prog_entry, interp_base).
fn load_segments(src: &ElfSource, base: u64, space: *mut crate::addrspace::AddrSpace) -> Option<SegLoad> {
    // Cabecalho ELF (64 B), lido da fonte — nao do buffer inteiro.
    if src.size() < 64 {
        crate::serial_write_str("[LOAD] small size=");
        crate::serial_write_num(src.size());
        crate::serial_write_str("\n");
        return None;
    }
    let mut hdr = [0u8; 64];
    if src.read_at(0, hdr.as_mut_ptr(), 64)? != 64 {
        crate::serial_write_str("[LOAD] hdr read fail\n");
        return None;
    }
    if hdr[EI_MAG0..EI_MAG0 + 4] != [0x7F, b'E', b'L', b'F'] {
        crate::serial_write_str("[LOAD] bad magic\n");
        return None;
    }
    if hdr[4] != 2 || hdr[5] != 1 {
        crate::serial_write_str("[LOAD] bad class\n");
        return None; // so ELF64 little-endian
    }
    let ty = rd16(&hdr, 16);
    if ty != ET_EXEC && ty != ET_DYN {
        crate::serial_write_str("[LOAD] bad type ty=");
        crate::serial_write_num(ty as usize);
        crate::serial_write_str("\n");
        return None;
    }
    if rd16(&hdr, 18) != EM_X86_64 {
        crate::serial_write_str("[LOAD] bad machine\n");
        return None;
    }
    let entry = base + rd64(&hdr, 24);
    let phoff = rd64(&hdr, 32) as usize;
    let phentsize = rd16(&hdr, 54) as usize;
    let phnum = rd16(&hdr, 56) as usize;
    if phoff == 0 || phentsize < 56 || phnum == 0 || phnum > 16 {
        crate::serial_write_str("[LOAD] bad phdr-hdr phoff=");
        crate::serial_write_num(phoff);
        crate::serial_write_str(" phentsize=");
        crate::serial_write_num(phentsize);
        crate::serial_write_str(" phnum=");
        crate::serial_write_num(phnum);
        crate::serial_write_str("\n");
        return None;
    }
    let mut brk_base: usize = 0;
    // p_vaddr do 1o PT_LOAD (p/ o AT_PHDR do ET_EXEC — o `load()`
    // antigo o achava re-lendo os phdrs do buffer; aqui quem tem
    // os phdrs na mao ja registra). None = nenhum PT_LOAD visto.
    let mut first_load_vaddr: Option<u64> = None;
    // Caminho do PT_INTERP, lido p/ um buffer proprio (antes era
    // um slice emprestado do buffer inteiro).
    let mut interp: Option<([u8; 256], usize)> = None;
    let mut segs: [SegInfo; 8] = [SegInfo::empty(); 8];
    let mut nsegs: usize = 0;
    for i in 0..phnum {
        // Um phdr por vez (56 B na stack) — o offset e checado
        // contra o tamanho do arquivo, nao contra um buffer.
        let ph = match phoff.checked_add(i.checked_mul(phentsize)?) {
            Some(p) => p,
            None => return None,
        };
        if ph.checked_add(56)? > src.size() {
            return None;
        }
        let mut phb = [0u8; 56];
        if src.read_at(ph, phb.as_mut_ptr(), 56)? != 56 {
            crate::serial_write_str("[LOAD] phdr read fail i=");
            crate::serial_write_num(i);
            crate::serial_write_str("\n");
            return None;
        }
        let p_type = rd32(&phb, 0);
        if p_type == PT_INTERP {
            let off = rd64(&phb, 8) as usize;
            // p_filesz esta em ph+32 (NAO ph+16, que e p_vaddr — para o
            // dynhello o p_vaddr e 0x270=624, que e > 256 e fazia o loader
            // rejeitar o ELF inteiro; bug encontrado 2026-12-04).
            let size = rd64(&phb, 32) as usize;
            if off.checked_add(size)? > src.size() || size == 0 || size > 256 {
                return None;
            }
            let mut path = [0u8; 256];
            if src.read_at(off, path.as_mut_ptr(), size)? != size {
                return None;
            }
            interp = Some((path, size));
            continue;
        }
        if p_type != PT_LOAD {
            continue;
        }
        let offset = rd64(&phb, 8) as usize;
        let vaddr = base + rd64(&phb, 16);
        let filesz = rd64(&phb, 32) as usize;
        let memsz = rd64(&phb, 40) as usize;
        // Registra o 1o PT_LOAD antes do pulo do segmento vazio —
        // o AT_PHDR do ET_EXEC usa o p_vaddr dele mesmo quando o
        // segmento e vazio (o `load()` antigo nao pulava vazios
        // na varredura do phdr).
        if first_load_vaddr.is_none() {
            first_load_vaddr = Some(rd64(&phb, 16));
        }
        // Segmento vazio (ex.: .data sem conteudo — o link.ld com PHDRS
        // emite um LOAD RW vazio para programas sem dados): nao contribui
        // nada; pula em vez de rejeitar o ELF inteiro. Sem isso, o
        // execve de hello/linux-hello falhava (2o LOAD vaddr=0, memsz=0).
        if memsz == 0 {
            continue;
        }
        // /proc/<pid>/maps (Fase 6 item 29): registra o segmento
        // ANTES de mapear (o p_flags esta em ph+4: PF_X=1, PF_W=2,
        // PF_R=4). So os 8 primeiros (o ELF tipico tem 2-4).
        if nsegs < 8 {
            segs[nsegs] = SegInfo {
                start: vaddr,
                end: vaddr + memsz as u64,
                flags: rd32(&phb, 4) as u8,
                offset: (offset & !4095) as u64,
            };
            nsegs += 1;
        }
        if !vaddr_ok(vaddr) || !vaddr_ok(vaddr + memsz as u64 - 1) {
            crate::serial_write_str("[LOAD] vaddr fail vaddr=0x");
            crate::serial_write_hex(vaddr as usize);
            crate::serial_write_str(" memsz=0x");
            crate::serial_write_hex(memsz);
            crate::serial_write_str("\n");
            return None;
        }
        if offset.checked_add(filesz)? > src.size() {
            crate::serial_write_str("[LOAD] bounds fail off=0x");
            crate::serial_write_hex(offset);
            crate::serial_write_str(" filesz=0x");
            crate::serial_write_hex(filesz);
            crate::serial_write_str(" size=0x");
            crate::serial_write_hex(src.size());
            crate::serial_write_str("\n");
            return None;
        }
        // Fase 1 do roadmap: com espacos por processo, as paginas do
        // segmento NAO estao mapeadas no espaco novo (o mapa identidade
        // global morreu) — mapeia-as aqui (frames novos zerados, USER),
        // antes de copiar os bytes. `space` e o espaco do processo
        // sendo carregado (o chamador ja trocou o CR3 p/ ele — ver
        // spawn_elf/execve_load). O BSS (memsz > filesz) ja vem zerado
        // (frames novos); o write_bytes abaixo e redundante, mas fica
        // (defesa + o guarda ZERO-OVERLAP continua valendo).
        // map_anon_keep (nao map_anon): dois PT_LOAD podem compartilhar
        // uma pagina (.rodata termina no meio dela e .data comeca nela)
        // — o map_anon comum realocaria a pagina com um frame zerado e
        // apagaria o .rodata do segmento anterior (bug 2026-12-06).
        let seg_start = (vaddr as usize) & !4095;
        let seg_end = ((vaddr as usize) + memsz + 4095) & !4095;
        if space.is_null()
            || !unsafe {
                (*space).map_anon_keep(seg_start, seg_end - seg_start, crate::addrspace::PTE_USER_FLAGS)
            }
        {
            // Diagnostico: um segmento grande falha aqui por falta
            // de frames (e nao por bug do loader) — o free_frames
            // do [EXEC] load fail decide entre as duas causas.
            crate::serial_write_str("[LOAD] map fail vaddr=0x");
            crate::serial_write_hex(vaddr as usize);
            crate::serial_write_str(" len=0x");
            crate::serial_write_hex(seg_end - seg_start);
            crate::serial_write_str("\n");
            return None;
        }
        // Copia do segmento em fatias de ate SEG_READ_CHUNK, DIRETO
        // da fonte p/ o VA de destino (sem buffer intermediario e
        // sem tocar no heap do kernel — ver ElfSource). A fatia
        // solta o Ext2Guard entre as chamadas. Short read (n == 0
        // antes do fim) = arquivo truncado/corrompido: falha.
        let dst = vaddr as *mut u8;
        let mut done = 0usize;
        while done < filesz {
            let want = core::cmp::min(filesz - done, SEG_READ_CHUNK);
            let n = match src.read_at(offset + done, unsafe { dst.add(done) }, want) {
                Some(n) => n,
                None => {
                    crate::serial_write_str("[LOAD] copy fail off=0x");
                    crate::serial_write_hex(offset + done);
                    crate::serial_write_str(" done=0x");
                    crate::serial_write_hex(done);
                    crate::serial_write_str(" filesz=0x");
                    crate::serial_write_hex(filesz);
                    crate::serial_write_str("\n");
                    return None;
                }
            };
            if n == 0 {
                crate::serial_write_str("[LOAD] copy short off=0x");
                crate::serial_write_hex(offset + done);
                crate::serial_write_str(" done=0x");
                crate::serial_write_hex(done);
                crate::serial_write_str(" filesz=0x");
                crate::serial_write_hex(filesz);
                crate::serial_write_str("\n");
                return None;
            }
            done += n;
        }
        unsafe {
            if memsz > filesz {
                // Guarda (crash xstart 2026-12-04): o zeramento do BSS
                // nao pode alcancar a arena de stacks de kernel
                // (0x18000000..0x18080000) — senao o frame de retorno
                // da syscall de um processo e destruido e o `iretq`
                // pula p/ 0. (A arena era 0x07000000 antes de 2026-12-04
                // e 0x0E000000 ate 2026-12-13.)
                let zaddr = (vaddr as usize) + filesz;
                let zsize = memsz - filesz;
                if zsize != 0 && zaddr < 0x1808_0000 && zaddr + zsize > 0x1800_0000 {
                    crate::serial_write_str("ZERO-OVERLAP elf-bss addr=0x");
                    crate::serial_write_hex(zaddr);
                    crate::serial_write_str(" size=0x");
                    crate::serial_write_hex(zsize);
                    crate::serial_write_str(" pid=");
                    crate::serial_write_num(crate::process::current_pid());
                    crate::serial_write_str("\n");
                    loop {
                        core::arch::asm!("cli; hlt", options(nomem, nostack, preserves_flags));
                    }
                }
                core::ptr::write_bytes(dst.add(filesz), 0, memsz - filesz);
            }
        }
        let end = (vaddr as usize) + memsz;
        if end > brk_base {
            brk_base = end;
        }
    }
    if brk_base == 0 {
        return None;
    }
    // AT_PHDR/AT_PHNUM p/ o auxv (ver SegLoad::phdr): ET_DYN usa
    // a base do slot; ET_EXEC usa o p_vaddr do 1o PT_LOAD (que
    // sempre existe aqui — brk_base != 0 implica >= 1 PT_LOAD
    // nao-vazio processado).
    let phdr_base = if ty == ET_DYN {
        base
    } else {
        first_load_vaddr.unwrap_or(0)
    };
    let phdr = phdr_base + rd64(&hdr, 32);
    let phnum_u = phnum as u64;
    // Interpretador dinamico (PT_INTERP): NAO carrega aqui — o
    // load_segments antigo chamava a si mesmo p/ o interpretador
    // (recursao) e o execve de binario dinamico estourava a stack
    // de kernel de 8 KB uteis (KSTACK-OVERFLOW em load_segments+0x63,
    // visto no boot: o kernel parava no 1o execve dinamico —
    // syslogd ou xstart, conforme o servico). O caminho do execve
    // (dispatch 3256B + do_execve_linux 1320B + execve_load 1432B
    // + load 2x 1912B) ja somava ~10,8 KB; a recursao custava um
    // frame inteiro (1912B). Agora so REGISTRA o caminho (ipath/
    // ilen) e devolve o SegLoad do programa; quem carrega o
    // interpretador e o load(), em sequencia (mesmo nivel de
    // aninhamento), nao aninhado. entry aqui e o do programa — o
    // load() troca p/ o do interpretador depois.
    if let Some((interp_path, interp_size)) = interp {
        // O caminho vem com NUL; corta nele.
        let n = core::cmp::min(interp_size, 255);
        let mut len = 0;
        while len < n && interp_path[len] != 0 {
            len += 1;
        }
        let mut ipath = [0u8; 64];
        let ilen = core::cmp::min(len, 63);
        ipath[..ilen].copy_from_slice(&interp_path[..ilen]);
        return Some(SegLoad {
            entry,
            brk_base,
            prog_entry: entry,
            ibase: 0,
            phdr,
            phnum: phnum_u,
            segs,
            nsegs,
            isegs: [SegInfo::empty(); 8],
            nisegs: 0,
            interp_path: ipath,
            interp_len: ilen,
        });
    }
    Some(SegLoad {
        entry,
        brk_base,
        prog_entry: entry,
        ibase: 0,
        phdr,
        phnum: phnum_u,
        segs,
        nsegs,
        isegs: [SegInfo::empty(); 8],
        nisegs: 0,
        interp_path: [0u8; 64],
        interp_len: 0,
    })
}

/// Le os primeiros bytes de um programa (ate `max` bytes), sem
/// materializar o arquivo inteiro — p/ o sniff de `#!` do
/// resolve_shebang. O `read_program_bytes` antigo lia o arquivo
/// TODO p/ o heap (teto `VFS_EXEC_MAX` de 48 MiB): um binario
/// grande (o Surf, 161 MB) morria no `resolve_shebang` ANTES
/// mesmo do `load()` — o execve virava ENOENT. O shebang so
/// precisa da primeira linha (o Linux limita a linha a 256
/// bytes), entao 512 bytes bastam; o resto do arquivo nunca e
/// lido aqui. Resolve symlinks (max 8, como o `load()`).
/// Usado pelo suporte a `#!` do execve_load (syscall.rs), que
/// precisa espiar os 2 primeiros bytes ANTES de decidir o que
/// carregar: o load() so sabe ler ELF, e um script chegaria la
/// como lixo.
pub(crate) fn read_program_head(path: &str, max: usize) -> Option<Vec<u8>> {
    let mut cur = path;
    let mut resolved = [0u8; 256];
    for _ in 0..8 {
        match initramfs::readlink(cur) {
            Some(target) => {
                let t = target.as_bytes();
                let n = core::cmp::min(t.len(), 255);
                resolved[..n].copy_from_slice(&t[..n]);
                cur = match core::str::from_utf8(&resolved[..n]) {
                    Ok(s) => s,
                    Err(_) => return None,
                };
            }
            None => break,
        }
    }
    let src = ElfSource::open(cur)?;
    let n = core::cmp::min(src.size(), max);
    let mut v: Vec<u8> = Vec::with_capacity(n);
    // SAFETY: o Vec tem capacidade p/ n; o read_at escreve direto
    // no buffer e o set_len so acontece depois (sem set_len
    // parcial, sem leak).
    let got = src.read_at(0, v.as_mut_ptr(), n)?;
    if got == 0 {
        return None;
    }
    unsafe {
        v.set_len(got);
    }
    Some(v)
}

/// Resolve `#!` p/ o execve_load (syscall.rs): se `path` for um
/// script, devolve (interpretador, argv reescrito como [interp,
/// opt-arg?, script, argv[1..]] — a semantica do Linux); senao
/// devolve (path, argv) intactos. Max 4 niveis de interpretador
/// (o Linux aceita alguns; na pratica 1 basta p/ os hooks do XDM).
/// None = falha: interpretador sem bit X, shebang vazio, caminho
/// invalido ou arquivo sumido — o execve falha (o chamador vira
/// ENOENT/EACCES). Sem isso o load() lia o script como ELF e
/// falhava, e o xdm morria apos o login com `can't execute
/// "/etc/X11/xdm/Xsetup_0" (err 2)` (item 36): o modo 0644 dos
/// scripts (ver initramfs_file_mode) era so a primeira causa.
pub(crate) fn resolve_shebang(
    path: &str,
    argv: &[&[u8]],
) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
    let mut cur_path: Vec<u8> = path.as_bytes().to_vec();
    let mut cur_argv: Vec<Vec<u8>> = argv.iter().map(|a| a.to_vec()).collect();
    for _ in 0..4 {
        let cur_str = core::str::from_utf8(&cur_path).ok()?;
        // So a cabeca do arquivo (512 B): o shebang e a 1a linha.
        // Ler o arquivo inteiro aqui matava o execve de binario
        // grande antes do load() (ver read_program_head).
        let bytes = read_program_head(cur_str, 512)?;
        if bytes.len() < 2 || &bytes[..2] != b"#!" {
            break; // nao e script: carrega como ELF
        }
        // Linha do shebang ate o \n (ou fim do arquivo).
        let mut lend = bytes.len();
        for i in 2..bytes.len() {
            if bytes[i] == b'\n' {
                lend = i;
                break;
            }
        }
        let line = &bytes[2..lend];
        let mut i = 0usize;
        while i < line.len() && (line[i] == b' ' || line[i] == b'\t') {
            i += 1;
        }
        let istart = i;
        while i < line.len() && line[i] != b' ' && line[i] != b'\t' {
            i += 1;
        }
        let interp = &line[istart..i];
        if interp.is_empty() {
            return None; // `#!` sem interpretador: ENOEXEC no Linux
        }
        // Argumento opcional: UM so (o resto da linha, sem os
        // espacos das pontas) — como o Linux; `#!/bin/sh -x` vira
        // ["-x"].
        let mut j = i;
        while j < line.len() && (line[j] == b' ' || line[j] == b'\t') {
            j += 1;
        }
        let mut k = line.len();
        while k > j
            && (line[k - 1] == b' '
                || line[k - 1] == b'\t'
                || line[k - 1] == b'\r')
        {
            k -= 1;
        }
        let optarg = &line[j..k];
        let interp_str = core::str::from_utf8(interp).ok()?;
        // O interpretador tambem precisa do bit X (mesmo backstop
        // do alvo; sem ele o execve cairia no mesmo ENOENT um
        // nivel abaixo).
        let (imode, iuid, igid) =
            crate::compat::linux::syscalls::file_owner_ids(interp_str);
        if imode & 0o170000 == 0o040000
            || !crate::process::perm_ok(imode, iuid, igid, 0o1)
        {
            return None;
        }
        // Novo argv: [interp, opt-arg?, script, argv[1..]].
        let mut next: Vec<Vec<u8>> = Vec::new();
        next.push(interp.to_vec());
        if !optarg.is_empty() {
            next.push(optarg.to_vec());
        }
        next.push(cur_path.clone());
        for a in cur_argv.iter().skip(1) {
            next.push(a.clone());
        }
        cur_argv = next;
        cur_path = interp.to_vec();
    }
    Some((cur_path, cur_argv))
}

/// Carrega um ELF do initramfs (ou da VFS gravavel — /home ext2,
/// /tmp tmpfs) no espaco `space`. Retorna Loaded ou None.
pub fn load(path: &str, space: *mut crate::addrspace::AddrSpace) -> Option<Loaded> {
    // Resolve symlinks (ex.: /bin/ls -> /bin/busybox): o `find` so
    // olha FILES; sem isso o execve de um applet via symlink falha
    // e o `sh` retorna 127 para qualquer comando externo. Max 8.
    let mut cur = path;
    let mut resolved = [0u8; 256];
    for _ in 0..8 {
        match initramfs::readlink(cur) {
            Some(target) => {
                let t = target.as_bytes();
                let n = core::cmp::min(t.len(), 255);
                resolved[..n].copy_from_slice(&t[..n]);
                cur = match core::str::from_utf8(&resolved[..n]) {
                    Ok(s) => s,
                    Err(_) => return None,
                };
            }
            None => break,
        }
    }
    // Fonte do ELF (initramfs ou VFS gravavel — /home ext2, /tmp
    // tmpfs — e o que permite executar um binario instalado pelo
    // `pkg`, Fase 8 item 22). Streaming: o arquivo nunca e
    // materializado no heap (ver ElfSource) — o `load_segments`
    // le por partes, direto da fonte.
    let src = match ElfSource::open(cur) {
        Some(s) => s,
        None => {
            crate::serial_write_str("[LOAD] open fail path=");
            crate::serial_write_str(cur);
            crate::serial_write_str("\n");
            return None;
        }
    };
    // Base do programa: ET_DYN (PIE) -> slot proprio (refcount);
    // ET_EXEC -> 0. Sem slot livre, o execve falha (ENOMEM).
    let ty = match src.elf_type() {
        Some(t) => t,
        None => {
            crate::serial_write_str("[LOAD] type fail path=");
            crate::serial_write_str(cur);
            crate::serial_write_str("\n");
            return None;
        }
    };
    let (base, dyn_base) = if ty == ET_DYN {
        match dyn_slot_alloc() {
            Some(b) => (b, b),
            None => {
                    return None;
            }
        }
    } else {
        (0, 0)
    };
    let mut seg = match load_segments(&src, base, space) {
        Some(t) => t,
        None => {
            // Falha apos alocar o slot: devolve (senao vaza 32 MB).
            if dyn_base != 0 {
                dyn_slot_release(dyn_base);
            }
            return None;
        }
    };
    // Interpretador dinamico (PT_INTERP): carrega EM SEQUENCIA
    // (mesmo nivel de aninhamento do programa), nao dentro do
    // load_segments — ver o comentario la (KSTACK-OVERFLOW).
    // O entry vira o do interpretador; brk_base, prog_entry
    // (AT_ENTRY), segs e o caminho continuam sendo do programa.
    if seg.interp_len != 0 {
        let ok = (|| -> Option<()> {
            let path = core::str::from_utf8(&seg.interp_path[..seg.interp_len]).ok()?;
            let interp_bytes = initramfs::find(path)?;
            let isrc = ElfSource::Mem(interp_bytes);
            let ity = isrc.elf_type()?;
            let ibase = if ity == ET_DYN {
                ET_DYN_INTERP_BASE
            } else {
                0
            };
            let iload = load_segments(&isrc, ibase, space)?;
            seg.entry = iload.entry;
            seg.ibase = ibase;
            seg.isegs = iload.segs;
            seg.nisegs = iload.nsegs;
            Some(())
        })();
        if ok.is_none() {
            if dyn_base != 0 {
                dyn_slot_release(dyn_base);
            }
            return None;
        }
    }
    let (entry, brk_base, at_entry, at_base) = (seg.entry, seg.brk_base, seg.prog_entry, seg.ibase);
    // AT_PHDR/AT_PHNUM: o musl (PIE/static-pie e ld-musl) precisa deles
    // para se relocar; sem eles o programa trava antes da 1a syscall.
    // phdr = base_de_carga + e_phoff (offset 32), phnum = e_phnum
    // (offset 56). A base de carga NAO e 0 p/ ET_EXEC: e o p_vaddr do
    // primeiro PT_LOAD (0x02800000, 0x30000000...). Antes o ET_EXEC
    // usava base=0 e o AT_PHDR saia 0x40 — o musl lia lixo no
    // dl_iterate_phdr (dladdr falhava, build_id NULL, o Mesa travava
    // no virgl_disk_cache_create com note NULL). P/ ET_DYN a base e
    // o slot alocado (como antes). Os dois ja vem do load_segments
    // (ver SegLoad::phdr) — sem re-varredura dos phdrs.
    let phdr = seg.phdr;
    let phnum = seg.phnum;
    Some(Loaded {
        entry,
        at_entry,
        at_base,
        brk_base,
        phdr,
        phnum,
        dyn_base,
        segs: seg.segs,
        nsegs: seg.nsegs,
        isegs: seg.isegs,
        nisegs: seg.nisegs,
        interp_path: seg.interp_path,
        interp_len: seg.interp_len,
    })
}

/// Monta a pilha System V no topo da stack dada.
/// `argv`/`envp` sao fatias de strings ja copiadas (kernel).
/// Retorna o RSP inicial (16-alinhado), ou 0 em falha.
pub fn build_stack(
    stack_top: usize,
    argv: &[&[u8]],
    envp: &[&[u8]],
    entry: u64,
    at_entry: u64,
    phdr: u64,
    phnum: u64,
    at_base: u64,
) -> usize {
    // A pilha e montada de cima para baixo num buffer temporario e
    // depois copiada para a stack real (evita escrever ao contrario).
    let mut rsp = stack_top;
    // 1. Strings (argv + envp), do fim para o comeco.
    let mut argv_ptrs: [usize; 66] = [0; 66];
    let mut envp_ptrs: [usize; 66] = [0; 66];
    if argv.len() > 66 || envp.len() > 66 {
        return 0;
    }
    for (i, s) in argv.iter().enumerate() {
        if s.len() + 1 > 1024 {
            return 0;
        }
        rsp -= s.len() + 1;
        unsafe {
            core::ptr::copy_nonoverlapping(s.as_ptr(), rsp as *mut u8, s.len());
            *(rsp as *mut u8).add(s.len()) = 0;
        }
        argv_ptrs[i] = rsp;
    }
    for (i, s) in envp.iter().enumerate() {
        if s.len() + 1 > 1024 {
            return 0;
        }
        rsp -= s.len() + 1;
        unsafe {
            core::ptr::copy_nonoverlapping(s.as_ptr(), rsp as *mut u8, s.len());
            *(rsp as *mut u8).add(s.len()) = 0;
        }
        envp_ptrs[i] = rsp;
    }
    // 1b. AT_RANDOM (ABI do Linux): 16 bytes aleatorios na stack. A
    // glibc (__libc_start_main_impl) le o _dl_random p/ o canary do
    // stack protector — sem AT_RANDOM o _dl_random fica NULL e o
    // binario morre com SIGSEGV antes do main (rip no _dl_random,
    // addr=0x0). O musl tolera a falta, por isso os binarios do ORRA
    // nunca viram o buraco; qualquer binario glibc estatico (o
    // bigbin de teste, e no futuro um binario vindo de fora) precisa
    // dele. Fonte: fill_random (xorshift64*, o mesmo do getrandom).
    let mut rand_bytes: [u8; 16] = [0; 16];
    crate::syscall::fill_random(&mut rand_bytes);
    rsp -= 16;
    unsafe {
        core::ptr::copy_nonoverlapping(rand_bytes.as_ptr(), rsp as *mut u8, 16);
    }
    let at_random = rsp;
    // 2. auxv + envp + argv + argc, com alinhamento de 16.
    // AT_PHDR/AT_PHENT/AT_PHNUM sao obrigatorios p/ PIE (musl se reloca
    // por eles); sem eles o programa trava antes da 1a syscall.
    // AT_BASE (base do interpretador) so existe com interpretador:
    // sem ele o ld-musl usa o fallback dos phdrs e se reloca errado
    // (ver Loaded::at_base — causa raiz do giro do ET_DYN, item 8).
    // AT_UID/AT_EUID/AT_GID/AT_EGID (item 22): a glibc estatica
    // tambem os le no arranque; AT_HWCAP fica 0 (sem extensoes
    // anunciadas). O auxv cabe 14 pares (13 no maximo: os 12 fixos
    // + AT_BASE condicional + AT_NULL).
    let mut auxv: [(u64, u64); 14] = [(0, 0); 14];
    let mut naux = 0;
    auxv[naux] = (AT_PHDR, phdr);
    naux += 1;
    auxv[naux] = (AT_PHENT, 56);
    naux += 1;
    auxv[naux] = (AT_PHNUM, phnum);
    naux += 1;
    auxv[naux] = (AT_PAGESZ, 4096);
    naux += 1;
    auxv[naux] = (AT_HWCAP, 0);
    naux += 1;
    auxv[naux] = (AT_UID, crate::process::current_uid() as u64);
    naux += 1;
    auxv[naux] = (AT_EUID, crate::process::current_euid() as u64);
    naux += 1;
    auxv[naux] = (AT_GID, crate::process::current_gid() as u64);
    naux += 1;
    auxv[naux] = (AT_EGID, crate::process::current_egid() as u64);
    naux += 1;
    if at_base != 0 {
        auxv[naux] = (AT_BASE, at_base);
        naux += 1;
    }
    auxv[naux] = (AT_ENTRY, at_entry);
    naux += 1;
    auxv[naux] = (AT_RANDOM, at_random as u64);
    naux += 1;
    auxv[naux] = (AT_NULL, 0);
    naux += 1;
    // Frame com folga p/ argc + argv (ate 66+1) + envp (ate 66+1) +
    // auxv (14 pares): 160 u64. O array antigo (64) ja estourava
    // com argv+envp grandes; o auxv maior (AT_RANDOM etc.) piorou.
    let mut frame: [u64; 160] = [0; 160];
    let mut n = 0;
    frame[n] = argv.len() as u64;
    n += 1;
    for i in 0..argv.len() {
        frame[n] = argv_ptrs[i] as u64;
        n += 1;
    }
    frame[n] = 0;
    n += 1;
    for i in 0..envp.len() {
        frame[n] = envp_ptrs[i] as u64;
        n += 1;
    }
    frame[n] = 0;
    n += 1;
    for (k, v) in auxv.iter().take(naux) {
        frame[n] = *k;
        frame[n + 1] = *v;
        n += 2;
    }
    let _ = entry;
    let bytes = n * 8;
    rsp -= bytes;
    rsp &= !15usize;
    unsafe {
        core::ptr::copy_nonoverlapping(frame.as_ptr() as *const u8, rsp as *mut u8, bytes);
    }
    rsp
}

/// Lanca um ELF do initramfs como processo NOVO. `argv` sao as
/// strings (a primeira e o caminho). Retorna o pid ou 0 em falha.
/// Fase 1 do roadmap: cria um espaco de endereco NOVO p/ o processo e
/// carrega o ELF LA (sob o CR3 novo, via `with_space`) — o load, o
/// build_stack e o frame de iretq escrevem em VAs de usuario, que so
/// existem nas tabelas do espaco novo. Se falhar, destroi o espaco.
/// Preenche o cmdline do PCB com o argv (strings unidas por NUL,
/// formato do /proc/<pid>/cmdline; ate 255 bytes, sem NUL final
/// obrigatorio — o ultimo arg pode ser cortado no limite). Usado
/// pelo spawn_elf e pelo execve_load (syscall.rs).
pub unsafe fn pcb_set_cmdline(pcb: *mut crate::process::PCB, argv: &[&[u8]]) {
    let mut clen = 0usize;
    for a in argv {
        for &b in a.iter() {
            if clen >= 255 {
                break;
            }
            (*pcb).cmdline[clen] = b;
            clen += 1;
        }
        if clen >= 255 {
            break;
        }
        (*pcb).cmdline[clen] = 0;
        clen += 1;
    }
    (*pcb).cmdline_len = clen;
}

/// Preenche os segmentos do /proc/<pid>/maps do PCB a partir do
/// Loaded (programa + interpretador). Usado pelo spawn_elf e pelo
/// execve_load.
pub unsafe fn pcb_set_maps(pcb: *mut crate::process::PCB, loaded: &Loaded) {
    for i in 0..8 {
        (*pcb).segs[i] = (
            loaded.segs[i].start as usize,
            loaded.segs[i].end as usize,
            loaded.segs[i].flags,
            loaded.segs[i].offset,
        );
        (*pcb).isegs[i] = (
            loaded.isegs[i].start as usize,
            loaded.isegs[i].end as usize,
            loaded.isegs[i].flags,
            loaded.isegs[i].offset,
        );
    }
    (*pcb).nsegs = loaded.nsegs;
    (*pcb).nisegs = loaded.nisegs;
    let n = core::cmp::min(loaded.interp_len, 63);
    core::ptr::copy_nonoverlapping(
        loaded.interp_path.as_ptr(),
        core::ptr::addr_of_mut!((*pcb).interp_path).cast::<u8>(),
        n,
    );
    (*pcb).interp_path[n] = 0;
    (*pcb).interp_len = n;
}

pub fn spawn_elf(path: &str, argv: &[&[u8]]) -> usize {
    let space = crate::addrspace::addrspace_new();
    if space.is_null() {
        return 0;
    }
    let result = unsafe {
        crate::addrspace::with_space(space, || {
            let loaded = match load(path, space) {
                Some(l) => l,
                None => return None,
            };
            let (base, top) = crate::addrspace::map_user_stack(space);
            if base == 0 {
                if loaded.dyn_base != 0 {
                    dyn_slot_release(loaded.dyn_base);
                }
                return None;
            }
            let rsp = build_stack(
                top,
                argv,
                &[],
                loaded.entry,
                loaded.at_entry,
                loaded.phdr,
                loaded.phnum,
                loaded.at_base,
            );
            if rsp == 0 {
                if loaded.dyn_base != 0 {
                    dyn_slot_release(loaded.dyn_base);
                }
                return None;
            }
            let pcb = process::create_user_process_at(
                loaded.entry as usize,
                path,
                rsp,
                base,
                crate::addrspace::USER_STACK_SIZE,
                space,
            );
            if pcb.is_null() {
                // PCB nao criado: devolve o slot (senao vaza 32 MB).
                if loaded.dyn_base != 0 {
                    dyn_slot_release(loaded.dyn_base);
                }
                return None;
            }
            (*pcb).brk_base = (loaded.brk_base + 4095) & !4095;
            (*pcb).brk_end = (*pcb).brk_base;
            // Demand paging do brk: registra a faixa no espaco.
            (*space).brk_base = (*pcb).brk_base;
            (*pcb).dyn_base = loaded.dyn_base;
            // /proc (Fase 6 item 29): cmdline + segmentos do maps.
            pcb_set_cmdline(pcb, argv);
            pcb_set_maps(pcb, &loaded);
            Some((*pcb).pid)
        })
    };
    match result {
        Some(pid) => pid,
        None => {
            unsafe {
                crate::addrspace::addrspace_destroy(space);
            }
            0
        }
    }
}

/// Copia o argv do userland (ponteiros + strings) para buffers do
/// kernel. `argv_ptr` e o endereco do array de ponteiros no userland.
/// Retorna as strings (em buffers estaticos, max 64 args de 1024 bytes
/// — item 21: o collect2 do GCC passa 21 args (teto era 16) e o driver
/// exporta LIBRARY_PATH/COMPILER_PATH com ~300-400 bytes (teto era 256:
/// o copy falhava com EFAULT no envp[15]).
/// Copia um vetor de strings do userland (argv/envp) para buffers
/// estaticos do kernel. `slot` escolhe o buffer: 0=argv, 1=envp.
/// DOIS buffers sao obrigatorios: argv e envp sao copiados em
/// chamadas separadas, e um unico buffer faria o envp sobrescrever
/// o argv (bug real: argv[0] virava "SHLVL=1" e o `sh -c /bin/ls`
/// saia 127 porque o BusyBox nao achava o applet).
pub fn copy_user_argv(
    argv_ptr: usize,
    slot: usize,
) -> Option<([&'static [u8]; 64], usize)> {
    static mut BUFS_A: [[u8; 1024]; 64] = [[0; 1024]; 64];
    static mut BUFS_B: [[u8; 1024]; 64] = [[0; 1024]; 64];
    // Ponteiro cru para o buffer escolhido (estatico = 'static).
    // Usar &mut aqui conflita com o borrow checker: o `out` guarda
    // refs 'static para o buffer enquanto o loop ainda escreve nele.
    let base = if slot == 0 {
        core::ptr::addr_of_mut!(BUFS_A) as *mut [u8; 1024]
    } else {
        core::ptr::addr_of_mut!(BUFS_B) as *mut [u8; 1024]
    };
    let mut out: [&'static [u8]; 64] = [&[]; 64];
    let mut count = 0;
    unsafe {
        let mut i = 0;
        while i < 64 {
            let ptr = match crate::syscall::user_ptr_read(argv_ptr + i * 8) {
                Some(p) => p,
                // Diagnostico item 21: o execv do collect2 pelo driver
                // morre com EFAULT; o serial diz QUAL ponteiro falhou.
                None => {
                    crate::serial_write_str("[EXEC] argv ptr fail slot=");
                    crate::serial_write_hex(slot);
                    crate::serial_write_str(" i=");
                    crate::serial_write_hex(i);
                    crate::serial_write_str(" addr=");
                    crate::serial_write_hex(argv_ptr + i * 8);
                    crate::serial_write_str("\n");
                    return None;
                }
            };
            if ptr == 0 {
                break;
            }
            // Com espacos de endereco por processo, o ponteiro ja esta
            // no espaco do chamador: se aponta p/ a stack, e a stack
            // DELE (a copia do fork esta no mesmo VA). Nao ha mais
            // traducao de ponteiro de stack (o translate_fork_stack_ptr
            // morreu com o espaco compartilhado).
            let buf = &mut *base.add(i);
            let len = match user_cstr_copy(ptr, buf) {
                Some(l) => l,
                // Diagnostico item 21: idem, p/ a string do arg.
                None => {
                    crate::serial_write_str("[EXEC] argv str fail slot=");
                    crate::serial_write_hex(slot);
                    crate::serial_write_str(" i=");
                    crate::serial_write_hex(i);
                    crate::serial_write_str(" ptr=");
                    crate::serial_write_hex(ptr);
                    crate::serial_write_str("\n");
                    return None;
                }
            };
            out[count] = core::slice::from_raw_parts(
                (*base.add(i)).as_ptr(),
                len,
            );
            count += 1;
            i += 1;
        }
    }
    Some((out, count))
}
