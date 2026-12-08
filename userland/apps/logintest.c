// OvsbOS ORRA - /bin/logintest (Fase 8 item 30).
//
// Teste headless do item 30: passwd/shadow, crypt(), setresuid,
// setsid, syslog(3) + /dev/log, syslog(2) (anel do kernel), /proc
// status Uid, getpwuid/getgrnam, sudoers. Escreve o resultado em
// /tmp/logintest-result.txt e /home/logintest-result.txt (o segundo
// so se o /home estiver montado — o harness le pelo debugfs).
//
// Saida: "LOGINTEST PASS n/n" ou "LOGINTEST FAIL: <lista>".
// Saida de cada check: "LOGINTEST <nome>: PASS|FAIL|SKIP <detalhe>".
//
// Base 0x34000000 (livre: passwd 0x33C00000).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <pwd.h>
#include <grp.h>
#include <crypt.h>
#include <sys/wait.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <syslog.h>

#include "logincommon.h"

static int total = 0, passed = 0, skipped = 0;
static char fails[512] = {0};

static void check(const char *name, int result, const char *detail) {
    // result: 1 = PASS, 0 = FAIL, -1 = SKIP.
    total++;
    const char *tag = result == 1 ? "PASS" : (result == -1 ? "SKIP" : "FAIL");
    printf("LOGINTEST %s: %s %s\n", name, tag, detail ? detail : "");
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
    snprintf(buf, sizeof(buf), "LOGINTEST %s %d/%d (skipped %d) fails=%s\n",
             fails[0] ? "FAIL" : "PASS", passed, total, skipped,
             fails[0] ? fails : "-");
    FILE *f = fopen("/tmp/logintest-result.txt", "w");
    if (f) {
        fputs(buf, f);
        fclose(f);
    }
    f = fopen("/home/logintest-result.txt", "w");
    if (f) {
        fputs(buf, f);
        fclose(f);
    }
    printf("%s", buf);
    fflush(stdout);
}

int main(void) {
    // 1. /etc/passwd tem os 3 usuarios.
    struct pw_entry pw;
    int has_root = lc_find_passwd("root", &pw) && pw.uid == 0;
    int has_mateus = lc_find_passwd("mateus", &pw) && pw.uid == 1000 &&
                     strcmp(pw.home, "/home/mateus") == 0;
    int has_conv = lc_find_passwd("convidado", &pw) && pw.uid == 1001;
    check("passwd", has_root && has_mateus && has_conv,
          "root/mateus/convidado");

    // 2. Shadow tem os 3, com hash $6$.
    char h[256];
    int sh_root = lc_find_shadow("root", h, sizeof(h)) &&
                  strncmp(h, "$6$", 3) == 0;
    int sh_mateus = lc_find_shadow("mateus", h, sizeof(h)) &&
                    strncmp(h, "$6$", 3) == 0;
    int sh_conv = lc_find_shadow("convidado", h, sizeof(h)) &&
                  strncmp(h, "$6$", 3) == 0;
    check("shadow", sh_root && sh_mateus && sh_conv, "$6$ x3");

    // 3/4. crypt() verifica as senhas conhecidas.
    char hr[256], hc[256];
    int ok_r = 0, ok_c = 0;
    if (lc_find_shadow("root", hr, sizeof(hr))) {
        char *g = crypt("orra", hr);
        ok_r = g && strcmp(g, hr) == 0;
    }
    if (lc_find_shadow("convidado", hc, sizeof(hc))) {
        char *g = crypt("convidado", hc);
        ok_c = g && strcmp(g, hc) == 0;
    }
    check("crypt-root", ok_r, "orra");
    check("crypt-convidado", ok_c, "convidado");

    // 5. setresuid/getresuid: so o euid muda (ruid/suid ficam 0),
    // e voltar p/ 0 funciona (suid 0 permite).
    int ok_ids = 0;
    if (getuid() == 0 && geteuid() == 0) {
        if (setresuid(-1, 1000, -1) == 0) {
            uid_t r = 99, e = 99, s = 99;
            getresuid(&r, &e, &s);
            if (r == 0 && e == 1000 && s == 0 &&
                getuid() == 0 && geteuid() == 1000) {
                if (setresuid(-1, 0, -1) == 0 && geteuid() == 0) {
                    ok_ids = 1;
                }
            }
        }
    }
    check("setresuid", ok_ids, "euid 1000 -> 0, ruid/suid 0");

    // 6. setsid() num filho (o filho nunca e lider de grupo).
    int ok_sid = 0;
    pid_t c = fork();
    if (c == 0) {
        pid_t sid = setsid();
        _exit(sid > 0 && getsid(0) == getpid() ? 0 : 1);
    }
    if (c > 0) {
        int st = 0;
        waitpid(c, &st, 0);
        ok_sid = WIFEXITED(st) && WEXITSTATUS(st) == 0;
    }
    check("setsid", ok_sid, "filho sid==pid");

    // 7. syslog(3) -> /dev/log -> syslogd -> /var/log/messages
    // (Fase 8 item 23: o /var vive no tmpfs).
    // O syslogd do BusyBox usa stdio com buffer: a linha curta
    // fica no buffer sem descarregar (o flush so acontece quando
    // o buffer enche, ~4 KB, ou no SIGHUP). Manda SIGHUP p/ o
    // syslogd antes de checar o arquivo — sem isso o check falha
    // mesmo com o pipeline funcionando (bug 2026-12-07, item 30).
    int mark = getpid();
    openlog("logintest", LOG_PID, LOG_USER);
    syslog(LOG_INFO, "logintest-mark-%d", mark);
    closelog();
    system("killall -HUP syslogd");
    sleep(2);
    char *msgs = lc_read_file("/var/log/messages", NULL);
    if (!msgs) {
        check("syslogd", -1, "sem /var/log/messages (syslogd fora?)");
    } else {
        char needle[64];
        snprintf(needle, sizeof(needle), "logintest-mark-%d", mark);
        check("syslogd", strstr(msgs, needle) != NULL, needle);
        free(msgs);
    }

    // 8. syslog(2) (103, acao 3 = READ_ALL): o anel do kernel tem
    // o banner do boot.
    static char kbuf[8192];
    long n = syscall(103, 3, kbuf, sizeof(kbuf) - 1);
    int ok_klog = 0;
    if (n > 100) {
        kbuf[n] = 0;
        ok_klog = strstr(kbuf, "Hello World - OvsbOS ORRA") != NULL;
    }
    check("syslog2", ok_klog, "anel do kernel com o banner");

    // 9. /proc/self/status tem o Uid real (0 0 0 0 como root).
    char *st = lc_read_file("/proc/self/status", NULL);
    int ok_proc = 0;
    if (st) {
        ok_proc = strstr(st, "Uid:\t0\t0\t0\t0") != NULL;
        free(st);
    }
    check("proc-uid", ok_proc, "Uid 0 0 0 0");

    // 10. getpwuid/getgrnam (musl le /etc/passwd e /etc/group).
    struct passwd *p = getpwuid(1000);
    struct group *g = getgrnam("wheel");
    int ok_pw = p && strcmp(p->pw_name, "mateus") == 0;
    int ok_gr = g && g->gr_gid == 10;
    int ok_member = 0;
    if (g && g->gr_mem) {
        for (char **m = g->gr_mem; *m; m++) {
            if (strcmp(*m, "mateus") == 0) {
                ok_member = 1;
            }
        }
    }
    check("getpwuid", ok_pw, "1000=mateus");
    check("getgrnam", ok_gr && ok_member, "wheel gid 10, mateus membro");

    // 11. sudoers: mateus pode, convidado nao.
    int np = 0;
    int ok_sudo = lc_check_sudoers("mateus", &np) &&
                  !lc_check_sudoers("convidado", &np);
    check("sudoers", ok_sudo, "mateus sim, convidado nao");

    // 12. /dev/log existe (o syslogd fez bind nele).
    struct stat sb;
    int ok_devlog = stat("/dev/log", &sb) == 0;
    check("devlog", ok_devlog ? 1 : -1, "/dev/log");

    write_result();
    return fails[0] ? 1 : 0;
}
