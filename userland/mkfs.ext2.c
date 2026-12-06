// /bin/mkfs.ext2 — formata /dev/vda como ext2 (Fase 3 item 12).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, openat=257, close=3, lseek=8, pread64=17,
//   pwrite64=18, sync=162, exit_group=231.
//
// Formato escrito (rev 0, blocos de 4 KiB, 1 grupo):
//   bloco 0: setor de boot (bytes 0..1023) + superbloco (bytes
//     1024..2047 — o superbloco fica SEMPRE no byte 1024 do disco)
//   bloco 1: descritor de grupo (32 bytes)
//   bloco 2: bitmap de blocos
//   bloco 3: bitmap de inodes
//   blocos 4..: tabela de inodes (1 inode por 4 KiB de disco)
//   primeiro bloco de dados: diretorio raiz (ino 2, "." e "..").
// (Com blocos de 4K o GDT fica no bloco 1, nao no 2: o bloco 2 so e
// o GDT com blocos de 1K, onde o superbloco ocupa o bloco 1 inteiro.
// Escrever o GDT no bloco 2 com 4K deixa o FS ilegivel — o kernel le
// o GDT do bloco 1 e acha lixo/zeros.)
// Inodes 1 e 2 marcados como usados; o resto livre. Sem blocos
// reservados p/ root (s_r_blocks_count = 0).
//
// Limites honestos: disco de ate 128 MiB (32768 blocos — os contadores
// por grupo sao u16) e multiplo de 4096 bytes; fora disso, falha com
// mensagem em vez de escrever um FS quebrado.
// As escritas sao sincronas pela camada de bloco (cada requisicao
// espera a conclusao), entao ao sair o FS ja esta no disco.
//
// Uso: mkfs.ext2  (sem argumentos; formata /dev/vda)
// Saida: "MKFS.EXT2 OK <blocos> blocos" ou "MKFS.EXT2 FAIL <motivo>".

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
static void pwrite_all(unsigned long off, const unsigned char *b, unsigned long n) {
    // pwrite64(fd, buf, n, off): offset e tamanho multiplos de 512
    // (camada de bloco); escreve em blocos de ate 4096 bytes.
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        long w = sys6(18, fd, (long)(b + done), (long)chunk, (long)(off + done), 0, 0);
        if (w != (long)chunk) fail("pwrite");
        done += chunk;
    }
}

static void zero_block(unsigned long blkno) {
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
    pwrite_all(blkno * 4096, blk, 4096);
}

__attribute__((used)) void _start(void) {
    // Abre /dev/vda e mede a capacidade.
    fd = sys6(257, -100, (long)"/dev/vda", 02, 0, 0, 0); // O_RDWR
    if (fd < 0) fail("open /dev/vda");
    long cap = sys3(8, fd, 0, 2); // lseek(fd, 0, SEEK_END)
    if (cap <= 0) fail("capacidade");
    if (cap % 4096 != 0) fail("capacidade nao multipla de 4096");
    unsigned long blocks = (unsigned long)cap / 4096;
    if (blocks < 1024) fail("disco pequeno demais (< 4 MiB)");
    if (blocks > 32768) fail("disco grande demais (> 128 MiB, 1 grupo)");

    unsigned long inodes = blocks; // 1 inode por 4 KiB
    unsigned long itable_blocks = inodes / 32; // inode de 128 B
    unsigned long first_data = 4 + itable_blocks;
    // O bloco first_data JA e usado: e o bloco de dados do diretorio
    // raiz (i_block[0] do inode 2). O bitmap tem que marca-lo usado,
    // senao o primeiro arquivo criado aloca o proprio bloco da raiz e
    // sobrescreve o diretorio raiz (bug real: testdir ganhou o bloco
    // 516 da raiz e o FS ficou ilegivel p/ o e2fsck).
    unsigned long free_blocks = blocks - first_data - 1;
    unsigned long free_inodes = inodes - 2; // inodes 1 e 2 usados

    // Bloco 0: boot sector zerado.
    zero_block(0);

    // Bloco 1: superbloco (1024 bytes em offset 1024).
    for (unsigned long i = 0; i < 1024; i++) blk[i] = 0;
    w32(blk, 0, inodes);        // s_inodes_count
    w32(blk, 4, blocks);        // s_blocks_count
    w32(blk, 8, 0);             // s_r_blocks_count
    w32(blk, 12, free_blocks);  // s_free_blocks_count
    w32(blk, 16, free_inodes);  // s_free_inodes_count
    w32(blk, 20, 0);            // s_first_data_block (4K)
    w32(blk, 24, 2);            // s_log_block_size (1024<<2 = 4096)
    w32(blk, 28, 2);            // s_log_cluster_size (= log_block_size;
                                // 0 aqui faz o e2fsck dizer "superblock
                                // is corrupt" na abertura)
    w32(blk, 32, blocks);       // s_blocks_per_group
    w32(blk, 36, blocks);       // s_clusters_per_group
    w32(blk, 40, inodes);       // s_inodes_per_group
    w32(blk, 44, 0);            // s_mtime
    w32(blk, 48, 0);            // s_wtime
    w16(blk, 52, 0);            // s_mnt_count
    w16(blk, 54, 0);            // s_max_mnt_count
    w16(blk, 56, 0xEF53);       // s_magic
    w16(blk, 58, 1);            // s_state: limpo
    w16(blk, 60, 1);            // s_errors: continuar
    w16(blk, 62, 0);            // s_minor_rev_level
    w32(blk, 64, 0);            // s_lastcheck
    w32(blk, 68, 0);            // s_checkinterval
    w32(blk, 72, 0);            // s_creator_os (Linux)
    w32(blk, 76, 0);            // s_rev_level: 0
    w16(blk, 80, 0);            // s_def_resuid
    w16(blk, 82, 0);            // s_def_resgid
    pwrite_all(1024, blk, 1024);

    // Bloco 1: descritor de grupo (com blocos de 4K o GDT fica no
    // bloco 1; ver o comentario do formato no topo).
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
    w32(blk, 0, 2);             // bg_block_bitmap
    w32(blk, 4, 3);             // bg_inode_bitmap
    w32(blk, 8, 4);             // bg_inode_table
    w16(blk, 12, (unsigned short)free_blocks);
    w16(blk, 14, (unsigned short)free_inodes);
    w16(blk, 16, 1);            // bg_used_dirs_count (raiz)
    pwrite_all(1 * 4096, blk, 4096);

    // Bloco 2: bitmap de blocos (blocos 0..first_data usados: o
    // first_data inclusive, que e o bloco de dados da raiz).
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
    for (unsigned long b = 0; b <= first_data; b++)
        blk[b / 8] |= (unsigned char)(1u << (b % 8));
    pwrite_all(2 * 4096, blk, 4096);

    // Bloco 3: bitmap de inodes (inodes 1 e 2 usados).
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
    blk[0] = 0x03; // bits 0 e 1 = inodes 1 e 2
    pwrite_all(3 * 4096, blk, 4096);

    // Tabela de inodes: tudo zero, exceto o inode 2 (raiz) no
    // primeiro bloco. Inode 1 (bad blocks) fica zerado.
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
    // Inode 2 em offset 128 dentro do bloco 4.
    unsigned char *ino = blk + 128;
    w16(ino, 0, 040755);        // i_mode: diretorio 0755
    w16(ino, 2, 0);             // i_uid
    w32(ino, 4, 4096);          // i_size
    w32(ino, 8, 0);             // i_atime
    w32(ino, 12, 0);            // i_ctime
    w32(ino, 16, 0);            // i_mtime
    w32(ino, 20, 0);            // i_dtime
    w16(ino, 24, 0);            // i_gid
    w16(ino, 26, 2);            // i_links_count ("." e "..")
    w32(ino, 28, 8);            // i_blocks (4096 B = 8 x 512)
    w32(ino, 32, 0);            // i_flags
    w32(ino, 40, first_data);   // i_block[0]: bloco do diretorio raiz
    pwrite_all(4 * 4096, blk, 4096);
    for (unsigned long b = 1; b < itable_blocks; b++)
        zero_block(4 + b);

    // Primeiro bloco de dados: diretorio raiz ("." e "..", rev 0:
    // name_len e u16, sem file_type).
    for (unsigned long i = 0; i < 4096; i++) blk[i] = 0;
    w32(blk, 0, 2);             // ino "."
    w16(blk, 4, 12);            // rec_len
    w16(blk, 6, 1);             // name_len
    blk[8] = '.';
    w32(blk, 12, 2);            // ino ".."
    w16(blk, 16, 4096 - 12);    // rec_len (resto do bloco)
    w16(blk, 18, 2);            // name_len
    blk[20] = '.';
    blk[21] = '.';
    pwrite_all(first_data * 4096, blk, 4096);

    sys3(3, fd, 0, 0); // close
    sys3(162, 0, 0, 0); // sync
    putstr("MKFS.EXT2 OK ");
    putnum((long)blocks);
    putstr(" blocos\n");
    sys3(231, 0, 0, 0);
    for (;;) {}
}
