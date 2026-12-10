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

    .multiboot ALIGN(8) : {
        KEEP(*(.multiboot))
    }

    . = ALIGN(4096);
    .text : {
        *(.text)
        *(.text.*)
    }

    .rodata : {
        *(.rodata)
        *(.rodata.*)
    }

    .data.rel.ro : {
        *(.data.rel.ro)
        *(.data.rel.ro.*)
    }

    .got : {
        *(.got)
        *(.got.*)
    }

    .data : {
        *(.data)
        *(.data.*)
    }

    .paging ALIGN(4096) : {
        *(.paging)
    }

    .eh_frame_hdr : { *(.eh_frame_hdr) }
    .eh_frame : { *(.eh_frame) }

    /* .bss comeca aqui: o wipe do boot.asm usa __bss_start..__bss_end. */
    . = ALIGN(4096);
    __bss_start = .;
    .bss (NOLOAD) : {
        *(.bss)
        *(.bss.*)
        *(COMMON)
    }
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


    /DISCARD/ : {
        *(.comment)
        *(.note.*)
    }
}
