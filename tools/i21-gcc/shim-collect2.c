/* Item 21 (Xande): shim do collect2 p/ diagnosticar o EFAULT do execv.
 * O driver executa o collect2 e morre com "execv: Bad address"; o mesmo
 * collect2 com 21 args, invocado do shell, EXECUTA. O shim registra o
 * argc/argv/envp exatos que o driver passa e depois executa o collect2
 * real com os mesmos argv/envp. Se o shim rodar, o exec do driver
 * funciona e o problema esta no argv/envp ou no binario; se o shim
 * nem rodar, o problema esta no exec do driver em si. */
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
int main(int argc, char **argv, char **envp) {
    FILE *f = fopen("/home/shim-log.txt", "a");
    if (f) {
        fprintf(f, "SHIM argc=%d\n", argc);
        for (int i = 0; i < argc; i++)
            fprintf(f, "argv[%d] len=%zu %s\n", i, strlen(argv[i]), argv[i]);
        int e = 0;
        while (envp[e]) e++;
        fprintf(f, "SHIM envc=%d\n", e);
        for (int i = 0; i < e; i++)
            fprintf(f, "envp[%d] len=%zu %s\n", i, strlen(envp[i]), envp[i]);
        fclose(f);
    }
    execve("/home/gcc/libexec/gcc/x86_64-linux-musl/13.3.0/collect2.real",
          argv, envp);
    f = fopen("/home/shim-log.txt", "a");
    if (f) { fprintf(f, "SHIM execve real falhou errno=%d\n", errno); fclose(f); }
    return 1;
}
