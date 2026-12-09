// /bin/spdiag4 — diagnostico do padrao do cliente tmux (item 32).
//
// Parte A (deterministica, sem corrida): o poll() volta a reportar
// POLLOUT depois que o anel de 4 KB do socket enche e e drenado?
// O cliente tmux enche o anel com o identify (~6 KB, flush sincrono)
// e so depois manda o MSG_COMMAND via EV_WRITE (poll POLLOUT). Se o
// POLLOUT nao voltar apos o dreno, o comando nunca sai — e esse e o
// wedge. Testa: enche 4095, poll POLLOUT (espera 0), drena tudo, poll
// POLLOUT (espera POLLOUT), e o mesmo com wrap (4000/4000/4000) e
// dreno parcial (4095, le 100, poll). Repete 20x.
//
// Parte B (padrao tmux): rajada sincrona de ~6,1 KB em ~90 iovecs
// (identify, com 1 SCM_RIGHTS) + 49 bytes ("comando") enviados SO
// via poll(POLLIN|POLLOUT) em loop, como o EV_WRITE do libevent.
// O filho (servidor lento) dorme 1 s, le devagar (1 KB / 50 ms) e
// conta os bytes 'I' (identify) e 'C' (comando). Se o 'C' nao
// chegar, o flush por poll falhou — mesmo que a parte A passe, o
// bug esta no caminho sendmsg-via-poll (e nao no POLLOUT em si).
//
// Parte C (forma do libevent): poll com 2 fds (peer + socketpair de
// sinais parado) — ver part_c.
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

static int failures = 0;

static void check_pollout(const char *tag, int fd, int want) {
    struct pollfd pfd = { fd, POLLOUT, 0 };
    int pr = poll(&pfd, 1, 0);
    int got = (pr > 0 && (pfd.revents & POLLOUT)) ? 1 : 0;
    // So imprime quando FALHA: 20 rounds x 6 linhas estouram o
    // despejo do toolstest (4000 bytes) e as partes B/C somem.
    if (got != want) {
        printf("SPDIAG4 A %s poll=%d revents=0x%x want=%d got=%d FAIL\n",
               tag, pr, pfd.revents, want, got);
        failures++;
    }
}

static void drain_all(int fd, long want) {
    char buf[1024];
    long total = 0;
    while (total < want) {
        ssize_t n = read(fd, buf, sizeof(buf));
        if (n <= 0) break;
        total += n;
    }
    // So imprime quando FALHA (mesmo motivo do check_pollout:
    // 20 rounds estouram o despejo do toolstest).
    if (total != want) {
        printf("SPDIAG4 A dreno total=%ld want=%ld FAIL\n", total, want);
        failures++;
    }
}

static void part_a(void) {
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG4 A FAIL socketpair errno=%d\n", errno);
        failures++;
        return;
    }
    static char fill[4095];
    memset(fill, 'F', sizeof(fill));
    char buf[1024];
    for (int round = 0; round < 20; round++) {
        // Enche o anel ate o maximo (4095 = BUF_SIZE-1).
        ssize_t w = write(sv[0], fill, sizeof(fill));
        if (w != (ssize_t)sizeof(fill)) {
            printf("SPDIAG4 A round=%d write-cheio=%zd errno=%d FAIL\n",
                   round, w, errno);
            failures++;
            break;
        }
        check_pollout("cheio", sv[0], 0);
        // Dreno parcial: 100 bytes ja devolvem o POLLOUT?
        ssize_t r = read(sv[1], buf, 100);
        if (r != 100) {
            printf("SPDIAG4 A round=%d read-parcial=%zd FAIL\n", round, r);
            failures++;
            break;
        }
        check_pollout("parcial-100", sv[0], 1);
        // Drena o resto e confere o POLLOUT de novo.
        drain_all(sv[1], (long)sizeof(fill) - 100);
        check_pollout("vazio", sv[0], 1);
        // Wrap: 4000 (head avanca), drena, 4000 (head da a volta).
        w = write(sv[0], fill, 4000);
        if (w != 4000) {
            printf("SPDIAG4 A round=%d write-wrap1=%zd FAIL\n", round, w);
            failures++;
            break;
        }
        drain_all(sv[1], 4000);
        w = write(sv[0], fill, 4000);
        if (w != 4000) {
            printf("SPDIAG4 A round=%d write-wrap2=%zd FAIL\n", round, w);
            failures++;
            break;
        }
        check_pollout("wrap-cheio-quase", sv[0], 1);
        drain_all(sv[1], 4000);
        check_pollout("wrap-vazio", sv[0], 1);
    }
    close(sv[0]);
    close(sv[1]);
    printf("SPDIAG4 A fim failures=%d\n", failures);
}

static void part_b(void) {
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG4 B FAIL socketpair errno=%d\n", errno);
        failures++;
        return;
    }
    long t0 = now_ms();
    pid_t pid = fork();
    if (pid < 0) {
        printf("SPDIAG4 B FAIL fork errno=%d\n", errno);
        failures++;
        return;
    }
    if (pid == 0) {
        close(sv[0]);
        sleep(1); // servidor lento (parse de bindings)
        char buf[1024];
        long got_i = 0, got_c = 0;
        long deadline = now_ms() + 30000;
        while (now_ms() < deadline && (got_i < 6100 || got_c < 49)) {
            struct pollfd pfd = { sv[1], POLLIN, 0 };
            int pr = poll(&pfd, 1, 200);
            if (pr > 0 && (pfd.revents & POLLIN)) {
                ssize_t n = read(sv[1], buf, sizeof(buf));
                if (n <= 0) break;
                for (ssize_t i = 0; i < n; i++) {
                    if (buf[i] == 'I') got_i++;
                    else if (buf[i] == 'C') got_c++;
                }
                usleep(50 * 1000); // le devagar, como o servidor
            } else if (pr > 0 && (pfd.revents & (POLLERR | POLLHUP))) {
                printf("SPDIAG4 B filho HUP revents=0x%x i=%ld c=%ld\n",
                       pfd.revents, got_i, got_c);
                break;
            }
        }
        printf("SPDIAG4 B filho i=%ld c=%ld (want 6100/49)\n", got_i, got_c);
        fflush(stdout);
        if (got_i >= 6100 && got_c >= 49) {
            ssize_t w = write(sv[1], "OK", 2);
            if (w != 2) _exit(2);
        }
        _exit((got_i >= 6100 && got_c >= 49) ? 0 : 3);
    }
    close(sv[1]);
    // Rajada sincrona (identify): ~90 iovecs, ~6100 bytes, 1 fd.
    static char big[6000];
    memset(big, 'I', sizeof(big));
    char hdr[16]; memset(hdr, 'I', sizeof(hdr));
    char small[24]; memset(small, 'I', sizeof(small));
    struct iovec iov[90];
    long off = 0;
    for (int i = 0; i < 90; i++) {
        if (i == 0) { iov[i].iov_base = hdr; iov[i].iov_len = 16; off += 16; }
        else if (i == 1) { iov[i].iov_base = small; iov[i].iov_len = 24; off += 24; }
        else if (i == 2) { iov[i].iov_base = big; iov[i].iov_len = 6000; off += 6000; }
        else { iov[i].iov_base = small; iov[i].iov_len = 1; off += 1; }
    }
    // off = 16+24+6000+87 = 6127; ajusta o ultimo p/ fechar 6100.
    iov[89].iov_len = 1; // mantem; total 6127, o filho aceita >=6100
    char cmsgbuf[CMSG_SPACE(sizeof(int))];
    memset(cmsgbuf, 0, sizeof(cmsgbuf));
    struct msghdr m1; memset(&m1, 0, sizeof(m1));
    m1.msg_iov = iov; m1.msg_iovlen = 90;
    m1.msg_control = cmsgbuf; m1.msg_controllen = sizeof(cmsgbuf);
    struct cmsghdr *c = CMSG_FIRSTHDR(&m1);
    c->cmsg_len = CMSG_LEN(sizeof(int));
    c->cmsg_level = SOL_SOCKET; c->cmsg_type = SCM_RIGHTS;
    *(int *)CMSG_DATA(c) = 0;
    // sendmsg sincrono em loop (o imsg_flush do cliente): repete
    // ate esgotar os iovecs, como o msgbuf_write faria por EV_WRITE.
    // Aqui e propositalmente SINCRONO (o proc_flush_peer do tmux).
    long sent = 0, want = 6127;
    int tries = 0;
    while (sent < want && tries < 200) {
        // Reconstroi o sendmsg a partir de `sent` (1 iovec por vez,
        // simples; o ponto e encher o anel e deixar o filho drenar).
        long o = sent;
        void *base; long left;
        if (o < 16) { base = (char *)hdr + o; left = 16 - o; }
        else if (o < 40) { base = (char *)small + (o - 16); left = 40 - o; }
        else if (o < 6040) { base = big + (o - 40); left = 6040 - o; }
        else { base = (char *)small; left = want - o; if (left > 1) left = 1; }
        struct iovec iv; iv.iov_base = base; iv.iov_len = left;
        struct msghdr m; memset(&m, 0, sizeof(m));
        m.msg_iov = &iv; m.msg_iovlen = 1;
        if (sent == 0) { m.msg_control = cmsgbuf; m.msg_controllen = sizeof(cmsgbuf); }
        ssize_t n = sendmsg(sv[0], &m, 0);
        if (n <= 0) {
            printf("SPDIAG4 B t=%ld sendmsg-rajada=%zd errno=%d sent=%ld FAIL\n",
                   now_ms() - t0, n, errno, sent);
            break;
        }
        sent += n;
        tries++;
    }
    printf("SPDIAG4 B t=%ld rajada sent=%ld want=%ld\n", now_ms() - t0, sent, want);
    if (sent < want) failures++;
    // "Comando" (49 bytes 'C'): SO via poll(POLLIN|POLLOUT), como o
    // EV_WRITE do libevent. Sem write direto, sem busy loop. O loop
    // e por TEMPO (30 s), nao por iteracoes: o poll volta na hora
    // quando o POLLOUT esta pronto, entao 200 iteracoes se esgotam
    // em ~1 s — antes do filho lento (1 s de sleep + leitura a
    // 1 KB/50 ms) escrever o "OK" — e o check marcava FAIL com o
    // filho tendo recebido tudo (bug do teste, corrida 8). O send
    // parcial (anel quase cheio) reenvia SO o resto (offset).
    static char cmd[49];
    memset(cmd, 'C', sizeof(cmd));
    int cmd_sent = 0, cmd_off = 0, got_ok = 0, pollouts = 0, polls = 0;
    long t_end = now_ms() + 30000;
    while (now_ms() < t_end && !got_ok) {
        struct pollfd pfd = { sv[0], POLLIN | POLLOUT, 0 };
        int pr = poll(&pfd, 1, 100);
        polls++;
        if (pr < 0) {
            printf("SPDIAG4 B t=%ld poll errno=%d FAIL\n", now_ms() - t0, errno);
            failures++;
            break;
        }
        if (pr == 0) continue;
        if (pfd.revents & POLLOUT) {
            pollouts++;
            if (!cmd_sent) {
                struct iovec iv; iv.iov_base = cmd + cmd_off; iv.iov_len = sizeof(cmd) - cmd_off;
                struct msghdr m; memset(&m, 0, sizeof(m));
                m.msg_iov = &iv; m.msg_iovlen = 1;
                ssize_t n = sendmsg(sv[0], &m, 0);
                printf("SPDIAG4 B t=%ld EV_WRITE pollout#%d sendmsg-cmd=%zd errno=%d\n",
                       now_ms() - t0, pollouts, n, errno);
                if (n > 0) {
                    cmd_off += (int)n;
                    if (cmd_off >= (int)sizeof(cmd)) cmd_sent = 1;
                }
                else if (n < 0) { failures++; break; }
            }
        }
        if (pfd.revents & POLLIN) {
            char buf[8] = {0};
            ssize_t n = read(sv[0], buf, 7);
            if (n == 2 && memcmp(buf, "OK", 2) == 0) got_ok = 1;
        }
        if ((pfd.revents & (POLLERR | POLLHUP)) && !(pfd.revents & POLLIN)) {
            printf("SPDIAG4 B t=%ld HUP-SEM-DADO revents=0x%x cmd_sent=%d\n",
                   now_ms() - t0, pfd.revents, cmd_sent);
            break;
        }
    }
    int status = 0;
    waitpid(pid, &status, 0);
    printf("SPDIAG4 B polls=%d pollouts=%d cmd_sent=%d got_ok=%d filho_status=%d %s\n",
           polls, pollouts, cmd_sent, got_ok, status,
           (cmd_sent && got_ok && status == 0) ? "PASS" : "FAIL");
    if (!(cmd_sent && got_ok && status == 0)) failures++;
}

// Parte C (forma do libevent): o poll do cliente tmux tem >= 2 fds
// (o socketpair do peer + o socketpair interno de sinais do
// libevent, parado). Se o poll com 1 fd volta o POLLOUT (parte A)
// mas com 2 fds nao volta nunca, o wedge esta no do_poll com
// nfds > 1 — e nao no anel nem no sendmsg. Testa: controle com
// 1 fd (tem que voltar POLLOUT de imediato) e depois com 2 fds
// (peer POLLOUT + sinal POLLIN parado), 50 tentativas de 100 ms.
static void part_c(void) {
    int sv[2], sg[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0 ||
        socketpair(AF_UNIX, SOCK_STREAM, 0, sg) != 0) {
        printf("SPDIAG4 C FAIL socketpair errno=%d\n", errno);
        failures++;
        return;
    }
    // Controle: 1 fd, anel vazio — POLLOUT tem que voltar de imediato.
    struct pollfd one = { sv[0], POLLOUT, 0 };
    int pr1 = poll(&one, 1, 100);
    int ok1 = (pr1 > 0 && (one.revents & POLLOUT)) ? 1 : 0;
    printf("SPDIAG4 C controle-1fd poll=%d revents=0x%x ok=%d\n",
           pr1, one.revents, ok1);
    if (!ok1) failures++;
    // 2 fds: peer (POLLOUT, anel vazio) + sinal parado (POLLIN).
    int outs = 0;
    for (int i = 0; i < 50; i++) {
        struct pollfd pf[2];
        pf[0].fd = sv[0]; pf[0].events = POLLIN | POLLOUT; pf[0].revents = 0;
        pf[1].fd = sg[0]; pf[1].events = POLLIN; pf[1].revents = 0;
        int pr = poll(pf, 2, 100);
        if (pr > 0 && (pf[0].revents & POLLOUT)) outs++;
        else if (pr < 0) {
            printf("SPDIAG4 C poll errno=%d FAIL\n", errno);
            failures++;
            break;
        }
    }
    printf("SPDIAG4 C 2fd pollouts=%d/50 %s\n", outs,
           (outs > 0) ? "ok" : "FAIL");
    if (outs == 0) failures++;
    close(sv[0]); close(sv[1]); close(sg[0]); close(sg[1]);
    printf("SPDIAG4 C fim failures=%d\n", failures);
}

// Parte D (timeout -1): o libevent chama poll(..., -1) quando nao
// ha timers — e o caso do cliente/servidor tmux no loop. As partes
// A/B/C usam timeout finito (0/100); se o kernel tratar o -1 de
// forma errada (ex.: como 0, ou o loop de iteracoes nunca rechecar
// o ready), so esta parte pega. O anel esta VAZIO (gravavel), entao
// o poll(-1) tem que voltar DE IMEDIATO com POLLOUT. Roda num filho
// com watchdog do pai (10 s): se o poll(-1) travar, o pai mata o
// filho e marca FAIL em vez de travar a suite.
static void part_d(void) {
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("SPDIAG4 D FAIL socketpair errno=%d\n", errno);
        failures++;
        return;
    }
    pid_t pid = fork();
    if (pid < 0) {
        printf("SPDIAG4 D FAIL fork errno=%d\n", errno);
        failures++;
        return;
    }
    if (pid == 0) {
        struct pollfd pfd = { sv[0], POLLIN | POLLOUT, 0 };
        int pr = poll(&pfd, 1, -1);
        printf("SPDIAG4 D filho poll-menos1 pr=%d revents=0x%x\n",
               pr, pfd.revents);
        fflush(stdout);
        _exit((pr > 0 && (pfd.revents & POLLOUT)) ? 0 : 1);
    }
    close(sv[0]); close(sv[1]);
    int status = 0, done = 0;
    for (int i = 0; i < 100 && !done; i++) {
        pid_t w = waitpid(pid, &status, 1); // WNOHANG
        if (w == pid) done = 1;
        else usleep(100 * 1000);
    }
    if (!done) {
        kill(pid, 9);
        waitpid(pid, &status, 0);
        printf("SPDIAG4 D poll(-1) TRAVADO (watchdog 10 s) FAIL\n");
        failures++;
        return;
    }
    printf("SPDIAG4 D filho status=%d %s\n", status,
           (status == 0) ? "ok" : "FAIL");
    if (status != 0) failures++;
    printf("SPDIAG4 D fim failures=%d\n", failures);
}

int main(void) {
    // Saida sem buffer: se o programa morrer com SIGSEGV, os
    // printfs ja emitidos chegam ao arquivo (com buffer cheio, o
    // conteudo se perde no crash e o "saida do filho" sai vazio).
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("SPDIAG4 inicio\n");
    part_a();
    printf("SPDIAG4 parte A fim failures=%d\n", failures);
    part_b();
    part_c();
    part_d();
    printf("SPDIAG4 failures=%d %s\n", failures,
           (failures == 0) ? "PASS" : "FAIL");
    return (failures == 0) ? 0 : 1;
}
