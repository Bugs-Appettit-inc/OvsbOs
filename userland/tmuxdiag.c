// /bin/tmuxdiag — diagnostico do wedge do servidor tmux (item 32).
//
// Replica passo a passo o que o server_start do tmux 3.5a faz, com
// um print apos cada passo. O filho (daemon) escreve os passos no
// socketpair herdado (a stdout dele vira /dev/null no daemon); o pai
// le e imprime. Se o filho travar, o pai imprime ate onde chegou e
// sai com FAIL — o ultimo passo impresso e o culpado.
//
// Passos (server.c/proc.c do tmux 3.5a):
//   1. event_base_new + 8 eventos de sinal (como o cliente tmux)
//   2. sigfillset + sigprocmask(SIG_BLOCK) (server_start)
//   3. socketpair + fork + daemon(1,0) (proc_fork_and_daemon)
//   4. sigaction(SIGPIPE/SIGTSTP, DFL) + event_del x8
//      (proc_clear_signals)
//   5. event_reinit(base)
//   6. uname (proc_start) + abrir log em /tmp
//   7. sigaction(SIGPIPE,...IGN) + signal_set/add x8 (proc_set_signals)
//   8. socket/bind/listen em /tmp/tmuxdiag-sock (server_create_socket)
//   9. poll no socketpair (o pai escreve PING; o servidor precisa
//      acordar — e o que o loop do tmux faz com o fd do cliente)
//  10. event_base_loop(EVLOOP_ONCE) com um timer de 1s
//
// Uso: tmuxdiag (imprime TMUXDIAG PASS ou o ultimo passo + TIMEOUT).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <signal.h>
#include <poll.h>
#include <time.h>
#include <fcntl.h>
#include <sys/wait.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/utsname.h>
#include <event2/event.h>

static int pairfd = -1; // filho: escreve os passos aqui

static void step(const char *s) {
    char b[128];
    int n = snprintf(b, sizeof b, "STEP %s\n", s);
    if (pairfd >= 0) {
        ssize_t w = write(pairfd, b, (size_t)n);
        (void)w;
    }
    // Espelho em arquivo (o daemon fecha 0/1/2, mas o open aqui e
    // novo a cada passo; se o socketpair for o problema, o arquivo
    // continua mostrando ate onde o filho chegou).
    int fd = open("/tmp/tmuxdiag-child.log", O_WRONLY | O_CREAT | O_APPEND, 0644);
    if (fd >= 0) {
        ssize_t w = write(fd, b, (size_t)n);
        (void)w;
        close(fd);
    }
}

static void on_signal(evutil_socket_t fd, short what, void *arg) { (void)fd; (void)what; (void)arg; }
static void on_timer(evutil_socket_t fd, short what, void *arg) { (void)fd; (void)what; (void)arg; }

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    // Mede o timeout do poll() com relogio monotonico: um poll de
    // 2000 ms num pipe vazio tem que demorar ~2000 ms. O poll do
    // ORRA conta o timeout em iteracoes de scheduler() (cada uma e
    // so uma troca de contexto) — se voltar em poucos ms, o timeout
    // e falso e todo timer do libevent (e do tmux) gira em falso.
    {
        int pp[2];
        if (pipe(pp) == 0) {
            struct pollfd pfd = { pp[0], POLLIN, 0 };
            long t0 = now_ms();
            int pr = poll(&pfd, 1, 2000);
            long el = now_ms() - t0;
            printf("TMUXDIAG poll-2s: pr=%d elapsed=%ldms (esperado ~2000)\n", pr, el);
            close(pp[0]);
            close(pp[1]);
        } else printf("TMUXDIAG poll-2s: pipe falhou errno=%d\n", errno);
    }
    struct event_base *base = event_base_new();
    if (base == NULL) { printf("TMUXDIAG FAIL event_base_new errno=%d\n", errno); return 1; }
    printf("TMUXDIAG base ok metodo=%s\n", event_base_get_method(base));
    int sigs[8] = { SIGINT, SIGHUP, SIGCHLD, SIGCONT, SIGTERM, SIGUSR1, SIGUSR2, SIGWINCH };
    struct event *sev[8];
    for (int i = 0; i < 8; i++) {
        sev[i] = evsignal_new(base, sigs[i], on_signal, NULL);
        if (sev[i] == NULL) { printf("TMUXDIAG FAIL evsignal_new %d errno=%d\n", sigs[i], errno); return 1; }
        if (evsignal_add(sev[i], NULL) != 0) { printf("TMUXDIAG FAIL evsignal_add %d errno=%d\n", sigs[i], errno); return 1; }
    }
    printf("TMUXDIAG sinais ok\n");

    sigset_t set, oldset;
    sigfillset(&set);
    sigprocmask(SIG_BLOCK, &set, &oldset);

    int pair[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, pair) != 0) { printf("TMUXDIAG FAIL socketpair errno=%d\n", errno); return 1; }
    pid_t pid = fork();
    if (pid < 0) { printf("TMUXDIAG FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        close(pair[0]);
        pairfd = pair[1];
        step("FORK_OK");
        if (daemon(1, 0) != 0) { step("DAEMON_FAIL"); _exit(1); }
        step("DAEMON_OK");
        // proc_clear_signals(client, 0)
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        sigemptyset(&sa.sa_mask);
        sa.sa_flags = SA_RESTART;
        sa.sa_handler = SIG_DFL;
        int r1 = sigaction(SIGPIPE, &sa, NULL);
        int r2 = sigaction(SIGTSTP, &sa, NULL);
        char b[64];
        snprintf(b, sizeof b, "SIGACTION_DFL pipe=%d tstp=%d", r1, r2);
        step(b);
        for (int i = 0; i < 8; i++) {
            int r = event_del(sev[i]);
            if (r != 0) { snprintf(b, sizeof b, "EVENT_DEL_FAIL i=%d r=%d", i, r); step(b); _exit(1); }
        }
        step("CLEAR_OK");
        if (event_reinit(base) != 0) { step("REINIT_FAIL"); _exit(1); }
        step("REINIT_OK");
        struct utsname u;
        int ur = uname(&u);
        snprintf(b, sizeof b, "UNAME r=%d sys=%s", ur, ur == 0 ? u.sysname : "?");
        step(b);
        int lfd = open("/tmp/tmuxdiag-server.log", O_WRONLY | O_CREAT | O_TRUNC, 0644);
        snprintf(b, sizeof b, "LOG_OPEN fd=%d", lfd);
        step(b);
        if (lfd >= 0) { const char *m = "tmuxdiag server log\n"; ssize_t w = write(lfd, m, strlen(m)); (void)w; }
        // proc_set_signals: SIGPIPE etc. -> IGN + 8 signal events
        sa.sa_handler = SIG_IGN;
        sigaction(SIGPIPE, &sa, NULL);
        sigaction(SIGTSTP, &sa, NULL);
        sigaction(SIGTTIN, &sa, NULL);
        sigaction(SIGTTOU, &sa, NULL);
        sigaction(SIGQUIT, &sa, NULL);
        struct event *sev2[8];
        for (int i = 0; i < 8; i++) {
            sev2[i] = evsignal_new(base, sigs[i], on_signal, NULL);
            if (sev2[i] == NULL) { step("SIGNAL_NEW_FAIL"); _exit(1); }
            if (evsignal_add(sev2[i], NULL) != 0) { step("SIGNAL_ADD_FAIL"); _exit(1); }
        }
        step("SIGNALS_OK");
        sigprocmask(SIG_SETMASK, &oldset, NULL);
        step("UNBLOCK_OK");
        // server_create_socket
        int sfd = socket(AF_UNIX, SOCK_STREAM, 0);
        if (sfd < 0) { step("SOCKET_FAIL"); _exit(1); }
        struct sockaddr_un sa_un;
        memset(&sa_un, 0, sizeof sa_un);
        sa_un.sun_family = AF_UNIX;
        strcpy(sa_un.sun_path, "/tmp/tmuxdiag-sock");
        unlink(sa_un.sun_path);
        if (bind(sfd, (struct sockaddr *)&sa_un, sizeof sa_un) != 0) { step("BIND_FAIL"); _exit(1); }
        if (listen(sfd, 128) != 0) { step("LISTEN_FAIL"); _exit(1); }
        step("SOCKET_OK");
        // poll no socketpair: o pai escreve PING depois de 1s
        struct pollfd pfd = { pairfd, POLLIN, 0 };
        int pr = poll(&pfd, 1, 5000);
        snprintf(b, sizeof b, "POLL pr=%d revents=%d errno=%d", pr, (int)pfd.revents, errno);
        step(b);
        if (pr > 0 && (pfd.revents & POLLIN)) {
            char rb[16] = {0};
            ssize_t n = read(pairfd, rb, 15);
            snprintf(b, sizeof b, "PING_READ n=%zd rb=[%s]", n, rb);
            step(b);
        }
        // event loop com timer de 1s (o loop do servidor)
        struct event *tev = evtimer_new(base, on_timer, NULL);
        struct timeval tv = { 1, 0 };
        evtimer_add(tev, &tv);
        int lr = event_base_loop(base, EVLOOP_ONCE);
        snprintf(b, sizeof b, "LOOP_ONCE r=%d", lr);
        step(b);
        step("DIAG_PASS");
        _exit(0);
    }
    // Pai: fecha pair[1], le os passos com timeout.
    close(pair[1]);
    int status = 0;
    waitpid(pid, &status, 0); // recolhe o intermediario (ja saiu)
    char buf[4096];
    size_t got = 0;
    int done = 0;
    int ping_sent = 0;
    long t_start = now_ms();
    // Espera ate 20s de TEMPO REAL (o poll() do ORRA volta antes do
    // timeout — contar polls nao mede tempo; ver poll-2s acima).
    while (now_ms() - t_start < 20000 && !done) {
        struct pollfd pfd = { pair[0], POLLIN, 0 };
        int pr = poll(&pfd, 1, 500);
        if (pr > 0 && (pfd.revents & POLLIN)) {
            ssize_t n = read(pair[0], buf + got, sizeof(buf) - got - 1);
            if (n > 0) {
                got += (size_t)n;
                buf[got] = 0;
                if (strstr(buf, "DIAG_PASS") != NULL) done = 1;
            } else if (n == 0) {
                printf("TMUXDIAG filho fechou o socketpair (EOF)\n");
                break;
            }
        } else if (pr == 0) {
            if (!ping_sent && now_ms() - t_start >= 1000) {
                // 1s: manda o PING que o filho espera no poll
                const char *m = "PING";
                ssize_t w = write(pair[0], m, 4);
                (void)w;
                ping_sent = 1;
            }
        } else {
            printf("TMUXDIAG FAIL poll pai=%d errno=%d\n", pr, errno);
            return 1;
        }
    }
    long waited = now_ms() - t_start;
    buf[got] = 0;
    printf("TMUXDIAG passos do filho:\n%s", buf);
    {
        int lfd = open("/tmp/tmuxdiag-child.log", O_RDONLY);
        if (lfd >= 0) {
            char lb[2048];
            ssize_t ln = read(lfd, lb, sizeof(lb) - 1);
            if (ln > 0) {
                lb[ln] = 0;
                printf("TMUXDIAG log em arquivo do filho:\n%s", lb);
            } else printf("TMUXDIAG log em arquivo: vazio (fd=%d)\n", lfd);
            close(lfd);
        } else printf("TMUXDIAG sem log em arquivo (errno=%d)\n", errno);
    }
    if (strstr(buf, "DIAG_PASS") != NULL) {
        printf("TMUXDIAG PASS\n");
        return 0;
    }
    printf("TMUXDIAG FAIL ultimo passo acima (timeout=%s, esperado=%ldms)\n", waited >= 20000 ? "sim" : "nao", waited);
    return 1;
}
