// linuxtest.c — teste da camada Linux §8 (Fase 2 item 9 do roadmap).
// Binario DINAMICO musl (como o dyntest): exercita as syscalls novas
// e as corrigidas — sinais de verdade, eventfd/timerfd/signalfd/
// inotify, preadv/pwritev, prctl, rlimits, getrusage, sched_*.
// Saida esperada: "LINUXTEST OK" e exit 0 (cada FAIL imprime o motivo).
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <time.h>
#include <sched.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <sys/syscall.h>
#include <sys/eventfd.h>
#include <sys/timerfd.h>
#include <sys/signalfd.h>
#include <sys/inotify.h>
#include <sys/uio.h>
#include <sys/stat.h>

static int fails = 0;
static volatile sig_atomic_t got_usr1, got_usr2, got_alrm;

static void h_usr1(int s) { (void)s; got_usr1 = 1; }
static void h_usr2(int s) { (void)s; got_usr2 = 1; }
static void h_alrm(int s) { (void)s; got_alrm = 1; }

#define CHECK(cond, ...) do { \
    if (!(cond)) { printf("LINUXTEST FAIL " __VA_ARGS__); printf("\n"); fails++; } \
} while (0)

int main(void) {
    printf("linuxtest start pid=%d\n", (int)getpid());

    // 1. rlimits: get/set/prlimit.
    struct rlimit rl;
    CHECK(getrlimit(RLIMIT_NOFILE, &rl) == 0, "getrlimit NOFILE rc");
    CHECK(rl.rlim_cur == 64 && rl.rlim_max == 64, "NOFILE==64 cur=%llu max=%llu",
          (unsigned long long)rl.rlim_cur, (unsigned long long)rl.rlim_max);
    CHECK(getrlimit(RLIMIT_STACK, &rl) == 0, "getrlimit STACK rc");
    CHECK(rl.rlim_cur == 8u * 1024 * 1024, "STACK==8M cur=%llu",
          (unsigned long long)rl.rlim_cur);
    rl.rlim_cur = 32; rl.rlim_max = 64; // so o soft (o hard nao sobe depois)
    CHECK(setrlimit(RLIMIT_NOFILE, &rl) == 0, "setrlimit 32 rc errno=%d", errno);
    CHECK(getrlimit(RLIMIT_NOFILE, &rl) == 0 && rl.rlim_cur == 32, "NOFILE==32 cur=%llu",
          (unsigned long long)rl.rlim_cur);
    rl.rlim_cur = 64; rl.rlim_max = 64;
    CHECK(setrlimit(RLIMIT_NOFILE, &rl) == 0, "setrlimit 64 rc");
    CHECK(prlimit(0, RLIMIT_NOFILE, NULL, &rl) == 0 && rl.rlim_cur == 64, "prlimit");

    // 2. getrusage.
    struct rusage ru;
    CHECK(getrusage(RUSAGE_SELF, &ru) == 0, "getrusage SELF rc");
    CHECK(getrusage(RUSAGE_CHILDREN, &ru) == 0, "getrusage CHILDREN rc");

    // 3. setpgid/getpgrp.
    CHECK(setpgid(0, 0) == 0, "setpgid(0,0) rc errno=%d", errno);
    CHECK(getpgrp() == getpid(), "getpgrp==pid %d vs %d", getpgrp(), (int)getpid());
    CHECK(setpgid(999999, 0) == -1 && errno == ESRCH, "setpgid ESRCH");

    // 4. sched_*. O musl desta toolchain NAO implementa
    // sched_getscheduler/sched_getparam/sched_setparam/sched_setscheduler
    // como syscall — o wrapper retorna -ENOSYS direto (sem syscall).
    // Usa syscall() direto p/ testar o kernel. priority_max/min e
    // rr_get_interval sao syscalls de verdade no musl.
    CHECK(syscall(SYS_sched_getscheduler, 0) == SCHED_OTHER, "sched_getscheduler==OTHER got=%ld errno=%d",
          syscall(SYS_sched_getscheduler, 0), errno);
    CHECK(sched_get_priority_max(SCHED_OTHER) == 0, "prio_max OTHER==0");
    CHECK(sched_get_priority_max(SCHED_FIFO) == 99, "prio_max FIFO==99");
    CHECK(sched_get_priority_min(SCHED_FIFO) == 1, "prio_min FIFO==1");
    CHECK(sched_get_priority_min(SCHED_OTHER) == 0, "prio_min OTHER==0");
    CHECK(sched_get_priority_max(99) == -1 && errno == EINVAL, "prio_max EINVAL");
    struct timespec ts;
    CHECK(sched_rr_get_interval(0, &ts) == 0, "rr_get_interval rc");
    CHECK(ts.tv_sec == 0 && ts.tv_nsec == 10000000, "rr quantum 10ms got %ld.%09ld",
          (long)ts.tv_sec, (long)ts.tv_nsec);

    // 5. prctl.
    CHECK(prctl(PR_SET_NAME, "linuxtest") == 0, "prctl SET_NAME rc");
    char name[16] = {0};
    CHECK(prctl(PR_GET_NAME, name) == 0 && strcmp(name, "linuxtest") == 0,
          "prctl GET_NAME [%s]", name);
    CHECK(prctl(PR_SET_DUMPABLE, 0) == 0, "prctl SET_DUMPABLE rc");
    CHECK(prctl(PR_GET_DUMPABLE) == 0, "prctl GET_DUMPABLE==0");
    CHECK(prctl(PR_SET_DUMPABLE, 1) == 0, "prctl SET_DUMPABLE 1 rc");
    CHECK(prctl(PR_GET_DUMPABLE) == 1, "prctl GET_DUMPABLE==1");
    CHECK(prctl(PR_SET_NO_NEW_PRIVS, 1) == 0, "prctl SET_NNP rc");
    CHECK(prctl(PR_GET_NO_NEW_PRIVS) == 1, "prctl GET_NNP==1");
    CHECK(prctl(PR_SET_CHILD_SUBREAPER, 1) == 0, "prctl SET_SUBREAPER rc");
    CHECK(prctl(PR_GET_CHILD_SUBREAPER) == 1, "prctl GET_SUBREAPER==1");
    CHECK(prctl(PR_SET_CHILD_SUBREAPER, 0) == 0, "prctl UNSET_SUBREAPER rc");
    int pdeath = -1;
    CHECK(prctl(PR_GET_PDEATHSIG, &pdeath) == 0 && pdeath == 0, "prctl PDEATHSIG==0");
    CHECK(prctl(0xdead, 0) == -1 && errno == ENOSYS, "prctl ENOSYS");

    // 6. sinais: handlers + kill + rt_sigpending + alarm + itimer.
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = h_usr1; sigemptyset(&sa.sa_mask);
    CHECK(sigaction(SIGUSR1, &sa, NULL) == 0, "sigaction USR1 rc");
    sa.sa_handler = h_usr2;
    CHECK(sigaction(SIGUSR2, &sa, NULL) == 0, "sigaction USR2 rc");
    sa.sa_handler = h_alrm;
    CHECK(sigaction(SIGALRM, &sa, NULL) == 0, "sigaction ALRM rc");
    CHECK(kill(0, 0) == 0, "kill(0,0)");
    CHECK(kill(getpid(), 0) == 0, "kill(self,0)");
    CHECK(kill(999999, 0) == -1 && errno == ESRCH, "kill ESRCH");
    CHECK(syscall(SYS_tkill, syscall(SYS_gettid), 0) == 0, "tkill 0");
    // kill com handler: o handler roda no retorno da proxima syscall.
    got_usr1 = 0;
    CHECK(kill(getpid(), SIGUSR1) == 0, "kill self USR1 rc");
    getpid(); // syscall p/ entregar
    CHECK(got_usr1 == 1, "handler USR1 rodou");
    // rt_sigpending: bloqueia USR2, mata, ve o pendente.
    sigset_t set, old;
    sigemptyset(&set); sigaddset(&set, SIGUSR2);
    CHECK(sigprocmask(SIG_BLOCK, &set, &old) == 0, "sigprocmask BLOCK rc");
    got_usr2 = 0;
    CHECK(kill(getpid(), SIGUSR2) == 0, "kill self USR2 rc");
    sigset_t pend;
    CHECK(sigpending(&pend) == 0, "sigpending rc");
    CHECK(sigismember(&pend, SIGUSR2) == 1, "USR2 pendente");
    getpid(); // nao pode entregar (bloqueado)
    CHECK(got_usr2 == 0, "USR2 nao entregue bloqueado");
    CHECK(sigprocmask(SIG_SETMASK, &old, NULL) == 0, "sigprocmask UNBLOCK rc");
    getpid();
    CHECK(got_usr2 == 1, "USR2 entregue apos unblock");
    // alarm + setitimer.
    got_alrm = 0;
    CHECK(alarm(1) == 0, "alarm rc");
    sleep(2);
    CHECK(got_alrm == 1, "alarm disparou");
    got_alrm = 0;
    struct itimerval it = {{0, 0}, {1, 0}};
    CHECK(setitimer(ITIMER_REAL, &it, NULL) == 0, "setitimer rc");
    struct itimerval cur;
    CHECK(getitimer(ITIMER_REAL, &cur) == 0, "getitimer rc");
    CHECK(cur.it_value.tv_sec == 1 || cur.it_value.tv_sec == 0, "getitimer ~1s");
    sleep(2);
    CHECK(got_alrm == 1, "setitimer disparou");
    it.it_value.tv_sec = 0; it.it_value.tv_usec = 0;
    CHECK(setitimer(ITIMER_REAL, &it, NULL) == 0, "setitimer desarma rc");

    // 7. rt_sigtimedwait (com timeout + com sinal).
    sigemptyset(&set); sigaddset(&set, SIGUSR2);
    CHECK(sigprocmask(SIG_BLOCK, &set, NULL) == 0, "block USR2 p/ timedwait");
    struct timespec to = {0, 200 * 1000 * 1000};
    siginfo_t info;
    errno = 0;
    CHECK(sigtimedwait(&set, &info, &to) == -1 && errno == EAGAIN, "timedwait timeout EAGAIN");
    CHECK(kill(getpid(), SIGUSR2) == 0, "kill USR2 p/ timedwait");
    to.tv_sec = 2; to.tv_nsec = 0;
    int r = sigtimedwait(&set, &info, &to);
    CHECK(r == SIGUSR2, "timedwait retornou %d", r);
    CHECK(info.si_signo == SIGUSR2 && info.si_pid == getpid(),
          "timedwait siginfo signo=%d pid=%d", info.si_signo, info.si_pid);
    CHECK(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0, "unblock USR2");

    // 8. rt_sigsuspend: filho mata o pai com USR1 apos 1s.
    sigemptyset(&set); sigaddset(&set, SIGUSR1);
    CHECK(sigprocmask(SIG_BLOCK, &set, NULL) == 0, "block USR1 p/ suspend");
    pid_t kid = fork();
    if (kid == 0) {
        struct timespec s1 = {1, 0};
        nanosleep(&s1, NULL);
        kill(getppid(), SIGUSR1);
        _exit(0);
    }
    got_usr1 = 0;
    sigset_t empty;
    sigemptyset(&empty);
    errno = 0;
    r = sigsuspend(&empty);
    CHECK(r == -1 && errno == EINTR, "sigsuspend EINTR r=%d errno=%d", r, errno);
    CHECK(got_usr1 == 1, "handler USR1 no sigsuspend");
    // A mascara anterior (USR1 bloqueado) foi restaurada pelo sigreturn.
    sigset_t cur2;
    CHECK(sigprocmask(SIG_SETMASK, NULL, &cur2) == 0, "get mask apos suspend");
    CHECK(sigismember(&cur2, SIGUSR1) == 1, "USR1 bloqueado de novo apos suspend");
    int st;
    CHECK(waitpid(kid, &st, 0) == kid, "waitpid filho suspend");
    CHECK(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0, "unblock USR1");

    // 9. sigaltstack.
    static char altstack[8192];
    stack_t ss = {.ss_sp = altstack, .ss_size = sizeof altstack, .ss_flags = 0};
    CHECK(sigaltstack(&ss, NULL) == 0, "sigaltstack set rc errno=%d", errno);
    stack_t oss;
    CHECK(sigaltstack(NULL, &oss) == 0, "sigaltstack get rc");
    CHECK(oss.ss_sp == altstack && oss.ss_size == sizeof altstack && oss.ss_flags == 0,
          "sigaltstack get valores");
    ss.ss_flags = SS_DISABLE;
    CHECK(sigaltstack(&ss, NULL) == 0, "sigaltstack disable rc");

    // 10. eventfd/eventfd2.
    int efd = eventfd(0, EFD_NONBLOCK);
    CHECK(efd >= 0, "eventfd rc errno=%d", errno);
    uint64_t v = 5;
    CHECK(write(efd, &v, 8) == 8, "eventfd write");
    CHECK(read(efd, &v, 8) == 8 && v == 5, "eventfd read 5 got %llu", (unsigned long long)v);
    v = 3; CHECK(write(efd, &v, 8) == 8, "eventfd write 3");
    v = 2; CHECK(write(efd, &v, 8) == 8, "eventfd write 2");
    CHECK(read(efd, &v, 8) == 8 && v == 5, "eventfd read soma 5 got %llu", (unsigned long long)v);
    errno = 0;
    CHECK(read(efd, &v, 8) == -1 && errno == EAGAIN, "eventfd vazio EAGAIN");
    int efd2 = eventfd(0, EFD_SEMAPHORE | EFD_NONBLOCK);
    CHECK(efd2 >= 0, "eventfd2 rc");
    v = 3; CHECK(write(efd2, &v, 8) == 8, "eventfd2 write 3");
    CHECK(read(efd2, &v, 8) == 8 && v == 1, "eventfd2 semaforo 1");
    CHECK(read(efd2, &v, 8) == 8 && v == 1, "eventfd2 semaforo 1 (2)");
    CHECK(read(efd2, &v, 8) == 8 && v == 1, "eventfd2 semaforo 1 (3)");
    errno = 0;
    CHECK(read(efd2, &v, 8) == -1 && errno == EAGAIN, "eventfd2 semaforo EAGAIN");
    close(efd); close(efd2);

    // 11. timerfd.
    int tfd = timerfd_create(CLOCK_MONOTONIC, TFD_NONBLOCK);
    CHECK(tfd >= 0, "timerfd_create rc errno=%d", errno);
    struct itimerspec its = {{0, 0}, {0, 100 * 1000 * 1000}};
    CHECK(timerfd_settime(tfd, 0, &its, NULL) == 0, "timerfd_settime rc");
    struct itimerspec curts;
    CHECK(timerfd_gettime(tfd, &curts) == 0, "timerfd_gettime rc");
    CHECK(curts.it_value.tv_nsec > 0 || curts.it_value.tv_sec > 0, "timerfd_gettime valor");
    errno = 0;
    CHECK(read(tfd, &v, 8) == -1 && errno == EAGAIN, "timerfd antes EAGAIN");
    struct timespec slp = {0, 250 * 1000 * 1000};
    nanosleep(&slp, NULL);
    CHECK(read(tfd, &v, 8) == 8 && v >= 1, "timerfd expirou %llu", (unsigned long long)v);
    close(tfd);

    // 12. signalfd.
    sigemptyset(&set); sigaddset(&set, SIGUSR1);
    CHECK(sigprocmask(SIG_BLOCK, &set, NULL) == 0, "block USR1 p/ signalfd");
    int sfd = signalfd(-1, &set, SFD_NONBLOCK | SFD_CLOEXEC);
    CHECK(sfd >= 0, "signalfd rc errno=%d", errno);
    CHECK(kill(getpid(), SIGUSR1) == 0, "kill USR1 p/ signalfd");
    struct signalfd_siginfo ssi;
    CHECK(read(sfd, &ssi, sizeof ssi) == (ssize_t)sizeof ssi, "signalfd read rc errno=%d", errno);
    CHECK(ssi.ssi_signo == SIGUSR1, "signalfd signo %u", ssi.ssi_signo);
    CHECK(ssi.ssi_pid == (uint32_t)getpid(), "signalfd pid %u", ssi.ssi_pid);
    errno = 0;
    CHECK(read(sfd, &ssi, sizeof ssi) == -1 && errno == EAGAIN, "signalfd vazio EAGAIN");
    close(sfd);
    CHECK(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0, "unblock USR1");

    // 13. inotify.
    int ifd = inotify_init1(IN_NONBLOCK | IN_CLOEXEC);
    CHECK(ifd >= 0, "inotify_init1 rc errno=%d", errno);
    int wd = inotify_add_watch(ifd, "/tmp", IN_ALL_EVENTS);
    CHECK(wd >= 0, "inotify_add_watch rc errno=%d", errno);
    CHECK(inotify_rm_watch(ifd, wd) == 0, "inotify_rm_watch rc");
    char evbuf[64];
    ssize_t n = read(ifd, evbuf, sizeof evbuf);
    CHECK(n >= 16, "inotify read IN_IGNORED n=%zd", n);
    if (n >= 16) {
        struct inotify_event *ev = (struct inotify_event *)evbuf;
        CHECK(ev->wd == wd && (ev->mask & IN_IGNORED), "inotify evento wd=%d mask=0x%x", ev->wd, ev->mask);
    }
    close(ifd);

    // 14. preadv/pwritev.
    int fd = open("/tmp/linuxtest.txt", O_RDWR | O_CREAT | O_TRUNC, 0644);
    CHECK(fd >= 0, "open /tmp/linuxtest.txt rc errno=%d", errno);
    struct iovec wv[2] = {{(void *)"ABCDE", 5}, {(void *)"HELLO", 5}};
    CHECK(pwritev(fd, wv, 2, 0) == 10, "pwritev 10 rc errno=%d", errno);
    char rbuf[16] = {0};
    struct iovec rv[2] = {{rbuf, 5}, {rbuf + 5, 5}};
    CHECK(preadv(fd, rv, 2, 0) == 10, "preadv 10 rc errno=%d", errno);
    CHECK(memcmp(rbuf, "ABCDEHELLO", 10) == 0, "preadv conteudo [%.*s]", 10, rbuf);
    // pwritev2/preadv2 (offset + flags 0) — via syscall direto: o
    // musl 1.2.1 desta toolchain nao declara preadv2/pwritev2.
    struct iovec wv2[1] = {{(void *)"XYZ", 3}};
    CHECK(syscall(SYS_pwritev2, fd, wv2, 1, 10, 0) == 3, "pwritev2 rc");
    char rbuf2[4] = {0};
    struct iovec rv2[1] = {{rbuf2, 3}};
    CHECK(syscall(SYS_preadv2, fd, rv2, 1, 10, 0) == 3, "preadv2 rc");
    CHECK(memcmp(rbuf2, "XYZ", 3) == 0, "preadv2 conteudo [%.*s]", 3, rbuf2);
    close(fd);

    // 15. waitid.
    pid_t w = fork();
    if (w == 0) _exit(7);
    siginfo_t wi;
    memset(&wi, 0, sizeof wi);
    CHECK(waitid(P_PID, w, &wi, WEXITED) == 0, "waitid rc errno=%d", errno);
    CHECK(wi.si_signo == SIGCHLD && wi.si_code == CLD_EXITED && wi.si_status == 7 && wi.si_pid == w,
          "waitid info signo=%d code=%d status=%d pid=%d", wi.si_signo, wi.si_code, wi.si_status, wi.si_pid);

    if (fails == 0) {
        printf("LINUXTEST OK\n");
        return 0;
    }
    printf("LINUXTEST FAIL (%d)\n", fails);
    return 1;
}
