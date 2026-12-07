// /bin/sptest — socketpair + fork + daemon (tmux) refcount.
// Pai: socketpair, fork; filho fecha sv[0], chama daemon(1,0); o neto
// escreve "OK" em sv[1] e sai. O pai fecha sv[1], dorme 1s (o
// intermediario ja saiu) e le sv[0]: "OK" = PASS, EOF = FAIL (o
// _exit do intermediario destruiu o endpoint — refcount do fork).
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <stdlib.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <poll.h>

int main(void) {
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPTEST FAIL socketpair errno=%d\n", errno);
        return 1;
    }
    pid_t pid = fork();
    if (pid < 0) { printf("SPTEST FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        close(sv[0]);
        if (daemon(1, 0) != 0) {
            printf("SPTEST FAIL daemon errno=%d\n", errno);
            _exit(1);
        }
        const char *m = "OK";
        ssize_t w = write(sv[1], m, 2);
        if (w != 2) _exit(2);
        _exit(0);
    }
    close(sv[1]);
    sleep(1);
    struct pollfd pfd = { sv[0], POLLIN, 0 };
    int pr = poll(&pfd, 1, 3000);
    if (pr <= 0) {
        printf("SPTEST FAIL poll=%d errno=%d (neto nao escreveu)\n", pr, errno);
        return 1;
    }
    char buf[8] = {0};
    ssize_t n = read(sv[0], buf, 7);
    if (n == 2 && memcmp(buf, "OK", 2) == 0) {
        printf("SPTEST PASS\n");
        return 0;
    }
    printf("SPTEST FAIL read=%zd buf=[%s] errno=%d\n", n, buf, errno);
    return 1;
}
