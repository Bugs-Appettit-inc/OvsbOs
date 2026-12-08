// OvsbOS ORRA - /bin/sectest (Fase 8 item 34).
//
// Teste headless de seguranca: capabilities (capget/capset,
// bounding set, keepcaps, setuid), namespaces UTS (unshare/clone)
// e de montagem (/home por namespace), seccomp strict e filter
// (cBPF, ERRNO/KILL, sobrevivencia ao execve). Escreve o resultado
// em /tmp/sectest-result.txt e /home/sectest-result.txt (o segundo
// so se o /home estiver montado — o harness le pelo debugfs).
//
// Saida: "SECTEST PASS n/n" ou "SECTEST FAIL: <lista>".
// Saida de cada check: "SECTEST <nome>: PASS|FAIL|SKIP <detalhe>".
//
// Modos auxiliares (p/ os filhos que fazem execve):
//   sectest --check-euid <arquivo>: escreve euid + CapEff/CapPrm.
//   sectest --check-getpid-blocked <arquivo>: escreve "blocked" se
//     o getpid() voltar EPERM (filtro seccomp ativo), "ok" senao.
//
// Base 0x36A00000 (livre: who 0x36800000). O /bin/sectest-suid e o
// mesmo binario com modo 04755 (ver initramfs_file_mode) — p/ o
// teste no_new_privs x setuid.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <signal.h>
#include <sys/mount.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/types.h>
#include <sys/utsname.h>
#include <sys/wait.h>

// Numeros Linux x86-64 (unistd_64.h) — definidos aqui p/ nao
// depender dos headers do musl terem o wrapper.
#define N_GETPID 39
#define N_EXIT 60
#define N_CAPGET 125
#define N_CAPSET 126
#define N_SETTIMEOFDAY 164
#define N_SETHOSTNAME 170
#define N_SETDOMAINNAME 171
#define N_UNSHARE 272
#define N_SETNS 308
#define N_SECCOMP 317
#define N_OPENAT 257

#define CAP_FULL 0x1ffffffffffULL
#define CAP_SYS_ADMIN 21
#define CAP_KILL 5
#define CAP_SETPCAP 8
#define CAP_SYS_TIME 25

#define PR_CAPBSET_READ 23
#define PR_CAPBSET_DROP 24

#define SECCOMP_SET_MODE_STRICT 0
#define SECCOMP_SET_MODE_FILTER 1

struct cap_hdr {
    unsigned int version;
    int pid;
};
struct cap_data {
    unsigned int eff, prm, inh;
};

struct sf {
    unsigned short code;
    unsigned char jt, jf;
    unsigned int k;
};
struct sfprog {
    unsigned short len;
    struct sf *filter;
};

// cBPF: LD=0x00 LDX=0x01 JMP=0x05 RET=0x06 W=0x00 ABS=0x20 IMM=0x00
// K=0x00 JEQ=0x10.
#define BPF_LD_W_ABS 0x20
#define BPF_JMP_JEQ_K 0x15
#define BPF_RET_K 0x06
#define SECCOMP_RET_ALLOW 0x7fff0000U
#define SECCOMP_RET_KILL_PROCESS 0x80000000U
#define SECCOMP_RET_ERRNO 0x00050000U

static int total = 0, passed = 0, skipped = 0;
static char fails[512] = {0};

static void check(const char *name, int result, const char *detail) {
    total++;
    const char *tag = result == 1 ? "PASS" : (result == -1 ? "SKIP" : "FAIL");
    printf("SECTEST %s: %s %s\n", name, tag, detail ? detail : "");
    fflush(stdout);
    if (result == 1) {
        passed++;
    } else if (result == -1) {
        skipped++;
    } else {
        if (fails[0]) {
            strncat(fails, ",", sizeof(fails) - strlen(fails) - 1);
        }
        strncat(fails, name, sizeof(fails) - strlen(fails) - 1);
    }
}

static void write_result(void) {
    char buf[1024];
    snprintf(buf, sizeof(buf), "SECTEST %s %d/%d (skipped %d) fails=%s\n",
             fails[0] ? "FAIL" : "PASS", passed, total, skipped,
             fails[0] ? fails : "-");
    FILE *f = fopen("/tmp/sectest-result.txt", "w");
    if (f) {
        fputs(buf, f);
        fclose(f);
    }
    f = fopen("/home/sectest-result.txt", "w");
    if (f) {
        fputs(buf, f);
        fclose(f);
    }
    printf("%s", buf);
    fflush(stdout);
}

// capget do processo atual (0) ou de `pid`. Devolve 0 ou -1.
static int capget_pid(int pid, unsigned long long *eff,
                      unsigned long long *prm, unsigned long long *inh) {
    struct cap_hdr h = {0x20080522, pid};
    struct cap_data d[2];
    memset(d, 0, sizeof(d));
    if (syscall(N_CAPGET, &h, d) != 0) {
        return -1;
    }
    *eff = (unsigned long long)d[0].eff |
           ((unsigned long long)d[1].eff << 32);
    *prm = (unsigned long long)d[0].prm |
           ((unsigned long long)d[1].prm << 32);
    *inh = (unsigned long long)d[0].inh |
           ((unsigned long long)d[1].inh << 32);
    return 0;
}

// capset do processo atual (0). Devolve 0 ou -1.
static int capset_self(unsigned long long eff, unsigned long long prm,
                       unsigned long long inh) {
    struct cap_hdr h = {0x20080522, 0};
    struct cap_data d[2];
    d[0].eff = (unsigned int)eff;
    d[0].prm = (unsigned int)prm;
    d[0].inh = (unsigned int)inh;
    d[1].eff = (unsigned int)(eff >> 32);
    d[1].prm = (unsigned int)(prm >> 32);
    d[1].inh = (unsigned int)(inh >> 32);
    return syscall(N_CAPSET, &h, d);
}

// Espera o filho `pid`; devolve 1 se saiu com codigo 0.
static int wait_ok(pid_t pid) {
    int st = 0;
    if (waitpid(pid, &st, 0) < 0) {
        return 0;
    }
    return WIFEXITED(st) && WEXITSTATUS(st) == 0;
}

// Espera o filho; devolve 1 se morreu com o sinal `sig`.
static int wait_sig(pid_t pid, int sig) {
    int st = 0;
    if (waitpid(pid, &st, 0) < 0) {
        return 0;
    }
    return WIFSIGNALED(st) && WTERMSIG(st) == sig;
}

// Le um arquivo inteiro (ate 4095 bytes) p/ `buf`. Devolve 1 ou 0.
static int read_file(const char *path, char *buf, size_t bufsz) {
    FILE *f = fopen(path, "r");
    if (!f) {
        return 0;
    }
    size_t n = fread(buf, 1, bufsz - 1, f);
    buf[n] = 0;
    fclose(f);
    return 1;
}

// --- Filtros seccomp ---

// Bloqueia getpid (EPERM) e openat (EACCES), permite o resto.
// Saltos (pc += 1 + jt/jf): insn 1: getpid -> 4, senao -> 2;
// insn 2: openat -> 5, senao -> 3.
static struct sf filter_errno[] = {
    {BPF_LD_W_ABS, 0, 0, 0},                    // A = nr
    {BPF_JMP_JEQ_K, 2, 0, N_GETPID},            // nr==getpid? -> 4
    {BPF_JMP_JEQ_K, 2, 0, N_OPENAT},            // nr==openat? -> 5
    {BPF_RET_K, 0, 0, SECCOMP_RET_ALLOW},        // 3: allow
    {BPF_RET_K, 0, 0, SECCOMP_RET_ERRNO | 1},    // 4: EPERM (getpid)
    {BPF_RET_K, 0, 0, SECCOMP_RET_ERRNO | 13},   // 5: EACCES (openat)
};

// Mata o processo no getpid, permite o resto.
static struct sf filter_kill[] = {
    {BPF_LD_W_ABS, 0, 0, 0},
    {BPF_JMP_JEQ_K, 1, 0, N_GETPID},
    {BPF_RET_K, 0, 0, SECCOMP_RET_ALLOW},
    {BPF_RET_K, 0, 0, SECCOMP_RET_KILL_PROCESS},
};

// Permite tudo (p/ o teste NNP x EACCES).
static struct sf filter_allow[] = {
    {BPF_RET_K, 0, 0, SECCOMP_RET_ALLOW},
};

static int install_filter(struct sf *prog, int len) {
    struct sfprog fp = {(unsigned short)len, prog};
    return syscall(N_SECCOMP, SECCOMP_SET_MODE_FILTER, 0, &fp);
}

// --- Modos auxiliares ---

static int mode_check_euid(const char *path) {
    unsigned long long eff = 0, prm = 0, inh = 0;
    capget_pid(0, &eff, &prm, &inh);
    FILE *f = fopen(path, "w");
    if (!f) {
        return 1;
    }
    fprintf(f, "euid=%d cap_eff=%llx cap_prm=%llx\n",
            geteuid(), eff, prm);
    fclose(f);
    return 0;
}

static int mode_check_getpid_blocked(const char *path) {
    FILE *f = fopen(path, "w");
    if (!f) {
        return 1;
    }
    errno = 0;
    long r = syscall(N_GETPID);
    fprintf(f, "%s\n", (r == -1 && errno == EPERM) ? "blocked" : "ok");
    fclose(f);
    return 0;
}

// --- Filhos (cada check destrutivo roda num fork) ---

// 3. Larga CAP_SYS_ADMIN do efetivo+permitido, sethostname tem
// que dar EPERM; com CAP_SETPCAP, readmite e sethostname volta.
static void child_capset_readmit(void) {
    unsigned long long eff, prm, inh;
    if (capget_pid(0, &eff, &prm, &inh) != 0) {
        _exit(1);
    }
    unsigned long long noadmin = CAP_FULL & ~(1ULL << CAP_SYS_ADMIN);
    if (capset_self(noadmin, noadmin, 0) != 0) {
        _exit(2);
    }
    errno = 0;
    if (syscall(N_SETHOSTNAME, "x", 1) == 0 || errno != EPERM) {
        _exit(3);
    }
    if (capset_self(CAP_FULL, CAP_FULL, 0) != 0) {
        _exit(4);
    }
    if (syscall(N_SETHOSTNAME, "ovsbos", 6) != 0) {
        _exit(5);
    }
    _exit(0);
}

// 4. Bounding set: larga CAP_SYS_ADMIN do limitante e do
// efetivo+permitido; readmitir no permitido tem que dar EPERM e
// sethostname tambem.
static void child_capbset_drop(void) {
    if (prctl(PR_CAPBSET_DROP, CAP_SYS_ADMIN, 0, 0, 0) != 0) {
        _exit(1);
    }
    if (prctl(PR_CAPBSET_READ, CAP_SYS_ADMIN, 0, 0, 0) != 0) {
        _exit(2);
    }
    unsigned long long noadmin = CAP_FULL & ~(1ULL << CAP_SYS_ADMIN);
    if (capset_self(noadmin, noadmin, 0) != 0) {
        _exit(3);
    }
    if (capset_self(CAP_FULL, CAP_FULL, 0) == 0) {
        _exit(4);
    }
    errno = 0;
    if (syscall(N_SETHOSTNAME, "x", 1) == 0 || errno != EPERM) {
        _exit(5);
    }
    _exit(0);
}

// 5. UTS via unshare: hostname novo so no filho.
static void child_uts_unshare(int wfd) {
    if (unshare(CLONE_NEWUTS) != 0) {
        _exit(1);
    }
    if (syscall(N_SETHOSTNAME, "jaula", 5) != 0) {
        _exit(2);
    }
    if (syscall(N_SETDOMAINNAME, "jaula.lan", 9) != 0) {
        _exit(3);
    }
    struct utsname u;
    if (uname(&u) != 0) {
        _exit(4);
    }
    if (strcmp(u.nodename, "jaula") != 0 ||
        strcmp(u.domainname, "jaula.lan") != 0) {
        _exit(5);
    }
    if (write(wfd, "jaula", 5) != 5) {
        _exit(6);
    }
    _exit(0);
}

// 6. UTS via clone(CLONE_NEWUTS).
static int child_uts_clone_fn(void *arg) {
    (void)arg;
    if (syscall(N_SETHOSTNAME, "clone-jaula", 11) != 0) {
        return 1;
    }
    struct utsname u;
    if (uname(&u) != 0) {
        return 2;
    }
    return strcmp(u.nodename, "clone-jaula") == 0 ? 0 : 3;
}

// 7. Mount ns: desmonta /home no filho (o pai continua vendo),
// remonta, e sai. O pai verifica o /home dele depois.
static void child_mount_ns(void) {
    if (unshare(CLONE_NEWNS) != 0) {
        _exit(1);
    }
    if (umount2("/home", 0) != 0) {
        _exit(2);
    }
    errno = 0;
    if (access("/home/.sectest-mount-probe", F_OK) == 0 ||
        errno != ENOENT) {
        _exit(3);
    }
    if (mount("/dev/vda", "/home", "ext2", 0, NULL) != 0) {
        _exit(4);
    }
    if (access("/home/.sectest-mount-probe", F_OK) != 0) {
        _exit(5);
    }
    _exit(0);
}

// 8. CAP_KILL com keepcaps: uid 1000 + so CAP_KILL no permitido
// consegue kill(1, 0); sem o efetivo, EPERM.
static void child_kill_cap(void) {
    if (prctl(PR_SET_KEEPCAPS, 1, 0, 0, 0) != 0) {
        _exit(1);
    }
    if (capset_self(0, 1ULL << CAP_KILL, 0) != 0) {
        _exit(2);
    }
    if (setuid(1000) != 0) {
        _exit(3);
    }
    if (geteuid() != 1000) {
        _exit(4);
    }
    unsigned long long eff, prm, inh;
    if (capget_pid(0, &eff, &prm, &inh) != 0) {
        _exit(5);
    }
    if (eff != 0 || prm != (1ULL << CAP_KILL)) {
        _exit(6);
    }
    errno = 0;
    if (kill(1, 0) == 0 || errno != EPERM) {
        _exit(7);
    }
    errno = 0;
    if (syscall(N_SETTIMEOFDAY, 0, 0) == 0 || errno != EPERM) {
        _exit(8);
    }
    if (capset_self(1ULL << CAP_KILL, 1ULL << CAP_KILL, 0) != 0) {
        _exit(9);
    }
    if (kill(1, 0) != 0) {
        _exit(10);
    }
    _exit(0);
}

// 9a/9b. no_new_privs x setuid: exec do /bin/sectest-suid com e
// sem NNP; o modo --check-euid escreve o resultado no arquivo.
static void child_nnp_exec(int use_nnp, const char *outfile) {
    if (setuid(1000) != 0) {
        _exit(1);
    }
    if (use_nnp && prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0) {
        _exit(2);
    }
    execl("/bin/sectest-suid", "sectest-suid", "--check-euid",
          outfile, NULL);
    _exit(3);
}

// 10. Seccomp strict: write ok, getpid mata com SIGKILL.
static void child_seccomp_strict(void) {
    if (prctl(PR_GET_SECCOMP, 0, 0, 0, 0) != 0) {
        _exit(1);
    }
    if (syscall(N_SECCOMP, SECCOMP_SET_MODE_STRICT, 0, NULL) != 0) {
        _exit(2);
    }
    if (write(1, "", 0) != 0) {
        _exit(3);
    }
    syscall(N_GETPID); // tem que matar (SIGKILL)
    syscall(N_EXIT, 42); // se voltou, o strict falhou
    _exit(43);
}

// 11. Seccomp filter ERRNO: getpid EPERM, openat EACCES, resto ok.
static void child_seccomp_filter_errno(void) {
    if (install_filter(filter_errno, 6) != 0) {
        _exit(1);
    }
    if (prctl(PR_GET_SECCOMP, 0, 0, 0, 0) != 2) {
        _exit(2);
    }
    errno = 0;
    if (syscall(N_GETPID) != -1 || errno != EPERM) {
        _exit(3);
    }
    errno = 0;
    if (syscall(N_OPENAT, AT_FDCWD, "/etc/passwd", O_RDONLY) != -1 ||
        errno != EACCES) {
        _exit(4);
    }
    if (write(1, "", 0) != 0) {
        _exit(5);
    }
    if (getuid() != 0) {
        _exit(6);
    }
    _exit(0);
}

// 12. Seccomp filter KILL: getpid mata com SIGKILL.
static void child_seccomp_filter_kill(void) {
    if (install_filter(filter_kill, 4) != 0) {
        _exit(1);
    }
    syscall(N_GETPID); // tem que matar (SIGKILL)
    syscall(N_EXIT, 42);
    _exit(43);
}

// 13. Seccomp sobrevive ao execve.
static void child_seccomp_exec(void) {
    if (install_filter(filter_errno, 6) != 0) {
        _exit(1);
    }
    execl("/bin/sectest", "sectest", "--check-getpid-blocked",
          "/tmp/getpid-blocked.txt", NULL);
    _exit(2);
}

// 14. Instalar filtro sem NNP e sem CAP_SYS_ADMIN: EACCES; com
// NNP, instala.
static void child_seccomp_nnp(void) {
    if (setuid(1000) != 0) {
        _exit(1);
    }
    errno = 0;
    if (install_filter(filter_allow, 1) == 0 || errno != EACCES) {
        _exit(2);
    }
    if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0) {
        _exit(3);
    }
    if (install_filter(filter_allow, 1) != 0) {
        _exit(4);
    }
    _exit(0);
}

// 15. Sem privilegio: sethostname, unshare e clone NEWUTS negados.
static void child_nopriv(void) {
    if (setuid(1000) != 0) {
        _exit(1);
    }
    errno = 0;
    if (syscall(N_SETHOSTNAME, "x", 1) == 0 || errno != EPERM) {
        _exit(2);
    }
    errno = 0;
    if (unshare(CLONE_NEWUTS) == 0 || errno != EPERM) {
        _exit(3);
    }
    _exit(0);
}

static char clone_stack[65536];

int main(int argc, char **argv) {
    if (argc >= 3 && strcmp(argv[1], "--check-euid") == 0) {
        return mode_check_euid(argv[2]);
    }
    if (argc >= 3 && strcmp(argv[1], "--check-getpid-blocked") == 0) {
        return mode_check_getpid_blocked(argv[2]);
    }

    if (geteuid() != 0) {
        printf("SECTEST precisa rodar como root\n");
        return 2;
    }

    // 1. capget como root: efetivo = permitido = limitante = FULL.
    unsigned long long eff, prm, inh;
    int ok1 = capget_pid(0, &eff, &prm, &inh) == 0 && eff == CAP_FULL &&
              prm == CAP_FULL && inh == 0;
    check("capget-root", ok1, "eff=prm=FULL inh=0");

    // 2. /proc/self/status tem CapEff cheio e Seccomp 0.
    char stbuf[2048];
    int ok2 = 0;
    if (read_file("/proc/self/status", stbuf, sizeof(stbuf))) {
        ok2 = strstr(stbuf, "CapEff:\t000001ffffffffff") != NULL &&
              strstr(stbuf, "CapBnd:\t000001ffffffffff") != NULL &&
              strstr(stbuf, "Seccomp:\t0") != NULL &&
              strstr(stbuf, "NoNewPrivs:\t0") != NULL;
    }
    check("proc-caps", ok2, "CapEff/CapBnd FULL, Seccomp 0");

    // 3. capset: larga e readmite CAP_SYS_ADMIN (filho).
    pid_t c = fork();
    if (c == 0) {
        child_capset_readmit();
    }
    check("capset-readmit", c > 0 && wait_ok(c),
          "drop SYS_ADMIN -> EPERM, readmit -> ok");

    // 4. bounding set (filho).
    c = fork();
    if (c == 0) {
        child_capbset_drop();
    }
    check("capbset-drop", c > 0 && wait_ok(c),
          "DROP do bounding bloqueia readmitir");

    // 5. UTS via unshare (filho) + pai intacto.
    int pipefd[2];
    int ok5 = 0;
    if (pipe(pipefd) == 0) {
        c = fork();
        if (c == 0) {
            close(pipefd[0]);
            child_uts_unshare(pipefd[1]);
        }
        close(pipefd[1]);
        char rbuf[16] = {0};
        ssize_t n = read(pipefd[0], rbuf, sizeof(rbuf) - 1);
        close(pipefd[0]);
        struct utsname u;
        ok5 = c > 0 && wait_ok(c) && n == 5 &&
              memcmp(rbuf, "jaula", 5) == 0 && uname(&u) == 0 &&
              strcmp(u.nodename, "ovsbos") == 0;
    }
    check("uts-unshare", ok5, "filho=jaula, pai=ovsbos");

    // 6. UTS via clone(CLONE_NEWUTS).
    int ok6 = 0;
    pid_t cl = clone(child_uts_clone_fn, clone_stack + sizeof(clone_stack),
                     CLONE_NEWUTS | SIGCHLD, NULL);
    if (cl > 0) {
        struct utsname u;
        ok6 = wait_ok(cl) && uname(&u) == 0 &&
              strcmp(u.nodename, "ovsbos") == 0;
    }
    check("uts-clone", ok6, "clone NEWUTS, pai=ovsbos");

    // 7. Mount ns (filho desmonta/remonta; pai continua vendo).
    int ok7 = -1;
    FILE *probe = fopen("/home/.sectest-mount-probe", "w");
    if (!probe) {
        check("mount-ns", -1, "sem /home montado (rode com /home)");
    } else {
        fclose(probe);
        c = fork();
        if (c == 0) {
            child_mount_ns();
        }
        ok7 = c > 0 && wait_ok(c) &&
              access("/home/.sectest-mount-probe", F_OK) == 0;
        unlink("/home/.sectest-mount-probe");
        check("mount-ns", ok7, "umount no filho nao afeta o pai");
    }

    // 8. CAP_KILL com keepcaps (filho uid 1000).
    c = fork();
    if (c == 0) {
        child_kill_cap();
    }
    check("kill-cap", c > 0 && wait_ok(c),
          "uid 1000 + CAP_KILL sinaliza o init");

    // 9. no_new_privs x setuid.
    unlink("/tmp/euid-ctrl.txt");
    unlink("/tmp/euid-nnp.txt");
    c = fork();
    if (c == 0) {
        child_nnp_exec(0, "/tmp/euid-ctrl.txt");
    }
    int ok9a = c > 0 && wait_ok(c);
    char ebuf[128] = {0};
    ok9a = ok9a && read_file("/tmp/euid-ctrl.txt", ebuf, sizeof(ebuf)) &&
           strstr(ebuf, "euid=0") != NULL &&
           strstr(ebuf, "cap_eff=1ffffffffff") != NULL;
    c = fork();
    if (c == 0) {
        child_nnp_exec(1, "/tmp/euid-nnp.txt");
    }
    int ok9b = c > 0 && wait_ok(c);
    ebuf[0] = 0;
    ok9b = ok9b && read_file("/tmp/euid-nnp.txt", ebuf, sizeof(ebuf)) &&
           strstr(ebuf, "euid=1000") != NULL &&
           strstr(ebuf, "cap_eff=0") != NULL;
    check("nnp-suid", ok9a && ok9b,
          "sem NNP euid 0+FULL, com NNP euid 1000+0");

    // 10. Seccomp strict.
    c = fork();
    if (c == 0) {
        child_seccomp_strict();
    }
    check("seccomp-strict", c > 0 && wait_sig(c, SIGKILL),
          "getpid mata com SIGKILL");

    // 11. Seccomp filter ERRNO.
    c = fork();
    if (c == 0) {
        child_seccomp_filter_errno();
    }
    check("seccomp-filter-errno", c > 0 && wait_ok(c),
          "getpid EPERM, openat EACCES, resto ok");

    // 12. Seccomp filter KILL.
    c = fork();
    if (c == 0) {
        child_seccomp_filter_kill();
    }
    check("seccomp-filter-kill", c > 0 && wait_sig(c, SIGKILL),
          "getpid mata com SIGKILL");

    // 13. Seccomp sobrevive ao execve.
    unlink("/tmp/getpid-blocked.txt");
    c = fork();
    if (c == 0) {
        child_seccomp_exec();
    }
    int ok13 = c > 0 && wait_ok(c);
    char gbuf[32] = {0};
    ok13 = ok13 && read_file("/tmp/getpid-blocked.txt", gbuf, sizeof(gbuf)) &&
           strncmp(gbuf, "blocked", 7) == 0;
    check("seccomp-exec", ok13, "filtro ativo apos o execve");

    // 14. Filtro sem NNP e sem CAP_SYS_ADMIN: EACCES; com NNP, ok.
    c = fork();
    if (c == 0) {
        child_seccomp_nnp();
    }
    check("seccomp-nnp", c > 0 && wait_ok(c),
          "sem NNP EACCES, com NNP instala");

    // 15. Sem privilegio: sethostname/unshare negados.
    c = fork();
    if (c == 0) {
        child_nopriv();
    }
    check("nopriv", c > 0 && wait_ok(c), "uid 1000: EPERM");

    // 16. Negacoes no processo principal: namespace nao suportado,
    // setns, capget com versao errada, settimeofday como root.
    errno = 0;
    int ok16a = unshare(CLONE_NEWPID) == -1 && errno == EINVAL;
    errno = 0;
    int ok16b = syscall(N_SETNS, 0, CLONE_NEWUTS) == -1 && errno == ENOSYS;
    struct cap_hdr hbad = {0x19980330, 0};
    struct cap_data dbad[2];
    errno = 0;
    int ok16c = syscall(N_CAPGET, &hbad, dbad) == -1 && errno == EINVAL;
    int ok16d = syscall(N_SETTIMEOFDAY, 0, 0) == 0;
    check("negacoes", ok16a && ok16b && ok16c && ok16d,
          "NEWPID EINVAL, setns ENOSYS, capget v1 EINVAL, settimeofday ok");

    write_result();
    return fails[0] ? 1 : 0;
}
