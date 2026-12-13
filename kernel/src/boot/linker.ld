/* OvsbOS Redondo - linker.ld - Kernel (Multiboot2 + Long Mode)
 * ENTRY(_start) -> bootstrap em boot.asm -> kmain (Rust).
 * End. 0x08000000, mapa identity 1GB (2MB pages) em boot.asm.
 *
 * Multiboot2: o cabecalho deve estar nos primeiros 32 KiB do arquivo.
 * .multiboot e a PRIMEIRA secao do ELF (offset 0x1000 apos os headers).
 *
 * TODAS as secoes devem ser declaradas aqui: secoes orfas (.rodata.*,
 * .eh_frame*) sao inseridas pelo ld entre .paging e .bss e fariam
 * __bss_start apontar para elas — o rep stosb do boot.asm entao zeraria
 * as strings do kernel (sintoma: write() imprime \0 com n correto,
 * pois o GCC faz fold de strlen("literal")).
 */
ENTRY(_start)

SECTIONS
{
    . = 0x08000000;

    /* Simbolos de limite de secao p/ o /dev/kernel (instalador,
     * docs/instalador-ovsb.md §2.2): o kernel sintetiza a propria
     * imagem ELF a partir destes enderecos (ver kernelimg.rs). */
    __kimg_start = .;
    .multiboot ALIGN(8) : {
        KEEP(*(.multiboot))
    }
    __kimg_mb_end = .;

    . = ALIGN(4096);
    __text_start = .;
    .text : {
        *(.text)
        *(.text.*)
    }
    __text_end = .;

    __rodata_start = ADDR(.rodata);
    .rodata : {
        *(.rodata)
        *(.rodata.*)
    }
    __rodata_end = .;

    __relro_start = ADDR(.data.rel.ro);
    .data.rel.ro : {
        *(.data.rel.ro)
        *(.data.rel.ro.*)
    }

    .got : {
        *(.got)
        *(.got.*)
    }
    __got_end = .;

    __data_start = .;
    .data : {
        *(.data)
        *(.data.*)
    }
    __data_end = .;

    __paging_start = ADDR(.paging);
    .paging ALIGN(4096) : {
        *(.paging)
    }

    .eh_frame_hdr : { *(.eh_frame_hdr) }
    .eh_frame : { *(.eh_frame) }
    __eh_end = .;

    /* .bss comeca aqui: o wipe do boot.asm usa __bss_start..__bss_end. */
    . = ALIGN(4096);
    __bss_start = .;
    .bss (NOLOAD) : {
        *(.bss)
        *(.bss.*)
        *(COMMON)
    }
    /* Fim exato do .bss (sem o alinhamento de pagina): e o memsz do
     * segmento no ELF do host — o /dev/kernel (kernelimg.rs) usa
     * este p/ o ELF sintetizado bater com o do host. */
    __bss_real_end = .;
    . = ALIGN(4096);
    __bss_end = .;

    /* Heap global do kernel: região para o alocador free-list.
     * Fica acima do `.bss` (pilha do bootstrap) e dentro do mapeamento
     * identidade de 1GB feito pelo boot.asm.
     *
     * 16 MB (item 13 do roadmap, tmpfs): o tmpfs guarda o conteudo dos
     * arquivos em buffers alocados neste heap (teto proprio de 8 MiB
     * no total, 4 MiB por arquivo — ver tmpfs.rs); 1 MB era pouco
     * demais (um unico arquivo de 200 KiB ja comia 20% do heap).
     * E so reserva de endereco (nao entra no arquivo do kernel).
     *
     * 96 MB (item 21, GCC): o heap do kernel cresceu p/ caber o
     * tmpfs maior e, na epoca, o loader que lia o binario inteiro
     * p/ o heap antes de carregar (VFS_EXEC_MAX 48 MiB p/ caber o
     * cc1 de ~32 MiB + folga). Desde 2026-12-10 o loader le por
     * partes, direto da fonte (streaming, `ElfSource` em
     * elf.rs) e nao usa mais o heap p/ o arquivo — o heap de
     * 96 MB fica pelo tmpfs e pelo uso geral. Continua sendo so
     * reserva de endereco. */
    . = ALIGN(4096);
    __heap_start = .;
    . = __heap_start + 0x6000000;  /* 96 MB */
    __heap_end = .;

    /* Invariante de layout (2026-12-13, docs/i915-layout-fix.md): o
     * .bss NAO pode alcancar a arena de stacks de kernel em
     * 0x18000000. Antes a arena era 0x0E000000 e o BSS cresceu ate
     * cobri-la (o SCANOUT_PIXELS, 9,3 MB em BSS, escrevia por cima do
     * canario do PID 1 e o boot morria em KSTACK-CANARY). O heap
     * (96 MB apos o BSS) pode cobrir a arena sem quebrar nada: o
     * init do heap divide o bloco ao redor dela (memory.rs) e o
     * alocador de frames corta a arena (addrspace.rs).
     * O ASSERT fica FORA do bloco SECTIONS (no fim do arquivo): o
     * rust-lld rejeita ASSERT dentro de SECTIONS (a forma de 1 arg
     * pede virgula e a de 2 args quebra o /DISCARD/ seguinte).
     * Se o BSS voltar a crescer ate aqui, o link falha em vez de
     * gerar um kernel que corrompe as stacks — ai e hora de mover a
     * arena (process.rs: KERNEL_STACK_ARENA) para cima de novo. */

    /DISCARD/ : {
        *(.comment)
        *(.note.*)
    }
}

/* Invariante de layout: o .bss nao pode alcancar a arena de stacks
 * de kernel em 0x18000000 (ver o comentario dentro de SECTIONS). */
ASSERT(__bss_end <= 0x18000000, "BSS invadiu a arena de stacks de kernel");
