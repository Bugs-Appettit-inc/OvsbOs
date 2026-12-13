// /bin/mkfs.ext2 — formata um disco como ext2 (Fase 3 item 12;
// Fase 11: multi-grupo + outro dispositivo + rotulo).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, openat=257, close=3, lseek=8, pread64=17,
//   pwrite64=18, sync=162, exit_group=231.
//
// Formato escrito (rev 1 + INCOMPAT_FILETYPE, blocos de 4 KiB, N
// grupos): o driver ext2 do kernel escreve o byte file_type no
// dirent SEMPRE (dir_add_entry_l), mesmo num FS rev 0 — e o e2fsck
// reclama ("has filetype set") de todo arquivo criado num FS rev 0.
// Declarar rev 1 + FILETYPE alinha o formato com o que o driver
// escreve (o mount aceita: so FILETYPE como incompat, inode_size
// 128..1024 em offset 88) e o e2fsck passa limpo depois do
// ext2test criar arquivos.
//   grupo 0, bloco 0: setor de boot (bytes 0..1023) + superbloco
//     (bytes 1024..2047 — o superbloco fica SEMPRE no byte 1024 do
//     disco); blocos 1..: descritor de grupo (GDT, 32 bytes/grupo)
//   grupo 0: bitmap de blocos, bitmap de inodes, tabela de inodes
//     (1024 blocos), primeiro bloco de dados = diretorio raiz
//     (ino 2, "." e "..", dirents rev 1: name_len u8 + file_type u8).
//   grupo g >= 1: copia do superbloco + copia da GDT + bitmap de
//     blocos + bitmap de inodes + tabela de inodes (1024 blocos) +
//     blocos de dados (rev 0 sem sparse_super: TODOS os grupos tem
//     copia de reserva).
//     Sem as copias o e2fsck diz que os descritores estao ruins e
//     que o bitmap "conflita" com o superbloco de reserva que ele
//     espera ali (visto no FS de 8 grupos: todos os grupos >= 1
//     reclamados). O mount do kernel so le o grupo 0 e ignora as
//     copias — elas so servem p/ o e2fsck e p/ recuperar o FS se o
//     superbloco principal corromper (pendrive sem journal agradece).
// (Com blocos de 4K o GDT fica no bloco 1, nao no 2: o bloco 2 so e
// o GDT com blocos de 1K, onde o superbloco ocupa o bloco 1 inteiro.
// Escrever o GDT no bloco 2 com 4K deixa o FS ilegivel — o kernel le
// o GDT do bloco 1 e acha lixo/zeros.)
// Inodes 1..10 marcados como usados (reservados do ext2,
// s_first_ino = 11); o resto livre. Sem blocos reservados p/ root
// (s_r_blocks_count = 0).
//
// Limites honestos: 32768 blocos por grupo (os contadores por grupo
// sao u16 e o bitmap tem 1 bloco de 4 KiB), ate 64 grupos (o mount
// do kernel aceita no maximo 64 — 8 GiB com blocos de 4 KiB), disco
// multiplo de 4096 bytes e com pelo menos 2048 blocos (8 MiB — a
// tabela de inodes do grupo 0 ja ocupa 1024 blocos). Fora disso,
// falha com mensagem em vez de escrever um FS quebrado.
// As escritas sao sincronas pela camada de bloco (cada requisicao
// espera a conclusao), entao ao sair o FS ja esta no disco.
//
// Uso: mkfs.ext2 [-o <lba>] [dispositivo] [rotulo]
//   dispositivo padrao: /dev/vda (compat com o uso nos testes).
//   rotulo: ate 16 caracteres, vai p/ s_volume_name (ex.: OVSB-DATA).
//   -o <lba> (ou o sufixo dispositivo@<lba>, ex.: /dev/usbblk@2048):
//     formata a PARTICAO que comeca no setor <lba> (512 B) em vez do
//     disco inteiro. Com offset, o tamanho do FS vem da entrada da
//     particao no MBR (a particao tem que existir na tabela) e NADA
//     e escrito antes do offset — o MBR e as outras particoes ficam
//     intactos (o bloco 0 zerado e o bloco 0 DO FS, em off+0). Sem
//     offset, o comportamento e o de sempre (disco inteiro, bloco 0
//     do disco zerado).
// Saida: "MKFS.EXT2 OK <blocos> blocos <grupos> grupos" ou
// "MKFS.EXT2 FAIL <motivo>".

static long sys2(long num, long a1, long a2) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3),
                        "r"(r10), "r"(r8), "r"(r9)
                      : "rcx", "r11", "memory");
    return r;
}

static void putstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(1, 1, (long)s, (long)n);
}

static void putnum(long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { putstr("0"); return; }
    if (v < 0) { putstr("-"); v = -v; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

static void fail(const char *msg) {
    putstr("MKFS.EXT2 FAIL ");
    putstr(msg);
    putstr("\n");
    sys3(231, 1, 0, 0);
    for (;;) {}
}

static unsigned char blk[4096];
static unsigned char sb[1024]; // superbloco (reusado nas copias)

static void w16(unsigned char *b, unsigned long off, unsigned short v) {
    b[off] = (unsigned char)(v & 0xFF);
    b[off + 1] = (unsigned char)((v >> 8) & 0xFF);
}
static void w32(unsigned char *b, unsigned long off, unsigned long v) {
    b[off] = (unsigned char)(v & 0xFF);
    b[off + 1] = (unsigned char)((v >> 8) & 0xFF);
    b[off + 2] = (unsigned char)((v >> 16) & 0xFF);
    b[off + 3] = (unsigned char)((v >> 24) & 0xFF);
}

static long fd;
// Offset da particao em bytes (0 = disco inteiro). Somado a TODA
// escrita (pwrite_all) — com offset, o FS nunca toca no bloco 0
// do disco (MBR) nem nas outras particoes.
static unsigned long g_off;

static void pwrite_all(unsigned long off, const unsigned char *b, unsigned long n) {
    // pwrite64(fd, buf, n, off): offset e tamanho multiplos de 512
    // (camada de bloco); escreve em blocos de ate 4096 bytes.
    // `off` e relativo ao FS; o offset da particao (g_off) e somado
    // aqui, num so lugar.
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        // Retry: timeout de bulk USB sob TCG/contencao e transitorio
        // (BOT reset no kernel); nao mata a formatacao por isso.
        long w = -1;
        for (int tent = 0; tent < 10; tent++) {
            w = sys6(18, fd, (long)(b + done), (long)chunk, (long)(off + done + g_off), 0, 0);
            if (w == (long)chunk) break;
            if (w > 0) break; // escrita parcial: nao repete
            struct { long tv_sec; long tv_nsec; } req = { 0, 200000000 };
            sys2(35, (long)&req, 0); // nanosleep 200 ms
        }
        if (w != (long)chunk) {
            putstr("MKFS.EXT2 pwrite off=");
            putnum((long)(off + done + g_off));
            putstr(" retorno=");
            putnum(w);
            putstr("\n");
            fail("pwrite");
        }
        done += chunk;
    }
}

// pread em blocos de ate 4096 B (mesmo limite da camada de bloco).
static void pread_all(unsigned long off, unsigned char *b, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        long r = sys6(17, fd, (long)(b + done), (long)chunk, (long)(off + done), 0, 0);
        if (r != (long)chunk) fail("pread");
        done += chunk;
    }
}

// Le u32 little-endian.
static unsigned long rd32(const unsigned char *b, unsigned long off) {
    return (unsigned long)b[off]
        | ((unsigned long)b[off + 1] << 8)
        | ((unsigned long)b[off + 2] << 16)
        | ((unsigned long)b[off + 3] << 24);
}

// Tamanho da particao em bytes, lido do MBR: a entrada cuja LBA
// inicial e `lba` (setores de 512 B). 0 = nao achada.
static unsigned long part_size_from_mbr(unsigned long lba) {
    static unsigned char mbr[512];
    pread_all(0, mbr, 512);
    if (mbr[510] != 0x55 || mbr[511] != 0xAA) return 0;
    for (int i = 0; i < 4; i++) {
        unsigned long o = 446 + (unsigned long)i * 16;
        if (rd32(mbr, o + 8) == lba) {
            return rd32(mbr, o + 12) * 512;
        }
    }
    return 0;
}

// Parse de decimal sem sinal; -1 = invalido.
static long parse_u64(const char *s, unsigned long *out) {
    if (!s || !*s) return -1;
    unsigned long v = 0;
    for (const char *p = s; *p; p++) {
        if (*p < '0' || *p > '9') return -1;
        v = v * 10 + (unsigned long)(*p - '0');
    }
    *out = v;
    return 0;
}

static void zero_block(unsigned long blkno) {
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
    pwrite_all(blkno * 4096, blk, 4096);
}

static void zero_buf(void) {
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
}

// Geometria fixa (blocos de 4 KiB).
#define BPG 32768UL           // blocos por grupo (8 * 4096 bits)
#define IPG 32768UL           // inodes por grupo (1 inode por 4 KiB)
#define ITABLE_BLOCKS 1024UL // IPG / 32 (inode de 128 B)
#define MAX_GROUPS 64UL       // limite do mount do kernel (ext2.rs)

static unsigned long g_blocks; // blocos totais do disco
static unsigned long g_groups;
static unsigned long g_gdt_blocks;

// Grupos com copia de reserva do superbloco: no ext2 SEM a
// flag sparse_super, TODOS os grupos >= 1 tem copia do superbloco
// + copia da GDT (o sparse_super e que reduziu isso p/ 1 e potencias
// de 3, 5 e 7). Sem as copias o e2fsck diz que os descritores estao
// ruins e que o bitmap "conflita" com o superbloco de reserva que
// ele espera ali (visto no FS de 8 grupos: com copias so em 1, 3, 5
// e 7, os grupos 2, 4 e 6 continuaram reclamados).
static int has_backup(unsigned long g) {
    return g >= 1;
}

// Layout de um grupo: bitmap de blocos (bb), bitmap de inodes (ib),
// tabela de inodes (it), blocos usados no comeco do grupo (used —
// inclui o bloco de dados da raiz no grupo 0) e primeiro bloco de
// dados (first_data). Grupo 0: superbloco + GDT + bitmaps + itable.
// Grupo >= 1: superbloco de reserva + GDT de reserva + bitmaps +
// itable.
static void group_layout(unsigned long g, unsigned long *bb,
                         unsigned long *ib, unsigned long *it,
                         unsigned long *used, unsigned long *first_data) {
    if (g == 0) {
        *bb = 1 + g_gdt_blocks;
        *ib = *bb + 1;
        *it = *ib + 1;
        *used = *it + ITABLE_BLOCKS + 1; // + bloco de dados da raiz
    } else if (has_backup(g)) {
        *bb = g * BPG + 1 + g_gdt_blocks;
        *ib = *bb + 1;
        *it = *ib + 1;
        *used = 1 + g_gdt_blocks + 2 + ITABLE_BLOCKS;
    } else {
        *bb = g * BPG;
        *ib = *bb + 1;
        *it = *ib + 1;
        *used = 2 + ITABLE_BLOCKS;
    }
    *first_data = *it + ITABLE_BLOCKS;
}

// Blocos do grupo g (o ultimo pode ser parcial).
static unsigned long group_blocks(unsigned long g) {
    unsigned long gb = g_blocks - g * BPG;
    if (gb > BPG) gb = BPG;
    return gb;
}

// Preenche blk com o bloco b da GDT (descritores de 32 bytes/grupo).
static void fill_gdt_block(unsigned long b) {
    zero_buf();
    for (unsigned long g = 0; g < g_groups; g++) {
        unsigned long o = g * 32 - b * 4096;
        if (o >= 4096) continue;
        unsigned long gb = group_blocks(g);
        unsigned long bb, ib, it, used, fd0;
        group_layout(g, &bb, &ib, &it, &used, &fd0);
        if (used > gb) used = gb;
        w32(blk, o + 0, bb);   // bg_block_bitmap
        w32(blk, o + 4, ib);   // bg_inode_bitmap
        w32(blk, o + 8, it);   // bg_inode_table
        w16(blk, o + 12, (unsigned short)(gb - used)); // bg_free_blocks_count
        w16(blk, o + 14, (unsigned short)(g == 0 ? IPG - 10 : IPG)); // bg_free_inodes_count
        w16(blk, o + 16, (unsigned short)(g == 0 ? 1 : 0)); // bg_used_dirs_count (raiz)
    }
}

__attribute__((used)) static void run(unsigned long rsp) {
    // argc/argv: padrao do ext2test.c — o _start naked le o RSP.
    unsigned long *sp = (unsigned long *)rsp;
    int argc = (int)sp[0];
    const char **argv = (const char **)(sp + 1);
    static char devbuf[64];
    const char *dev = "/dev/vda";
    const char *label = 0;
    unsigned long off_lba = 0;
    int have_off = 0;
    int npos = 0; // posicionais ja vistos (0 = dispositivo, 1 = rotulo)
    for (int i = 1; i < argc; i++) {
        const char *a = argv[i];
        if (a[0] == '-' && a[1] == 'o' && a[2] == 0) {
            // -o <lba>
            unsigned long v;
            if (i + 1 >= argc || parse_u64(argv[i + 1], &v) != 0)
                fail("uso: mkfs.ext2 [-o <lba>] [dispositivo] [rotulo]");
            if (have_off && off_lba != v) fail("offset conflitante");
            off_lba = v;
            have_off = 1;
            i++;
        } else if (npos == 0) {
            // dispositivo, com sufixo @<lba> opcional
            const char *at = 0;
            for (const char *p = a; *p; p++) {
                if (*p == '@') { at = p; break; }
            }
            if (at) {
                unsigned long v;
                unsigned long n = (unsigned long)(at - a);
                if (n == 0 || n >= sizeof(devbuf)) fail("dispositivo invalido");
                if (parse_u64(at + 1, &v) != 0) fail("offset invalido");
                if (have_off && off_lba != v) fail("offset conflitante");
                off_lba = v;
                have_off = 1;
                for (unsigned long k = 0; k < n; k++) devbuf[k] = a[k];
                devbuf[n] = 0;
                dev = devbuf;
            } else {
                dev = a;
            }
            npos++;
        } else if (npos == 1) {
            label = a;
            npos++;
        } else {
            fail("uso: mkfs.ext2 [-o <lba>] [dispositivo] [rotulo]");
        }
    }
    g_off = off_lba * 512;

    // Abre o dispositivo e mede a capacidade.
    fd = sys6(257, -100, (long)dev, 02, 0, 0, 0); // O_RDWR
    if (fd < 0) fail("open dispositivo");
    long cap = sys3(8, fd, 0, 2); // lseek(fd, 0, SEEK_END)
    if (cap <= 0) fail("capacidade");
    unsigned long fs_bytes;
    if (have_off && off_lba != 0) {
        // Particao: o tamanho vem da entrada do MBR com essa LBA
        // inicial (o instalador escreve o MBR antes de chamar).
        fs_bytes = part_size_from_mbr(off_lba);
        if (fs_bytes == 0) fail("particao nao achada no MBR p/ o offset");
        if (g_off + fs_bytes > (unsigned long)cap) fail("particao alem do fim do disco");
    } else {
        // Disco inteiro (comportamento original, offset 0).
        fs_bytes = (unsigned long)cap;
    }
    if (fs_bytes % 4096 != 0) fail("tamanho nao multiplo de 4096");
    g_blocks = fs_bytes / 4096;
    if (g_blocks < 2048) fail("disco pequeno demais (< 8 MiB)");
    g_groups = (g_blocks + BPG - 1) / BPG;
    if (g_groups > MAX_GROUPS) fail("disco grande demais (> 8 GiB, 64 grupos)");

    g_gdt_blocks = (g_groups * 32 + 4095) / 4096;
    unsigned long first_data0;
    {
        unsigned long bb, ib, it, used;
        group_layout(0, &bb, &ib, &it, &used, &first_data0);
    }

    unsigned long inodes = g_groups * IPG; // 1 inode por 4 KiB
    unsigned long free_inodes = inodes - 10; // inodes 1..10 reservados
    unsigned long free_blocks = 0;
    for (unsigned long g = 0; g < g_groups; g++) {
        unsigned long gb = group_blocks(g);
        unsigned long bb, ib, it, used, fd0;
        group_layout(g, &bb, &ib, &it, &used, &fd0);
        if (used > gb) used = gb;
        free_blocks += gb - used;
    }

    // Bloco 0 do FS: boot sector zerado. Com offset, e o bloco 0
    // DA PARTICAO (em g_off) — o bloco 0 do disco (MBR) nao e
    // tocado.
    zero_block(0);

    // Superbloco (1024 bytes em offset 1024 do bloco 0).
    for (unsigned long i = 0; i < 1024; i++) sb[i] = 0;
    w32(sb, 0, inodes);        // s_inodes_count
    w32(sb, 4, g_blocks);      // s_blocks_count
    w32(sb, 8, 0);             // s_r_blocks_count
    w32(sb, 12, free_blocks);  // s_free_blocks_count
    w32(sb, 16, free_inodes);  // s_free_inodes_count
    w32(sb, 20, 0);            // s_first_data_block (4K)
    w32(sb, 24, 2);            // s_log_block_size (1024<<2 = 4096)
    w32(sb, 28, 2);            // s_log_cluster_size (= log_block_size;
                                // 0 aqui faz o e2fsck dizer "superblock
                                // is corrupt" na abertura)
    w32(sb, 32, BPG);          // s_blocks_per_group
    w32(sb, 36, BPG);          // s_clusters_per_group
    w32(sb, 40, IPG);          // s_inodes_per_group
    w32(sb, 44, 0);            // s_mtime
    w32(sb, 48, 0);            // s_wtime
    w16(sb, 52, 0);            // s_mnt_count
    w16(sb, 54, 0);            // s_max_mnt_count
    w16(sb, 56, 0xEF53);       // s_magic
    w16(sb, 58, 1);            // s_state: limpo
    w16(sb, 60, 1);            // s_errors: continuar
    w16(sb, 62, 0);            // s_minor_rev_level
    w32(sb, 64, 0);            // s_lastcheck
    w32(sb, 68, 0);            // s_checkinterval
    w32(sb, 72, 0);            // s_creator_os (Linux)
    w32(sb, 76, 1);            // s_rev_level: 1 (filetype, ver topo)
    w16(sb, 80, 0);            // s_def_resuid
    w16(sb, 82, 0);            // s_def_resgid
    w32(sb, 84, 11);           // s_first_ino (1..10 reservados)
    w16(sb, 88, 128);          // s_inode_size (rev >= 1; o mount
                                // exige 128..1024 multiplo de 8)
    w32(sb, 96, 0x0002);       // s_feature_incompat: FILETYPE
    if (label) {                // s_volume_name (offset 120, 16 bytes)
        for (int i = 0; i < 16 && label[i]; i++) sb[120 + i] = (unsigned char)label[i];
    }
    pwrite_all(1024, sb, 1024);

    // GDT principal (blocos 1..gdt_blocks).
    for (unsigned long b = 0; b < g_gdt_blocks; b++) {
        fill_gdt_block(b);
        pwrite_all((1 + b) * 4096, blk, 4096);
    }

    // Por grupo: copias de reserva (se houver), bitmaps, tabela de
    // inodes, bloco da raiz (grupo 0).
    for (unsigned long g = 0; g < g_groups; g++) {
        unsigned long gb = group_blocks(g);
        unsigned long bb, ib, it, used, fd0;
        group_layout(g, &bb, &ib, &it, &used, &fd0);
        if (used > gb) used = gb;
        if (has_backup(g)) {
            // Copia do superbloco (bloco inteiro, superbloco em
            // offset 1024, s_block_group_nr = g) + copia da GDT.
            zero_buf();
            for (unsigned long i = 0; i < 1024; i++) blk[1024 + i] = sb[i];
            w16(blk, 1024 + 90, (unsigned short)g); // s_block_group_nr
            pwrite_all(g * BPG * 4096, blk, 4096);
            for (unsigned long b = 0; b < g_gdt_blocks; b++) {
                fill_gdt_block(b);
                pwrite_all((g * BPG + 1 + b) * 4096, blk, 4096);
            }
        }
        // Bitmap de blocos: blocos 0..used-1 usados (o used-1
        // inclusive e o bloco de dados da raiz no grupo 0 — senao o
        // primeiro arquivo criado aloca o proprio bloco da raiz e
        // sobrescreve o diretorio raiz, bug visto no formato de 1
        // grupo) + os bits alem do fim do disco no ultimo grupo.
        zero_buf();
        for (unsigned long b = 0; b < used; b++)
            blk[b / 8] |= (unsigned char)(1u << (b % 8));
        for (unsigned long b = gb; b < BPG; b++)
            blk[b / 8] |= (unsigned char)(1u << (b % 8));
        pwrite_all(bb * 4096, blk, 4096);
        // Bitmap de inodes: grupo 0 tem os inodes 1..10 usados.
        zero_buf();
        if (g == 0) { blk[0] = 0xFF; blk[1] = 0x03; }
        pwrite_all(ib * 4096, blk, 4096);
        // Tabela de inodes: tudo zero, exceto o inode 2 (raiz) no
        // primeiro bloco do grupo 0. Inode 1 (bad blocks) zerado.
        for (unsigned long b = 0; b < ITABLE_BLOCKS; b++) {
            zero_buf();
            if (g == 0 && b == 0) {
                unsigned char *ino = blk + 128;
                w16(ino, 0, 040755);       // i_mode: diretorio 0755
                w16(ino, 2, 0);            // i_uid
                w32(ino, 4, 4096);         // i_size
                w32(ino, 8, 0);            // i_atime
                w32(ino, 12, 0);           // i_ctime
                w32(ino, 16, 0);           // i_mtime
                w32(ino, 20, 0);           // i_dtime
                w16(ino, 24, 0);           // i_gid
                w16(ino, 26, 2);           // i_links_count ("." e "..")
                w32(ino, 28, 8);           // i_blocks (4096 B = 8 x 512)
                w32(ino, 32, 0);           // i_flags
                w32(ino, 40, first_data0); // i_block[0]: bloco da raiz
            }
            pwrite_all((it + b) * 4096, blk, 4096);
        }
    }

    // Primeiro bloco de dados do grupo 0: diretorio raiz ("." e "..",
    // rev 1: name_len u8 + file_type u8, file_type 0 = desconhecido).
    zero_buf();
    w32(blk, 0, 2);             // ino "."
    w16(blk, 4, 12);            // rec_len
    w16(blk, 6, 1);             // name_len
    blk[8] = '.';
    w32(blk, 12, 2);            // ino ".."
    w16(blk, 16, 4096 - 12);    // rec_len (resto do bloco)
    w16(blk, 18, 2);            // name_len
    blk[20] = '.';
    blk[21] = '.';
    pwrite_all(first_data0 * 4096, blk, 4096);

    sys3(3, fd, 0, 0); // close
    sys3(162, 0, 0, 0); // sync
    putstr("MKFS.EXT2 OK ");
    putnum((long)g_blocks);
    putstr(" blocos ");
    putnum((long)g_groups);
    putstr(" grupos");
    if (g_off != 0) {
        putstr(" off=");
        putnum((long)(g_off / 512));
        putstr(" setores");
    }
    putstr("\n");
    sys3(231, 0, 0, 0);
    for (;;) {}
}

// Entry point (_start): padrao do ext2test.c — o link.ld espera
// `_start`; o _start naked le o RSP de entrada sem prologo.
__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov %%rsp, %%rdi\n\t"
        "call run\n\t"
        "1: hlt\n\t"
        "jmp 1b\n\t"
        :
        :
        : "memory"
    );
}
