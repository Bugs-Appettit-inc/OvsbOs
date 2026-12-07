// OvsbOS ORRA - /bin/passwd (Fase 8 item 30).
//
// Troca de senha: root muda a de qualquer usuario; nao-root so a
// propria (e precisa da senha atual). A nova senha e pedida 2x e
// gravada no overlay (/home/etc/shadow se o /home estiver montado,
// senao /tmp/shadow) — nunca no initramfs.
//
// Salt aleatorio via /dev/urandom, hash SHA-512 ($6$, crypt da musl).
//
// Uso: passwd [usuario]
//
// Base 0x33C00000 (livre: sudo 0x33A00000, logintest 0x34000000).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <crypt.h>
#include <syslog.h>

#include "logincommon.h"

int main(int argc, char **argv) {
    uid_t me = getuid();
    const char *target = NULL;
    char self_name[64] = {0};
    if (argc > 1) {
        target = argv[1];
    } else {
        struct pw_entry self;
        if (!lc_find_passwd_uid(me, &self)) {
            fprintf(stderr, "passwd: usuario desconhecido (uid %d)\n", me);
            return 1;
        }
        strncpy(self_name, self.name, sizeof(self_name) - 1);
        target = self_name;
    }
    struct pw_entry pw;
    if (!lc_find_passwd(target, &pw)) {
        fprintf(stderr, "passwd: usuario desconhecido: %s\n", target);
        return 1;
    }
    if (me != 0 && me != pw.uid) {
        fprintf(stderr, "passwd: so pode trocar a propria senha\n");
        return 1;
    }
    if (me != 0) {
        char *cur = lc_read_password("Senha atual: ");
        int ok = cur && lc_verify_password(target, cur);
        if (cur) {
            memset(cur, 0, strlen(cur));
        }
        if (!ok) {
            fprintf(stderr, "passwd: senha atual incorreta\n");
            return 1;
        }
    }
    char *n1 = lc_read_password("Nova senha: ");
    char n1_copy[128] = {0};
    if (n1) {
        strncpy(n1_copy, n1, sizeof(n1_copy) - 1);
        memset(n1, 0, strlen(n1));
    }
    char *n2 = lc_read_password("Nova senha (novamente): ");
    int match = n2 && strcmp(n1_copy, n2) == 0;
    if (n2) {
        memset(n2, 0, strlen(n2));
    }
    if (!match) {
        fprintf(stderr, "passwd: as senhas nao conferem\n");
        memset(n1_copy, 0, sizeof(n1_copy));
        return 1;
    }
    if (n1_copy[0] == 0) {
        fprintf(stderr, "passwd: senha vazia nao vale\n");
        memset(n1_copy, 0, sizeof(n1_copy));
        return 1;
    }
    char salt[24];
    lc_gen_salt(salt, sizeof(salt));
    char *hash = crypt(n1_copy, salt);
    if (!hash) {
        fprintf(stderr, "passwd: crypt falhou\n");
        memset(n1_copy, 0, sizeof(n1_copy));
        return 1;
    }
    char hash_copy[256];
    strncpy(hash_copy, hash, sizeof(hash_copy) - 1);
    hash_copy[sizeof(hash_copy) - 1] = 0;
    memset(n1_copy, 0, sizeof(n1_copy));
    if (lc_shadow_write(target, hash_copy) != 0) {
        fprintf(stderr, "passwd: nao consegui gravar a senha\n");
        return 1;
    }
    printf("passwd: senha de %s trocada\n", target);
    openlog("passwd", LOG_PID, LOG_AUTH);
    syslog(LOG_INFO, "password changed for %s by uid %d", target, me);
    closelog();
    return 0;
}
