// /bin/evtest2 — diagnostico do EV_WRITE do libevent (item 32, tmux).
//
// Replica a forma do cliente tmux, sem o tmux: socketpair + rajada
// sincrona de ~6,1 KB em ~90 iovecs + SCM_RIGHTS (identify, flush
// sincrono) + 49 bytes ("comando") enviados SO via EV_WRITE do
// libevent, com um filho lento que le devagar e responde "OK".
// O evento do peer e re-registrado a cada callback (event_del +
// event_set + event_add, com EV_WRITE so quando ha byte na fila) —
// exatamente o proc_update_event do tmux. Tambem ha um evento de
// sinal (SIGCHLD, como o proc_set_signals) e um timer de 20 s que
// quebra o loop (o teste nao pode travar a suite).
//
// Se o callback de EV_WRITE nunca disparar (o wedge do tmux), o
// filho nao recebe o 'C' e o teste marca FAIL — e o bug esta no
// backend poll do libevent (ou na interacao dele com o kernel),
// NAO no proc.c do tmux. Se disparar e o filho responder OK, o
// libevent esta exonerado e o bug esta no proc.c do tmux.
// Uso: evtest2 (deve imprimir EVTEST2 ... PASS).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <signal.h>
#include <time.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <sys/uio.h>
#include <poll.h>
#include <fcntl.h>
#include <pthread.h>
#include <event2/event.h>
#include <event2/event_compat.h> // event_set (deprecated, como o proc.c do tmux usa)

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

// O libevent escreve os warnings no stderr — que divide o arquivo
// com o stdout do filho (o toolstest junta os dois em
// /tmp/tools-out) e as linhas se misturam no meio ("[warn]
// event_adEVTEST2 filho..."). O callback desvia o log do libevent
// p/ o stdout (uma linha por write, com prefixo), legivel no dump.
static void libevent_log(int severity, const char *msg) {
    printf("[LIBEVENT sev=%d] %s\n", severity, msg);
    fflush(stdout);
}

static struct event_base *base;
static struct event *peer_ev;
static struct event *timer_ev;
static int peer_fd;
static char cmd[49];
static int cmd_off = 0;
static int cmd_sent = 0;
static int got_ok = 0;
static int cb_count = 0;
static int cb_write = 0;
static int cb_read = 0;
static long t0;

static void on_peer(evutil_socket_t fd, short what, void *arg);

// Re-registra o evento do peer com a mascara atual (EV_READ
// sempre, EV_WRITE so quando ha byte na fila) — igual ao
// proc_update_event do tmux (event_del + event_set + event_add).
static void update_event2(void) {
    short ev = EV_READ;
    if (!cmd_sent) ev |= EV_WRITE;
    event_del(peer_ev);
    event_set(peer_ev, peer_fd, ev, on_peer, NULL);
    event_add(peer_ev, NULL);
}

static void on_peer(evutil_socket_t fd, short what, void *arg) {
    (void)fd; (void)arg;
    cb_count++;
    if (cb_count <= 5 || (what & EV_READ))
        printf("EVTEST2 cb#%d t=%ld what=0x%x\n", cb_count, now_ms() - t0, what);
    if (what & EV_WRITE) {
        cb_write++;
        if (!cmd_sent) {
            struct iovec iv; iv.iov_base = cmd + cmd_off; iv.iov_len = sizeof(cmd) - cmd_off;
            struct msghdr m; memset(&m, 0, sizeof(m));
            m.msg_iov = &iv; m.msg_iovlen = 1;
            ssize_t n = sendmsg(peer_fd, &m, 0);
            printf("EVTEST2 t=%ld EV_WRITE sendmsg-cmd=%zd errno=%d\n", now_ms() - t0, n, errno);
            if (n > 0) {
                cmd_off += (int)n;
                if (cmd_off >= (int)sizeof(cmd)) cmd_sent = 1;
            }
        }
    }
    if (what & EV_READ) {
        cb_read++;
        char buf[8] = {0};
        ssize_t n = read(peer_fd, buf, 7);
        if (n == 2 && memcmp(buf, "OK", 2) == 0) got_ok = 1;
        if (n == 0) {
            // EOF: o filho saiu e fechou o peer. Sem isso, o
            // poll() volta com HUP na hora e o callback
            // re-registra EV_READ para sempre (spin a plena
            // velocidade num unico vCPU TCG: o relogio do guest
            // dilata e o run_timeout de 120 s vira dezenas de
            // minutos de parede — a corrida 23 estourou o teto
            // de 1500 s do harness). O teste ja tem o que
            // precisa (got_ok); sai do loop agora.
            printf("EVTEST2 EOF t=%ld got_ok=%d\n", now_ms() - t0, got_ok);
            event_base_loopbreak(base);
            return;
        }
    }
    update_event2();
}

static void on_timer(evutil_socket_t fd, short what, void *arg) {
    (void)fd; (void)what; (void)arg;
    printf("EVTEST2 timer 5 s: loopbreak cb=%d write=%d read=%d cmd_sent=%d got_ok=%d\n",
           cb_count, cb_write, cb_read, cmd_sent, got_ok);
    event_base_loopbreak(base);
}

// Heartbeat de uma thread separada: se a thread principal travar
// no poll(), o heartbeat continua imprimindo (prova que o processo
// esta vivo e o relogio anda, e que o bloqueio e no poll()); se o
// heartbeat tambem parar, o processo inteiro travou (trava de
// kernel ou relogio parado). Criada antes do loop de eventos.
static void *heartbeat(void *arg) {
    (void)arg;
    // Arquivo proprio (O_APPEND): o stdout (/tmp/tools-out) e
    // compartilhado com a thread principal e as escritas se
    // sobrescrevem no mesmo offset (linhas garbled na corrida
    // 18). Aqui nao ha interleaving.
    int fd = open("/tmp/evtest2-hb.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    for (int i = 1; i <= 10; i++) {
        sleep(1);
        if (fd >= 0) {
            char b[64];
            int n = snprintf(b, sizeof(b), "EVTEST2 hb %d t=%ld\n", i, now_ms() - t0);
            write(fd, b, n);
        }
    }
    if (fd >= 0) close(fd);
    return NULL;
}

static void on_sig(evutil_socket_t fd, short what, void *arg) {
    (void)fd; (void)what; (void)arg;
    printf("EVTEST2 sinal %d (ignorado)\n", (int)fd);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    event_set_log_callback(libevent_log);
    // Debug do libevent DESLIGADO nesta corrida: com ele ligado,
    // cada dispatch gera varias linhas e o dump de 6000 bytes do
    // toolstest so cobre ~1,4 s — nao da p/ ver se o timer de 5 s
    // dispara. (A corrida 14 ja provou, com o debug ligado, que
    // o re-registro del/set/add funciona no backend poll: cb#1
    // EV_WRITE 16 bytes, cb#2 EV_WRITE 33 bytes, cb#3 EV_READ.)
    // Sem o debug, o dump cabe as linhas do proprio evtest2.
    t0 = now_ms();
    printf("EVTEST2 inicio\n");
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("EVTEST2 FAIL socketpair errno=%d\n", errno);
        return 1;
    }
    peer_fd = sv[0];
    // O tmux poe os fds do par em nao-bloqueante (proc.c) e o
    // libevent EXIGE isso (event_assign aborta no assert de
    // O_NONBLOCK com debug ligado). O evtest2 nao fazia — o fd
    // ficava bloqueante e o read/sendmsg do callback podia
    // bloquear o loop. (O pipe2 do kernel ignorava as flags e
    // foi corrigido junto; aqui e o fcntl explicito, igual ao
    // tmux.)
    { int fl = fcntl(peer_fd, F_GETFL); fcntl(peer_fd, F_SETFL, fl | O_NONBLOCK); }
    pid_t pid = fork();
    if (pid < 0) { printf("EVTEST2 FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        close(sv[0]);
        sleep(1); // servidor lento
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
                usleep(50 * 1000);
            } else if (pr > 0 && (pfd.revents & (POLLERR | POLLHUP))) break;
        }
    // O filho escreve os contadores num arquivo separado: o stdout
    // dele divide o arquivo com o do pai (fork) e as escritas se
    // sobrepoem no mesmo offset — as linhas do pai (rajada, warnings
    // do libevent) sumiam do dump. O pai le o arquivo depois do
    // waitpid e imprime.
    int ffd = open("/tmp/evtest2-filho.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (ffd >= 0) {
        char fb[64];
        int fl = snprintf(fb, sizeof(fb), "filho i=%ld c=%ld (want 6100/49)\n", got_i, got_c);
        (void)!write(ffd, fb, fl);
        close(ffd);
    }
    if (got_i >= 6100 && got_c >= 49) {
            ssize_t w = write(sv[1], "OK", 2);
            if (w != 2) _exit(2);
        }
        _exit((got_i >= 6100 && got_c >= 49) ? 0 : 3);
    }
    close(sv[1]);
    // Rajada sincrona (identify): ~90 iovecs, ~6127 bytes, 1 fd.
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
    (void)off;
    char cmsgbuf[CMSG_SPACE(sizeof(int))];
    memset(cmsgbuf, 0, sizeof(cmsgbuf));
    struct msghdr m1; memset(&m1, 0, sizeof(m1));
    m1.msg_iov = iov; m1.msg_iovlen = 90;
    m1.msg_control = cmsgbuf; m1.msg_controllen = sizeof(cmsgbuf);
    struct cmsghdr *c = CMSG_FIRSTHDR(&m1);
    c->cmsg_len = CMSG_LEN(sizeof(int));
    c->cmsg_level = SOL_SOCKET; c->cmsg_type = SCM_RIGHTS;
    *(int *)CMSG_DATA(c) = 0;
    long sent = 0, want = 6127;
    int tries = 0;
    while (sent < want && tries < 200) {
        long o = sent;
        void *b; long left;
        if (o < 16) { b = (char *)hdr + o; left = 16 - o; }
        else if (o < 40) { b = (char *)small + (o - 16); left = 40 - o; }
        else if (o < 6040) { b = big + (o - 40); left = 6040 - o; }
        else { b = (char *)small; left = want - o; if (left > 1) left = 1; }
        struct iovec iv; iv.iov_base = b; iv.iov_len = left;
        struct msghdr m; memset(&m, 0, sizeof(m));
        m.msg_iov = &iv; m.msg_iovlen = 1;
        if (sent == 0) { m.msg_control = cmsgbuf; m.msg_controllen = sizeof(cmsgbuf); }
        ssize_t n = sendmsg(sv[0], &m, 0);
        if (n <= 0) {
            printf("EVTEST2 t=%ld sendmsg-rajada=%zd errno=%d sent=%ld FAIL\n",
                   now_ms() - t0, n, errno, sent);
            break;
        }
        sent += n;
        tries++;
    }
    printf("EVTEST2 t=%ld rajada sent=%ld want=%ld\n", now_ms() - t0, sent, want);
    if (sent < want) { printf("EVTEST2 FAIL rajada incompleta\n"); return 1; }
    // Event loop do libevent (forma do cliente tmux). O tmux usa
    // event_init() (osdep_event_init) e EVENT_NOEPOLL=1 no Linux
    // (osdep-linux.c) — o backend e POLL, nao epoll (o log do
    // servidor confirma: 'using libevent 2.1.12-stable poll'), e
    // o event_init() poe o current_base (o event_set do
    // proc_update_event depende dele: com event_base_new() o
    // current_base fica NULL e o event_set zera o ev_base do
    // evento — o event_add seguinte falha com 'event has no
    // event_base set' e o peer some do epoll. Isso foi o que o
    // evtest2 mediu nas corridas 9-11: um artefato do proprio
    // teste, NAO o wedge do tmux. Aqui e igual ao tmux.
    setenv("EVENT_NOEPOLL", "1", 1);
    // Debug do libevent LIGADO: sem ele, event_debug() e no-op e
    // o callback de log so recebe warnings (sev=2) — foi por isso
    // que as corridas 15/18/20 nao mostraram nenhuma linha
    // [LIBEVENT] (poll_dispatch, timeout_next). Com ele, o dump
    // de 30000 bytes mostra cada poll() (msec/nfds/res) e cada
    // timeout_next — e isso que vai dizer onde o timer de 5 s
    // some depois do cb#4.
    event_enable_debug_mode();
    base = event_init();
    unsetenv("EVENT_NOEPOLL");
    if (base == NULL) { printf("EVTEST2 FAIL event_init errno=%d\n", errno); return 1; }
    printf("EVTEST2 base ok metodo=%s\n", event_base_get_method(base));
    peer_ev = event_new(base, peer_fd, EV_READ | EV_WRITE, on_peer, NULL);
    if (peer_ev == NULL) { printf("EVTEST2 FAIL event_new errno=%d\n", errno); return 1; }
    if (event_add(peer_ev, NULL) != 0) { printf("EVTEST2 FAIL event_add errno=%d\n", errno); return 1; }
    struct event *sev = evsignal_new(base, SIGCHLD, on_sig, NULL);
    if (sev == NULL) { printf("EVTEST2 FAIL evsignal_new errno=%d\n", errno); return 1; }
    if (evsignal_add(sev, NULL) != 0) { printf("EVTEST2 FAIL evsignal_add errno=%d\n", errno); return 1; }
    timer_ev = evtimer_new(base, on_timer, NULL);
    if (timer_ev == NULL) { printf("EVTEST2 FAIL evtimer_new errno=%d\n", errno); return 1; }
    struct timeval tv = { 5, 0 };
    if (evtimer_add(timer_ev, &tv) != 0) { printf("EVTEST2 FAIL evtimer_add errno=%d\n", errno); return 1; }
    memset(cmd, 'C', sizeof(cmd));
    pthread_t hb;
    if (pthread_create(&hb, NULL, heartbeat, NULL) != 0)
        printf("EVTEST2 hb falhou errno=%d\n", errno);
    printf("EVTEST2 loop enter (cmd na fila, 49 bytes)\n");
    event_base_dispatch(base);
    printf("EVTEST2 loop exit cb=%d write=%d read=%d cmd_sent=%d got_ok=%d\n",
           cb_count, cb_write, cb_read, cmd_sent, got_ok);
    int status = 0;
    waitpid(pid, &status, 0);
    printf("EVTEST2 filho status=%d\n", status);
    FILE *ff = fopen("/tmp/evtest2-filho.txt", "r");
    if (ff) {
        char fb[128];
        if (fgets(fb, sizeof(fb), ff)) printf("EVTEST2 %s", fb);
        fclose(ff);
    }
    int ok = (cmd_sent && got_ok && status == 0);
    printf("EVTEST2 %s\n", ok ? "PASS" : "FAIL");
    return ok ? 0 : 1;
}
