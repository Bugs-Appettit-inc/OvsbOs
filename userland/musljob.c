// musljob.c — diagnostico do controle de job com a libc musl de
// verdade (Fase 2 item 10). O jobctl.c usa syscalls cruas; este usa
// getpgrp()/getpgid()/tcgetpgrp()/tcsetpgrp() da musl, p/ ver se a
// libc chama os mesmos numeros e o que devolve no console serial.
// Binario musl estatico (molde do phdr-test).
#include <unistd.h>
#include <stdio.h>
#include <errno.h>

int main(void)
{
    printf("musljob: pid=%d getpgrp=%d getpgid(0)=%d\n",
           getpid(), getpgrp(), getpgid(0));
    fflush(stdout);
    errno = 0;
    int r = tcgetpgrp(0);
    printf("musljob: tcgetpgrp(0)=%d errno=%d\n", r, errno);
    fflush(stdout);
    errno = 0;
    r = tcsetpgrp(0, getpgrp());
    printf("musljob: tcsetpgrp(0,getpgrp)=%d errno=%d\n", r, errno);
    fflush(stdout);
    return 0;
}
