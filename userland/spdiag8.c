// /bin/spdiag8 — fcntl O_NONBLOCK no kernel (item 32).
//
// A corrida 21 do evtest2 abortou (rc=-6, SIGABRT) no assert do
// libevent: event_debug_assert_socket_nonblocking_ (event.c:385)
// — fcntl(fd, F_GETFL) nao devolve O_NONBLOCK num fd que o
// libevent acabou de por em nao-bloqueante (evutil_make_internal_
// pipe_: pipe2(O_NONBLOCK) ou pipe()+F_SETFL, ou socketpair()+
// F_SETFL). Se o O_NONBLOCK nao "pega" no kernel, os fds do
// tmux (que o proc.c poe em nao-bloqueante) ficam BLOQUEANTES
// e um read/write no callback do libevent bloqueia o loop para
// sempre — o wedge. Testa: pipe, pipe2, socketpair, e um fd
// regular; F_SETFL O_NONBLOCK e rele F_GETFL; e um read num
// pipe vazio nao-bloqueante (tem que dar EAGAIN, nao bloquear).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <fcntl.h>
#include <time.h>
#include <sys/socket.h>
#include <poll.h>

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static int test_fd(const char *nome, int fd) {
    int f0 = fcntl(fd, F_GETFL);
    printf("SPDIAG8 %s F_GETFL inicial=0x%x O_NONBLOCK=%d\n", nome, f0, (f0 & O_NONBLOCK) != 0);
    if (fcntl(fd, F_SETFL, f0 | O_NONBLOCK) != 0) {
        printf("SPDIAG8 %s F_SETFL falhou errno=%d\n", nome, errno);
        return 1;
    }
    int f1 = fcntl(fd, F_GETFL);
    printf("SPDIAG8 %s F_GETFL apos SETFL=0x%x O_NONBLOCK=%d\n", nome, f1, (f1 & O_NONBLOCK) != 0);
    if (!(f1 & O_NONBLOCK)) {
        printf("SPDIAG8 %s FAIL: O_NONBLOCK nao pegou\n", nome);
        return 1;
    }
    printf("SPDIAG8 %s ok\n", nome);
    return 0;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("SPDIAG8 inicio\n");
    int fails = 0;
    // pipe()
    int p[2];
    if (pipe(p) == 0) {
        fails += test_fd("pipe[0]", p[0]);
        fails += test_fd("pipe[1]", p[1]);
        // read num pipe vazio nao-bloqueante: tem que dar EAGAIN.
        char b[4];
        long t1 = now_ms();
        ssize_t n = read(p[0], b, sizeof(b));
        long dt = now_ms() - t1;
        printf("SPDIAG8 read pipe vazio n=%zd errno=%d dt=%ld (quer EAGAIN=11, dt~0)\n", n, errno, dt);
        if (n != -1 || errno != EAGAIN) { printf("SPDIAG8 read pipe vazio FAIL\n"); fails++; }
        close(p[0]); close(p[1]);
    } else { printf("SPDIAG8 pipe() falhou errno=%d\n", errno); fails++; }
    // pipe2(O_NONBLOCK)
    int p2[2];
    if (pipe2(p2, O_NONBLOCK) == 0) {
        int f = fcntl(p2[0], F_GETFL);
        printf("SPDIAG8 pipe2 O_NONBLOCK F_GETFL=0x%x O_NONBLOCK=%d\n", f, (f & O_NONBLOCK) != 0);
        if (!(f & O_NONBLOCK)) { printf("SPDIAG8 pipe2 FAIL\n"); fails++; }
        close(p2[0]); close(p2[1]);
    } else { printf("SPDIAG8 pipe2() falhou errno=%d (pode nao existir)\n", errno); }
    // socketpair
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0) {
        fails += test_fd("socketpair[0]", sv[0]);
        fails += test_fd("socketpair[1]", sv[1]);
        char b[4];
        long t1 = now_ms();
        ssize_t n = read(sv[0], b, sizeof(b));
        long dt = now_ms() - t1;
        printf("SPDIAG8 read socket vazio n=%zd errno=%d dt=%ld (quer EAGAIN=11, dt~0)\n", n, errno, dt);
        if (n != -1 || errno != EAGAIN) { printf("SPDIAG8 read socket vazio FAIL\n"); fails++; }
        close(sv[0]); close(sv[1]);
    } else { printf("SPDIAG8 socketpair falhou errno=%d\n", errno); fails++; }
    printf("SPDIAG8 failures=%d %s\n", fails, fails == 0 ? "PASS" : "FAIL");
    return fails != 0;
}
