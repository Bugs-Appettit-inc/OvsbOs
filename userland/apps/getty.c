// OvsbOS ORRA - /bin/getty (Fase 8 item 30).
//
// Getty do console: imprime o /etc/issue, le o nome de usuario e
// executa o /bin/login. Servico do init (respawn automatico).
//
// Sem controle de tty de verdade no getty em si (o TIOCSCTTY quem
// faz e o filho do login, apos o setsid — sem ele o ash para em
// SIGTTIN no setjobctl, bug 2026-12-10, item 38; o rastreio de tty
// controlador fica p/ o item 23) — o getty so le o console (fd 0)
// e o login faz setsid(). Enquanto o X esta no ar o teclado do
// console esta com grab (EVIOCGRAB) e o getty fica bloqueado no
// read — semantica de VT do item 28: o console so volta quando o
// desktop sai.
//
// Base 0x33600000 (livre: login 0x33400000, su 0x33800000).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>

#include "logincommon.h"

static void print_issue(void) {
    FILE *f = fopen("/etc/issue", "r");
    if (f) {
        char buf[256];
        while (fgets(buf, sizeof(buf), f)) {
            fputs(buf, stdout);
        }
        fclose(f);
    } else {
        printf("OvsbOS ORRA\n");
    }
    fputc('\n', stdout);
    fflush(stdout);
}

int main(void) {
    for (;;) {
        print_issue();
        printf("login: ");
        fflush(stdout);
        char user[64];
        if (!fgets(user, sizeof(user), stdin)) {
            // EOF no console: sai e o init respawna.
            return 0;
        }
        lc_strip(user);
        if (user[0] == 0) {
            continue;
        }
        pid_t pid = fork();
        if (pid == 0) {
            execl("/bin/login", "login", user, (char *)NULL);
            _exit(1);
        }
        if (pid < 0) {
            continue;
        }
        int st = 0;
        waitpid(pid, &st, 0);
        // O login saiu (sessao fechou): volta p/ o prompt.
    }
    return 0;
}
