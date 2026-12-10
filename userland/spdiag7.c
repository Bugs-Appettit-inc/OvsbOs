// /bin/spdiag7 — mede o tempo real do poll() com timeout (item 32).
//
// O evtest2 (poll + event_init) tem o heartbeat provando que o
// processo esta vivo e o relogio anda (1 print/s), mas o timer de
// 5 s nunca dispara e o run_timeout de 120 s o mata. Hipotese: o
// poll() do kernel conta o timeout em iteracoes de scheduler()
// (do_poll_inner: max_iter = timeout_ms/10+1) e cada iteracao
// (um yield) leva ~1 s de tempo do guest sob carga — um timeout
// de 5 s (500 iteracoes) levaria ~500 s de guest, e o timer do
// libevent nunca dispara dentro do run_timeout. Nenhum teste
// mediu o caminho do timeout (poll voltar 0 sem fd pronto):
// spdiag4 B/C/D sempre tinham fd pronto (volta na iteracao 0).
// Este teste mede: poll() sem fd pronto, timeout 100/1000/2000
// ms, e o tempo decorrido (guest) ate voltar 0.
// Uso: spdiag7 (imprime os tempos; PASS se voltar com n=0).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <time.h>
#include <sys/socket.h>
#include <poll.h>

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    long t0 = now_ms();
    printf("SPDIAG7 inicio\n");
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG7 FAIL socketpair errno=%d\n", errno);
        return 1;
    }
    // sv[0] sem dado e sem peer escrevendo: nada pronto p/ POLLIN.
    // (POLLOUT estaria pronto — por isso so POLLIN aqui.)
    int timeouts[] = { 100, 1000, 2000 };
    for (int k = 0; k < 3; k++) {
        struct pollfd pfd = { sv[0], POLLIN, 0 };
        long t1 = now_ms();
        int n = poll(&pfd, 1, timeouts[k]);
        long dt = now_ms() - t1;
        printf("SPDIAG7 poll timeout=%d n=%d revents=0x%x dt=%ld (razao %.1fx)\n",
               timeouts[k], n, pfd.revents, dt, (double)dt / timeouts[k]);
    }
    // E com POLLIN|POLLOUT num fd sem peer (o 2o par, peer fechado
    // na hora — HUP imediato, controle de que o retorno rapido
    // funciona quando ha evento).
    int sv2[2];
    socketpair(AF_UNIX, SOCK_STREAM, 0, sv2);
    close(sv2[1]);
    struct pollfd pfd2 = { sv2[0], POLLIN | POLLOUT, 0 };
    long t1 = now_ms();
    int n = poll(&pfd2, 1, 5000);
    printf("SPDIAG7 poll HUP n=%d revents=0x%x dt=%ld\n", n, pfd2.revents, now_ms() - t1);
    printf("SPDIAG7 fim\n");
    return 0;
}
