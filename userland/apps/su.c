// OvsbOS ORRA - /bin/su (Fase 8 item 30).
//
// Troca de usuario: root troca sem senha; nao-root precisa da senha
// do usuario-ALVO (3 tentativas nao — uma so, como o su do Linux
// pede uma vez por invocacao; aqui 1 tentativa). Trocar p/ si mesmo
// nao pede senha.
//
// Uso: su [usuario] [-c comando]  (padrao: root)
//
// O applet `su` do BusyBox NAO esta compilado (o symlink antigo era
// morto) — este e o su de verdade.
//
// Base 0x33800000 (livre: getty 0x33600000, sudo 0x33A00000).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <libgen.h>
#include <syslog.h>

#include "logincommon.h"

int main(int argc, char **argv) {
    const char *target = "root";
    char cmdbuf[256] = {0};
    const char *cmd = NULL;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "-c") == 0 && i + 1 < argc) {
            // Junta o resto dos args num comando so (como o
            // `su -c` do Linux com aspas): "su u -c sudo id".
            size_t off = 0;
            for (int j = i + 1; j < argc && off < sizeof(cmdbuf) - 1; j++) {
                if (j > i + 1) {
                    cmdbuf[off++] = ' ';
                }
                size_t n = strlen(argv[j]);
                if (off + n >= sizeof(cmdbuf)) {
                    n = sizeof(cmdbuf) - 1 - off;
                }
                memcpy(cmdbuf + off, argv[j], n);
                off += n;
            }
            cmdbuf[off] = 0;
            cmd = cmdbuf;
            break;
        } else if (argv[i][0] != '-') {
            target = argv[i];
        }
    }
    struct pw_entry pw;
    if (!lc_find_passwd(target, &pw)) {
        fprintf(stderr, "su: usuario desconhecido: %s\n", target);
        return 1;
    }
    uid_t me = getuid();
    if (me != 0 && me != pw.uid) {
        char prompt[96];
        snprintf(prompt, sizeof(prompt), "Password: ");
        char *pass = lc_read_password(prompt);
        int ok = pass && lc_verify_password(target, pass);
        if (pass) {
            memset(pass, 0, strlen(pass));
        }
        if (!ok) {
            fprintf(stderr, "su: senha incorreta\n");
            openlog("su", LOG_PID, LOG_AUTH);
            syslog(LOG_WARNING, "FAILED su to %s by uid %d", target, me);
            closelog();
            return 1;
        }
    }
    // Troca de identidade: o retorno TEM que ser checado (correcao
    // do item 30, 2026-12-08). Antes o su ignorava o retorno e, se o
    // setuid falhasse (ex.: su sem o bit setuid-root, EPERM p/
    // nao-root), executava o comando como o chamador em silencio —
    // `su root -c id` como mateus imprimia uid=1000(mateus). Agora
    // falha com erro claro em vez de rodar como o usuario errado.
    // Ordem: setgid antes do setuid (depois de largar o uid nao da
    // mais p/ trocar o grupo).
    if (setgid(pw.gid) != 0) {
        fprintf(stderr, "su: nao consegui trocar de grupo p/ %d (%s)\n",
                pw.gid, strerror(errno));
        openlog("su", LOG_PID, LOG_AUTH);
        syslog(LOG_WARNING, "FAILED su to %s by uid %d (setgid: %s)",
               target, me, strerror(errno));
        closelog();
        return 1;
    }
    if (setuid(pw.uid) != 0) {
        fprintf(stderr, "su: nao consegui trocar de usuario p/ %s (%s)\n",
                target, strerror(errno));
        openlog("su", LOG_PID, LOG_AUTH);
        syslog(LOG_WARNING, "FAILED su to %s by uid %d (setuid: %s)",
               target, me, strerror(errno));
        closelog();
        return 1;
    }
    if (chdir(pw.home) != 0) {
        chdir("/");
    }
    setenv("HOME", pw.home, 1);
    setenv("USER", pw.name, 1);
    setenv("LOGNAME", pw.name, 1);
    setenv("SHELL", pw.shell, 1);
    if (cmd) {
        execl("/bin/sh", "sh", "-c", cmd, (char *)NULL);
        return 1;
    }
    char shell_copy[64];
    strncpy(shell_copy, pw.shell, sizeof(shell_copy) - 1);
    shell_copy[sizeof(shell_copy) - 1] = 0;
    char dash[80];
    snprintf(dash, sizeof(dash), "-%s", basename(shell_copy));
    execl(pw.shell, dash, (char *)NULL);
    return 1;
}
