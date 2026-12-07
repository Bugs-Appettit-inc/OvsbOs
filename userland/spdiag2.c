// /bin/spdiag2 — diagnostico do padrao exato do cliente tmux.
// Pai: socketpair, fork; filho fecha sv[0], daemon(1,0), DORME 2s
// (o servidor tmux demora p/ parsear os key bindings) e so entao
// escreve "HELLO" em sv[1]. O pai (como o cliente tmux) fecha sv[1],
// poe sv[0] em O_NONBLOCK e faz poll(POLLIN|POLLOUT, 100ms) em loop,
// imprimindo todo revents != 0, e tenta read() nao-bloqueante quando
// POLLIN aparece. Se o poll reportar POLLERR|POLLHUP, ou o read
// devolver 0 (EOF), com o neto VIVO e sem ter escrito nada, o kernel
// esta matando o peer espuriamente — e esse e o bug do tmux
// ("server exited unexpectedly" 2ms apos o loop entrar).
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <stdlib.h>
#include <fcntl.h>
#include <time.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <poll.h>

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int main(void) {
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG2 FAIL socketpair errno=%d\n", errno);
        return 1;
    }
    long t0 = now_ms();
    pid_t pid = fork();
    if (pid < 0) { printf("SPDIAG2 FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        close(sv[0]);
        if (daemon(1, 0) != 0) _exit(1);
        // Servidor lento: 2s de startup antes de escrever.
        sleep(2);
        ssize_t w = write(sv[1], "HELLO", 5);
        if (w != 5) _exit(2);
        _exit(0);
    }
    close(sv[1]);
    int flags = fcntl(sv[0], F_GETFL, 0);
    fcntl(sv[0], F_SETFL, flags | O_NONBLOCK);
    int bad = 0, got_hello = 0;
    for (int i = 0; i < 40; i++) {
        struct pollfd pfd = { sv[0], POLLIN | POLLOUT, 0 };
        int pr = poll(&pfd, 1, 100);
        long t = now_ms() - t0;
        if (pr < 0) {
            printf("SPDIAG2 t=%ld poll ERR errno=%d\n", t, errno);
            bad = 1;
            break;
        }
        if (pr > 0 && pfd.revents != POLLOUT) {
            printf("SPDIAG2 t=%ld poll revents=0x%x\n", t, pfd.revents);
            // POLLHUP junto com POLLIN e normal (o neto escreveu e
            // saiu): o dado vem primeiro; so e morte espuria se o
            // read devolver 0 sem dado, ou HUP/ERR sem POLLIN.
            if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) &&
                !(pfd.revents & POLLIN)) {
                printf("SPDIAG2 t=%ld PEER-MORTO-ESPURIO revents=0x%x\n", t, pfd.revents);
                bad = 1;
            }
            if (pfd.revents & POLLIN) {
                char buf[16] = {0};
                ssize_t n = read(sv[0], buf, 15);
                printf("SPDIAG2 t=%ld read=%zd buf=[%s] errno=%d\n", t, n, buf, errno);
                if (n == 0) {
                    printf("SPDIAG2 t=%ld EOF-ESPURIO (neto vivo)\n", t);
                    bad = 1;
                }
                if (n == 5 && memcmp(buf, "HELLO", 5) == 0) got_hello = 1;
            }
        }
        if (got_hello) break;
        if (t > 3500) break;
        // O poll volta na hora quando so POLLOUT esta pronto (o anel
        // esta vazio): sem o sleep o loop gira 40x em milissegundos,
        // antes do neto escrever (o cliente tmux processa EV_WRITE
        // nesse giro; aqui o ritmo vem do sleep).
        usleep(100 * 1000);
    }
    // O neto deve ter escrito HELLO e saido; espera ele.
    int status = 0;
    waitpid(pid, &status, 0);
    printf("SPDIAG2 neto status=%d got_hello=%d bad=%d %s\n",
           status, got_hello, bad,
           (!bad && got_hello) ? "PASS" : "FAIL");
    return (!bad && got_hello) ? 0 : 1;
}
