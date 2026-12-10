// /bin/vintrtest — validacao direta do VINTR->SIGINT no pty (item 32).
//
// Teste de kernel, sem X/st/QMP: openpty + fork, o filho roda
// `sleep 60` no slave (setsid + controlling terminal); o pai
// escreve 0x03 (VINTR) no master e espera o filho. Se o VINTR
// funciona, o filho morre por SIGINT (WIFSIGNALED + WTERMSIG==2)
// em < 5 s. Se nao funciona, o filho segue dormindo e o waitpid
// com timeout expira (o pai mata com SIGKILL e da FAIL).
// Uso: vintrtest (imprime VINTRTEST PASS/FAIL). Base 0x3ea00000.
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <stdlib.h>
#include <fcntl.h>
#include <pty.h>
#include <time.h>
#include <sys/wait.h>
#include <sys/select.h>
#include <sys/ioctl.h>
#include <errno.h>

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("VINTRTEST inicio\n");
    int master = -1, slave = -1;
    if (openpty(&master, &slave, NULL, NULL, NULL) != 0) {
        printf("VINTRTEST FAIL openpty errno=%d\n", errno);
        return 1;
    }
    printf("VINTRTEST openpty ok master=%d slave=%d\n", master, slave);
    pid_t pid = fork();
    if (pid == 0) {
        close(master);
        setsid();
        // Torna o slave o terminal de controle (p/ o SIGINT ir
        // p/ o grupo foreground do pty).
        ioctl(slave, TIOCSCTTY, 0);
        dup2(slave, 0);
        dup2(slave, 1);
        dup2(slave, 2);
        if (slave > 2)
            close(slave);
        char *argv[] = { "sleep", "60", NULL };
        execv("/bin/sleep", argv);
        printf("VINTRTEST filho: exec sleep falhou errno=%d\n", errno);
        _exit(1);
    }
    close(slave);
    // Da tempo do filho entrar no sleep.
    sleep(1);
    // Escreve 0x03 (VINTR) no master.
    unsigned char c = 0x03;
    ssize_t w = write(master, &c, 1);
    printf("VINTRTEST pai escreveu 0x03 no master w=%d errno=%d\n", (int)w, errno);
    // Espera o filho morrer (ate 5 s), com waitpid WNOHANG.
    long t1 = now_ms();
    int st = 0;
    pid_t r = 0;
    while (now_ms() - t1 < 5000) {
        r = waitpid(pid, &st, WNOHANG);
        if (r == pid)
            break;
        if (r < 0) {
            printf("VINTRTEST waitpid erro errno=%d\n", errno);
            break;
        }
        usleep(100 * 1000);
    }
    long dt = now_ms() - t1;
    if (r == pid && WIFSIGNALED(st) && WTERMSIG(st) == 2) {
        printf("VINTRTEST filho morto por SIGINT em %ld ms\n", dt);
        printf("VINTRTEST PASS\n");
        close(master);
        return 0;
    }
    if (r == pid) {
        printf("VINTRTEST filho saiu mas nao por SIGINT status=0x%x dt=%ld\n", st, dt);
    } else {
        printf("VINTRTEST filho NAO morreu em 5 s (r=%d) dt=%ld — VINTR nao funcionou\n", (int)r, dt);
        kill(pid, 9);
        waitpid(pid, &st, 0);
    }
    printf("VINTRTEST FAIL\n");
    close(master);
    return 1;
}
