// /bin/ovsb-install — instalador do OVSB no pendrive
// (docs/instalador-ovsb.md §3; desenho aprovado 2026-12-13).
//
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`
// (mesmo molde do mkfs.ext2.c / blktest.c):
//   read=0, write=1, openat=257, close=3, stat=4, lseek=8,
//   ioctl=16, pread64=17, pwrite64=18, nanosleep=35, fork=57,
//   execve=59, wait4=61, fsync=74, mkdir=83, sync=162, mount=165,
//   umount2=166, exit_group=231.
//
// Fluxo (§3, com o partprobe do §2.8 — requisito do Mateus):
//   1. detecta /dev/usbblk (sem pendrive: erro claro, sai);
//   2. alvo SEMPRE /dev/usbblk — qualquer outro --target e recusado
//      (o disco interno nem aparece: sem driver AHCI/SATA);
//   3. mostra o disco + geometria e pede confirmacao explicita
//      (digitar `usbblk`); sem ela, NADA e escrito;
//   4. desmonta /home se montado (o instalador usa /home como ponto
//      de montagem temporario das particoes);
//   5. escreve o MBR (boot.img + tabela de 2 entradas + 55aa) e o
//      core.img no setor 1 (de /boot/grub-boot.img e
//      /boot/grub-core.img, gerados no host e embutidos no initramfs);
//   6. PARTPROBE: ioctl BLKRRPART em /dev/usbblk — o kernel rele a
//      tabela e os nos /dev/usbblk1 e /dev/usbblk2 passam a existir
//      sem reboot; confere que os dois nos apareceram, com o
//      tamanho certo. Se o ioctl ou os nos nao existirem (kernel
//      sem o §2.8), falha com erro claro — nao segue no escuro;
//   7. mkfs.ext2 nos nos: /dev/usbblk1 (LABEL=OVSB-BOOT) e
//      /dev/usbblk2 (LABEL=OVSB-DATA), por fork+exec (o I/O do no
//      ja vem com o offset da particao; o argumento de offset do
//      mkfs continua existindo como fallback, nao e o caminho aqui);
//   8. monta /dev/usbblk1 como /home; cria /boot, /boot/grub; copia
//      a origem do kernel -> /boot/kernel.elf; escreve
//      /boot/grub/grub.cfg; verifica; sync; desmonta;
//   9. monta /dev/usbblk2 como /home; cria /mateus, /convidado,
//      /etc, /var/log; sync; desmonta;
//   10. verifica: rele o MBR (55aa + tipos 0x83 + boot na P1 +
//      LBAs), remonta a P1 e confere kernel.elf (tamanho + magic
//      ELF + magic multiboot2) e grub.cfg; remonta a P2 e confere
//      os diretorios; superblocos crus das duas (magic + rotulo).
//
// Origem do kernel: /dev/kernel por padrao (a propria imagem do
// kernel em execucao, §2.2). Se nao existir, falha com erro claro
// e nao escreve nada. `--kernel <caminho>` troca a origem (gancho
// de teste; a origem e SO LEITURA — o alvo da escrita continua
// sendo sempre /dev/usbblk).
//
// Geometria (§2.7): P1 = arredonda(kernel + 64 MiB, 1 MiB), minimo
// 200 MiB; P2 = resto; disco minimo 1 GiB.
//
// Guarda do teto de 4 GiB (§2.5): o offset de fd e u64 no kernel
// atual, mas antes de formatar a P2 de um disco > 4 GiB o
// instalador SONDA (pread em 4 GiB e compara com o MBR — se voltar
// o MBR, o offset enrolou num kernel velho) e falha com erro claro
// em vez de corromper o inicio do disco.
//
// Uso: ovsb-install [--kernel <caminho>] [--target /dev/usbblk]
// Saida: "OVSB-INSTALL OK ..." ou "OVSB-INSTALL FAIL <motivo>".

static long sys0(long num) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num)
                      : "rcx", "r11", "memory");
    return r;
}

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

static long sys4(long num, long a1, long a2, long a3, long a4) {
    register long r10 __asm__("r10") = a4;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3),
                        "r"(r10)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys5(long num, long a1, long a2, long a3, long a4, long a5) {
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3),
                        "r"(r10), "r"(r8)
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

static void putu64(unsigned long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { putstr("0"); return; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

// 1 quando o MBR ja foi escrito: a falha depois dele deixa o disco
// meio instalado (o fail avisa p/ rodar de novo).
static int g_mbr_written;

static void fail(const char *msg) {
    putstr("OVSB-INSTALL FAIL ");
    putstr(msg);
    if (g_mbr_written)
        putstr(" (disco meio instalado — rode o instalador de novo)");
    putstr("\n");
    sys3(231, 1, 0, 0);
    for (;;) {}
}

static void step(const char *msg) {
    putstr("OVSB-INSTALL ");
    putstr(msg);
    putstr("\n");
}

static int streq(const char *a, const char *b) {
    while (*a && *b) {
        if (*a != *b) return 0;
        a++; b++;
    }
    return *a == *b;
}

static void sleep_ms(long ms) {
    struct { long tv_sec; long tv_nsec; } req;
    req.tv_sec = ms / 1000;
    req.tv_nsec = (ms % 1000) * 1000000;
    sys2(35, (long)&req, 0); // nanosleep
}

// --- Constantes do layout (§2.7) ---
#define TARGET "/dev/usbblk"
#define PART1 "/dev/usbblk1"
#define PART2 "/dev/usbblk2"
#define KERNEL_DEFAULT "/dev/kernel"
#define STAGE3_DEFAULT "/boot/stage3.tar.xz"
#define P1_STAGE3_MIB 256UL // P1 fixa no modo stage3 (kernel+grub+folga)
#define GRUB_BOOT_IMG "/boot/grub-boot.img"
#define GRUB_CORE_IMG "/boot/grub-core.img"
#define BLKRRPART 0x125FUL // ioctl de reler a tabela (§2.8, igual ao Linux)
#define P1_START_LBA 2048UL          // 1 MiB
#define MIN_DISK_BYTES (1UL << 30)   // 1 GiB
#define MIN_P1_MIB 200UL
#define P1_EXTRA_MIB 64UL
#define MIN_P2_BYTES (512UL << 20)   // 512 MiB
#define FOUR_GIB (1UL << 32)
#define MULTIBOOT2_MAGIC 0xE85250D6UL

static long g_disk_fd = -1;
static unsigned long g_cap;          // capacidade do disco (bytes)
static unsigned long g_kernel_size;  // tamanho da origem do kernel
static unsigned long g_p1_sectors;   // setores da P1
static unsigned long g_p2_lba;       // LBA inicial da P2
static unsigned long g_p2_sectors;   // setores da P2
static const char *g_kernel_src = KERNEL_DEFAULT;
static const char *g_stage3_src = STAGE3_DEFAULT;
static int g_stage3 = 0;        // 1 = extrai o tarball stage3 (§2.9)
static int g_kernel_explicit = 0; // --kernel dado: nao usa stage3
static unsigned long g_stage3_size;
static unsigned char g_mbr[512];

static unsigned char buf4k[4096];
static unsigned char buf32k[32768];

// Le u32 little-endian.
static unsigned long rd32(const unsigned char *b, unsigned long off) {
    return (unsigned long)b[off]
        | ((unsigned long)b[off + 1] << 8)
        | ((unsigned long)b[off + 2] << 16)
        | ((unsigned long)b[off + 3] << 24);
}
static void w32(unsigned char *b, unsigned long off, unsigned long v) {
    b[off] = (unsigned char)(v & 0xFF);
    b[off + 1] = (unsigned char)((v >> 8) & 0xFF);
    b[off + 2] = (unsigned char)((v >> 16) & 0xFF);
    b[off + 3] = (unsigned char)((v >> 24) & 0xFF);
}

// pread64 em blocos de ate 4096 B (limite da camada de bloco p/
// uma chamada); falha se nao ler tudo.
static void pread_exact(long fd, unsigned long off, unsigned char *b, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        long r = -1;
        for (int tent = 0; tent < 10; tent++) {
            r = sys6(17, fd, (long)(b + done), (long)chunk, (long)(off + done), 0, 0);
            if (r == (long)chunk || r > 0) break;
            sleep_ms(200); // timeout USB transitorio (BOT reset)
        }
        if (r != (long)chunk) {
            putstr("OVSB-INSTALL pread off=");
            putu64(off + done);
            putstr(" retorno=");
            putnum(r);
            putstr("\n");
            fail("pread do disco");
        }
        done += chunk;
    }
}

// pwrite64 no disco em blocos de ate 4096 B; falha se nao escrever tudo.
static void pwrite_disk(unsigned long off, const unsigned char *b, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        long w = -1;
        for (int tent = 0; tent < 10; tent++) {
            w = sys6(18, g_disk_fd, (long)(b + done), (long)chunk, (long)(off + done), 0, 0);
            if (w == (long)chunk || w > 0) break;
            sleep_ms(200); // timeout USB transitorio (BOT reset)
        }
        if (w != (long)chunk) {
            putstr("OVSB-INSTALL pwrite off=");
            putu64(off + done);
            putstr(" chunk=");
            putu64(chunk);
            putstr(" retorno=");
            putnum(w);
            putstr("\n");
            fail("pwrite do disco");
        }
        done += chunk;
    }
}

// read() ate encher n bytes (arquivo comum / initramfs); falha se
// nao ler tudo (EOF ou erro).
static void read_exact(long fd, unsigned char *b, unsigned long n) {
    unsigned long done = 0;
    while (done < n) {
        unsigned long chunk = n - done;
        if (chunk > 4096) chunk = 4096;
        long r = sys3(0, fd, (long)(b + done), (long)chunk);
        if (r <= 0) fail("read (EOF ou erro)");
        done += (unsigned long)r;
    }
}

// struct stat (144 bytes, x86-64): st_size@48.
static unsigned char stbuf[144];
static long do_stat(const char *path) {
    return sys3(4, (long)path, (long)stbuf, 0);
}
static unsigned long st_size(void) {
    return *(unsigned long *)(stbuf + 48);
}

static long do_open(const char *path, long flags, long mode) {
    return sys6(257, -100, (long)path, flags, mode, 0, 0);
}

// mkdir best-effort (EEXIST ok).
static void mkdir_p(const char *path) {
    long r = sys3(83, (long)path, 0755, 0);
    if (r != 0 && r != -17) fail("mkdir");
}

// O magic multiboot2 (0xE85250D6, LE: D6 50 52 E8) esta nos primeiros
// 32 KiB da imagem? (O GRUB so aceita a imagem com ele la.)
static int has_multiboot2_magic(const unsigned char *b, unsigned long n) {
    for (unsigned long i = 0; i + 4 <= n; i++) {
        if (b[i] == 0xD6 && b[i + 1] == 0x50 && b[i + 2] == 0x52 && b[i + 3] == 0xE8)
            return 1;
    }
    return 0;
}

// Le os primeiros 32 KiB da origem do kernel e confere o magic ELF
// + o magic multiboot2. Falha com erro claro se nao for um kernel.
static void check_kernel_source(void) {
    long fd = do_open(g_kernel_src, 0, 0); // O_RDONLY
    if (fd < 0) {
        putstr("OVSB-INSTALL FAIL sem origem do kernel: ");
        putstr(g_kernel_src);
        putstr(" nao existe; nada foi escrito\n");
        sys3(231, 1, 0, 0);
        for (;;) {}
    }
    long cap = sys3(8, fd, 0, 2); // lseek(fd, 0, SEEK_END)
    if (cap <= 0 || cap < 32768) {
        sys3(3, fd, 0, 0);
        fail("origem do kernel invalida (tamanho)");
    }
    g_kernel_size = (unsigned long)cap;
    // Leitura SEQUENCIAL (lseek + read): o pread64 nao aceita o
    // FD_KERNEL do /dev/kernel (ESPIPE — a lista do do_pread_pwrite
    // nao o inclui); lseek e read funcionam.
    if (sys3(8, fd, 0, 0) != 0) { // lseek(fd, 0, SEEK_SET)
        sys3(3, fd, 0, 0);
        fail("origem do kernel invalida (lseek)");
    }
    read_exact(fd, buf32k, 32768);
    sys3(3, fd, 0, 0);
    if (!(buf32k[0] == 0x7F && buf32k[1] == 'E' && buf32k[2] == 'L' && buf32k[3] == 'F'))
        fail("origem do kernel invalida (sem magic ELF)");
    if (!has_multiboot2_magic(buf32k, 32768))
        fail("origem do kernel invalida (sem magic multiboot2 nos primeiros 32 KiB)");
}

// Roda /bin/mkfs.ext2 <no> <label> por fork+execve e exige saida 0
// (o mkfs imprime o proprio diagnostico). O no de particao ja vem
// com o offset (§2.8) — sem o argumento -o aqui.
static void run_mkfs(const char *node, const char *label) {
    const char *argv[4];
    argv[0] = "mkfs.ext2";
    argv[1] = node;
    argv[2] = label;
    argv[3] = 0;
    static char *envp[1] = { 0 };
    long pid = sys0(57); // fork
    if (pid < 0) fail("mkfs fork");
    if (pid == 0) {
        // Filho: fecha o fd do disco (o mkfs abre o dele) e vira o mkfs.
        if (g_disk_fd >= 0) sys3(3, g_disk_fd, 0, 0);
        sys3(59, (long)"/bin/mkfs.ext2", (long)argv, (long)envp); // execve
        sys3(231, 127, 0, 0);
        for (;;) {}
    }
    int status = 0;
    long w = sys4(61, -1, (long)&status, 0, 0); // wait4
    if (w < 0) fail("mkfs wait4");
    if (status != 0) {
        putstr("OVSB-INSTALL FAIL mkfs.ext2 saiu status=");
        putnum(status);
        putstr(" (ver a saida dele acima)\n");
        sys3(231, 1, 0, 0);
        for (;;) {}
    }
}

// mount(2) da particao escolhida (/dev/usbblk1 ou /dev/usbblk2,
// §2.8) em /home, com retentativas.
static void mount_home(const char *source) {
    long r = -1;
    for (int i = 0; i < 5 && r != 0; i++) {
        r = sys5(165, (long)source, (long)"/home", (long)"ext2", 0, 0);
        if (r != 0) sleep_ms(200);
    }
    if (r != 0) {
        putstr("OVSB-INSTALL FAIL mount ");
        putstr(source);
        putstr(" em /home (errno ");
        putnum(r);
        putstr(")");
        if (g_mbr_written)
            putstr(" (disco meio instalado — rode o instalador de novo)");
        putstr("\n");
        sys3(231, 1, 0, 0);
        for (;;) {}
    }
}

// Passo partprobe (§2.8): ioctl BLKRRPART em /dev/usbblk p/ o
// kernel reler a tabela que acabamos de escrever — os nos
// /dev/usbblk1 e /dev/usbblk2 passam a existir sem reboot.
// Confere os dois nos (existem + tamanho exato da particao: e a
// trava que impede o mkfs de formatar alem da particao se o no
// reportar a capacidade errada). Sem ioctl ou sem nos (kernel sem
// o §2.8), falha com erro claro — nao segue no escuro.
static void partprobe_step(void) {
    long rc = sys3(16, g_disk_fd, (long)BLKRRPART, 0); // ioctl
    if (rc < 0) {
        putstr("OVSB-INSTALL FAIL partprobe: ioctl BLKRRPART recusado (errno ");
        putnum(rc);
        putstr(") — o kernel ainda nao tem o partprobe (§2.8); nao da p/ enxergar as particoes novas sem reboot");
        if (g_mbr_written)
            putstr(" (disco meio instalado — rode o instalador de novo)");
        putstr("\n");
        sys3(231, 1, 0, 0);
        for (;;) {}
    }
    putstr("OVSB-INSTALL partprobe: tabela relida (rc=");
    putnum(rc);
    putstr(")\n");
    const char *nodes[2] = { PART1, PART2 };
    unsigned long want[2] = { g_p1_sectors * 512, g_p2_sectors * 512 };
    for (int i = 0; i < 2; i++) {
        long fd = do_open(nodes[i], 2, 0); // O_RDWR
        if (fd < 0) {
            putstr("OVSB-INSTALL FAIL partprobe: ");
            putstr(nodes[i]);
            putstr(" nao apareceu depois de reler a tabela (errno ");
            putnum(fd);
            putstr(")");
            if (g_mbr_written)
                putstr(" (disco meio instalado — rode o instalador de novo)");
            putstr("\n");
            sys3(231, 1, 0, 0);
            for (;;) {}
        }
        long cap = sys3(8, fd, 0, 2); // lseek(fd, 0, SEEK_END)
        sys3(3, fd, 0, 0);
        if (cap < 0 || (unsigned long)cap != want[i]) {
            putstr("OVSB-INSTALL FAIL partprobe: ");
            putstr(nodes[i]);
            putstr(" com tamanho ");
            putnum(cap);
            putstr(" (esperado ");
            putu64(want[i]);
            putstr(") — nao formato no escuro");
            if (g_mbr_written)
                putstr(" (disco meio instalado — rode o instalador de novo)");
            putstr("\n");
            sys3(231, 1, 0, 0);
            for (;;) {}
        }
        putstr("OVSB-INSTALL partprobe: ");
        putstr(nodes[i]);
        putstr(" ok (");
        putu64(want[i] >> 20);
        putstr(" MiB)\n");
    }
}

// umount(2) de /home; 0 ou EINVAL (nao montado) ok.
static void umount_home(void) {
    long r = sys3(166, (long)"/home", 0, 0);
    if (r != 0 && r != -22) fail("umount /home");
}

// grub.cfg do pendrive (§2.6): search por LABEL (o mkfs.ext2 ja
// aceita rotulo), timeout=5, 2 entradas (normal + modo texto),
// sem video_bochs/video_cirrus (so QEMU).
static const char GRUB_CFG[] =
    "insmod vbe\n"
    "insmod vga\n"
    "set gfxmode=1024x768x32\n"
    "set gfxpayload=keep\n"
    "terminal_output gfxterm\n"
    "set timeout=5\n"
    "set default=0\n"
    "\n"
    "menuentry \"OvsbOS ORRA (pendrive)\" {\n"
    "    search --no-floppy --label --set=root OVSB-BOOT\n"
    "    multiboot2 /boot/kernel.elf\n"
    "    boot\n"
    "}\n"
    "\n"
    "menuentry \"OvsbOS ORRA (modo texto / sem VBE)\" {\n"
    "    search --no-floppy --label --set=root OVSB-BOOT\n"
    "    terminal_output console\n"
    "    multiboot2 /boot/kernel.elf\n"
    "    boot\n"
    "}\n";
static unsigned long grub_cfg_len(void) {
    unsigned long n = 0;
    while (GRUB_CFG[n]) n++;
    return n;
}

// Copia a origem do kernel -> /home/boot/kernel.elf (blocos de
// 4 KiB, leitura SEQUENCIAL — o pread64 nao aceita o FD_KERNEL do
// /dev/kernel, ESPIPE). A origem pode ser um dispositivo de bloco
// (stand-in de teste): a leitura pede multiplos de 512 e a cauda
// (tamanho nao multiplo de 512, caso do /dev/kernel real) escreve
// so os bytes que faltam. Leitura curta e tolerada (acumula).
static void copy_kernel(void) {
    long src = do_open(g_kernel_src, 0, 0); // O_RDONLY
    if (src < 0) fail("open da origem do kernel (sumiu?)");
    if (sys3(8, src, 0, 0) != 0) { // lseek(src, 0, SEEK_SET)
        sys3(3, src, 0, 0);
        fail("lseek da origem do kernel");
    }
    // O_WRONLY|O_CREAT|O_TRUNC = 1|64|512, 0644.
    long dst = do_open("/home/boot/kernel.elf", 577, 0644);
    if (dst < 0) {
        sys3(3, src, 0, 0);
        fail("create /home/boot/kernel.elf");
    }
    unsigned long done = 0;
    unsigned long next_report = 16UL << 20; // progresso a cada 16 MiB
    while (done < g_kernel_size) {
        unsigned long want = g_kernel_size - done;
        if (want > 4096) want = 4096;
        unsigned long rchunk = (want + 511) & ~511UL;
        if (rchunk > 4096) rchunk = 4096;
        unsigned long got = 0;
        while (got < want) {
            long r = sys3(0, src, (long)(buf4k + got), (long)(rchunk - got));
            if (r <= 0) {
                sys3(3, src, 0, 0);
                sys3(3, dst, 0, 0);
                fail("read da origem do kernel");
            }
            got += (unsigned long)r;
        }
        unsigned long wdone = 0;
        while (wdone < want) {
            long w = sys3(1, dst, (long)(buf4k + wdone), (long)(want - wdone));
            if (w <= 0) {
                sys3(3, src, 0, 0);
                sys3(3, dst, 0, 0);
                fail("write de /home/boot/kernel.elf");
            }
            wdone += (unsigned long)w;
        }
        done += want;
        // Progresso (a copia leva minutos num pendrive USB 2.0 — sem
        // isso a tela fica parada e parece travado).
        if (done >= next_report || done == g_kernel_size) {
            putstr("OVSB-INSTALL copia do kernel: ");
            putu64(done >> 20);
            putstr(" MiB / ");
            putu64(g_kernel_size >> 20);
            putstr(" MiB\n");
            next_report += 16UL << 20;
        }
    }
    sys3(3, src, 0, 0);
    if (sys3(74, dst, 0, 0) != 0) { // fsync
        sys3(3, dst, 0, 0);
        fail("fsync de /home/boot/kernel.elf");
    }
    sys3(3, dst, 0, 0);
}

static void write_grub_cfg(void) {
    long fd = do_open("/home/boot/grub/grub.cfg", 577, 0644); // O_WRONLY|O_CREAT|O_TRUNC
    if (fd < 0) fail("create /home/boot/grub/grub.cfg");
    unsigned long n = grub_cfg_len();
    unsigned long done = 0;
    while (done < n) {
        long w = sys3(1, fd, (long)(GRUB_CFG + done), (long)(n - done));
        if (w <= 0) {
            sys3(3, fd, 0, 0);
            fail("write de /home/boot/grub/grub.cfg");
        }
        done += (unsigned long)w;
    }
    if (sys3(74, fd, 0, 0) != 0) {
        sys3(3, fd, 0, 0);
        fail("fsync de /home/boot/grub/grub.cfg");
    }
    sys3(3, fd, 0, 0);
}

// Modo stage3 (§2.9): a ISO do instalador embute o tarball em
// /boot/stage3.tar.xz (feature stage3-iso do kernel). Se ele
// existe, o sistema instalado vem dele (boot/ na P1, esqueleto
// na P2) em vez de copiar /dev/kernel + mkdir.
static int check_stage3(void) {
    long fd = do_open(g_stage3_src, 0, 0);
    if (fd < 0) return 0;
    long sz = sys3(8, fd, 0, 2); // lseek END
    sys3(3, fd, 0, 0);
    if (sz < (1L << 20)) return 0; // tarball de verdade tem dezenas de MB
    g_stage3_size = (unsigned long)sz;
    return 1;
}

// Extrai membros do stage3 p/ /home (particao ja montada):
// unxz -c <tarball> | tar -xv -C /home <membros...>
// (BusyBox; /bin/unxz e /bin/tar sao links p/ o busybox).
static int extract_stage3(const char *m1, const char *m2,
                          const char *m3, const char *m4) {
    // cwd = /home (particao montada): os membros do tar sao
    // relativos (boot/..., mateus/...) e o -C do BusyBox tar nao
    // resolveu o cwd aqui (mkdir caiu fora de /home -> EROFS).
    // Os filhos herdam o cwd do instalador.
    if (sys3(80, (long)"/home", 0, 0) != 0) // chdir
        fail("chdir /home p/ extrair o stage3");
    {
        static char cwd[128];
        long r = sys3(79, (long)cwd, sizeof(cwd), 0); // getcwd
        putstr("OVSB-INSTALL extraindo em ");
        putstr(r > 0 ? cwd : "?");
        putstr("\n");
    }
    int fds[2];
    if (sys3(22, (long)fds, 0, 0) != 0) fail("pipe p/ extrair o stage3");
    long pid_unxz = sys0(57); // fork
    if (pid_unxz == 0) {
        // Filho unxz: stdout -> pipe.
        sys3(33, fds[1], 1, 0); // dup2
        sys3(3, fds[0], 0, 0);
        sys3(3, fds[1], 0, 0);
        sys3(3, g_disk_fd, 0, 0);
        const char *argv[] = { "unxz", "-c", g_stage3_src, 0 };
        const char *envp[] = { "PATH=/bin", 0 };
        sys3(59, (long)"/bin/unxz", (long)argv, (long)envp); // execve
        sys3(231, 127, 0, 0);
        for (;;) {}
    }
    if (pid_unxz < 0) fail("fork do unxz");
    long pid_tar = sys0(57); // fork
    if (pid_tar == 0) {
        // Filho tar: stdin <- pipe.
        sys3(33, fds[0], 0, 0); // dup2
        sys3(3, fds[0], 0, 0);
        sys3(3, fds[1], 0, 0);
        sys3(3, g_disk_fd, 0, 0);
        const char *argv[] = { "tar", "-xv",
                               m1, m2, m3, m4, 0 };
        // Remove membros NULL do fim (argv contiguo).
        int n = 2;
        if (m1) n = 3;
        if (m2) n = 4;
        if (m3) n = 5;
        if (m4) n = 6;
        argv[n] = 0;
        const char *envp[] = { "PATH=/bin", 0 };
        sys3(59, (long)"/bin/tar", (long)argv, (long)envp); // execve
        sys3(231, 127, 0, 0);
        for (;;) {}
    }
    if (pid_tar < 0) fail("fork do tar");
    sys3(3, fds[0], 0, 0);
    sys3(3, fds[1], 0, 0);
    int status_unxz = 0, status_tar = 0;
    long r1 = sys4(61, pid_unxz, (long)&status_unxz, 0, 0); // wait4
    long r2 = sys4(61, pid_tar, (long)&status_tar, 0, 0);
    if (r1 < 0 || r2 < 0) fail("wait4 da extracao do stage3");
    if (status_tar != 0 || status_unxz != 0) {
        // Nao falha ainda: o pipe unxz|tar pode perder bytes do
        // rabo sob backpressure (o stage3 tem zzz-pad no fim p/
        // absorver isso). Quem chama verifica o conteudo extraido
        // (sha256 do kernel / diretorios) e decide.
        putstr("OVSB-INSTALL aviso: tar status=");
        putnum(status_tar);
        putstr(" unxz status=");
        putnum(status_unxz);
        putstr(" (verificando o conteudo)\n");
        return 1;
    }
    return 0;
}

// Confere boot/kernel.elf contra boot/kernel.elf.sha256 do
// stage3 (cwd = /home, P1 montada). 0 = integro.
static int verify_kernel_sha256(void) {
    long pid = sys0(57); // fork
    if (pid == 0) {
        sys3(3, g_disk_fd, 0, 0);
        const char *argv[] = { "sha256sum", "-c", "boot/kernel.elf.sha256", 0 };
        const char *envp[] = { "PATH=/bin", 0 };
        sys3(59, (long)"/bin/sha256sum", (long)argv, (long)envp);
        sys3(231, 127, 0, 0);
        for (;;) {}
    }
    if (pid < 0) return 1;
    int status = 0;
    if (sys4(61, pid, (long)&status, 0, 0) < 0) return 1;
    return status != 0;
}

// Verifica o conteudo da P1 montada em /home (kernel.elf com
// tamanho + magic ELF + magic multiboot2, e o grub.cfg). Usada no
// passo 8 (logo depois de copiar) e no passo 10 (remontagem).
static void verify_p1_mounted(void) {
    if (do_stat("/home/boot/kernel.elf") != 0) fail("verificacao P1: sem /home/boot/kernel.elf");
    if (st_size() != g_kernel_size) fail("verificacao P1: tamanho do kernel.elf");
    long fd = do_open("/home/boot/kernel.elf", 0, 0);
    if (fd < 0) fail("verificacao P1: open kernel.elf");
    read_exact(fd, buf32k, 32768);
    sys3(3, fd, 0, 0);
    if (!(buf32k[0] == 0x7F && buf32k[1] == 'E' && buf32k[2] == 'L' && buf32k[3] == 'F'))
        fail("verificacao P1: kernel.elf sem magic ELF");
    if (!has_multiboot2_magic(buf32k, 32768))
        fail("verificacao P1: kernel.elf sem magic multiboot2");
    if (do_stat("/home/boot/grub/grub.cfg") != 0) fail("verificacao P1: sem /home/boot/grub/grub.cfg");
    if (g_stage3) {
        // grub.cfg veio do tarball: tamanho livre (so sanidade).
        if (st_size() == 0 || st_size() > 4096) fail("verificacao P1: tamanho do grub.cfg");
        if (do_stat("/home/boot/grub/boot.img") != 0 || st_size() != 512)
            fail("verificacao P1: sem boot.img de 512 B do stage3");
        if (do_stat("/home/boot/grub/core.img") != 0 || st_size() == 0)
            fail("verificacao P1: sem core.img do stage3");
    } else if (st_size() != grub_cfg_len()) {
        fail("verificacao P1: tamanho do grub.cfg");
    }
    fd = do_open("/home/boot/grub/grub.cfg", 0, 0);
    if (fd < 0) fail("verificacao P1: open grub.cfg");
    read_exact(fd, buf4k, 16);
    sys3(3, fd, 0, 0);
    if (!(buf4k[0] == 'i' && buf4k[1] == 'n' && buf4k[2] == 's' && buf4k[3] == 'm'))
        fail("verificacao P1: grub.cfg com conteudo errado");
}

// Confere o superbloco ext2 cru de uma particao (magic 0xEF53 +
// rotulo) sem montar.
static void check_sb_label(unsigned long part_lba, const char *label) {
    static unsigned char sb[1024];
    pread_exact(g_disk_fd, part_lba * 512 + 1024, sb, 1024);
    if (!(sb[56] == 0x53 && sb[57] == 0xEF)) fail("verificacao: superbloco sem magic ext2");
    for (int i = 0; label[i]; i++) {
        if (sb[120 + i] != (unsigned char)label[i]) fail("verificacao: rotulo do superbloco");
    }
}

// Le uma linha do stdin (fd 0); devolve o tamanho (sem o \n).
// EOF antes de qualquer byte = linha vazia.
static int read_line(char *buf, int max) {
    int n = 0;
    while (n < max - 1) {
        char c;
        long r = sys3(0, 0, (long)&c, 1);
        if (r <= 0) break; // EOF
        if (c == '\n' || c == '\r') break;
        buf[n++] = c;
    }
    buf[n] = 0;
    return n;
}

__attribute__((used)) static void run(unsigned long rsp) {
    unsigned long *sp = (unsigned long *)rsp;
    int argc = (int)sp[0];
    const char **argv = (const char **)(sp + 1);
    for (int i = 1; i < argc; i++) {
        if (streq(argv[i], "--kernel")) {
            if (i + 1 >= argc) fail("uso: ovsb-install [--kernel <caminho>] [--stage3 <caminho>] [--target /dev/usbblk]");
            g_kernel_src = argv[i + 1];
            g_kernel_explicit = 1;
            i++;
        } else if (streq(argv[i], "--stage3")) {
            if (i + 1 >= argc) fail("uso: ovsb-install [--kernel <caminho>] [--stage3 <caminho>] [--target /dev/usbblk]");
            g_stage3_src = argv[i + 1];
            i++;
        } else if (streq(argv[i], "--target")) {
            if (i + 1 >= argc) fail("uso: ovsb-install [--kernel <caminho>] [--target /dev/usbblk]");
            if (!streq(argv[i + 1], TARGET)) {
                putstr("OVSB-INSTALL FAIL alvo recusado: ");
                putstr(argv[i + 1]);
                putstr(" (o alvo e sempre /dev/usbblk)\n");
                sys3(231, 1, 0, 0);
                for (;;) {}
            }
            i++;
        } else if (streq(argv[i], "--help") || streq(argv[i], "-h")) {
            putstr("uso: ovsb-install [--kernel <caminho>] [--target /dev/usbblk]\n");
            putstr("instala o OVSB no pendrive /dev/usbblk (APAGA TODO O CONTEUDO dele).\n");
            sys3(231, 0, 0, 0);
            for (;;) {}
        } else {
            fail("uso: ovsb-install [--kernel <caminho>] [--target /dev/usbblk]");
        }
    }

    step("[1/11] origem do sistema");
    if (!g_kernel_explicit && check_stage3()) {
        g_stage3 = 1;
        putstr("OVSB-INSTALL stage3: ");
        putstr(g_stage3_src);
        putstr(" (");
        putu64(g_stage3_size);
        putstr(" bytes) — o instalado vem do tarball\n");
    } else {
        check_kernel_source();
        putstr("OVSB-INSTALL kernel: ");
        putstr(g_kernel_src);
        putstr(" (");
        putu64(g_kernel_size);
        putstr(" bytes)\n");
    }

    step("[2/11] disco alvo");
    g_disk_fd = do_open(TARGET, 2, 0); // O_RDWR
    if (g_disk_fd < 0) {
        putstr("OVSB-INSTALL FAIL sem pendrive: /dev/usbblk nao existe (conecte o pendrive e rode de novo); nada foi escrito\n");
        sys3(231, 1, 0, 0);
        for (;;) {}
    }
    long cap = sys3(8, g_disk_fd, 0, 2); // lseek(fd, 0, SEEK_END)
    if (cap <= 0) fail("capacidade do disco");
    g_cap = (unsigned long)cap;
    if (g_cap < MIN_DISK_BYTES) fail("disco pequeno demais (< 1 GiB)");

    // Geometria (§2.7): P1 = arredonda(kernel + 64 MiB, 1 MiB),
    // minimo 200 MiB; P2 = resto (arredondada p/ baixo p/ multiplo
    // de 4 KiB, que o mkfs.ext2 exige).
    unsigned long p1_mib;
    if (g_stage3) {
        // O tamanho do kernel so aparece na extracao; P1 fixa com
        // folga (kernel ~142 MB + grub + margem) e P2 = resto do
        // pendrive inteiro.
        p1_mib = P1_STAGE3_MIB;
    } else {
        p1_mib = (g_kernel_size + (P1_EXTRA_MIB << 20) + ((1UL << 20) - 1)) >> 20;
        if (p1_mib < MIN_P1_MIB) p1_mib = MIN_P1_MIB;
        unsigned long p1_bytes = p1_mib << 20;
        if (g_kernel_size > p1_bytes - (P1_EXTRA_MIB << 20))
            fail("kernel maior que a P1 (nem com 64 MiB de folga)");
    }
    g_p1_sectors = p1_mib * 2048;
    g_p2_lba = P1_START_LBA + g_p1_sectors;
    unsigned long total_sectors = g_cap / 512;
    if (g_p2_lba >= total_sectors) fail("disco pequeno demais p/ P1 + P2");
    g_p2_sectors = total_sectors - g_p2_lba;
    g_p2_sectors &= ~7UL; // multiplo de 4096 bytes
    if (g_p2_sectors * 512 < MIN_P2_BYTES) fail("disco pequeno demais (P2 < 512 MiB)");

    putstr("OVSB-INSTALL disco: /dev/usbblk (");
    putu64(g_cap >> 20);
    putstr(" MiB) P1=OVSB-BOOT ");
    putu64(p1_mib);
    putstr(" MiB (LBA 2048) P2=OVSB-DATA ");
    putu64((g_p2_sectors * 512) >> 20);
    putstr(" MiB (LBA ");
    putu64(g_p2_lba);
    putstr(")\n");

    step("[3/11] confirmacao");
    putstr("OVSB-INSTALL ATENCAO: TODO O CONTEUDO de /dev/usbblk sera APAGADO.\n");
    putstr("OVSB-INSTALL digite o nome do dispositivo (usbblk) p/ confirmar, ou qualquer outra coisa p/ cancelar: ");
    {
        static char line[64];
        read_line(line, sizeof(line));
        if (!streq(line, "usbblk") && !streq(line, "/dev/usbblk")) {
            putstr("OVSB-INSTALL cancelado — nada foi escrito.\n");
            sys3(231, 1, 0, 0);
            for (;;) {}
        }
    }
    putstr("OVSB-INSTALL confirmado.\n");

    step("[4/11] desmonta /home (se montado)");
    umount_home();

    step("[5/11] MBR + core.img do GRUB");
    // Le os blobs ANTES de escrever qualquer coisa (se faltarem,
    // falha sem tocar no disco).
    long bfd = do_open(GRUB_BOOT_IMG, 0, 0);
    if (bfd < 0) fail("falta /boot/grub-boot.img no initramfs");
    long bsz = sys3(8, bfd, 0, 2);
    if (bsz != 512) {
        sys3(3, bfd, 0, 0);
        fail("/boot/grub-boot.img com tamanho errado (esperado 512)");
    }
    sys3(8, bfd, 0, 0); // rebobina (lseek END deixou no fim)
    static unsigned char bootimg[512];
    read_exact(bfd, bootimg, 512);
    sys3(3, bfd, 0, 0);
    long cfd = do_open(GRUB_CORE_IMG, 0, 0);
    if (cfd < 0) fail("falta /boot/grub-core.img no initramfs");
    long csz = sys3(8, cfd, 0, 2);
    if (csz <= 0 || csz > (long)((P1_START_LBA - 1) * 512)) {
        sys3(3, cfd, 0, 0);
        fail("/boot/grub-core.img grande demais (nao cabe entre o MBR e a P1)");
    }
    sys3(8, cfd, 0, 0); // rebobina p/ o streaming abaixo
    // Monta o MBR: boot.img nos 440 bytes + tabela de 2 entradas + 55aa.
    for (int i = 0; i < 512; i++) g_mbr[i] = 0;
    for (int i = 0; i < 440; i++) g_mbr[i] = bootimg[i];
    // Entrada da particao: [0] boot, [1..3] CHS inicio, [4] tipo,
    // [5..7] CHS fim, [8..11] LBA, [12..15] setores.
    unsigned long o = 446;
    g_mbr[o + 0] = 0x80; // P1 bootavel
    g_mbr[o + 1] = 0x00; g_mbr[o + 2] = 0x02; g_mbr[o + 3] = 0x00; // CHS (0,2,0)
    g_mbr[o + 4] = 0x83; // Linux
    g_mbr[o + 5] = 0xFE; g_mbr[o + 6] = 0xFF; g_mbr[o + 7] = 0xFF;
    w32(g_mbr, o + 8, P1_START_LBA);
    w32(g_mbr, o + 12, g_p1_sectors);
    o = 462;
    g_mbr[o + 0] = 0x00;
    g_mbr[o + 1] = 0xFE; g_mbr[o + 2] = 0xFF; g_mbr[o + 3] = 0xFF;
    g_mbr[o + 4] = 0x83;
    g_mbr[o + 5] = 0xFE; g_mbr[o + 6] = 0xFF; g_mbr[o + 7] = 0xFF;
    w32(g_mbr, o + 8, g_p2_lba);
    w32(g_mbr, o + 12, g_p2_sectors);
    g_mbr[510] = 0x55;
    g_mbr[511] = 0xAA;
    pwrite_disk(0, g_mbr, 512);
    g_mbr_written = 1;
    // core.img no setor 1 (streaming: le 4 KiB do initramfs, grava
    // 4 KiB). I/O de bloco exige multiplos de 512: o ultimo chunk
    // vai com pad de zeros ate o proximo setor.
    {
        unsigned long done = 0;
        unsigned long total = (unsigned long)csz;
        while (done < total) {
            unsigned long chunk = total - done;
            if (chunk > 4096) chunk = 4096;
            read_exact(cfd, buf4k, chunk);
            unsigned long padded = (chunk + 511) & ~511UL;
            for (unsigned long i = chunk; i < padded; i++) buf4k[i] = 0;
            pwrite_disk(512 + done, buf4k, padded);
            done += chunk;
        }
    }
    sys3(3, cfd, 0, 0);
    sys0(162); // sync

    // Guarda do teto de 4 GiB (§2.5): se a P2 passa de 4 GiB e o
    // kernel for velho (offset de fd u32), o pwrite alem de 4 GiB
    // enrolaria e corromperia o inicio do disco. Le 512 B em
    // 4 GiB: se voltar o MBR, o offset enrolou — falha AGORA,
    // antes de formatar qualquer coisa. (Kernel atual: u64, a
    // sonda passa e nao custa nada.)
    if ((g_p2_lba + g_p2_sectors) * 512 > FOUR_GIB) {
        pread_exact(g_disk_fd, FOUR_GIB, buf4k, 512);
        int same = 1;
        for (int i = 0; i < 512; i++) {
            if (buf4k[i] != g_mbr[i]) { same = 0; break; }
        }
        if (same)
            fail("kernel sem suporte a offsets > 4 GiB (fd u32, §2.5) — disco > 4 GiB nao suportado neste kernel; use um disco de ate 4 GiB");
    }

    step("[6/11] partprobe (reler a tabela, sem reboot)");
    partprobe_step();

    step("[7/11] mkfs.ext2 na P1 (OVSB-BOOT) e na P2 (OVSB-DATA)");
    run_mkfs(PART1, "OVSB-BOOT");
    run_mkfs(PART2, "OVSB-DATA");

    step("[8/11] P1: /boot + kernel.elf + grub.cfg");
    mount_home(PART1);
    // Sanidade: a P1 recem-formatada nao tem /mateus nem /boot — se
    // tiver, o mount pegou a particao errada.
    if (do_stat("/home/mateus") == 0) fail("mount pegou a particao errada (P2?)");
    if (do_stat("/home/boot") == 0) fail("mount pegou a particao errada (P2?)");
    if (g_stage3) {
        // Retry: o pipe unxz|tar pode entregar EOF espurio sob
        // backpressure (tar short read + unxz EPIPE, visto no
        // QEMU) — reextrai e so aceita com o sha256 conferindo.
        int ok = 0;
        for (int tent = 1; tent <= 3 && !ok; tent++) {
            if (tent > 1) {
                putstr("OVSB-INSTALL reextraindo boot/ (tentativa ");
                putnum(tent);
                putstr(")\n");
            }
            (void)extract_stage3("boot", 0, 0, 0);
            ok = verify_kernel_sha256() == 0;
        }
        if (!ok)
            fail("kernel.elf extraido nao confere com o sha256 do stage3");
        putstr("OVSB-INSTALL sha256 do kernel.elf confere\n");
        // Tamanho do kernel instalado (p/ verificacao e relatorio).
        if (do_stat("/home/boot/kernel.elf") != 0)
            fail("stage3 sem boot/kernel.elf");
        g_kernel_size = st_size();
        if (g_kernel_size < 32768) fail("kernel.elf do stage3 pequeno demais");
        if (g_kernel_size > (p1_mib << 20) - (16UL << 20))
            fail("kernel.elf do stage3 nao cabe na P1 com folga");
        putstr("OVSB-INSTALL kernel instalado: ");
        putu64(g_kernel_size);
        putstr(" bytes\n");
    } else {
        mkdir_p("/home/boot");
        mkdir_p("/home/boot/grub");
        copy_kernel();
        write_grub_cfg();
    }
    verify_p1_mounted();
    putstr("OVSB-INSTALL P1 verificada (kernel.elf + grub.cfg OK)\n");
    sys0(162); // sync
    umount_home();

    step("[9/11] P2: /mateus /convidado /etc /var/log");
    mount_home(PART2);
    if (do_stat("/home/boot") == 0) fail("mount pegou a particao errada (P1?)");
    if (g_stage3) {
        int ok = 0;
        for (int tent = 1; tent <= 3 && !ok; tent++) {
            (void)extract_stage3("mateus", "convidado", "etc", "var");
            ok = do_stat("/home/mateus") == 0 &&
                 do_stat("/home/convidado") == 0 &&
                 do_stat("/home/etc") == 0 &&
                 do_stat("/home/var/log") == 0;
        }
        if (!ok)
            fail("esqueleto do stage3 nao extraiu na P2");
    } else {
        mkdir_p("/home/mateus");
        mkdir_p("/home/convidado");
        mkdir_p("/home/etc");
        mkdir_p("/home/var");
        mkdir_p("/home/var/log");
    }
    sys0(162); // sync
    umount_home();

    step("[10/11] verificacao final");
    // MBR (55aa + tipos 0x83 + flag boot na P1 + LBAs).
    pread_exact(g_disk_fd, 0, buf4k, 512);
    if (!(buf4k[510] == 0x55 && buf4k[511] == 0xAA)) fail("verificacao: MBR sem 55aa");
    if (!(buf4k[446 + 4] == 0x83 && buf4k[446] == 0x80)) fail("verificacao: P1 sem tipo 0x83/boot");
    if (!(buf4k[462 + 4] == 0x83)) fail("verificacao: P2 sem tipo 0x83");
    if (rd32(buf4k, 446 + 8) != P1_START_LBA || rd32(buf4k, 446 + 12) != g_p1_sectors)
        fail("verificacao: P1 com LBA/tamanho errado");
    if (rd32(buf4k, 462 + 8) != g_p2_lba || rd32(buf4k, 462 + 12) != g_p2_sectors)
        fail("verificacao: P2 com LBA/tamanho errado");
    // Superblocos crus das duas particoes (magic + rotulo).
    check_sb_label(P1_START_LBA, "OVSB-BOOT");
    check_sb_label(g_p2_lba, "OVSB-DATA");
    // Remonta a P1 (pelo no, §2.8) e confere kernel.elf + grub.cfg.
    mount_home(PART1);
    verify_p1_mounted();
    umount_home();
    // Remonta a P2 e confere os diretorios.
    mount_home(PART2);
    if (do_stat("/home/mateus") != 0) fail("verificacao: sem /home/mateus na P2");
    if (do_stat("/home/convidado") != 0) fail("verificacao: sem /home/convidado na P2");
    if (do_stat("/home/etc") != 0) fail("verificacao: sem /home/etc na P2");
    if (do_stat("/home/var/log") != 0) fail("verificacao: sem /home/var/log na P2");
    umount_home();
    sys3(3, g_disk_fd, 0, 0);

    putstr("OVSB-INSTALL OK — pendrive pronto: P1 OVSB-BOOT (");
    putu64(p1_mib);
    putstr(" MiB) + P2 OVSB-DATA (");
    putu64((g_p2_sectors * 512) >> 20);
    putstr(" MiB). Reinicie e boote pelo pendrive.\n");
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
