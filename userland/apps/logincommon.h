// OvsbOS ORRA - Helpers compartilhados do login/senhas/sudo (Fase 8 item 30).
//
// Usado por login.c, getty.c (so o read_password), su.c, sudo.c,
// passwd.c e logintest.c. Tudo em C puro musl estatico.
//
// Regras de desenho (ver PROGRESS.md, item 30):
// - /etc/passwd e /etc/group sao de build (initramfs, so-leitura);
//   as SENHAS vivem no overlay gravavel, lido nesta ordem:
//   /home/etc/shadow -> /tmp/shadow -> /etc/shadow (build).
//   O passwd escreve no overlay: /home/etc/shadow se o /home
//   estiver montado (ext2, item 12), senao /tmp/shadow (tmpfs).
//   A senha NUNCA muda no initramfs.
// - Hash SHA-512 ($6$, crypt da musl) — o mesmo formato do Python
//   `crypt` que gerou as senhas padrao em userland/shadow.txt.
// - O sudoers e um parser minimo (usuario ou %grupo, NOPASSWD:).

#ifndef LOGINCOMMON_H
#define LOGINCOMMON_H

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <termios.h>
#include <fcntl.h>
#include <crypt.h>
#include <sys/stat.h>
#include <sys/types.h>

#define LOGIN_MAX_LINE 512
#define SHADOW_PATHS_COUNT 3

// Ordem de leitura do shadow (overlay primeiro).
static const char *shadow_paths[SHADOW_PATHS_COUNT] = {
    "/home/etc/shadow",
    "/tmp/shadow",
    "/etc/shadow",
};

struct pw_entry {
    char name[64];
    char passwd[16];
    uid_t uid;
    gid_t gid;
    char gecos[64];
    char home[128];
    char shell[64];
};

static void lc_strip(char *s) {
    size_t n = strlen(s);
    while (n > 0 && (s[n - 1] == '\n' || s[n - 1] == '\r')) {
        s[--n] = 0;
    }
}

// Le um arquivo inteiro; retorna malloc'd (NULL se nao existir).
static char *lc_read_file(const char *path, size_t *out_len) {
    FILE *f = fopen(path, "r");
    if (!f) {
        return NULL;
    }
    size_t cap = 4096, len = 0;
    char *buf = (char *)malloc(cap);
    if (!buf) {
        fclose(f);
        return NULL;
    }
    for (;;) {
        if (len + 1024 > cap) {
            cap *= 2;
            char *nb = (char *)realloc(buf, cap);
            if (!nb) {
                free(buf);
                fclose(f);
                return NULL;
            }
            buf = nb;
        }
        size_t r = fread(buf + len, 1, 1024, f);
        len += r;
        if (r < 1024) {
            break;
        }
    }
    fclose(f);
    buf[len] = 0;
    if (out_len) {
        *out_len = len;
    }
    return buf;
}

// Parse de uma linha do passwd: nome:x:uid:gid:gecos:home:shell.
// Split manual (o strtok_r colapsa campos vazios — o gecos pode
// ser vazio e desalinharia tudo).
static int lc_parse_passwd_line(char *line, struct pw_entry *out) {
    char *f[7];
    int n = 0;
    f[n++] = line;
    for (char *p = line; *p && n < 7; p++) {
        if (*p == ':') {
            *p = 0;
            f[n++] = p + 1;
        }
    }
    if (n < 7) {
        return 0;
    }
    strncpy(out->name, f[0], sizeof(out->name) - 1);
    out->name[sizeof(out->name) - 1] = 0;
    strncpy(out->passwd, f[1], sizeof(out->passwd) - 1);
    out->passwd[sizeof(out->passwd) - 1] = 0;
    out->uid = (uid_t)atoi(f[2]);
    out->gid = (gid_t)atoi(f[3]);
    strncpy(out->gecos, f[4], sizeof(out->gecos) - 1);
    out->gecos[sizeof(out->gecos) - 1] = 0;
    strncpy(out->home, f[5], sizeof(out->home) - 1);
    out->home[sizeof(out->home) - 1] = 0;
    strncpy(out->shell, f[6], sizeof(out->shell) - 1);
    out->shell[sizeof(out->shell) - 1] = 0;
    return 1;
}

static int lc_find_passwd(const char *name, struct pw_entry *out) {
    char *data = lc_read_file("/etc/passwd", NULL);
    if (!data) {
        return 0;
    }
    int found = 0;
    char *save = NULL;
    for (char *line = strtok_r(data, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        struct pw_entry e;
        if (!lc_parse_passwd_line(line, &e)) {
            continue;
        }
        if (strcmp(e.name, name) == 0) {
            *out = e;
            found = 1;
            break;
        }
    }
    free(data);
    return found;
}

static int lc_find_passwd_uid(uid_t uid, struct pw_entry *out) {
    char *data = lc_read_file("/etc/passwd", NULL);
    if (!data) {
        return 0;
    }
    int found = 0;
    char *save = NULL;
    for (char *line = strtok_r(data, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        struct pw_entry e;
        if (!lc_parse_passwd_line(line, &e)) {
            continue;
        }
        if (e.uid == uid) {
            *out = e;
            found = 1;
            break;
        }
    }
    free(data);
    return found;
}

// Hash do usuario no overlay (primeiro arquivo que tiver a entrada).
// Retorna 1 e copia o hash (com o $6$...) em hash_out.
static int lc_find_shadow(const char *name, char *hash_out, size_t hash_sz) {
    for (int i = 0; i < SHADOW_PATHS_COUNT; i++) {
        char *data = lc_read_file(shadow_paths[i], NULL);
        if (!data) {
            continue;
        }
        int found = 0;
        char *save = NULL;
        for (char *line = strtok_r(data, "\n", &save); line;
             line = strtok_r(NULL, "\n", &save)) {
            char *colon = strchr(line, ':');
            if (!colon) {
                continue;
            }
            if ((size_t)(colon - line) == strlen(name) &&
                strncmp(line, name, colon - line) == 0) {
                char *hash = colon + 1;
                char *end = strchr(hash, ':');
                size_t n = end ? (size_t)(end - hash) : strlen(hash);
                if (n >= hash_sz) {
                    n = hash_sz - 1;
                }
                memcpy(hash_out, hash, n);
                hash_out[n] = 0;
                found = 1;
                break;
            }
        }
        free(data);
        if (found) {
            return 1;
        }
    }
    return 0;
}

// Verifica a senha em texto claro contra o hash do overlay.
static int lc_verify_password(const char *name, const char *plain) {
    char hash[256];
    if (!lc_find_shadow(name, hash, sizeof(hash))) {
        return 0;
    }
    if (hash[0] == 0 || hash[0] == '!' || hash[0] == '*') {
        return 0; // conta travada / sem senha
    }
    char *got = crypt(plain, hash);
    if (!got) {
        return 0;
    }
    return strcmp(got, hash) == 0;
}

// O usuario esta no grupo (lista de membros ou grupo primario)?
static int lc_user_in_group(const char *user, const char *group) {
    struct pw_entry pw;
    gid_t primary = (gid_t)-1;
    if (lc_find_passwd(user, &pw)) {
        primary = pw.gid;
    }
    char *data = lc_read_file("/etc/group", NULL);
    if (!data) {
        return 0;
    }
    int found = 0;
    char *save = NULL;
    for (char *line = strtok_r(data, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        char *save2 = NULL;
        char *gname = strtok_r(line, ":", &save2);
        if (!gname || strcmp(gname, group) != 0) {
            continue;
        }
        strtok_r(NULL, ":", &save2); // senha do grupo
        char *gid_s = strtok_r(NULL, ":", &save2);
        if (gid_s && primary != (gid_t)-1 && (gid_t)atoi(gid_s) == primary) {
            found = 1;
            break;
        }
        char *members = strtok_r(NULL, ":", &save2);
        if (members) {
            char *save3 = NULL;
            for (char *m = strtok_r(members, ",", &save3); m;
                 m = strtok_r(NULL, ",", &save3)) {
                if (strcmp(m, user) == 0) {
                    found = 1;
                    break;
                }
            }
        }
        if (found) {
            break;
        }
    }
    free(data);
    return found;
}

// Parser minimo do sudoers: linhas "usuario ALL=(ALL) ALL" ou
// "%grupo ALL=(ALL) ALL", com "NOPASSWD:" opcional antes do ultimo
// ALL. Retorna 1 se o usuario pode usar o sudo; nopasswd_out = 1
// se a regra tem NOPASSWD:.
static int lc_check_sudoers(const char *user, int *nopasswd_out) {
    if (nopasswd_out) {
        *nopasswd_out = 0;
    }
    char *data = lc_read_file("/etc/sudoers", NULL);
    if (!data) {
        return 0;
    }
    int allowed = 0;
    char *save = NULL;
    for (char *line = strtok_r(data, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        while (*line == ' ' || *line == '\t') {
            line++;
        }
        if (line[0] == 0 || line[0] == '#') {
            continue;
        }
        if (strncmp(line, "Defaults", 8) == 0) {
            continue;
        }
        // Tokens separados por espaco/tab. Formato real do arquivo:
        // "usuario ALL=(ALL) ALL" — o "ALL=(ALL)" e UM token so
        // (host=(runas)), e o comando vem depois (ALL, ou
        // "NOPASSWD: ALL" / "NOPASSWD:ALL").
        char *tok[8];
        int ntok = 0;
        char *save2 = NULL;
        for (char *t = strtok_r(line, " \t", &save2); t && ntok < 8;
             t = strtok_r(NULL, " \t", &save2)) {
            tok[ntok++] = t;
        }
        if (ntok < 3) {
            continue;
        }
        // tok[0] = usuario ou %grupo; tok[1] = host=(runas)
        // ("ALL=(ALL)" ou "ALL"); tok[2..] = comando.
        int match = 0;
        if (tok[0][0] == '%') {
            match = lc_user_in_group(user, tok[0] + 1);
        } else {
            match = strcmp(tok[0], user) == 0;
        }
        if (!match) {
            continue;
        }
        if (strcmp(tok[1], "ALL") != 0 &&
            strncmp(tok[1], "ALL=", 4) != 0) {
            continue;
        }
        // O comando tem que ser ALL; NOPASSWD: pode vir antes
        // (token proprio ou prefixo "NOPASSWD:ALL").
        int has_all = 0, has_nopasswd = 0;
        for (int i = 2; i < ntok; i++) {
            if (strcmp(tok[i], "ALL") == 0 ||
                strcmp(tok[i], "NOPASSWD:ALL") == 0) {
                has_all = 1;
            }
            if (strcmp(tok[i], "NOPASSWD:") == 0 ||
                strncmp(tok[i], "NOPASSWD:", 9) == 0) {
                has_nopasswd = 1;
            }
        }
        if (!has_all) {
            continue;
        }
        allowed = 1;
        if (has_nopasswd && nopasswd_out) {
            *nopasswd_out = 1;
        }
        break;
    }
    free(data);
    return allowed;
}

// Escreve a senha (hash ja pronto) no overlay: tenta
// /home/etc/shadow (disco ext2 montado), senao /tmp/shadow.
// Le o conteudo atual (do overlay, ou do /etc/shadow de build
// como base) e substitui/adiciona a linha do usuario.
static int lc_shadow_write(const char *name, const char *newhash) {
    char *base = NULL;
    for (int i = 0; i < SHADOW_PATHS_COUNT; i++) {
        base = lc_read_file(shadow_paths[i], NULL);
        if (base) {
            break;
        }
    }
    if (!base) {
        base = strdup("");
    }
    // Monta o conteudo novo.
    size_t cap = strlen(base) + strlen(name) + strlen(newhash) + 64;
    char *out = (char *)malloc(cap);
    if (!out) {
        free(base);
        return -1;
    }
    out[0] = 0;
    int replaced = 0;
    char *save = NULL;
    for (char *line = strtok_r(base, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        char *colon = strchr(line, ':');
        if (colon && (size_t)(colon - line) == strlen(name) &&
            strncmp(line, name, colon - line) == 0) {
            // Substitui o hash (campo 2), mantendo os demais.
            char *rest = strchr(colon + 1, ':');
            char tmp[LOGIN_MAX_LINE];
            snprintf(tmp, sizeof(tmp), "%s:%s%s", name, newhash,
                     rest ? rest : ":20000:0:99999:7:::");
            strncat(out, tmp, cap - strlen(out) - 1);
            strncat(out, "\n", cap - strlen(out) - 1);
            replaced = 1;
        } else {
            strncat(out, line, cap - strlen(out) - 1);
            strncat(out, "\n", cap - strlen(out) - 1);
        }
    }
    if (!replaced) {
        char tmp[LOGIN_MAX_LINE];
        snprintf(tmp, sizeof(tmp), "%s:%s:20000:0:99999:7:::\n", name,
                 newhash);
        strncat(out, tmp, cap - strlen(out) - 1);
    }
    free(base);
    // Destino: /home/etc/shadow se der p/ criar o diretorio e o
    // arquivo; senao /tmp/shadow (tmpfs, some no reboot).
    const char *dest = NULL;
    mkdir("/home/etc", 0755);
    FILE *f = fopen("/home/etc/shadow", "w");
    if (f) {
        dest = "/home/etc/shadow";
    } else {
        f = fopen("/tmp/shadow", "w");
        dest = "/tmp/shadow";
    }
    if (!f) {
        free(out);
        return -1;
    }
    fputs(out, f);
    fclose(f);
    chmod(dest, 0600);
    free(out);
    return 0;
}

// Le uma senha do stdin sem eco (termios). No console o kernel
// honra o ECHO off (tty.rs); no pty o eco e do proprio shell —
// um programa que le com fgets nao ecoa nada de qualquer forma.
// Devolve buffer estatico (NULL em EOF). Restaura o termios.
static char *lc_read_password(const char *prompt) {
    static char buf[128];
    struct termios oldt, newt;
    int have_termios = tcgetattr(0, &oldt) == 0;
    fputs(prompt, stdout);
    fflush(stdout);
    if (have_termios) {
        newt = oldt;
        newt.c_lflag &= ~(ECHO | ECHONL);
        tcsetattr(0, TCSANOW, &newt);
    }
    char *r = fgets(buf, sizeof(buf), stdin);
    if (have_termios) {
        tcsetattr(0, TCSANOW, &oldt);
    }
    fputc('\n', stdout);
    fflush(stdout);
    if (!r) {
        return NULL;
    }
    lc_strip(buf);
    return buf;
}

// Gera um salt p/ crypt: "$6$<16 chars>$" (SHA-512). Usa
// /dev/urandom (o kernel tem getrandom); cai p/ rand() se falhar.
static void lc_gen_salt(char *out, size_t out_sz) {
    static const char alpha[] =
        "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    unsigned char rnd[16];
    int fd = open("/dev/urandom", O_RDONLY);
    if (fd >= 0) {
        ssize_t n = read(fd, rnd, sizeof(rnd));
        close(fd);
        if (n != (ssize_t)sizeof(rnd)) {
            for (size_t i = 0; i < sizeof(rnd); i++) {
                rnd[i] = (unsigned char)(rand() ^ (i * 37));
            }
        }
    } else {
        for (size_t i = 0; i < sizeof(rnd); i++) {
            rnd[i] = (unsigned char)(rand() ^ (i * 37));
        }
    }
    char salt[17];
    for (int i = 0; i < 16; i++) {
        salt[i] = alpha[rnd[i] & 63];
    }
    salt[16] = 0;
    snprintf(out, out_sz, "$6$%s$", salt);
}

#endif // LOGINCOMMON_H
