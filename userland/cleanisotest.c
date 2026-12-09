// /bin/cleanisotest — verifica se a ISO tem (dev) ou nao tem (limpa)
// os programas de teste em /bin (Fase 9 item 36).
//
// Uso:
//   cleanisotest          auto-detecta: se /bin/toolstest existe, espera
//                         o conjunto dev; senao, espera o conjunto limpo.
//   cleanisotest dev      exige que TODOS os programas de teste existam
//   cleanisotest clean    exige que NENHUM programa de teste exista
//   cleanisotest install  copia /bin/cleanisotest p/ /home/cleanisotest
//                         (o disco ext2 sobrevive ao reboot: o harness
//                         boota a ISO limpa e roda o mesmo teste de la)
//
// Em todos os modos de verificacao, tambem exige que os programas do
// sistema existam. Escreve o veredito em /home/cleaniso-result.txt
// (o harness le no host via debugfs) e imprime CLEANISO-OK ou
// CLEANISO-FAIL no stdout. Saida 0 = OK, 1 = FAIL.
//
// A lista DEV_ONLY abaixo tem que ser IGUAL a lista de entradas com
// #[cfg(feature = "dev-tests")] em kernel/src/kernel/initramfs.rs
// (mais a man page do toolstest). ELF estatico, -nostdlib, syscalls
// Linux (mesmo molde do stattest.c / toolstest.c).

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    long r;
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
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

static int streq(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

// 1 se o caminho existe (abre p/ leitura), 0 se nao.
static int exists(const char *path) {
    long fd = sys6(257, -100, (long)path, 0, 0, 0, 0); // openat O_RDONLY
    if (fd < 0) return 0;
    sys3(3, fd, 0, 0); // close
    return 1;
}

// Programas de teste: so entram no initramfs com a feature
// dev-tests (item 36). A man page do toolstest tambem e dev-only.
static const char *DEV_ONLY[] = {
    "/bin/hello", "/bin/linux-hello", "/bin/linux-tls-test",
    "/bin/epoll-test", "/bin/drm-test",
    "/bin/addrtest", "/bin/printargv", "/bin/forktest",
    "/bin/exectest", "/bin/stattest", "/bin/segvtest", "/bin/hog",
    "/bin/memstress", "/bin/dup2test", "/bin/jobctl", "/bin/musljob",
    "/bin/blktest", "/bin/ext2test", "/bin/tmpfstest",
    "/bin/nettest", "/bin/dnstest", "/bin/sndtest", "/bin/usbtest",
    "/bin/proctest",
    "/bin/inittest", "/bin/splashtest", "/bin/killtest", "/bin/egl-test",
    "/bin/phdr-test", "/bin/xinfo", "/bin/socktest", "/bin/ptytest",
    "/bin/logintest", "/bin/sectest", "/bin/sectest-suid",
    "/bin/fonttest", "/bin/displaytest", "/bin/fbowner",
    "/bin/multitest", "/bin/dbustest",
    "/bin/pkgtest", "/bin/audiotest", "/bin/appstest",
    "/bin/toolstest",
    "/bin/hello-pie", "/bin/poptest", "/bin/pipetest",
    "/bin/dynhello", "/bin/dyntest", "/bin/linuxtest",
    "/bin/xevtest", "/bin/xkeypty", "/bin/ximtest", "/bin/ptyio",
    "/bin/sptest", "/bin/spdiag3", "/bin/spdiag2",
    "/bin/evtest", "/bin/tmuxdiag",
    "/bin/cleanisotest",
    "/usr/share/man/man1/toolstest.1",
};

// Programas do sistema: tem que existir nas duas ISOs. Amostra
// representativa (shell, boot, login, X, desktop, apps, ferramentas).
static const char *KEEP[] = {
    "/bin/shell", "/bin/init", "/bin/xstart", "/bin/busybox",
    "/bin/sh", "/bin/st", "/bin/fvwm", "/bin/xfocus",
    "/bin/mkfs.ext2",
    "/bin/login", "/bin/getty", "/bin/su", "/bin/sudo", "/bin/passwd",
    "/bin/xdm", "/bin/xrdb", "/bin/xdm-server", "/bin/xsession",
    "/bin/who",
    "/bin/dbus-daemon", "/bin/dbus-send", "/bin/settingsd",
    "/bin/notifyd", "/bin/lockd",
    "/bin/audiod", "/bin/curl", "/bin/pkg", "/bin/mixer",
    "/bin/x11", "/bin/Xfbdev", "/bin/xkbcomp",
    "/bin/gb", "/bin/gbx", "/bin/fm", "/bin/imgview", "/bin/web",
    "/bin/vidplay", "/bin/wavplay", "/bin/wallpaper", "/bin/xwallpaper",
    "/bin/coreutils", "/bin/bash", "/bin/nano", "/bin/git",
    "/bin/tmux", "/bin/man",
    "/bin/wm", "/bin/term",
};

#define N_DEV (sizeof(DEV_ONLY) / sizeof(DEV_ONLY[0]))
#define N_KEEP (sizeof(KEEP) / sizeof(KEEP[0]))

static long logfd = -1;

static void logstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    if (logfd >= 0) sys3(1, logfd, (long)s, (long)n);
}

static void lognum(long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { logstr("0"); return; }
    if (v < 0) { logstr("-"); v = -v; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    logstr(buf);
}

// Conta as entradas de /bin via getdents64 paginado (so informativo:
// o veredito vem das checagens por nome).
static long count_bin(void) {
    static unsigned char dents[4096];
    long fd = sys6(257, -100, (long)"/bin", 0, 0, 0, 0); // openat
    if (fd < 0) return -1;
    long total = 0;
    for (;;) {
        long n = sys3(217, fd, (long)dents, 4096); // getdents64
        if (n <= 0) break;
        long off = 0;
        while (off + 19 <= n) {
            unsigned short reclen = *(unsigned short *)(dents + off + 16);
            if (reclen < 19) break;
            total++;
            off += reclen;
        }
        if (n < 4096) break;
    }
    sys3(3, fd, 0, 0);
    return total;
}

static int do_install(void) {
    static unsigned char buf[4096];
    long src = sys6(257, -100, (long)"/bin/cleanisotest", 0, 0, 0, 0);
    if (src < 0) {
        putstr("CLEANISO-FAIL install: sem /bin/cleanisotest\n");
        return 1;
    }
    // O_WRONLY|O_CREAT|O_TRUNC = 01|0100|01000, modo 0755.
    long dst = sys6(257, -100, (long)"/home/cleanisotest", 0x241, 0755, 0, 0);
    if (dst < 0) {
        putstr("CLEANISO-FAIL install: nao criou /home/cleanisotest\n");
        sys3(3, src, 0, 0);
        return 1;
    }
    long n;
    while ((n = sys3(0, src, (long)buf, 4096)) > 0) { // read
        long off = 0;
        while (off < n) {
            long w = sys3(1, dst, (long)(buf + off), n - off); // write
            if (w <= 0) {
                putstr("CLEANISO-FAIL install: write\n");
                sys3(3, src, 0, 0);
                sys3(3, dst, 0, 0);
                return 1;
            }
            off += w;
        }
    }
    sys3(3, src, 0, 0);
    sys3(3, dst, 0, 0);
    sys3(162, 0, 0, 0); // sync
    putstr("CLEANISO-INSTALL-OK /home/cleanisotest\n");
    return 0;
}

int main(int argc, char **argv) {
    // install nao verifica nada: so copia p/ /home.
    if (argc > 1 && streq(argv[1], "install")) return do_install();

    int mode; // 1 = dev (testes presentes), 0 = clean (ausentes)
    const char *mode_name;
    if (argc > 1 && streq(argv[1], "dev")) {
        mode = 1; mode_name = "dev";
    } else if (argc > 1 && streq(argv[1], "clean")) {
        mode = 0; mode_name = "clean";
    } else {
        // Auto: se o toolstest existe, e a ISO dev.
        mode = exists("/bin/toolstest");
        mode_name = mode ? "dev(auto)" : "clean(auto)";
    }

    // O_WRONLY|O_CREAT|O_TRUNC = 01|0100|01000, modo 0644.
    logfd = sys6(257, -100, (long)"/home/cleaniso-result.txt", 0x241, 0644, 0, 0);

    int fail = 0;
    unsigned i;
    putstr("cleanisotest: modo ");
    putstr(mode_name);
    putstr("\n");
    logstr("modo ");
    logstr(mode_name);
    logstr("\n");

    for (i = 0; i < N_DEV; i++) {
        int e = exists(DEV_ONLY[i]);
        if (mode) {
            if (!e) {
                fail = 1;
                putstr("CLEANISO-FAIL dev: falta ");
                putstr(DEV_ONLY[i]);
                putstr("\n");
                logstr("FAIL dev falta ");
                logstr(DEV_ONLY[i]);
                logstr("\n");
            }
        } else {
            if (e) {
                fail = 1;
                putstr("CLEANISO-FAIL clean: presente ");
                putstr(DEV_ONLY[i]);
                putstr("\n");
                logstr("FAIL clean presente ");
                logstr(DEV_ONLY[i]);
                logstr("\n");
            }
        }
    }
    for (i = 0; i < N_KEEP; i++) {
        if (!exists(KEEP[i])) {
            fail = 1;
            putstr("CLEANISO-FAIL keep: falta ");
            putstr(KEEP[i]);
            putstr("\n");
            logstr("FAIL keep falta ");
            logstr(KEEP[i]);
            logstr("\n");
        }
    }

    long nbin = count_bin();
    putstr("cleanisotest: /bin tem ");
    putnum(nbin);
    putstr(" entradas\n");
    logstr("/bin entradas ");
    lognum(nbin);
    logstr("\n");

    if (fail) {
        putstr("CLEANISO-FAIL ");
        putstr(mode_name);
        putstr("\n");
        logstr("CLEANISO-FAIL ");
        logstr(mode_name);
        logstr("\n");
    } else {
        putstr("CLEANISO-OK ");
        putstr(mode_name);
        putstr("\n");
        logstr("CLEANISO-OK ");
        logstr(mode_name);
        logstr("\n");
    }
    if (logfd >= 0) sys3(3, logfd, 0, 0);
    logfd = -1;
    sys3(162, 0, 0, 0); // sync (o harness le o arquivo no host)
    return fail ? 1 : 0;
}

// Entry: a stack inicial tem argc em (%rsp) e argv em rsp+8
// (layout Linux padrao, montado pelo carregador ELF do kernel).
// Chama main(argc, argv) e sai com o codigo de retorno.
__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov (%%rsp), %%rdi\n\t"
        "lea 8(%%rsp), %%rsi\n\t"
        "call main\n\t"
        "mov %%rax, %%rdi\n\t"
        "mov $231, %%rax\n\t"
        "syscall\n\t"
        "1: hlt\n\t"
        "jmp 1b\n\t"
        :
        :
        : "memory"
    );
}
