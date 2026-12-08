// userland/apps/who.c — mostra quem esta logado (Fase 8 item 23).
//
// Le /var/run/utmp (registros do formato proprio do ORRA, ver
// apps/utmp.h) e imprime um por linha:
//
//   mateus   :0         14:32 (pid 123)
//
// So sessoes ativas (UT_USER_PROCESS). Sem utmp: erro. Sem sessao
// ativa: sai 1 (o `who` do Linux tambem nao imprime nada).
//
// Base 0x36800000.

#include <stdio.h>
#include <string.h>
#include <time.h>

#include "utmp.h"

int main(void) {
    FILE *f = fopen(ORRA_UTMP_PATH, "r");
    if (!f) {
        printf("who: sem %s\n", ORRA_UTMP_PATH);
        return 1;
    }
    struct orra_utmp rec;
    int any = 0;
    while (fread(&rec, sizeof(rec), 1, f) == 1) {
        if (rec.ut_type != UT_USER_PROCESS) {
            continue;
        }
        char tbuf[16];
        time_t t = (time_t)rec.ut_time;
        struct tm *tm = localtime(&t);
        if (tm) {
            strftime(tbuf, sizeof(tbuf), "%H:%M", tm);
        } else {
            snprintf(tbuf, sizeof(tbuf), "%ld", rec.ut_time);
        }
        printf("%-16s %-10s %s (pid %d)\n", rec.ut_user, rec.ut_line,
               tbuf, rec.ut_pid);
        any = 1;
    }
    fclose(f);
    return any ? 0 : 1;
}
