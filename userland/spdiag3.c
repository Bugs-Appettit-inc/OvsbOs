// /bin/spdiag3 — diagnostico do padrao de ESCRITA do cliente tmux.
// Pai: socketpair, fork; filho fecha sv[0], daemon(1,0), DORME 2s
// (servidor lento) e so entao LE de sv[1] (drena devagar, em
// pedacos de 1 KB) e responde "OK". O pai (como o cliente tmux)
// fecha sv[1], poe sv[0] em O_NONBLOCK e faz sendmsg em lotes com
// varios iovecs (9 iovecs + SCM_RIGHTS de 1 fd, depois 4 iovecs
// com um corpo de 9635 bytes — a mensagem IDENTIFY_ENVIRON do tmux),
// imprimindo o retorno/errno de cada sendmsg com timestamp, e
// depois poll+read p/ resposta. Se um sendmsg devolver 0 ou erro
// com o neto vivo, o bug do tmux esta na escrita (o msgbuf_write
// do imsg trata 0 como 'connection closed' e o cliente sai).
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <stdlib.h>
#include <fcntl.h>
#include <time.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <sys/uio.h>
#include <poll.h>

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int main(void) {
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG3 FAIL socketpair errno=%d\n", errno);
        return 1;
    }
    long t0 = now_ms();
    pid_t pid = fork();
    if (pid < 0) { printf("SPDIAG3 FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        close(sv[0]);
        if (daemon(1, 0) != 0) _exit(1);
        sleep(2); // servidor lento
        // Le devagar, como o servidor (que parseia bindings antes).
        char buf[1024];
        long total = 0;
        for (int i = 0; i < 20; i++) {
            ssize_t n = read(sv[1], buf, sizeof(buf));
            if (n <= 0) break;
            total += n;
            if (total >= 9900) break;
            usleep(50 * 1000);
        }
        printf("SPDIAG3 neto leu total=%ld\n", total);
        fflush(stdout);
        ssize_t w = write(sv[1], "OK", 2);
        if (w != 2) _exit(2);
        _exit(0);
    }
    close(sv[1]);
    int flags = fcntl(sv[0], F_GETFL, 0);
    fcntl(sv[0], F_SETFL, flags | O_NONBLOCK);

    // Lote 1: 9 iovecs pequenos + SCM_RIGHTS de 1 fd (stdin=0).
    char hdr[16]; memset(hdr, 'H', sizeof(hdr));
    char small[24]; memset(small, 's', sizeof(small));
    struct iovec iov1[9];
    for (int i = 0; i < 9; i++) { iov1[i].iov_base = (i == 0) ? hdr : small; iov1[i].iov_len = (i == 0) ? 16 : 24; }
    char cmsgbuf[CMSG_SPACE(sizeof(int))];
    memset(cmsgbuf, 0, sizeof(cmsgbuf));
    struct msghdr m1; memset(&m1, 0, sizeof(m1));
    m1.msg_iov = iov1; m1.msg_iovlen = 9;
    m1.msg_control = cmsgbuf; m1.msg_controllen = sizeof(cmsgbuf);
    struct cmsghdr *c = CMSG_FIRSTHDR(&m1);
    c->cmsg_len = CMSG_LEN(sizeof(int));
    c->cmsg_level = SOL_SOCKET; c->cmsg_type = SCM_RIGHTS;
    *(int *)CMSG_DATA(c) = 0;
    ssize_t n1 = sendmsg(sv[0], &m1, 0);
    printf("SPDIAG3 t=%ld sendmsg1=%zd errno=%d\n", now_ms() - t0, n1, errno);

    // Lote 2: 4 iovecs, o 3o com 9635 bytes (IDENTIFY_ENVIRON).
    static char big[9635]; memset(big, 'E', sizeof(big));
    char hdr2[16]; memset(hdr2, 'H', sizeof(hdr2));
    char mid[24]; memset(mid, 'm', sizeof(mid));
    struct iovec iov2[4];
    iov2[0].iov_base = hdr2; iov2[0].iov_len = 16;
    iov2[1].iov_base = mid; iov2[1].iov_len = 24;
    iov2[2].iov_base = big; iov2[2].iov_len = sizeof(big);
    iov2[3].iov_base = mid; iov2[3].iov_len = 24;
    struct msghdr m2; memset(&m2, 0, sizeof(m2));
    m2.msg_iov = iov2; m2.msg_iovlen = 4;
    ssize_t n2 = sendmsg(sv[0], &m2, 0);
    printf("SPDIAG3 t=%ld sendmsg2=%zd errno=%d (esperado ~9700 ou parcial)\n", now_ms() - t0, n2, errno);

    // O resto do lote 2 (se parcial): tenta de novo ate esgotar.
    // (o imsg faria isso via EV_WRITE; aqui e um loop simples.)
    // O fluxo concatenado e: hdr2[16] mid[24] big[9635] mid[24].
    long sent = (n2 > 0) ? n2 : 0;
    long want = 16 + 24 + 9635 + 24;
    int tries = 0;
    while (sent < want && tries < 50) {
        long off = sent;
        void *base; long left;
        if (off < 16) { base = (char *)hdr2 + off; left = 16 - off; }
        else if (off < 40) { base = (char *)mid + (off - 16); left = 40 - off; }
        else if (off < 9675) { base = big + (off - 40); left = 9675 - off; }
        else { base = (char *)mid + (off - 9675); left = 9699 - off; }
        struct iovec iv; iv.iov_base = base; iv.iov_len = left;
        struct msghdr m; memset(&m, 0, sizeof(m));
        m.msg_iov = &iv; m.msg_iovlen = 1;
        ssize_t n = sendmsg(sv[0], &m, 0);
        printf("SPDIAG3 t=%ld sendmsg2b=%zd errno=%d sent=%ld\n", now_ms() - t0, n, errno, sent);
        if (n <= 0) break;
        sent += n;
        tries++;
    }

    // Espera a resposta do neto.
    int got = 0;
    for (int i = 0; i < 40; i++) {
        struct pollfd pfd = { sv[0], POLLIN, 0 };
        int pr = poll(&pfd, 1, 100);
        if (pr > 0 && (pfd.revents & POLLIN)) {
            char buf[8] = {0};
            ssize_t n = read(sv[0], buf, 7);
            printf("SPDIAG3 t=%ld read=%zd buf=[%s] errno=%d\n", now_ms() - t0, n, buf, errno);
            if (n == 2 && memcmp(buf, "OK", 2) == 0) got = 1;
            break;
        }
        if (pr > 0 && (pfd.revents & (POLLERR | POLLHUP)) && !(pfd.revents & POLLIN)) {
            printf("SPDIAG3 t=%ld HUP-SEM-DADO revents=0x%x\n", now_ms() - t0, pfd.revents);
            break;
        }
        usleep(100 * 1000);
    }
    int status = 0;
    waitpid(pid, &status, 0);
    printf("SPDIAG3 sent=%ld want=%ld got=%d status=%d %s\n",
           sent, want, got, status,
           (sent >= want && got) ? "PASS" : "FAIL");
    return (sent >= want && got) ? 0 : 1;
}
