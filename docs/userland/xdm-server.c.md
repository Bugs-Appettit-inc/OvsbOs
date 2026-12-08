# xdm-server.c - Wrapper do servidor X para o XDM (Item 23)

**Caminho do Código:** `userland/xdm-server.c`, binário `/bin/xdm-server` (ELF estático, `-nostdlib`, syscalls Linux via `syscall`, como o `xstart.c`)
**Linguagem:** C (sem libc)
**Depende de:** `/bin/Xfbdev` (o servidor X), ioctl `FB_CLAIM_DISPLAY` do kernel
**É dependência de:** `xdm` (o `Xservers` lista `/bin/xdm-server` como o servidor do display `:0`)

## 📌 Responsabilidade

- Fazer o que o xdm não sabe: o xdm executa o servidor listado no `Xservers` com `execv(argv[0], argv)` e espera o SIGUSR1 de "pronto" (ou o openDelay). Ele não sabe reivindicar o display do ORRA nem escrever o pidfile que o xstart/harness leem. Este wrapper: forka o `/bin/Xfbdev` com os argumentos recebidos (os da linha do `Xservers` + o `-auth <arquivo>` que o xdm acrescenta), escreve o pid do X em `/tmp/xserver.pid`, reivindica o display p/ ele (ioctl `FB_CLAIM_DISPLAY`, como o xstart fazia) e espera o X morrer — aí libera o display e sai (o xdm reinicia o servidor sozinho, com um wrapper novo e uma reivindicação nova).
- **Repasse do SIGUSR1:** o X só manda o SIGUSR1 p/ o PAI dele (o wrapper) quando fica pronto — e o xdm é quem está esperando o sinal (`serverPause`). Sem o repasse, o xdm ficava preso no `serverPause` até o openDelay (15 s de tempo do convidado — sob TCG isso são minutos de parede; o boot de diagnóstico com `-debug 1` confirmou: "Server Started 10" e silêncio depois). O wrapper instala um handler de SIGUSR1 DEPOIS do fork (o X tem que herdar SIGUSR1=SIG_IGN, senão ele nem manda o sinal — ver `InitParentProcess` em `os/connection.c`) e o handler repassa o sinal p/ o pai do wrapper (o xdm, via `getppid`). O `wait4` do wrapper tolera o EINTR do repasse.
- **Roda como root** (o xdm executa o servidor como root). Saída no serial (fd 1).

## 🔗 Interligações

- **Conexão com Userland:** o `xdm` (`/bin/xdm -nodaemon`, lançado pelo `xstart`) o executa via `Xservers`; o `xstart` lê o `/tmp/xserver.pid` que ele escreve p/ saber que o X subiu.
- **Conexão com Kernel:** o ioctl `FB_CLAIM_DISPLAY` impede que o primeiro programa a mapear o `/dev/fb0` depois do X subir desenhe por cima do desktop (o problema que o `FB_CLAIM_DISPLAY` resolve desde a Fase 6 item 35).

## 💡 Notas e Débitos Técnicos

- Sem o wrapper, o primeiro programa a mapear o `/dev/fb0` depois do X subir poderia desenhar por cima do desktop.
- O wrapper sai quando o X morre; o xdm reinicia o servidor sozinho com um wrapper novo.
