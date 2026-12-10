// OvsbOS ORRA - /bin/login (Fase 8 item 30).
//
// Supervisor de sessao: prompt de usuario/senha (com crypt() contra
// o overlay do shadow), setsid() + setuid/setgid + chdir na home e
// exec do shell de login. O pai espera o shell sair, loga o fim da
// sessao no syslog e sai com o status do filho.
//
// So roda como root (o getty o executa; rodar como usuario comum
// da erro). 3 tentativas de senha.
//
// Base 0x33400000 (livre: wavplay 0x33200000, getty 0x33600000).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <libgen.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <syslog.h>

#include "logincommon.h"
#include "utmp.h"

int main(int argc, char **argv) {
    if (getuid() != 0) {
        fprintf(stderr, "login: so o root pode rodar o login\n");
        return 1;
    }
    char user[64] = {0};
    if (argc > 1) {
        strncpy(user, argv[1], sizeof(user) - 1);
    } else {
        printf("login: ");
        fflush(stdout);
        if (!fgets(user, sizeof(user), stdin)) {
            return 1;
        }
        lc_strip(user);
    }
    if (user[0] == 0) {
        return 1;
    }
    struct pw_entry pw;
    int attempts = 0;
    for (;;) {
        char *pass = lc_read_password("Password: ");
        int ok = 0;
        if (pass && lc_find_passwd(user, &pw) &&
            lc_verify_password(user, pass)) {
            ok = 1;
        }
        // Limpa a senha da memoria (nao fica no buffer estatico).
        if (pass) {
            memset(pass, 0, strlen(pass));
        }
        if (ok) {
            break;
        }
        printf("Login incorrect\n");
        fflush(stdout);
        openlog("login", LOG_PID, LOG_AUTH);
        syslog(LOG_WARNING, "FAILED LOGIN for %s", user);
        closelog();
        // Atraso anti-forca-bruta (como o login do Linux).
        sleep(1);
        if (++attempts >= 3) {
            return 1;
        }
    }
    openlog("login", LOG_PID, LOG_AUTH);
    syslog(LOG_INFO, "session opened for %s (uid %d)", user, pw.uid);
    closelog();
    // Garante a home (Fase 8 item 23): o disco nasce sem
    // /home/mateus — sem isso o chdir do filho cairia em "/".
    // mkdir falha com EEXIST se ja existir (ignorado); o chown
    // fixa o dono mesmo se o diretorio ja existia com dono errado.
    mkdir(pw.home, 0755);
    chown(pw.home, pw.uid, pw.gid);
    printf("Bem-vindo ao OvsbOS ORRA, %s.\n", pw.name);
    fflush(stdout);
    pid_t pid = fork();
    if (pid == 0) {
        // Filho: sessao nova, ids do usuario, home, env, shell.
        setsid();
        // Adquire o terminal como controlador (TIOCSCTTY): sem
        // isso o shell nasce numa sessao sem tty controlador e o
        // grupo em primeiro plano do terminal continua sendo o do
        // `login` pai — o setjobctl do ash (BusyBox) ve
        // tcgetpgrp() != getpgrp() e se manda SIGTTIN, parando
        // para sempre antes do primeiro prompt (bug 2026-12-10,
        // item 38: login aceita a senha, o banner sai, mas o
        // shell nunca le a entrada). O TIOCSCTTY registra o grupo
        // do filho como primeiro plano (console e pty slave, ver
        // ioctl_tty/ioctl_pty_slave) e o loop do setjobctl sai.
        // E o que o login(1) do Linux faz — e o que o filho do
        // st ja fazia (por isso o shell do desktop funcionava e
        // o shell do login nao).
        ioctl(0, TIOCSCTTY, 0);
        setgid(pw.gid);
        setuid(pw.uid);
        if (chdir(pw.home) != 0) {
            chdir("/");
        }
        setenv("HOME", pw.home, 1);
        setenv("USER", pw.name, 1);
        setenv("LOGNAME", pw.name, 1);
        setenv("SHELL", pw.shell, 1);
        setenv("PATH", "/bin:/usr/bin", 1);
        setenv("TERM", "xterm", 1);
        // Shell de login: argv[0] = "-sh".
        char shell_copy[64];
        strncpy(shell_copy, pw.shell, sizeof(shell_copy) - 1);
        shell_copy[sizeof(shell_copy) - 1] = 0;
        char dash[80];
        snprintf(dash, sizeof(dash), "-%s", basename(shell_copy));
        execl(pw.shell, dash, (char *)NULL);
        _exit(1);
    }
    if (pid < 0) {
        fprintf(stderr, "login: fork falhou\n");
        return 1;
    }
    // Pai (root): registra a sessao no utmp/wtmp (Fase 8 item 23).
    utmp_write(user, "console", (int)pid);
    int st = 0;
    waitpid(pid, &st, 0);
    utmp_mark_dead("console");
    openlog("login", LOG_PID, LOG_AUTH);
    syslog(LOG_INFO, "session closed for %s", user);
    closelog();
    if (WIFEXITED(st)) {
        return WEXITSTATUS(st);
    }
    return 1;
}
