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
        // Diagnostico: pid, pgid e o grupo foreground do pty
        // (TIOCGPGRP no stdin) — vai p/ o master, o pai le e
        // imprime. Se o fg nao for o pgid do filho, o VINTR
        // sinaliza o grupo errado (ou nenhum).
        {
            int fg = -1;
            ioctl(0, TIOCGPGRP, &fg);
            dprintf(2, "VINTRTEST filho pid=%d pgid=%d fg=%d\n", (int)getpid(), (int)getpgrp(), fg);
        }
        char *argv[] = { "sleep", "60", NULL };
        execv("/bin/sleep", argv);
        printf("VINTRTEST filho: exec sleep falhou errno=%d\n", errno);
        _exit(1);
    }
    close(slave);
    // Le o diagnostico do filho no master (ate 2 s).
    {
        char buf[256];
        long t0 = now_ms();
        while (now_ms() - t0 < 2000) {
            fd_set rfds;
            FD_ZERO(&rfds);
            FD_SET(master, &rfds);
            struct timeval tv = { 0, 100000 };
            int r = select(master + 1, &rfds, NULL, NULL, &tv);
            if (r > 0) {
                ssize_t n = read(master, buf, sizeof(buf) - 1);
                if (n > 0) {
                    buf[n] = 0;
                    printf("VINTRTEST diag: %s", buf);
                    break;
                }
            }
        }
    }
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
        // Experimento decisivo: kill(pid, SIGINT) direto. Se o
        // filho morrer, a entrega de sinal funciona e o elo
        // quebrado e o filtro VINTR (0x03 nao virou sinal). Se
        // nem o kill matar, o problema e a entrega (mascara ou
        // o nanosleep nao interrompivel).
        kill(pid, 2);
        long t2 = now_ms();
        r = 0;
        while (now_ms() - t2 < 2000) {
            r = waitpid(pid, &st, WNOHANG);
            if (r == pid)
                break;
            usleep(100 * 1000);
        }
        if (r == pid && WIFSIGNALED(st) && WTERMSIG(st) == 2)
            printf("VINTRTEST kill(SIGINT) MATOU o filho em %ld ms — entrega OK, filtro VINTR quebrado\n", now_ms() - t2);
        else if (r == pid)
            printf("VINTRTEST kill(SIGINT): filho saiu status=0x%x (nao SIGINT)\n", st);
        else
            printf("VINTRTEST kill(SIGINT) NAO matou o filho em 2 s — entrega de sinal quebrada\n");
        if (r != pid) {
            kill(pid, 9);
            waitpid(pid, &st, 0);
        }
    }
    printf("VINTRTEST FAIL\n");
    close(master);
    return 1;
}
