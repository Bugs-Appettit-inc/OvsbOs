// /bin/proctest — teste do /proc, /sys e /dev dinamico (Fase 6 item 29).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   read=0, write=1, close=3, getpid=39, getppid=110, getdents64=217,
//   exit_group=231, openat=257, readlinkat=267.
//
// Modo padrao: roda todas as checagens e imprime uma linha por
// checagem ("PROCTEST <nome> PASS" / "PROCTEST FAIL <nome> got=<n>")
// e no fim "PROCTEST PASS n/n" (exit 0) ou "PROCTEST FAIL n/m"
// (exit 1). Modo `proctest dev`: so imprime a presenca do /dev
// ("PROCTEST DEV usbhid=<0|1> usbblk=<0|1>"), p/ o passo de hotplug
// do harness (o no some junto com o hardware, como no devtmpfs).
//
// Checagens: /proc/meminfo (MemTotal 1048576, 0 < MemFree < total),
// cpuinfo (vendor_id + model name), version, uptime > 0, stat,
// mounts (/home ext2), devices, filesystems, interrupts, partitions,
// listagem do /proc (pid 1 + proprio pid, >= 5 processos), stat do
// proprio pid (ppid == getppid), cmdline, maps ([stack]/[heap]),
// readlink exe/cwd, fd/ (0/1/2 + fd/1 -> /dev/pts/N), /sys PCI
// (pelo menos 1 dispositivo virtio 0x1af4), /sys/block/vda (8:0),
// /sys/class/net/eth0 (address), /dev (usbhid + usbblk).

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
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(r10)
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
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(r10), "r"(r8), "r"(r9)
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

// Substring (buf nao precisa ser NUL-terminado; n = tamanho).
static int contains(const char *buf, long n, const char *needle) {
    long nl = 0;
    while (needle[nl]) nl++;
    if (nl == 0) return 1;
    for (long i = 0; i + nl <= n; i++) {
        long j = 0;
        while (j < nl && buf[i + j] == needle[j]) j++;
        if (j == nl) return 1;
    }
    return 0;
}

static long parse_num(const char *p, const char *end) {
    long v = 0;
    while (p < end && *p >= '0' && *p <= '9') { v = v * 10 + (*p - '0'); p++; }
    return v;
}

static int open_read(const char *path) {
    return (int)sys4(257, -100, (long)path, 0, 0);
}

// Le o arquivo inteiro (ate 2047 bytes) p/ buf; devolve o tamanho
// (-1 = nao abriu). O read do /proc gera o conteudo na hora.
static long read_file(const char *path, char *buf, long cap) {
    int fd = open_read(path);
    if (fd < 0) return -1;
    long total = 0;
    while (total < cap) {
        long n = sys3(0, fd, (long)(buf + total), cap - total);
        if (n <= 0) break;
        total += n;
    }
    sys3(3, fd, 0, 0);
    return total;
}

// ms desde o boot (clock_gettime MONOTONIC=1, PIT 1000 Hz).
static long now_ms(void) {
    static long ts[2];
    if (sys3(228, 1, (long)ts, 0) != 0) return -1;
    return ts[0] * 1000 + ts[1] / 1000000;
}

// Escreve o decimal de v em dst; devolve o tamanho.
static int fmt_num(char *dst, long v) {
    char tmp[24];
    int t = 0, i = 0;
    if (v == 0) { dst[0] = '0'; return 1; }
    if (v < 0) { dst[i++] = '-'; v = -v; }
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) dst[i++] = tmp[--t];
    return i;
}

// MemFree (KB) do /proc/meminfo; -1 se nao leu.
static long memfree_kb(void) {
    static char mbuf[2048];
    long n = read_file("/proc/meminfo", mbuf, 2047);
    if (n <= 0) return -1;
    mbuf[n] = 0;
    const char *p = mbuf;
    while (p < mbuf + n) {
        if (contains(p, 8, "MemFree:")) {
            const char *q = p + 8;
            while (q < mbuf + n && (*q == ' ' || *q == '\t')) q++;
            return parse_num(q, mbuf + n);
        }
        p++;
    }
    return -1;
}

static int passed = 0;
static int total_checks = 0;

static void check(const char *name, int ok, long got) {
    total_checks++;
    if (ok) {
        passed++;
        putstr("PROCTEST ");
        putstr(name);
        putstr(" PASS\n");
    } else {
        putstr("PROCTEST FAIL ");
        putstr(name);
        putstr(" got=");
        putnum(got);
        putstr("\n");
    }
}

// Lista um diretorio: chama f(nome, tipo) p/ cada entrada.
// Devolve o numero de entradas (-1 = nao abriu).
static int list_dir(const char *path, void (*f)(const char *, int)) {
    int fd = open_read(path);
    if (fd < 0) return -1;
    static char dbuf[4096];
    long n = sys3(217, fd, (long)dbuf, 4096);
    sys3(3, fd, 0, 0);
    if (n <= 0) return 0;
    int cnt = 0;
    long off = 0;
    while (off + 19 <= n) {
        unsigned short reclen = *(unsigned short *)(dbuf + off + 16);
        if (reclen < 19 || off + reclen > n) break;
        unsigned char dtype = (unsigned char)dbuf[off + 18];
        f(dbuf + off + 19, dtype);
        cnt++;
        off += reclen;
    }
    return cnt;
}

// --- estado global das listagens ---
static int proc_has_1 = 0, proc_has_self = 0, proc_numeric = 0;
static long my_pid = 0;
static int dev_has_usbhid = 0, dev_has_usbblk = 0;
static int pci_virtio = 0;
static char cur_slot[16];

static void proc_entry(const char *name, int type) {
    (void)type;
    if (streq(name, "1")) proc_has_1 = 1;
    if (streq(name, "self")) proc_has_self = 1;
    int num = 1, i = 0;
    if (!name[0]) num = 0;
    while (name[i]) { if (name[i] < '0' || name[i] > '9') num = 0; i++; }
    if (num) proc_numeric++;
}

static void dev_entry(const char *name, int type) {
    (void)type;
    if (streq(name, "usbhid")) dev_has_usbhid = 1;
    if (streq(name, "usbblk")) dev_has_usbblk = 1;
}

static void pci_entry(const char *name, int type) {
    (void)type;
    // "0000:00:DD.F": le o vendor e conta os virtio (0x1af4).
    if (name[0] != '0' || name[1] != '0' || name[2] != '0' || name[3] != '0') return;
    int i = 0;
    while (name[i] && i < 15) { cur_slot[i] = name[i]; i++; }
    cur_slot[i] = 0;
    static char path[64];
    static char vbuf[32];
    int j = 0;
    const char *pre = "/sys/devices/pci0000:00/";
    while (pre[j]) { path[j] = pre[j]; j++; }
    int k = 0;
    while (cur_slot[k]) { path[j++] = cur_slot[k++]; }
    const char *suf = "/vendor";
    k = 0;
    while (suf[k]) { path[j++] = suf[k++]; }
    path[j] = 0;
    long n = read_file(path, vbuf, 31);
    if (n > 0) {
        vbuf[n] = 0;
        if (contains(vbuf, n, "0x1af4")) pci_virtio++;
    }
}

int _start(int argc, char **argv) {
    (void)argc;
    // Modo dev: so a presenca do /dev (p/ o hotplug).
    if (argc > 1 && streq(argv[1], "dev")) {
        list_dir("/dev", dev_entry);
        putstr("PROCTEST DEV usbhid=");
        putnum(dev_has_usbhid);
        putstr(" usbblk=");
        putnum(dev_has_usbblk);
        putstr("\n");
        sys3(231, 0, 0, 0);
        for (;;) {}
    }

    static char buf[2048];
    long n;

    // meminfo: MemTotal 1048576 (1 GiB), 0 < MemFree < MemTotal.
    n = read_file("/proc/meminfo", buf, 2047);
    long total_kb = 0, free_kb = 0;
    if (n > 0) {
        buf[n] = 0;
        const char *p = buf;
        while (p < buf + n) {
            if (contains(p, 9, "MemTotal:")) {
                const char *q = p + 9;
                while (q < buf + n && (*q == ' ' || *q == '\t')) q++;
                total_kb = parse_num(q, buf + n);
                break;
            }
            p++;
        }
        p = buf;
        while (p < buf + n) {
            if (contains(p, 8, "MemFree:")) {
                const char *q = p + 8;
                while (q < buf + n && (*q == ' ' || *q == '\t')) q++;
                free_kb = parse_num(q, buf + n);
                break;
            }
            p++;
        }
    }
    check("meminfo", total_kb == 1048576 && free_kb > 0 && free_kb < total_kb, total_kb);

    // cpuinfo: vendor_id + model name (CPUID de verdade).
    n = read_file("/proc/cpuinfo", buf, 2047);
    check("cpuinfo", n > 0 && contains(buf, n, "vendor_id") && contains(buf, n, "model name"), n);

    // version: prefixo "Linux version".
    n = read_file("/proc/version", buf, 2047);
    check("version", n > 0 && contains(buf, 13, "Linux version"), n);

    // uptime: primeiro campo > 0.
    n = read_file("/proc/uptime", buf, 2047);
    long up = n > 0 ? parse_num(buf, buf + n) : 0;
    check("uptime", up > 0, up);

    // stat: cpu + processes.
    n = read_file("/proc/stat", buf, 2047);
    check("stat", n > 0 && contains(buf, n, "cpu ") && contains(buf, n, "processes "), n);

    // mounts: /proc proc + /home ext2.
    n = read_file("/proc/mounts", buf, 2047);
    check("mounts", n > 0 && contains(buf, n, "/proc proc") && contains(buf, n, "/dev/vda /home ext2"), n);

    // devices: drm 226 + sd 8.
    n = read_file("/proc/devices", buf, 2047);
    check("devices", n > 0 && contains(buf, n, "226 drm") && contains(buf, n, " 8 sd"), n);

    // filesystems: ext2.
    n = read_file("/proc/filesystems", buf, 2047);
    check("filesystems", n > 0 && contains(buf, n, "ext2"), n);

    // interrupts: timer do PIC.
    n = read_file("/proc/interrupts", buf, 2047);
    check("interrupts", n > 0 && contains(buf, n, "timer"), n);

    // partitions: vda.
    n = read_file("/proc/partitions", buf, 2047);
    check("partitions", n > 0 && contains(buf, n, "vda"), n);

    // thermal (Fase 11): /proc/thermal existe e responde. Sem DTS
    // (QEMU) vem "available: no" — tambem e PASS: o arquivo tem que
    // existir e responder nos dois casos; com sensor, traz a leitura.
    n = read_file("/proc/thermal", buf, 2047);
    check("thermal", n > 0 && contains(buf, n, "sensor: DTS") && contains(buf, n, "available: "), n);

    // Listagem do /proc: pid 1 + proprio pid + >= 5 processos.
    my_pid = sys3(39, 0, 0, 0);
    int cnt = list_dir("/proc", proc_entry);
    check("procdir", cnt > 0 && proc_has_1 && proc_has_self && proc_numeric >= 5, proc_numeric);

    // /proc/self/stat: campo 4 (ppid) == getppid().
    n = read_file("/proc/self/stat", buf, 2047);
    long ppid = -1;
    if (n > 0) {
        // Acha o ')' do comm; depois dele: estado ppid ...
        const char *p = buf;
        while (p < buf + n && *p != ')') p++;
        if (p < buf + n) {
            p += 2; // pula ") "
            while (p < buf + n && *p != ' ') p++; // estado
            if (p < buf + n) ppid = parse_num(p + 1, buf + n);
        }
    }
    long my_ppid = sys3(110, 0, 0, 0);
    check("selfstat", ppid == my_ppid, ppid);

    // status: Name = proctest.
    n = read_file("/proc/self/status", buf, 2047);
    check("status", n > 0 && contains(buf, n, "Name:\tproctest"), n);

    // cmdline: contem "proctest".
    n = read_file("/proc/self/cmdline", buf, 2047);
    check("cmdline", n > 0 && contains(buf, n, "proctest"), n);

    // maps: [stack] e [heap]. O [heap] so aparece se o processo
    // usou o brk (no Linux tambem: sem brk, sem [heap]) — cresce
    // o heap de proposito (brk=12) antes de ler.
    {
        long cur = sys3(12, 0, 0, 0);
        if (cur > 0) sys3(12, cur + 4096, 0, 0);
    }
    n = read_file("/proc/self/maps", buf, 2047);
    check("maps", n > 0 && contains(buf, n, "[stack]") && contains(buf, n, "[heap]"), n);

    // readlink exe == /bin/proctest; cwd == /.
    static char link[256];
    long ln = sys6(267, -100, (long)"/proc/self/exe", (long)link, 255, 0, 0);
    if (ln > 0) link[ln] = 0;
    check("exe", ln == 13 && streq(link, "/bin/proctest"), ln);
    ln = sys6(267, -100, (long)"/proc/self/cwd", (long)link, 255, 0, 0);
    if (ln > 0) link[ln] = 0;
    check("cwd", ln == 1 && streq(link, "/"), ln);

    // fd/: contem 0,1,2; fd/1 -> /dev/pts/N. Diagnostico: imprime
    // o que a listagem achou e o readlink por `self` e pelo pid
    // numerico (isola um problema de resolucao do `self`).
    static int fd_has[3];
    fd_has[0] = fd_has[1] = fd_has[2] = 0;
    {
        int fd = open_read("/proc/self/fd");
        if (fd >= 0) {
            static char dbuf[1024];
            long dn = sys3(217, fd, (long)dbuf, 1024);
            sys3(3, fd, 0, 0);
            long off = 0;
            while (off + 19 <= dn) {
                unsigned short reclen = *(unsigned short *)(dbuf + off + 16);
                if (reclen < 19 || off + reclen > dn) break;
                const char *nm = dbuf + off + 19;
                if (streq(nm, "0")) fd_has[0] = 1;
                if (streq(nm, "1")) fd_has[1] = 1;
                if (streq(nm, "2")) fd_has[2] = 1;
                off += reclen;
            }
        }
    }
    putstr("PROCTEST fdlist has=");
    putnum(fd_has[0] + fd_has[1] * 2 + fd_has[2] * 4);
    putstr("\n");
    ln = sys6(267, -100, (long)"/proc/self/fd/1", (long)link, 255, 0, 0);
    putstr("PROCTEST fdlink self ln=");
    putnum(ln);
    if (ln > 0) { link[ln] = 0; putstr(" target="); putstr(link); }
    putstr("\n");
    // Mesmo readlink pelo pid numerico.
    static char numpath[32];
    {
        const char *pre = "/proc/";
        int j = 0;
        while (pre[j]) { numpath[j] = pre[j]; j++; }
        // pid em decimal.
        char tmp[20];
        int t = 0;
        long v = my_pid;
        if (v == 0) tmp[t++] = '0';
        while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
        while (t > 0) numpath[j++] = tmp[--t];
        const char *suf = "/fd/1";
        int k = 0;
        while (suf[k]) { numpath[j++] = suf[k++]; }
        numpath[j] = 0;
    }
    long ln2 = sys6(267, -100, (long)numpath, (long)link, 255, 0, 0);
    putstr("PROCTEST fdlink pid ln=");
    putnum(ln2);
    if (ln2 > 0) { link[ln2] = 0; putstr(" target="); putstr(link); }
    putstr("\n");
    // Passa se um dos dois readlinks apontar p/ /dev/pts/N.
    long best = ln > 0 ? ln : ln2;
    if (ln2 > 0) { ln = ln2; }
    int fd1_pts = best > 9 && contains(link, 9, "/dev/pts/");
    check("fd", fd_has[0] && fd_has[1] && fd_has[2] && fd1_pts, ln);

    // /sys PCI: pelo menos 1 virtio (0x1af4) na arvore.
    list_dir("/sys/devices/pci0000:00", pci_entry);
    check("syspci", pci_virtio >= 1, pci_virtio);

    // /sys/block/vda/dev == "8:0".
    n = read_file("/sys/block/vda/dev", buf, 2047);
    check("sysblock", n >= 3 && contains(buf, 3, "8:0"), n);

    // /sys/class/net/eth0/address: MAC com ':'.
    n = read_file("/sys/class/net/eth0/address", buf, 2047);
    check("sysnet", n > 0 && contains(buf, n, ":"), n);

    // /dev: usbhid + usbblk presentes.
    list_dir("/dev", dev_entry);
    check("dev", dev_has_usbhid && dev_has_usbblk, dev_has_usbhid * 2 + dev_has_usbblk);

    // sched_mlfq (PR #86 do TipOS): tarefa interativa (rajadas
    // curtas + sched_yield) contra um hog de CPU puro.
    // - solo: N rajadas sem hog -> tA (ms).
    // - com hog: fork de um hog puro + N rajadas -> tB (ms).
    // Round-robin: cada rajada espera o quantum do hog (10 ms) ->
    // tB >> tA (razao ~dezenas). MLFQ: o hog afunda p/ o nivel 2
    // e a tarefa interativa (nivel 0) e escolhida primeiro a cada
    // decisao -> tB ~= tA (razao ~1-3x). PASS se tB < 5*tA.
    // Os numeros vao p/ a tela e p/ /home/sched-mlfq.txt (leitura
    // exata no host via debugfs).
    {
        long tA = -1, tB = -1;
        long t0 = now_ms();
        for (int i = 0; i < 200; i++) {
            volatile unsigned long x = 0;
            for (long j = 0; j < 2000; j++) x += (unsigned long)j * 3 + 1;
            (void)x;
            sys3(24, 0, 0, 0); // sched_yield
        }
        tA = now_ms() - t0;
        long hog = sys3(57, 0, 0, 0); // fork
        if (hog == 0) {
            volatile unsigned long x = 0;
            for (;;) x += 1; // hog puro: sem syscalls, nunca cede
        } else if (hog > 0) {
            t0 = now_ms();
            for (int i = 0; i < 200; i++) {
                volatile unsigned long x = 0;
                for (long j = 0; j < 2000; j++) x += (unsigned long)j * 3 + 1;
                (void)x;
                sys3(24, 0, 0, 0); // sched_yield
            }
            tB = now_ms() - t0;
            sys3(62, hog, 9, 0); // kill SIGKILL
            static long st;
            sys4(61, hog, (long)&st, 0, 0); // wait4
        }
        long ratio = (tA > 0 && tB >= 0) ? (tB * 100 / tA) : -1;
        putstr("PROCTEST sched_mlfq solo=");
        putnum(tA);
        putstr("ms hog=");
        putnum(tB);
        putstr("ms ratio=");
        putnum(ratio);
        putstr("\n");
        // Grava o arquivo (O_WRONLY|O_CREAT|O_TRUNC=0x241, 0644).
        int fd = (int)sys4(257, -100, (long)"/home/sched-mlfq.txt", 0x241, 420);
        if (fd >= 0) {
            static char out[96];
            int o = 0;
            const char *p1 = "solo_ms=";
            while (*p1) out[o++] = *p1++;
            o += fmt_num(out + o, tA);
            const char *p2 = " hog_ms=";
            while (*p2) out[o++] = *p2++;
            o += fmt_num(out + o, tB);
            const char *p3 = " ratio_x100=";
            while (*p3) out[o++] = *p3++;
            o += fmt_num(out + o, ratio);
            out[o++] = '\n';
            sys3(1, fd, (long)out, o);
            sys3(3, fd, 0, 0);
        }
        check("sched_mlfq", tA > 0 && tB > 0 && tB < 5 * tA, ratio);
    }

    // arena_big (arena escalavel): um processo tem que alocar bem
    // mais de 100 MB (JVM/HotSpot e GCC/Clang precisam disso — com a
    // arena fixa de 48 MB o mmap devolve ENOMEM). PASS se o mmap de
    // 128 MB funcionar, todas as paginas tocarem e lerem de volta, e
    // o munmap devolver os frames (MemFree volta). 256 MB e stretch
    // (so registrado, nao e gate). Os numeros vao p/ /home/arena-big.txt.
    {
        long free0 = memfree_kb();
        // Processo pequeno: 4 KB tem que funcionar e custar ~nada.
        long small = sys6(9, 0, 4096, 3, 0x22, -1, 0);
        long small_ok = (small > 0);
        if (small_ok) *(volatile char *)small = 0x5A;
        long free1 = memfree_kb();
        // 128 MB: o gate. ENOMEM (-12) aqui = arena travada em 48 MB.
        long big = sys6(9, 0, 128L * 1024 * 1024, 3, 0x22, -1, 0);
        long big_ok = (big > 0);
        long touched = 0, verify_ok = 0;
        if (big_ok) {
            volatile char *p = (volatile char *)big;
            long npages = (128L * 1024 * 1024) / 4096;
            for (long i = 0; i < npages; i++) { p[i * 4096] = (char)0xA5; touched++; }
            verify_ok = (p[0] == (char)0xA5) && (p[(npages / 2) * 4096] == (char)0xA5) && (p[(npages - 1) * 4096] == (char)0xA5);
        }
        long free2 = memfree_kb();
        if (big_ok) sys3(11, big, 128L * 1024 * 1024, 0);
        long free3 = memfree_kb();
        if (small_ok) sys3(11, small, 4096, 0);
        // Stretch 256 MB (informativo, nao e gate).
        long big2 = sys6(9, 0, 256L * 1024 * 1024, 3, 0x22, -1, 0);
        long ok256 = (big2 > 0);
        if (ok256) {
            volatile char *p = (volatile char *)big2;
            long npages = (256L * 1024 * 1024) / 4096;
            for (long i = 0; i < npages; i++) p[i * 4096] = (char)0xA5;
            if (p[0] != (char)0xA5 || p[(npages - 1) * 4096] != (char)0xA5) ok256 = 0;
            sys3(11, big2, 256L * 1024 * 1024, 0);
        }
        putstr("PROCTEST arena_big big128=");
        putnum(big_ok);
        putstr(" touched=");
        putnum(touched);
        putstr(" verify=");
        putnum(verify_ok);
        putstr(" ok256=");
        putnum(ok256);
        putstr(" free0=");
        putnum(free0);
        putstr(" free1=");
        putnum(free1);
        putstr(" free2=");
        putnum(free2);
        putstr(" free3=");
        putnum(free3);
        putstr("\n");
        int fd = (int)sys4(257, -100, (long)"/home/arena-big.txt", 0x241, 420);
        if (fd >= 0) {
            static char out[192];
            int o = 0;
            const char *w = "big128=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, big_ok);
            w = " touched=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, touched);
            w = " verify=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, verify_ok);
            w = " ok256=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, ok256);
            w = " free0=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, free0);
            w = " free1=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, free1);
            w = " free2=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, free2);
            w = " free3=";
            while (*w) out[o++] = *w++;
            o += fmt_num(out + o, free3);
            out[o++] = '\n';
            sys3(1, fd, (long)out, o);
            sys3(3, fd, 0, 0);
        }
        // Gate: 128 MB alocado+tocado+verificado, e os frames
        // voltaram apos o munmap (free3 perto de free1, tolerancia
        // 8 MB — o resto do desktop aloca entre as leituras).
        long recovered = (free3 >= 0 && free1 >= 0 && free3 > free1 - 8192);
        check("arena_big", big_ok && touched == 32768 && verify_ok && recovered, big);
    }

    putstr("PROCTEST ");
    if (passed == total_checks) {
        putstr("PASS ");
        putnum(passed);
        putstr("/");
        putnum(total_checks);
        putstr("\n");
        sys3(231, 0, 0, 0);
    } else {
        putstr("FAIL ");
        putnum(passed);
        putstr("/");
        putnum(total_checks);
        putstr("\n");
        sys3(231, 1, 0, 0);
    }
    for (;;) {}
}
