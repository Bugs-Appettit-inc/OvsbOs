// OvsbOS ORRA - Kernel Rust - Memory (alocador de heap).
//
// Alocador free-list (lista encadeada de blocos livres) sobre a região `.heap`
// definida por linker.ld (`__heap_start` / `__heap_end`). O kernel é `#![no_std]`
// e usa o crate `alloc` para `Box`, `Vec`, etc. — o `GlobalAlloc` abaixo é o
// alocador global.
//
// **Caminho do Código:** `src/kernel/memory.rs`
// **Depende de:** [paging.rs](paging.rs) (paginação), [main.rs](main.rs)
// **É dependência de:** `src/kernel/main.rs` (kmain usa `Box`/`Vec`)
//
// ### Estrutura do bloco (boundary-tag inline)
//
// ```text
//   [ size: usize | next: *mut Block | payload: usize | magic: u32 ]
//   <- cabecalho do bloco (32 bytes) ->
//   [ payload ... ]
// ```
// `size` e o tamanho total do bloco (cabecalho + payload + espaçamento)
// — a extensao VERDADEIRA do bloco no heap, mantida em `alloc` (no split
// o bloco alocado fica com `aligned + hdr_size`) e nunca reescrita no
// `dealloc`. E ela que permite o `heap_check` caminhar o heap por tiling:
// bloco N termina exatamente onde comeca o N+1, sem buracos.
// `next` aponta para o proximo bloco livre (`null` = fim da lista).
// `payload` e o tamanho pedido (alinhado a 8), guardado no cabecalho.
// `magic` distingue bloco alocado (`HEAP_ALLOC_MAGIC`) de livre
// (`HEAP_FREE_MAGIC`) — double-free e header corrompido sao detectados
// no `dealloc`/`alloc` com diagnostico, em vez de corromper a lista em
// silencio (item 7 do roadmap).
//
// ### Inicialização
// O heap é alocado pelo linker (`.heap` section, 1 MB) e encadeado no `kmain`
// via `KernelHeap::init(__heap_start, __heap_end)`.
//
// ### Auto-teste
// `heap_selftest()` roda 1x no boot (kmain, apos o init): aloca/libera
// padroes e valida o tiling + free-list. Sem ele, uma regressao no
// alocador so apareceria meses depois como corrupcao misteriosa.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::mem::size_of;
use core::ptr;

use spin::Mutex;

// Endereços da região `.heap` (definidos pelo linker.ld), lidos via
// `addr_of!` no `kmain`. São `static` globais importadas do linker.
extern "C" {
    pub static __heap_start: u8;
    pub static __heap_end: u8;
}

// Tamanho do heap: definido pelo linker (`.heap` em linker.ld), não por uma
// constante do módulo. O `kmain` lê `__heap_start`/`__heap_end` e passa os
// limites a `KernelHeap::init`. Não há `HEAP_SIZE`/`HEAP_ALIGN` aqui de
// propósito: a fonte única da verdade é o linker script.

pub struct KernelHeap {
    inner: Mutex<Inner>,
}

struct Inner {
    heap_bottom: usize,
    heap_top: usize,
    /// Cabeçalho do primeiro bloco livre, armazenado como *endereço* (usize)
    /// para manter `Inner: Send` (necessário para o `static`).
    free_list: usize,
    /// Bytes de payload atualmente alocados (espelha `used_bytes` do Zig).
    used_bytes: usize,
}

/// Magic do cabecalho do bloco: "HEAP" (alocado) / "FREE" (livre).
/// Detecta double-free (liberar um bloco FREE) e header corrompido
/// (magic que nao e nenhum dos dois — use-after-free ou escrita selvagem).
const HEAP_ALLOC_MAGIC: u32 = 0x48454150;
const HEAP_FREE_MAGIC: u32 = 0x46524545;

/// Bloco do heap (boundary-tag inline).
///
/// O layout é 32 bytes em x86_64 — `size: usize` + `next: *mut Block` +
/// `payload: usize` + `magic: u32` (4 bytes de padding). O cabecalho de
/// 32 bytes deixa o payload 16-alinhado (o comentario antigo dizia 16,
/// mas o cabecalho de 24 bytes so garantia 8 — um `Box<u128>` ou SIMD
/// no heap era UB silencioso).
///
/// `payload` é o tamanho **pedido** (alinhado a 8), guardado no cabeçalho.
/// É obrigatório: o `GlobalAlloc::dealloc` do Rust recebe o `Layout` de quem
/// desaloca, que **não** é o mesmo `Layout` do `alloc` original (um `Box<T>`
/// perde o `Layout` no `drop`), então o tamanho tem de viajar no próprio bloco.
struct Block {
    /// Tamanho total do bloco (cabecalho + payload + espaçamento).
    size: usize,
    /// Próximo bloco livre (`null` = fim da lista).
    next: *mut Block,
    /// Tamanho do payload pedido (alinhado a 8), para o `dealloc`.
    payload: usize,
    /// Magic de integridade (ALLOC ou FREE — ver acima).
    magic: u32,
}

/// O alocador global do kernel (registrado via `#[global_allocator]`).
#[global_allocator]
pub static GLOBAL_ALLOCATOR: KernelHeap = KernelHeap::empty();

impl KernelHeap {
    pub const fn empty() -> Self {
        KernelHeap {
            inner: Mutex::new(Inner::empty()),
        }
    }

    /// Inicializa o heap com a região `__heap_start`..`__heap_end`.
    pub fn init(&self, bottom: usize, top: usize) {
        self.inner.lock().init(bottom, top);
    }

    /// Checagem de integridade do heap (tiling + free-list). True = sao.
    /// Para uso normal (fora de panico/crash).
    pub fn heap_check(&self) -> bool {
        self.inner.lock().check()
    }

    /// Checagem sem bloquear: None se o lock do heap estiver ocupado
    /// (ex.: o panico aconteceu no meio de um alloc — o diagnostico de
    /// panico usa esta, nunca a que bloqueia).
    pub fn heap_check_try(&self) -> Option<bool> {
        self.inner.try_lock().map(|inner| inner.check())
    }

    /// Estatisticas sem bloquear: Some((used, free_bytes, free_blocks))
    /// ou None se o lock estiver ocupado.
    pub fn heap_stats_try(&self) -> Option<(usize, usize, usize)> {
        self.inner.try_lock().map(|inner| inner.stats())
    }

    /// Auto-teste do heap (1x no boot, kmain, apos o init): aloca e
    /// libera padroes de tamanhos variados (incl. um `Vec` que realoca
    /// e um bloco de 4 KB, na faixa dos usos reais do kernel) e valida
    /// o tiling + free-list. Panico com diagnostico se falhar — melhor
    /// travar no boot com a causa na cara do que corromper o heap no
    /// meio do desktop.
    pub fn heap_selftest(&self) {
        let a = Box::new(42u64);
        let b = Box::new([0xA5u8; 4096]);
        let mut v: Vec<u32> = Vec::with_capacity(1000);
        let mut i = 0u32;
        while i < 1000 {
            v.push(i);
            i += 1;
        }
        drop(v);
        drop(b);
        drop(a);
        if !self.heap_check() {
            crate::serial_write_str("[HEAP-SELFTEST] FAIL\n");
            panic!("heap_selftest: heap corrompido apos alloc/free");
        }
        let (used, free_bytes, free_blocks) = self.inner.lock().stats();
        crate::serial_write_str("HEAP-SELFTEST OK used=");
        crate::serial_write_num(used);
        crate::serial_write_str(" free=");
        crate::serial_write_num(free_bytes);
        crate::serial_write_str(" blocks=");
        crate::serial_write_num(free_blocks);
        crate::serial_write_str("\n");
    }
}

impl Inner {
    const fn empty() -> Self {
        Inner {
            heap_bottom: 0,
            heap_top: 0,
            free_list: 0,
            used_bytes: 0,
        }
    }

    fn init(&mut self, bottom: usize, top: usize) {
        self.heap_bottom = bottom;
        self.heap_top = top;
        self.used_bytes = 0;
        // A arena de stacks de kernel (0x18000000-0x18200000, 2 MB)
        // fica ACIMA da faixa do heap (96 MB, item 21) desde
        // 2026-12-13 (antes era 0x0E000000, dentro do heap); se um dia
        // o heap crescer ate cobri-la, o `if` abaixo divide o heap em
        // DOIS blocos livres, com a arena fora. Sem a divisao, o
        // alocador entregaria buffers que atravessam a arena — e a
        // primeira alocacao grande (o Vec de 2 MB do read_vfs_file no
        // execve do busybox extraido pelo dpkg-deb, item 22) escrevia
        // por cima da pagina de
        // guarda nao-mapeada do slot 0 e faultava (#PF em memcpy,
        // KSTACK-OVERFLOW com cr2=0xe000000, pid 82). Hoje a arena
        // esta fora do heap e ele nasce como UM bloco livre; se um
        // dia o heap crescer ate cobri-la, nasce como DOIS blocos
        // livres, com a arena fora: antes dela e depois dela. A lista
        // livre e ordenada por endereco (a coalescencia depende
        // disso), entao o bloco de baixo aponta p/ o de cima.
        let arena_lo = crate::process::KERNEL_STACK_ARENA;
        let arena_hi = crate::process::KERNEL_STACK_ARENA_END;
        if arena_lo > bottom && arena_hi < top {
            let lo = bottom as *mut Block;
            let hi = arena_hi as *mut Block;
            unsafe {
                (*lo).size = arena_lo - bottom;
                (*lo).next = hi;
                (*lo).payload = 0;
                (*lo).magic = HEAP_FREE_MAGIC;
                (*hi).size = top - arena_hi;
                (*hi).next = ptr::null_mut();
                (*hi).payload = 0;
                (*hi).magic = HEAP_FREE_MAGIC;
            }
            self.free_list = lo as usize;
        } else {
            // Arena fora do heap (ou heap menor que ela): um unico
            // bloco livre cobrindo todo o heap, como antes.
            let hdr = bottom as *mut Block;
            unsafe {
                (*hdr).size = top - bottom;
                (*hdr).next = ptr::null_mut();
                (*hdr).payload = 0;
                (*hdr).magic = HEAP_FREE_MAGIC;
            }
            self.free_list = hdr as usize;
        }
    }

    /// Diagnostico de corrupcao do heap: imprime o que se sabe (onde,
    /// magic, tamanho, uso) e entra em panico — o handler de panico
    /// despeja pid/rip/trace/ring. Nunca retorna: continuar com o heap
    /// corrompido so espalharia a corrupcao (a lista livre com um `next`
    /// selvagem e o classico "trava longe da causa").
    fn corrupt(&self, what: &str, addr: usize, magic: u32, size: usize) -> ! {
        crate::serial_write_str("\n[HEAP-CORRUPT] ");
        crate::serial_write_str(what);
        crate::serial_write_str(" bloco=0x");
        crate::serial_write_hex(addr);
        crate::serial_write_str(" magic=0x");
        crate::serial_write_hex(magic as usize);
        crate::serial_write_str(" size=");
        crate::serial_write_num(size);
        crate::serial_write_str(" used=");
        crate::serial_write_num(self.used_bytes);
        crate::serial_write_str("\n");
        panic!("heap do kernel corrompido");
    }

    /// Insere um bloco na free-list mantendo-a **ordenada por endereço** —
    /// igual ao `free_list_insert_sorted` do Zig, e pré-requisito da
    /// coalescência (vizinhos ficam adjacentes na lista).
    fn free_list_insert_sorted(&mut self, block: *mut Block) {
        if self.free_list == 0 || self.free_list >= block as usize {
            unsafe {
                (*block).next = self.free_list as *mut Block;
            }
            self.free_list = block as usize;
            return;
        }
        let mut cur = self.free_list;
        loop {
            let nxt = unsafe { (*(cur as *mut Block)).next };
            let insert = nxt.is_null() || (nxt as usize) >= block as usize;
            if insert {
                unsafe {
                    (*block).next = nxt;
                    (*(cur as *mut Block)).next = block;
                }
                return;
            }
            cur = nxt as usize;
        }
    }

    /// Mescla blocos livres adjacentes em memória (coalescência), como o
    /// `free` do Zig. A lista está ordenada por endereço, então vizinhos
    /// físicos são consecutivos na lista.
    fn coalesce(&mut self) {
        let mut prev: *mut Block = ptr::null_mut();
        let mut cur = self.free_list as *mut Block;
        while !cur.is_null() {
            if !prev.is_null() {
                // `size` inclui o próprio cabeçalho, então o fim do bloco é
                // simplesmente `prev + prev.size` (sem somar `hdr_size` de
                // novo — isso abria um buraco de um cabeçalho entre vizinhos).
                let prev_end = (prev as usize) + unsafe { (*prev).size };
                if prev_end == cur as usize {
                    unsafe {
                        (*prev).size += (*cur).size;
                        (*prev).next = (*cur).next;
                    }
                    // `cur` era o bloco absorvido por `prev`: a lista agora se
                    //gue em `prev.next`. Avançar para lá (e nao recuar para o
                    // proprio `prev`) e o loop re-verifica o proximo vizinho.
                    cur = unsafe { (*prev).next };
                    continue;
                }
            }
            prev = cur;
            cur = unsafe { (*cur).next };
        }
    }

    fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let needed = layout.size();
        let align = layout.align();

        // O heap começa alinhado a 4096 e o cabeçalho tem 32 bytes, logo todo
        // payload fica 16-alinhado. Alocações com `align` maior que isso
        // não são suportadas.
        if align > 16 {
            return ptr::null_mut();
        }
        // Igual ao Zig: `malloc(0)` retorna null.
        if needed == 0 {
            return ptr::null_mut();
        }

        let hdr_size = size_of::<Block>();
        // O Zig alinha o *payload* a 8 e só divide o bloco se sobrar espaço
        // para outro bloco livre.
        let aligned = (needed + 7) & !7;

        let mut prev: *mut Block = ptr::null_mut();
        let mut cur = self.free_list as *mut Block;
        while !cur.is_null() {
            // Integridade do bloco livre ANTES de usa-lo: magic, tamanho
            // e endereco tem de ser saos. Um bloco corrompido aqui
            // significa que alguem escreveu por cima do header (o
            // classico overflow de payload do bloco anterior) — falhar
            // rapido com diagnostico, nao entregar o bloco e corromper
            // a lista em silencio.
            let sz = unsafe { (*cur).size };
            let magic = unsafe { (*cur).magic };
            if magic != HEAP_FREE_MAGIC {
                self.corrupt(
                    "alloc: bloco livre com magic invalido",
                    cur as usize,
                    magic,
                    sz,
                );
            }
            if sz < hdr_size
                || (cur as usize) < self.heap_bottom
                || (cur as usize) + sz > self.heap_top
            {
                self.corrupt(
                    "alloc: bloco livre fora do heap",
                    cur as usize,
                    magic,
                    sz,
                );
            }
            if sz >= aligned + hdr_size {
                // Remove o bloco da lista (funciona em qualquer posição).
                let next = unsafe { (*cur).next };
                if prev.is_null() {
                    self.free_list = if next.is_null() { 0 } else { next as usize };
                } else {
                    unsafe {
                        (*prev).next = next;
                    }
                }

                // Divide o bloco se sobrar espaço para outro bloco livre.
                let remaining = sz - aligned - hdr_size;
                if remaining > hdr_size {
                    let split = (cur as usize) + aligned + hdr_size;
                    let rf = split as *mut Block;
                    unsafe {
                        (*rf).size = remaining;
                        (*rf).next = ptr::null_mut();
                        (*rf).payload = 0;
                        (*rf).magic = HEAP_FREE_MAGIC;
                    }
                    self.free_list_insert_sorted(rf);
                    // O bloco alocado fica com a sua extensao verdadeira
                    // (antes o `size` continuava o tamanho original e
                    // invadia o bloco livre recem-criado — o tiling do
                    // heap_check nao fechava).
                    unsafe {
                        (*cur).size = aligned + hdr_size;
                    }
                }

                self.used_bytes += aligned;
                unsafe {
                    (*cur).payload = aligned;
                    (*cur).magic = HEAP_ALLOC_MAGIC;
                }
                // O payload começa DEPOIS do cabeçalho (o Zig retorna o
                // payload, não o ponteiro do bloco).
                return (cur as *mut u8).wrapping_add(hdr_size);
            }
            prev = cur;
            cur = unsafe { (*cur).next };
        }
        ptr::null_mut()
    }

    fn dealloc(&mut self, ptr: *mut u8, _layout: Layout) {
        if ptr.is_null() {
            return;
        }
        let hdr_size = size_of::<Block>();
        let block_start = ptr.wrapping_sub(hdr_size) as *mut Block;
        let addr = block_start as usize;
        // Validacao do bloco sendo liberado: tem de estar dentro do heap
        // e com magic de alocado. FREE = double-free; outro valor =
        // use-after-free ou header sobrescrito por overflow do vizinho.
        if addr < self.heap_bottom || addr + hdr_size > self.heap_top {
            self.corrupt("dealloc: ponteiro fora do heap", addr, 0, 0);
        }
        let magic = unsafe { (*block_start).magic };
        let size = unsafe { (*block_start).size };
        if magic == HEAP_FREE_MAGIC {
            self.corrupt("dealloc: double-free", addr, magic, size);
        }
        if magic != HEAP_ALLOC_MAGIC {
            self.corrupt(
                "dealloc: magic invalido (use-after-free ou overflow)",
                addr,
                magic,
                size,
            );
        }
        if size < hdr_size || addr + size > self.heap_top {
            self.corrupt("dealloc: tamanho invalido", addr, magic, size);
        }
        // O tamanho do payload está no próprio bloco (o `GlobalAlloc::dealloc`
        // recebe um `Layout` que não é necessariamente o do `alloc`).
        let aligned = unsafe { (*block_start).payload };
        // O `size` NAO e reescrito (bug antigo: `size = aligned +
        // hdr_size` descartava o slack do bloco e abria um buraco sem
        // dono no heap — o tiling do heap_check nao fechava). O `size`
        // ja e a extensao verdadeira do bloco, mantida no alloc.
        unsafe {
            (*block_start).magic = HEAP_FREE_MAGIC;
            (*block_start).payload = 0;
        }
        self.free_list_insert_sorted(block_start);
        self.coalesce();
        self.used_bytes = self.used_bytes.saturating_sub(aligned);
    }

    /// Checagem de integridade do heap (chamada com o lock): caminha o
    /// heap por tiling (bloco N termina onde comeca o N+1, ate
    /// `heap_top`) e confere a free-list (nos dentro do heap, magic
    /// FREE, ordenada crescente, sem ciclo, e em mesma quantidade que
    /// os blocos livres do tiling). False no primeiro problema.
    fn check(&self) -> bool {
        let hdr_size = size_of::<Block>();
        if self.heap_bottom == 0 || self.heap_top <= self.heap_bottom {
            return false;
        }
        let mut p = self.heap_bottom;
        let mut free_tiling = 0usize;
        while p < self.heap_top {
            // A arena de stacks de kernel (init) nao e heap: ela nao
            // tem cabecalho de bloco — pula por cima dela no tiling
            // (senao o check leria lixo na guarda e diria que o heap
            // esta corrompido). A arena fica entre dois blocos livres
            // e nunca e entregue pelo alocador.
            let arena_lo = crate::process::KERNEL_STACK_ARENA;
            let arena_hi = crate::process::KERNEL_STACK_ARENA_END;
            if p >= arena_lo && p < arena_hi {
                p = arena_hi;
                continue;
            }
            if p + hdr_size > self.heap_top {
                return false;
            }
            let b = unsafe { &*(p as *const Block) };
            if b.magic != HEAP_ALLOC_MAGIC && b.magic != HEAP_FREE_MAGIC {
                return false;
            }
            if b.size < hdr_size || b.size % 8 != 0 || p + b.size > self.heap_top {
                return false;
            }
            if b.magic == HEAP_FREE_MAGIC {
                if b.payload != 0 {
                    return false;
                }
                free_tiling += 1;
            }
            p += b.size;
        }
        if p != self.heap_top {
            return false;
        }
        let mut n = 0usize;
        let mut cur = self.free_list;
        let mut prev = 0usize;
        while cur != 0 {
            if cur < self.heap_bottom || cur + hdr_size > self.heap_top {
                return false;
            }
            let b = unsafe { &*(cur as *const Block) };
            if b.magic != HEAP_FREE_MAGIC {
                return false;
            }
            if cur <= prev {
                return false;
            }
            prev = cur;
            n += 1;
            if n > 10000 {
                return false;
            }
            cur = b.next as usize;
        }
        n == free_tiling
    }

    /// Estatisticas: (bytes de payload alocados, bytes livres, blocos
    /// livres). Bytes livres somam `size - hdr` de cada no da free-list.
    fn stats(&self) -> (usize, usize, usize) {
        let hdr_size = size_of::<Block>();
        let mut free_bytes = 0usize;
        let mut free_blocks = 0usize;
        let mut cur = self.free_list;
        let mut guard = 0usize;
        while cur != 0 && guard < 10000 {
            let b = unsafe { &*(cur as *const Block) };
            free_bytes += b.size.saturating_sub(hdr_size);
            free_blocks += 1;
            guard += 1;
            cur = b.next as usize;
        }
        (self.used_bytes, free_bytes, free_blocks)
    }
}

unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut inner = self.inner.lock();
        inner.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let mut inner = self.inner.lock();
        inner.dealloc(ptr, layout);
    }
}
