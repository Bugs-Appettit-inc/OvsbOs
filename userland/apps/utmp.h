// OvsbOS ORRA - Registro de sessoes (utmp/wtmp) — Fase 8 item 23.
//
// Formato PROPRIO do ORRA (nao e o utmp do Linux): registros
// binarios de tamanho fixo. O utmp guarda o estado atual (um
// registro por linha — "console" ou ":0"); o wtmp e o historico
// (append-only, um registro por abertura/fechamento).
//
//   /var/run/utmp      — tmpfs (estado de runtime, some no reboot;
//                        o /var vive no tmpfs como "var/...")
//   /home/var/log/wtmp — ext2 (persistente; segue a convencao do
//                        projeto de estado persistente sob /home,
//                        como /home/etc/shadow e /home/etc/pkgdb)
//
// Escritores (todos rodam como root):
//   login.c  — sessao de console ("console")
//   xlogin.c — sessao grafica (":0", escrita pelo greeter)
//   xstart.c — marca DEAD quando o X morre (implementacao minima
//              propria em xstart.c, sem stdio — manter o layout do
//              `struct orra_utmp` em sincronia com este header)
// Leitores: who.c.
//
// O ut_pid da sessao grafica e o pid do xsession (lider da sessao),
// escrito pelo supervisor (xstart) — o greeter escreve o registro
// com pid 0 e o supervisor o atualiza quando a sessao sobe.

#ifndef ORRA_UTMP_H
#define ORRA_UTMP_H

#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#define ORRA_UTMP_PATH "/var/run/utmp"
#define ORRA_WTMP_PATH "/home/var/log/wtmp"

#define UT_UNKNOWN 0
#define UT_USER_PROCESS 7
#define UT_DEAD_PROCESS 8

struct orra_utmp {
    int ut_type;      // 7 = USER_PROCESS, 8 = DEAD_PROCESS
    int ut_pid;       // pid do lider da sessao (0 = desconhecido)
    char ut_user[32]; // nome do usuario
    char ut_line[32]; // "console" ou ":0"
    char ut_host[64]; // "" (sempre local)
    long ut_time;     // time() da abertura (o fechamento nao muda)
};

// Garante os diretorios (best-effort, como root).
static void utmp_ensure_dirs(void) {
    mkdir("/var/run", 0755);
    mkdir("/home/var", 0755);
    mkdir("/home/var/log", 0755);
}

// Apende um registro no wtmp (best-effort).
static void wtmp_append(const struct orra_utmp *rec) {
    utmp_ensure_dirs();
    int fd = open(ORRA_WTMP_PATH, O_WRONLY | O_CREAT | O_APPEND, 0644);
    if (fd < 0) {
        return;
    }
    ssize_t n = write(fd, rec, sizeof(*rec));
    (void)n;
    close(fd);
}

// Escreve (ou atualiza, pela linha) um registro USER_PROCESS no
// utmp e apenda o mesmo registro no wtmp. `pid` = lider da sessao.
static void utmp_write(const char *user, const char *line, int pid) {
    utmp_ensure_dirs();
    struct orra_utmp rec;
    memset(&rec, 0, sizeof(rec));
    rec.ut_type = UT_USER_PROCESS;
    rec.ut_pid = pid;
    strncpy(rec.ut_user, user, sizeof(rec.ut_user) - 1);
    strncpy(rec.ut_line, line, sizeof(rec.ut_line) - 1);
    rec.ut_time = (long)time(NULL);
    int fd = open(ORRA_UTMP_PATH, O_RDWR | O_CREAT, 0644);
    if (fd < 0) {
        wtmp_append(&rec);
        return;
    }
    // Procura um registro com a mesma linha p/ atualizar no lugar.
    struct orra_utmp cur;
    off_t pos = 0;
    int found = 0;
    while (read(fd, &cur, sizeof(cur)) == (ssize_t)sizeof(cur)) {
        if (strncmp(cur.ut_line, line, sizeof(cur.ut_line)) == 0) {
            found = 1;
            break;
        }
        pos += (off_t)sizeof(cur);
    }
    if (found) {
        lseek(fd, pos, SEEK_SET);
    } else {
        lseek(fd, 0, SEEK_END);
    }
    ssize_t n = write(fd, &rec, sizeof(rec));
    (void)n;
    close(fd);
    wtmp_append(&rec);
}

// Marca a linha como DEAD no utmp (mantem usuario/pid/tempo) e
// apenda o registro DEAD no wtmp.
static void utmp_mark_dead(const char *line) {
    utmp_ensure_dirs();
    int fd = open(ORRA_UTMP_PATH, O_RDWR, 0644);
    if (fd < 0) {
        return;
    }
    struct orra_utmp cur;
    off_t pos = 0;
    int found = 0;
    while (read(fd, &cur, sizeof(cur)) == (ssize_t)sizeof(cur)) {
        if (strncmp(cur.ut_line, line, sizeof(cur.ut_line)) == 0 &&
            cur.ut_type == UT_USER_PROCESS) {
            found = 1;
            break;
        }
        pos += (off_t)sizeof(cur);
    }
    if (!found) {
        close(fd);
        return;
    }
    cur.ut_type = UT_DEAD_PROCESS;
    lseek(fd, pos, SEEK_SET);
    ssize_t n = write(fd, &cur, sizeof(cur));
    (void)n;
    close(fd);
    wtmp_append(&cur);
}

#endif // ORRA_UTMP_H
