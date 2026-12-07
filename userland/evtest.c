// /bin/evtest — diagnostico do event_reinit do libevent (tmux).
// Replica o que o servidor do tmux faz: cria um event_base com um
// evento de sinal, fork, e no filho chama event_reinit() (o que o
// server_start faz). Imprime cada passo e o errno se falhar.
// Uso: evtest (deve imprimir EVTEST PASS).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <signal.h>
#include <sys/wait.h>
#include <event2/event.h>

static void on_signal(evutil_socket_t fd, short what, void *arg) { (void)fd; (void)what; (void)arg; }

int main(void) {
    struct event_base *base = event_base_new();
    if (base == NULL) { printf("EVTEST FAIL event_base_new errno=%d\n", errno); return 1; }
    printf("EVTEST base ok metodo=%s\n", event_base_get_method(base));
    struct event *sev = evsignal_new(base, SIGUSR1, on_signal, NULL);
    if (sev == NULL) { printf("EVTEST FAIL evsignal_new errno=%d\n", errno); return 1; }
    if (evsignal_add(sev, NULL) != 0) { printf("EVTEST FAIL evsignal_add errno=%d\n", errno); return 1; }
    printf("EVTEST sinal ok, fork...\n");
    fflush(stdout);
    pid_t pid = fork();
    if (pid < 0) { printf("EVTEST FAIL fork errno=%d\n", errno); return 1; }
    if (pid == 0) {
        // Filho: igual ao server_start do tmux (sem daemon).
        if (event_reinit(base) != 0) {
            printf("EVTEST FAIL event_reinit errno=%d\n", errno);
            _exit(1);
        }
        printf("EVTEST filho: event_reinit OK\n");
        fflush(stdout);
        _exit(0);
    }
    int status = 0;
    waitpid(pid, &status, 0);
    if (WIFEXITED(status) && WEXITSTATUS(status) == 0) {
        printf("EVTEST PASS\n");
        return 0;
    }
    printf("EVTEST FAIL filho status=%d\n", status);
    return 1;
}
