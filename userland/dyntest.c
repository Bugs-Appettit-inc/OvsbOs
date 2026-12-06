// dyntest.c — teste de binario DINAMICO maior (item 8 do roadmap).
// PIE musl (ld-musl), exercita a libc de verdade: malloc/free em
// volume, printf formatado, strings, qsort, getenv, getpid, errno.
// Saida esperada: "dyntest OK" e exit 0.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>

static int cmp_int(const void *a, const void *b) {
    int x = *(const int *)a, y = *(const int *)b;
    return (x > y) - (x < y);
}

int main(void) {
    printf("dyntest start pid=%d\n", (int)getpid());

    // 1. malloc/free em volume (o ld-musl usa brk/mmap p/ a heap).
    char *blk[256];
    for (int i = 0; i < 256; i++) {
        size_t n = 16 + (i * 37) % 4096;
        blk[i] = malloc(n);
        if (!blk[i]) { printf("dyntest FAIL malloc %d\n", i); return 1; }
        memset(blk[i], (char)(i & 0xff), n);
        if ((unsigned char)blk[i][n - 1] != (unsigned char)(i & 0xff)) {
            printf("dyntest FAIL pattern %d\n", i); return 1;
        }
    }
    for (int i = 0; i < 256; i += 2) free(blk[i]);
    for (int i = 1; i < 256; i += 2) free(blk[i]);
    printf("dyntest malloc OK\n");

    // 2. strings + printf formatado.
    char buf[128];
    snprintf(buf, sizeof buf, "n=%d hex=%x s=%s c=%c", 42, 0xdead, "abc", 'Z');
    if (strcmp(buf, "n=42 hex=dead s=abc c=Z") != 0) {
        printf("dyntest FAIL snprintf [%s]\n", buf); return 1;
    }
    char cat[64] = "foo";
    strcat(cat, "bar");
    if (strcmp(cat, "foobar") != 0 || strlen(cat) != 6) {
        printf("dyntest FAIL strcat\n"); return 1;
    }
    printf("dyntest string OK\n");

    // 3. qsort (ponteiros de funcao + relocacao).
    int v[1000];
    for (int i = 0; i < 1000; i++) v[i] = 1000 - i;
    qsort(v, 1000, sizeof(int), cmp_int);
    for (int i = 0; i < 1000; i++) {
        if (v[i] != i + 1) { printf("dyntest FAIL qsort %d\n", i); return 1; }
    }
    printf("dyntest qsort OK\n");

    // 4. env + errno (TLS: errno e por-thread via %fs).
    const char *p = getenv("PATH");
    printf("dyntest PATH=%s\n", p ? p : "(null)");
    errno = 0;
    FILE *f = fopen("/nao-existe/xyz", "r");
    if (f != NULL || errno != ENOENT) {
        printf("dyntest FAIL errno=%d\n", errno); return 1;
    }
    printf("dyntest errno OK\n");

    printf("dyntest OK\n");
    return 0;
}
