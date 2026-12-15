# Java no OVSB (HotSpot do Jey, ring 3 isolado)

`/bin/java` é o HotSpot 27 do OvsbOS-Jey como programa separado em
ring 3 (GPLv2+Classpath Exception), sobre a compatibilidade Linux
do OVSB. Cada app JVM é um processo isolado (espaço de endereço,
threads e heap próprios): `java [-cp caminho] [classe] [args...]`;
sem classe roda o degrau `jey.app.OvsbMain`. Componentes na imagem
de módulos embutida: java.base, java.logging, java.xml, java.sql,
java.desktop (headless), java.net.http, jdk.crypto.ec,
jdk.unsupported, mais app.jar/JDistro/HMCL/LWJGL embutidos pelo
blob. Display/rede crua/bloco do substrato Jey devolvem ENODEV no
OVSB (X11 e rede do OVSB são degrau seguinte).

Build: `sh userland/java-jey/build.sh && make JAVA_JEY=1` (blob
~75 MB fora do git; sem a flag a ISO padrão não muda). Heap de
degrau `-Xms32m -Xmx256m`: a arena mmap do OVSB é 1072 MiB
dividida com o desktop.

## Requisitos do PORT.md (TipOS/OHime) × OVSB

Referência de caminho: `userland-tipos/hotspot/PORT.md` do
TipGroup-inc/TipOS-staging (OHime autorizou usar o código dela;
aqui só os requisitos/ideias, com crédito — o Java que roda é o
nosso, do Jey, por já estar provado com JIT/G1/Swing/LWJGL no
QEMU; o do TipOS, HotSpot 26, roda Hello/desktop mas com
vazamento de ~136 MB por execução ainda aberto no PORT.md).

| Requisito | OVSB |
|---|---|
| sinais SIGSEGV/SIGBUS/SIGILL p/ safepoint/null check | rt_sigaction + entrega com siginfo/ucontext; #PF ring 3 vira SIGSEGV com si_addr |
| fila de pendentes, SA_SIGINFO, kill | kill/tgkill entregam (tgkill consertado); pendentes por bitmask (sem fila RT) |
| futex com espera de verdade | WAIT por polling com timeout/EINTR (sem lost wakeup: relê o valor); WAKE no-op |
| TLS FS.base | arch_prctl SET_FS/GET_FS por thread |
| clock_gettime/nanosleep | reais (PIT); gettimeofday consertado (era {0,0}) |
| mmap/mprotect/guard pages | mprotect real (PROT_NONE/RO/NX nas PTEs + faixas p/ demand paging), MAP_FIXED anonimo na arena |
| threads clone com stack | CLONE_VM real, tgid, clear_tid; exit_group mata o grupo |
| /proc, /sys mínimos | os que o desktop usa |
| mkdir/rename (javac) | existem (tmpfs e ext2) |
| jimage fora do kernel | divergência consciente: modules vai embutido no blob /bin/java (feature opcional), não solto no initramfs; mover p/ disco é degrau seguinte |

Limites honestos: sinais só 1–31, 64 FDs/processo, ~102
processos+threads no sistema (arena de kstacks), fork sem COW,
tmpfs 8 MiB. Teste: `tests/dbg-java-jey.py` (desktop de pé +
`JAVA OVSB OK` + rc=0 + EXC 0).
