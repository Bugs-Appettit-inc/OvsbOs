// OvsbOS ORRA - /bin/sudo (Fase 8 item 30).
//
// Sudo: executa um comando como outro usuario (padrao root). O
// binario e setuid root (04755, ver initramfs_file_mode no kernel):
// sem o bit, o processo ficaria no uid do chamador e o setuid(0)
// falharia.
//
// Regras: /etc/sudoers (usuario ou %grupo, NOPASSWD: opcional). Sem
// NOPASSWD, pede a senha do CHAMADOR (3 tentativas) contra o overlay
// do shadow. Tentativas negadas e execucoes vao p/ o syslog.
// Sem cache de timestamp (o sudo do Linux lembra a senha por 15
// min; aqui pede sempre — fica p/ o item 23, se o usuario quiser).
//
// Uso: sudo [-u usuario] [-n] comando [args...]
//
// Base 0x33A00000 (livre: su 0x33800000, passwd 0x33C00000).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <syslog.h>

#include "logincommon.h"

static void usage(void) {
    fprintf(stderr, "usage: sudo [-u user] [-n] comando [args...]\n");
}

int main(int argc, char **argv) {
    const char *target = "root";
    int noninteractive = 0;
    int i = 1;
    for (; i < argc; i++) {
        if (strcmp(argv[i], "-n") == 0) {
            noninteractive = 1;
        } else if (strcmp(argv[i], "-u") == 0 && i + 1 < argc) {
            target = argv[++i];
        } else if (argv[i][0] == '-') {
            usage();
            return 1;
        } else {
            break;
        }
    }
    if (i >= argc) {
        usage();
        return 1;
    }
    uid_t me = getuid();
    struct pw_entry me_pw, tgt;
    if (!lc_find_passwd_uid(me, &me_pw)) {
        fprintf(stderr, "sudo: usuario desconhecido (uid %d)\n", me);
        return 1;
    }
    if (!lc_find_passwd(target, &tgt)) {
        fprintf(stderr, "sudo: usuario desconhecido: %s\n", target);
        return 1;
    }
    int nopasswd = 0;
    if (!lc_check_sudoers(me_pw.name, &nopasswd)) {
        fprintf(stderr,
                "%s is not in the sudoers file. "
                "This incident will be reported.\n",
                me_pw.name);
        openlog("sudo", LOG_PID, LOG_AUTH);
        syslog(LOG_WARNING, "%s : user NOT in sudoers ; USER=%s ; COMMAND=%s",
               me_pw.name, target, argv[i]);
        closelog();
        return 1;
    }
    if (!nopasswd) {
        if (noninteractive) {
            fprintf(stderr, "sudo: a password is required\n");
            return 1;
        }
        int ok = 0;
        for (int a = 0; a < 3; a++) {
            char prompt[96];
            snprintf(prompt, sizeof(prompt), "[sudo] password for %s: ",
                     me_pw.name);
            char *pass = lc_read_password(prompt);
            if (pass && lc_verify_password(me_pw.name, pass)) {
                ok = 1;
                memset(pass, 0, strlen(pass));
                break;
            }
            if (pass) {
                memset(pass, 0, strlen(pass));
            }
            fprintf(stderr, "Sorry, try again.\n");
        }
        if (!ok) {
            openlog("sudo", LOG_PID, LOG_AUTH);
            syslog(LOG_WARNING,
                   "%s : 3 incorrect password attempts ; USER=%s ; COMMAND=%s",
                   me_pw.name, target, argv[i]);
            closelog();
            return 1;
        }
    }
    openlog("sudo", LOG_PID, LOG_AUTH);
    syslog(LOG_INFO, "%s : USER=%s ; COMMAND=%s", me_pw.name, target,
           argv[i]);
    closelog();
    // Vira o usuario-alvo (euid 0 pelo setuid bit: privilegiado).
    setgid(tgt.gid);
    setuid(tgt.uid);
    setenv("HOME", tgt.home, 1);
    setenv("USER", tgt.name, 1);
    setenv("LOGNAME", tgt.name, 1);
    execvp(argv[i], &argv[i]);
    fprintf(stderr, "sudo: %s: comando nao encontrado\n", argv[i]);
    return 1;
}
