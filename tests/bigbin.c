/* bigbin.c — binario de teste do loader com streaming (parte C).
 *
 * Um ELF estatico com ~100 MB em .rodata (o array `big`, definido
 * em bigbin-data.s): maior que o teto antigo VFS_EXEC_MAX (48 MiB)
 * e maior que o heap do kernel (96 MiB) — so passa com o loader
 * de streaming. O programa confere alguns bytes amostrados do
 * array (prova que o .rodata foi carregado inteiro e certo) e
 * imprime o marcador p/ o harness ler via debugfs. Sem libc
 * dinamica: estatico, ET_EXEC.
 *
 * O array NAO e definido aqui: um initializer de 100 MB em C
 * (`[0 ... N-1] = 0x5A`) estoura a memoria do cc1 no host (OOM).
 * Ele vive em bigbin-data.s (`.fill`), que o `as` monta com
 * memoria constante.
 */
#include <stdio.h>

/* Tamanho do array em MiB — via -DBIGBIN_MB (padrao 100). */
#ifndef BIGBIN_MB
#define BIGBIN_MB 100
#endif

#define BIG_LEN (BIGBIN_MB * 1024UL * 1024UL)

extern const unsigned char big[];

int main(void)
{
    unsigned long sum = 0;
    unsigned long i;
    /* Amostra: 1 byte a cada 1 MiB + primeiro e ultimo. */
    for (i = 0; i < BIG_LEN; i += 1024 * 1024)
        sum += big[i];
    sum += big[BIG_LEN - 1];
    if (sum != (unsigned long)(BIGBIN_MB + 1) * 0x5AU) {
        printf("BIGBIN CORRUPT sum=%lu\n", sum);
        return 1;
    }
    printf("BIGBIN OK size=%lu sum=%lu\n", BIG_LEN, sum);
    return 0;
}
