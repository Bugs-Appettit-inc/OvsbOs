# Java no OVSB (HotSpot do Jey)

`/bin/java` é o HotSpot 27 do OvsbOS-Jey rodando como programa
separado em ring 3 (GPLv2+Classpath Exception), sobre a camada de
compatibilidade Linux do OVSB — o kernel (GPLv3) só vê um processo
de usuário comum, sem fusão de binários.

Build (blob fora do git, ~75 MB):

```sh
sh userland/java-jey/build.sh
make JAVA_JEY=1
```

Sem `JAVA_JEY=1` a ISO padrão e o desktop não mudam. O backend
`JEY_BACKEND_OVSB` (no repo Ovsb-Jey) traduz as syscalls do
substrato Jey para as syscalls Linux do OVSB; display/rede crua/
bloco do substrato devolvem ENODEV (X11 e rede do OVSB são degrau
seguinte). Heap de degrau: `-Xms32m -Xmx256m` (arena mmap do OVSB
é 1072 MiB dividida com o desktop).
