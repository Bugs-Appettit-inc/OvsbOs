// /bin/spdiag6 — diagnostico do poll() com peer fechado (item 32).
//
// O evtest2 (poll + event_init) despacha o EV_WRITE/EV_READ certo
// (cb#1 16 bytes, cb#2 33 bytes, cb#3/cb#4 EV_READ) mas nunca sai:
// o timer de 5 s nao dispara e o processo e morto pelo run_timeout
// de 120 s. Depois do ultimo EV_READ o peer esta em EOF (o filho
// saiu) e o unico fd registrado e o peer com POLLIN. Este teste
// isola o poll() do kernel nesse caso: socketpair, filho escreve
// "OK" e sai (fecha o peer), pai le o "OK" e faz poll(POLLIN,
// 5000) — o poll deve voltar na hora com POLLHUP (peer_died) ou
// no timeout (0). Se travar, o poll do kernel nao volta com peer
// fechado + timeout — e o timer do libevent nunca dispara porque
// o poll nunca volta.
// Uso: spdiag6 (deve imprimir SPDIAG6 ... PASS).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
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
    setvbuf(stdout, NULL, _IONBF, 0);
    long t0 = now_ms();
    int fails = 0;
    printf("SPDIAG6 inicio\n");
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG6 FAIL socketpair errno=%d\n", errno);
        return 1;
    }
    pid_t pid = fork();
    if (pid < 0) { printf("SPDIAG6 FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        close(sv[0]);
        sleep(1);
        ssize_t w = write(sv[1], "OK", 2);
        (void)w;
        _exit(0); // fecha o peer
    }
    close(sv[1]);
    // Espera o "OK" chegar (poll ate 5 s).
    struct pollfd pfd = { sv[0], POLLIN, 0 };
    long t1 = now_ms();
    int n = poll(&pfd, 1, 5000);
    printf("SPDIAG6 t=%ld poll1(OK) n=%d revents=0x%x dt=%ld\n", now_ms() - t0, n, pfd.revents, now_ms() - t1);
    if (n != 1 || !(pfd.revents & POLLIN)) { printf("SPDIAG6 FAIL poll1 sem POLLIN\n"); fails++; }
    char buf[8] = {0};
    ssize_t r = read(sv[0], buf, 7);
    printf("SPDIAG6 t=%ld read=%zd buf=[%s]\n", now_ms() - t0, r, buf);
    if (r != 2 || memcmp(buf, "OK", 2) != 0) { printf("SPDIAG6 FAIL read != OK\n"); fails++; }
    // O filho ja saiu (waitpid nao bloqueante p/ confirmar).
    int status = 0;
    pid_t w = waitpid(pid, &status, WNOHANG);
    printf("SPDIAG6 t=%ld waitpid-WNOHANG=%d status=%d (filho morto=%d)\n",
           now_ms() - t0, (int)w, status, w == pid);
    // Agora o peer esta fechado e nao ha dado: poll(POLLIN, 5000).
    // Esperado: volta na hora com POLLHUP (peer_died) OU volta em
    // ~5 s com 0. Se nao voltar, o poll trava — e o bug.
    pfd.events = POLLIN; pfd.revents = 0;
    t1 = now_ms();
    n = poll(&pfd, 1, 5000);
    long dt = now_ms() - t1;
    printf("SPDIAG6 t=%ld poll2(peer fechado) n=%d revents=0x%x dt=%ld\n", now_ms() - t0, n, pfd.revents, dt);
    if (n < 0) { printf("SPDIAG6 FAIL poll2 errno=%d\n", errno); fails++; }
    else if (n == 0 && dt >= 4000 && dt <= 8000) printf("SPDIAG6 poll2 voltou no timeout (ok)\n");
    else if (n >= 1 && (pfd.revents & (POLLHUP | POLLERR))) printf("SPDIAG6 poll2 voltou com HUP/ERR (ok)\n");
    else { printf("SPDIAG6 FAIL poll2 inesperado n=%d revents=0x%x dt=%ld\n", n, pfd.revents, dt); fails++; }
    // De novo, com POLLIN|POLLOUT (a forma do libevent antes do
    // comando ser enviado): o peer fechado deve dar HUP na hora.
    pfd.events = POLLIN | POLLOUT; pfd.revents = 0;
    t1 = now_ms();
    n = poll(&pfd, 1, 5000);
    dt = now_ms() - t1;
    printf("SPDIAG6 t=%ld poll3(IN|OUT, peer fechado) n=%d revents=0x%x dt=%ld\n", now_ms() - t0, n, pfd.revents, dt);
    if (n >= 1 && (pfd.revents & (POLLHUP | POLLERR))) printf("SPDIAG6 poll3 voltou com HUP/ERR (ok)\n");
    else if (n == 0 && dt >= 4000) printf("SPDIAG6 poll3 voltou no timeout (ok)\n");
    else { printf("SPDIAG6 FAIL poll3 inesperado n=%d revents=0x%x dt=%ld\n", n, pfd.revents, dt); fails++; }
    waitpid(pid, &status, 0);
    printf("SPDIAG6 failures=%d %s\n", fails, fails == 0 ? "PASS" : "FAIL");
    return fails == 0 ? 0 : 1;
}
