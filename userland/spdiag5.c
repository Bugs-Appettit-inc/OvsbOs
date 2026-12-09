// /bin/spdiag5 — diagnostico do epoll do kernel (item 32, tmux).
//
// Replica a sequencia do libevent SEM o libevent: socketpair +
// rajada sincrona + epoll_create + ADD (IN|OUT) + wait (deve
// devolver OUT) + DEL + ADD + wait (deve devolver OUT de novo) +
// MOD (IN so) + wait (nao deve devolver nada com timeout 0) +
// MOD (IN|OUT) + wait (deve devolver OUT).
// Se o 2o wait nao devolver OUT, o bug esta no epoll_ctl/epoll_wait
// do kernel (a re-registro some). Se devolver, o epoll do kernel
// esta exonerado e o bug esta no uso que o libevent faz dele
// (event_del/event_set/event_add dentro do callback).
// Uso: spdiag5 (deve imprimir SPDIAG5 ... PASS).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <time.h>
#include <sys/socket.h>
#include <sys/epoll.h>
#include <sys/wait.h>
#include <sys/uio.h>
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
    printf("SPDIAG5 inicio\n");
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG5 FAIL socketpair errno=%d\n", errno);
        return 1;
    }
    pid_t pid = fork();
    if (pid < 0) { printf("SPDIAG5 FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        close(sv[0]);
        sleep(1);
        char buf[1024];
        long got = 0;
        long deadline = now_ms() + 30000;
        while (now_ms() < deadline && got < 6100) {
            struct pollfd pfd = { sv[1], POLLIN, 0 };
            int pr = poll(&pfd, 1, 200);
            if (pr > 0 && (pfd.revents & POLLIN)) {
                ssize_t n = read(sv[1], buf, sizeof(buf));
                if (n <= 0) break;
                got += n;
                usleep(50 * 1000);
            } else if (pr > 0 && (pfd.revents & (POLLERR | POLLHUP))) break;
        }
        printf("SPDIAG5 filho got=%ld (want 6100)\n", got);
        fflush(stdout);
        _exit(got >= 6100 ? 0 : 3);
    }
    close(sv[1]);
    // Rajada sincrona (enche o anel de 4 KB; o filho drena a 1 s).
    static char big[6000];
    memset(big, 'I', sizeof(big));
    long sent = 0, want = 6000;
    while (sent < want) {
        ssize_t n = write(sv[0], big + sent, want - sent);
        if (n <= 0) { printf("SPDIAG5 t=%ld rajada write=%zd errno=%d sent=%ld FAIL\n", now_ms() - t0, n, errno, sent); break; }
        sent += n;
    }
    printf("SPDIAG5 t=%ld rajada sent=%ld\n", now_ms() - t0, sent);
    if (sent < want) { printf("SPDIAG5 FAIL rajada incompleta\n"); return 1; }

    int epfd = epoll_create1(EPOLL_CLOEXEC);
    if (epfd < 0) { printf("SPDIAG5 FAIL epoll_create1 errno=%d\n", errno); return 1; }
    printf("SPDIAG5 epfd=%d\n", epfd);
    struct epoll_event epev, evs[4];
    memset(&epev, 0, sizeof(epev));
    epev.data.fd = sv[0];
    epev.events = EPOLLIN | EPOLLOUT;
    int r = epoll_ctl(epfd, EPOLL_CTL_ADD, sv[0], &epev);
    printf("SPDIAG5 t=%ld ADD(IN|OUT) r=%d errno=%d\n", now_ms() - t0, r, errno);
    if (r != 0) { printf("SPDIAG5 FAIL ADD\n"); fails++; }
    // 1o wait: o anel esta cheio (filho drena 1 KB/50 ms) — OUT
    // deve aparecer quando houver espaco (ate 2 s de espera).
    int n = epoll_wait(epfd, evs, 4, 2000);
    printf("SPDIAG5 t=%ld wait1 n=%d ev0=%s%s errno=%d\n", now_ms() - t0, n,
           n > 0 && (evs[0].events & EPOLLIN) ? "IN " : "",
           n > 0 && (evs[0].events & EPOLLOUT) ? "OUT" : "", errno);
    if (n <= 0 || !(evs[0].events & EPOLLOUT)) { printf("SPDIAG5 FAIL wait1 sem OUT\n"); fails++; }

    // Re-registro (a sequencia do libevent dentro do callback).
    r = epoll_ctl(epfd, EPOLL_CTL_DEL, sv[0], &epev);
    printf("SPDIAG5 t=%ld DEL r=%d errno=%d\n", now_ms() - t0, r, errno);
    if (r != 0) { printf("SPDIAG5 FAIL DEL\n"); fails++; }
    r = epoll_ctl(epfd, EPOLL_CTL_ADD, sv[0], &epev);
    printf("SPDIAG5 t=%ld ADD2(IN|OUT) r=%d errno=%d\n", now_ms() - t0, r, errno);
    if (r != 0) { printf("SPDIAG5 FAIL ADD2\n"); fails++; }
    n = epoll_wait(epfd, evs, 4, 2000);
    printf("SPDIAG5 t=%ld wait2 n=%d ev0=%s%s errno=%d\n", now_ms() - t0, n,
           n > 0 && (evs[0].events & EPOLLIN) ? "IN " : "",
           n > 0 && (evs[0].events & EPOLLOUT) ? "OUT" : "", errno);
    if (n <= 0 || !(evs[0].events & EPOLLOUT)) { printf("SPDIAG5 FAIL wait2 sem OUT (re-registro sumiu)\n"); fails++; }

    // MOD p/ IN so: nao deve devolver nada (timeout 0, sem dado p/ ler).
    epev.events = EPOLLIN;
    r = epoll_ctl(epfd, EPOLL_CTL_MOD, sv[0], &epev);
    printf("SPDIAG5 t=%ld MOD(IN) r=%d errno=%d\n", now_ms() - t0, r, errno);
    if (r != 0) { printf("SPDIAG5 FAIL MOD\n"); fails++; }
    n = epoll_wait(epfd, evs, 4, 0);
    printf("SPDIAG5 t=%ld wait3(IN,timeout 0) n=%d errno=%d\n", now_ms() - t0, n, errno);
    if (n != 0) { printf("SPDIAG5 FAIL wait3 devolveu %d (esperava 0)\n", n); fails++; }

    // MOD de volta p/ IN|OUT: OUT deve voltar.
    epev.events = EPOLLIN | EPOLLOUT;
    r = epoll_ctl(epfd, EPOLL_CTL_MOD, sv[0], &epev);
    printf("SPDIAG5 t=%ld MOD2(IN|OUT) r=%d errno=%d\n", now_ms() - t0, r, errno);
    if (r != 0) { printf("SPDIAG5 FAIL MOD2\n"); fails++; }
    n = epoll_wait(epfd, evs, 4, 2000);
    printf("SPDIAG5 t=%ld wait4 n=%d ev0=%s%s errno=%d\n", now_ms() - t0, n,
           n > 0 && (evs[0].events & EPOLLIN) ? "IN " : "",
           n > 0 && (evs[0].events & EPOLLOUT) ? "OUT" : "", errno);
    if (n <= 0 || !(evs[0].events & EPOLLOUT)) { printf("SPDIAG5 FAIL wait4 sem OUT\n"); fails++; }

    int status = 0;
    waitpid(pid, &status, 0);
    printf("SPDIAG5 filho status=%d\n", status);
    printf("SPDIAG5 failures=%d %s\n", fails, fails == 0 ? "PASS" : "FAIL");
    return fails == 0 ? 0 : 1;
}
