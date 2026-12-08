// userland/apps/multitest.c — teste do item 23 (Fase 8).
//
// kill EPERM por uid, permissoes da VFS (ext2/tmpfs), O_APPEND,
// exec com/sem bit X, utmp/wtmp, /var/log/messages, /etc/shadow
// 0600. Roda como root no st; usa a danca de setresuid (como o
// logintest) p/ os checks como usuario — cada check como usuario
// roda num filho que vira aquele uid por inteiro (setresuid
// uid,uid,uid) e sai com 1 (PASS) ou 0 (FAIL).
//
// Escreve /home/multitest-result.txt e /tmp/multitest-result.txt
// e imprime "MULTITEST PASS n/n" (ou FAIL com a lista).
//
// Base 0x36600000.

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <syslog.h>
#include <unistd.h>

#include "utmp.h"

static int total = 0, passed = 0;
static char fails[512] = {0};

static void check(const char *name, int result, const char *detail) {
    total++;
    const char *tag = result ? "PASS" : "FAIL";
    printf("MULTITEST %s: %s %s\n", name, tag, detail ? detail : "");
    fflush(stdout);
    if (result) {
        passed++;
    } else {
        if (fails[0]) {
            strncat(fails, ",", sizeof(fails) - strlen(fails) - 1);
        }
        strncat(fails, name, sizeof(fails) - strlen(fails) - 1);
    }
}

// Roda `fn(arg)` num filho como o uid (por inteiro). Devolve 1 se
// o filho saiu com 1.
static int run_as(uid_t uid, int (*fn)(void *), void *arg) {
    pid_t pid = fork();
    if (pid == 0) {
        if (setresuid(uid, uid, uid) != 0) {
            _exit(0);
        }
        int r = fn(arg);
        _exit(r ? 1 : 0);
    }
    if (pid < 0) {
        return 0;
    }
    int st = 0;
    waitpid(pid, &st, 0);
    return WIFEXITED(st) && WEXITSTATUS(st) == 1;
}

// --- checks como usuario ---

static int t_kill_eperm(void *arg) {
    (void)arg;
    // Matar um pid root (o pai) como mateus: EPERM.
    errno = 0;
    int r = kill(getppid(), 0);
    int e = errno;
    if (r != -1 || e != EPERM) {
        return 0;
    }
    // Matar a si mesmo: OK (mesmo uid).
    if (kill(getpid(), 0) != 0) {
        return 0;
    }
    return 1;
}

static int t_read_shadow_probe(void *arg) {
    (void)arg;
    int fd = open("/home/etc/shadow-probe", O_RDONLY);
    if (fd >= 0) {
        close(fd);
        return 0;
    }
    return errno == EACCES;
}

static int t_create_etc(void *arg) {
    (void)arg;
    int fd = open("/home/etc/probe-x", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd >= 0) {
        close(fd);
        unlink("/home/etc/probe-x");
        return 0;
    }
    return errno == EACCES;
}

static int t_create_home(void *arg) {
    (void)arg;
    int fd = open("/home/mateus/probe.txt", O_WRONLY | O_CREAT | O_TRUNC,
                  0644);
    if (fd < 0) {
        return 0;
    }
    ssize_t n = write(fd, "probe\n", 6);
    close(fd);
    return n == 6;
}

static int t_chmod_own(void *arg) {
    (void)arg;
    return chmod("/home/mateus/probe.txt", 0600) == 0;
}

static int t_chmod_root(void *arg) {
    (void)arg;
    errno = 0;
    int r = chmod("/home/etc/shadow-probe", 0600);
    return r == -1 && errno == EPERM;
}

static int t_convidado_read(void *arg) {
    (void)arg;
    int fd = open("/home/mateus/probe.txt", O_RDONLY);
    if (fd >= 0) {
        close(fd);
        return 0;
    }
    return errno == EACCES;
}

static int t_exec_nox(void *arg) {
    (void)arg;
    // Executar um arquivo 0644: EACCES (o filho sai com o errno).
    pid_t pid = fork();
    if (pid == 0) {
        char *argv[] = { "/home/mateus/probe-exec", NULL };
        char *envp[] = { NULL };
        execve("/home/mateus/probe-exec", argv, envp);
        _exit(errno);
    }
    int st = 0;
    waitpid(pid, &st, 0);
    return WIFEXITED(st) && WEXITSTATUS(st) == EACCES;
}

static int t_exec_ok(void *arg) {
    (void)arg;
    // chmod 0755 (dono) e executar: roda (o hello sai 0).
    if (chmod("/home/mateus/probe-exec", 0755) != 0) {
        return 0;
    }
    pid_t pid = fork();
    if (pid == 0) {
        char *argv[] = { "/home/mateus/probe-exec", NULL };
        char *envp[] = { NULL };
        execve("/home/mateus/probe-exec", argv, envp);
        _exit(127);
    }
    int st = 0;
    waitpid(pid, &st, 0);
    return WIFEXITED(st) && WEXITSTATUS(st) == 0;
}

static int t_utmp_readable(void *arg) {
    (void)arg;
    int fd = open(ORRA_UTMP_PATH, O_RDONLY);
    if (fd < 0) {
        return 0;
    }
    close(fd);
    return 1;
}

static int t_shadow_0600(void *arg) {
    (void)arg;
    int fd = open("/etc/shadow", O_RDONLY);
    if (fd >= 0) {
        close(fd);
        return 0;
    }
    if (errno != EACCES) {
        return 0;
    }
    struct stat st;
    if (stat("/etc/shadow", &st) != 0) {
        return 0;
    }
    return (st.st_mode & 0777) == 0600;
}

// --- checks como root ---

static int oappend_file(const char *path) {
    const char *lines[4] = { "l1\n", "l2\n", "l3\n", "l4\n" };
    for (int i = 0; i < 4; i++) {
        int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0644);
        if (fd < 0) {
            return 0;
        }
        ssize_t n = write(fd, lines[i], 3);
        close(fd);
        if (n != 3) {
            return 0;
        }
    }
    int fd = open(path, O_RDONLY);
    if (fd < 0) {
        return 0;
    }
    char buf[64];
    ssize_t n = read(fd, buf, sizeof(buf) - 1);
    close(fd);
    if (n < 0) {
        return 0;
    }
    buf[n] = 0;
    return strcmp(buf, "l1\nl2\nl3\nl4\n") == 0;
}

static int copy_file(const char *src, const char *dst) {
    int in = open(src, O_RDONLY);
    if (in < 0) {
        return -1;
    }
    int out = open(dst, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (out < 0) {
        close(in);
        return -1;
    }
    char buf[4096];
    ssize_t n;
    while ((n = read(in, buf, sizeof(buf))) > 0) {
        ssize_t off = 0;
        while (off < n) {
            ssize_t w = write(out, buf + off, (size_t)(n - off));
            if (w <= 0) {
                close(in);
                close(out);
                return -1;
            }
            off += w;
        }
    }
    close(in);
    close(out);
    return n == 0 ? 0 : -1;
}

int main(void) {
    if (getuid() != 0) {
        printf("MULTITEST: so o root pode rodar (usa setresuid)\n");
        return 1;
    }
    printf("MULTITEST: teste do item 23\n");
    fflush(stdout);

    // Setup (root): /home/etc + probe 0600 root; /home/mateus
    // (dono mateus) p/ os checks de criacao.
    mkdir("/home/etc", 0755);
    mkdir("/home/mateus", 0755);
    chown("/home/mateus", 1000, 1000);
    int fd = open("/home/etc/shadow-probe", O_WRONLY | O_CREAT | O_TRUNC,
                  0600);
    if (fd >= 0) {
        ssize_t n = write(fd, "x\n", 2);
        (void)n;
        close(fd);
    }
    chmod("/home/etc/shadow-probe", 0600);
    // probe-exec: copia do /bin/hello (ELF pequeno), 0644, dono
    // mateus (p/ o chmod do proprio usuario no t_exec_ok).
    if (copy_file("/bin/hello", "/home/mateus/probe-exec") == 0) {
        chmod("/home/mateus/probe-exec", 0644);
        chown("/home/mateus/probe-exec", 1000, 1000);
    }

    // 1. kill EPERM por uid (mateus nao mata pid root; mata a si).
    check("kill-eperm", run_as(1000, t_kill_eperm, NULL),
          "mateus kill(root,0)=EPERM, kill(self,0)=0");
    // Root mata qualquer um (sanidade: o kill do pai no filho).
    check("kill-root", kill(getpid(), 0) == 0, "root kill(self,0)=0");

    // 2. VFS ext2: ler/escrever/criar onde nao pode; criar onde pode.
    check("ext2-read-shadow", run_as(1000, t_read_shadow_probe, NULL),
          "mateus nao le /home/etc/shadow-probe 0600");
    check("ext2-create-etc", run_as(1000, t_create_etc, NULL),
          "mateus nao cria em /home/etc 0755 root");
    check("ext2-create-home", run_as(1000, t_create_home, NULL),
          "mateus cria /home/mateus/probe.txt");
    check("chmod-own", run_as(1000, t_chmod_own, NULL),
          "mateus chmod 0600 no proprio arquivo");
    check("chmod-root", run_as(1000, t_chmod_root, NULL),
          "mateus chmod em arquivo root = EPERM");
    check("convidado-read", run_as(1001, t_convidado_read, NULL),
          "convidado nao le probe.txt 0600 do mateus");

    // 3. exec com/sem bit X.
    check("exec-nox", run_as(1000, t_exec_nox, NULL),
          "exec de 0644 = EACCES");
    check("exec-ok", run_as(1000, t_exec_ok, NULL),
          "chmod 0755 + exec roda (hello sai 0)");

    // 4. O_APPEND (quirk do item 33): 4 appends, 4 linhas.
    check("oappend-ext2", oappend_file("/home/mateus/append.txt"),
          "4 appends no ext2 = 4 linhas");
    check("oappend-tmpfs", oappend_file("/tmp/append.txt"),
          "4 appends no tmpfs = 4 linhas");

    // 5. utmp/wtmp: a sessao atual (do /tmp/.xlogin) esta la.
    char sess_user[64] = {0};
    FILE *xf = fopen("/tmp/.xlogin", "r");
    if (xf) {
        int u, g;
        char home[128];
        if (fscanf(xf, "%d %d %63s %127s", &u, &g, sess_user, home) != 4) {
            sess_user[0] = 0;
        }
        fclose(xf);
    }
    int utmp_ok = 0, wtmp_ok = 0;
    if (sess_user[0]) {
        FILE *f = fopen(ORRA_UTMP_PATH, "r");
        if (f) {
            struct orra_utmp rec;
            while (fread(&rec, sizeof(rec), 1, f) == 1) {
                if (rec.ut_type == UT_USER_PROCESS &&
                    strcmp(rec.ut_line, ":0") == 0 &&
                    strcmp(rec.ut_user, sess_user) == 0) {
                    utmp_ok = 1;
                }
            }
            fclose(f);
        }
        f = fopen(ORRA_WTMP_PATH, "r");
        if (f) {
            struct orra_utmp rec;
            while (fread(&rec, sizeof(rec), 1, f) == 1) {
                if (rec.ut_type == UT_USER_PROCESS &&
                    strcmp(rec.ut_user, sess_user) == 0) {
                    wtmp_ok = 1;
                }
            }
            fclose(f);
        }
    }
    check("utmp", utmp_ok, sess_user);
    check("wtmp", wtmp_ok, sess_user);

    // 6. /var/log/messages existe e tem conteudo (klogd/syslogd).
    struct stat st;
    int msgs_ok = 0;
    if (stat("/var/log/messages", &st) == 0 && st.st_size > 0) {
        msgs_ok = 1;
    }
    // Probe no syslog (pode nao ter descarregado ainda — o check
    // acima e o que vale; o probe e so p/ o grep do harness).
    openlog("multitest", LOG_PID, LOG_USER);
    syslog(LOG_INFO, "multitest-probe-123");
    closelog();
    check("messages", msgs_ok, "/var/log/messages nao vazio");

    // 7. utmp legivel p/ usuario comum; /etc/shadow 0600.
    check("utmp-readable", run_as(1000, t_utmp_readable, NULL),
          "mateus le /var/run/utmp");
    check("shadow-0600", run_as(1000, t_shadow_0600, NULL),
          "mateus nao abre /etc/shadow (0600)");

    char buf[1024];
    snprintf(buf, sizeof(buf), "MULTITEST %s %d/%d fails=%s\n",
             fails[0] ? "FAIL" : "PASS", passed, total,
             fails[0] ? fails : "-");
    printf("%s", buf);
    fflush(stdout);
    FILE *f = fopen("/tmp/multitest-result.txt", "w");
    if (f) {
        fputs(buf, f);
        fclose(f);
    }
    f = fopen("/home/multitest-result.txt", "w");
    if (f) {
        fputs(buf, f);
        fclose(f);
    }
    return fails[0] ? 1 : 0;
}
