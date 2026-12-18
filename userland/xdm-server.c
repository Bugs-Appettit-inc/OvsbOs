// /bin/xdm-server — wrapper do servidor X p/ o XDM (Fase 8 item 23).
//
// O XDM (xdm) executa o servidor listado no Xservers com
// `execv(argv[0], argv)` e espera o SIGUSR1 de "pronto" (ou o
// openDelay). Ele nao sabe reivindicar o display do ORRA nem
// escrever o pidfile que o xstart/harness leem. Este wrapper faz
// isso: forka o /bin/Xfbdev com os argumentos recebidos (os da
// linha do Xservers + o `-auth <arquivo>` que o xdm acrescenta),
// escreve o pid do X em /tmp/xserver.pid, reivindica o display
// p/ ele (ioctl FB_CLAIM_DISPLAY, como o xstart fazia) e espera
// o X morrer — ai libera o display e sai (o xdm reinicia o
// servidor sozinho, com um wrapper novo e uma reivindicacao nova).
//
// SIGUSR1 (o "pronto" do X): o X so manda o SIGUSR1 p/ o PAI
// dele (o wrapper) quando fica pronto — e o xdm e quem esta
// esperando o sinal (serverPause). Sem o repasse, o xdm ficava
// preso no serverPause ate o openDelay (15 s de tempo do
// convidado — sob TCG isso sao minutos de parede; o boot de
// diagnostico com -debug 1 confirmou: "Server Started 10" e
// silencio depois). O wrapper instala um handler de SIGUSR1
// DEPOIS do fork (o X tem que herdar SIGUSR1=SIG_IGN, senao ele
// nem manda o sinal — ver InitParentProcess em os/connection.c)
// e o handler repassa o sinal p/ o pai do wrapper (o xdm, via
// getppid). O wait4 do wrapper tolera o EINTR do repasse.
//
// Sem o wrapper, o primeiro programa a mapear o /dev/fb0 depois
// do X subir poderia desenhar por cima do desktop (o problema que
// o FB_CLAIM_DISPLAY resolve desde a Fase 6 item 35).
//
// ELF estatico, -nostdlib, syscalls Linux via `syscall` (padrao
// do xstart.c). Roda como root (o xdm executa o servidor como
// root). Saida no serial (fd 1).

static long sys2(long num, long a1, long a2) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys4(long num, long a1, long a2, long a3, long a4) {
    register long r10 __asm__("r10") = a4;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(r10)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys1(long num, long a1) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys0(long num) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num)
                      : "rcx", "r11", "memory");
    return r;
}

// Numeros Linux x86_64.
#define SYS_WRITE 1
#define SYS_CLOSE 3
#define SYS_RT_SIGACTION 13
#define SYS_RT_SIGPROCMASK 14
#define SYS_IOCTL 16
#define SYS_FORK 57
#define SYS_EXECVE 59
#define SYS_EXIT 60
#define SYS_WAIT4 61
#define SYS_KILL 62
#define SYS_GETPPID 110
#define SYS_UNLINK 87
#define SYS_EXIT_GROUP 231
#define SYS_OPENAT 257

#define SIGUSR1 10

// Restorer do handler de SIGUSR1 (rt_sigreturn, syscall 15) — o
// kernel do ORRA exige sa_restorer (ver build_signal_frame: sem
// ele o retorno do handler pula p/ 0). Layout do sigaction do
// kernel (32 bytes): handler, flags, restorer, mask.
__attribute__((naked)) static void sigusr1_restorer(void) {
    __asm__ volatile ("mov $15, %rax\n\tsyscall\n\t");
}

// X_READY: handler so marca flag (nada de arquivo no handler);
// o loop principal grava o pidfile fora dele. Pidfile publicado
// = X sinalizou pronto (SIGUSR1), nao so fork/exec.
static volatile int x_ready = 0;
static void sigusr1_forward(int sig) {
    (void)sig;
    x_ready = 1;
    long ppid = sys0(SYS_GETPPID);
    if (ppid > 1) {
        sys2(SYS_KILL, ppid, SIGUSR1); // p/ o xdm
    }
}

struct kernel_sigaction {
    long handler;
    long flags;
    long restorer;
    long mask;
};

// Bloqueia/desbloqueia SIGUSR1 (rt_sigprocmask). Fecha a corrida
// do PC real: o X sobe em ms e mandava o SIGUSR1 antes do handler
// existir — caia no SIG_IGN herdado e o xdm ficava preso no
// serverPause (stipple cinza sem greeter). Bloqueado antes do
// fork, o sinal fica pendente e e entregue ao desbloquear, ja
// com o handler instalado. O filho desbloqueia antes do exec
// (a disposicao SIG_IGN se mantem, que e o que o X testa).
static void sigusr1_mask(long how) {
    long set = 1L << (SIGUSR1 - 1);
    sys4(SYS_RT_SIGPROCMASK, how, (long)&set, 0, 8);
}
#define SIG_BLOCK 0
#define SIG_UNBLOCK 1

static void install_sigusr1_forward(void) {
    struct kernel_sigaction act;
    act.handler = (long)sigusr1_forward;
    act.flags = 0;
    act.restorer = (long)sigusr1_restorer;
    act.mask = 0;
    sys4(SYS_RT_SIGACTION, SIGUSR1, (long)&act, 0, 8);
}

#define AT_FDCWD (-100)
#define O_WRONLY 01
#define O_CREAT 0100
#define O_TRUNC 01000

// ioctls ORRA-privados do /dev/fb0 (ver kernel/src/drivers/vesa.rs).
#define FB_CLAIM_DISPLAY 0x4607
#define FB_RELEASE_DISPLAY 0x4609

static void putstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(SYS_WRITE, 1, (long)s, (long)n);
}

static void putnum(long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { putstr("0"); return; }
    if (v < 0) { putstr("-"); v = -v; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

static void write_file(const char *path, const char *data) {
    long fd = sys4(SYS_OPENAT, AT_FDCWD, (long)path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    unsigned long n = 0;
    while (data[n]) n++;
    sys3(SYS_WRITE, fd, (long)data, (long)n);
    sys1(SYS_CLOSE, fd);
}

static void write_pidfile(long pid) {
    char buf[24];
    int i = 0;
    long v = pid;
    char tmp[24];
    int t = 0;
    if (v == 0) { buf[i++] = '0'; }
    else {
        while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
        while (t > 0) buf[i++] = tmp[--t];
    }
    buf[i++] = '\n';
    buf[i] = 0;
    write_file("/tmp/xserver.pid", buf);
}

// argv: ["/bin/xdm-server", <args do Xfbdev...>]. O argv do X e
// argv+1 com argv[0] trocado por /bin/Xfbdev (o execve precisa do
// caminho do servidor em argv[0]).
int main(int argc, char **argv) {
    (void)argc;
    static char *xargv[32];
    static char *xenvp[] = {
        "PATH=/bin:/usr/bin:/home/bin",
        "HOME=/tmp",
        "TERM=linux",
        "DISPLAY=:0",
        "DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/dbus-session",
        0
    };
    if (argc < 2 || argc > 30) {
        putstr("XDM-SERVER: uso: xdm-server <args do Xfbdev>\n");
        return 1;
    }
    xargv[0] = "/bin/Xfbdev";
    for (int i = 1; i < argc; i++) {
        xargv[i] = argv[i];
    }
    xargv[argc] = 0;
    sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
    sigusr1_mask(SIG_BLOCK);
    long pid = sys0(SYS_FORK);
    if (pid < 0) {
        putstr("XDM-SERVER: fork do X falhou\n");
        return 1;
    }
    if (pid == 0) {
        sigusr1_mask(SIG_UNBLOCK);
        sys3(SYS_EXECVE, (long)"/bin/Xfbdev", (long)xargv, (long)xenvp);
        sys1(SYS_EXIT, 1);
    }
    // Repasse do SIGUSR1 p/ o xdm: handler instalado com o sinal
    // ainda bloqueado; ao desbloquear, o pendente (X rapido no
    // PC real) e entregue e repassado. Sem isso: stipple eterno.
    install_sigusr1_forward();
    sigusr1_mask(SIG_UNBLOCK);
    // Sem pidfile ainda: fork nao prova exec nem X pronto.
    putstr("XDM-SERVER: X lancado pid=");
    putnum(pid);
    putstr("\n");
    // Reivindica o display p/ o X (o fd fica aberto ate o X
    // morrer: e ele que segura a reivindicacao).
    long fb_fd = sys4(SYS_OPENAT, AT_FDCWD, (long)"/dev/fb0", 0, 0);
    if (fb_fd >= 0) {
        long r = sys3(SYS_IOCTL, fb_fd, FB_CLAIM_DISPLAY, pid);
        if (r != 0) {
            putstr("XDM-SERVER: aviso: FB_CLAIM_DISPLAY falhou\n");
        }
    }
    // Espera o X morrer. O wait4 retorna -EINTR quando o SIGUSR1
    // do X chega (o handler repassa p/ o xdm) — volta a esperar
    // so nesse caso (outro erro sai do loop: o X ja nao e nosso
    // filho ou morreu).
    int status = 0;
    long w;
    int publicado = 0;
    for (;;) {
        w = sys4(SYS_WAIT4, pid, (long)&status, 0, 0);
        if (w == -4) { // -EINTR: SIGUSR1 chegou?
            if (x_ready && !publicado) {
                x_ready = 0;
                publicado = 1;
                write_pidfile(pid);
                putstr("XDM-SERVER: X_READY pid=");
                putnum(pid);
                putstr(" (pidfile publicado)\n");
            }
            continue;
        }
        break;
    }
    if (!publicado)
        putstr("XDM-SERVER: X morreu sem X_READY (exec/init falhou)\n");
    if (fb_fd >= 0) {
        sys3(SYS_IOCTL, fb_fd, FB_RELEASE_DISPLAY, 0);
        sys1(SYS_CLOSE, fb_fd);
    }
    sys1(SYS_UNLINK, (long)"/tmp/xserver.pid");
    putstr("XDM-SERVER: X morreu, saindo\n");
    // Devolve o status do X (o xdm so quer saber que o servidor
    // morreu; o codigo nao muda o restart dele).
    if (status == 0) {
        return 0;
    }
    return 1;
}

__attribute__((used)) static void run(unsigned long rsp) {
    (void)rsp;
    // O _start padrao do xstart passa rsp; o main aqui nao usa
    // argc/argv do stack — o kernel do ORRA entrega argv no stack
    // do processo no formato Linux; o run() do xstart nao o usa
    // porque o xstart nao tem args. Aqui precisamos do argv: ele
    // esta no stack em rsp ([rsp]=argc, [rsp+8]=argv[0]...).
    long argc = *(long *)rsp;
    char **argv = (char **)(rsp + 8);
    long rc = main((int)argc, argv);
    sys1(SYS_EXIT_GROUP, rc);
    for (;;) {}
}

__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov %%rsp, %%rdi\n\t"
        "call run\n\t"
        "1: hlt\n\t"
        "jmp 1b\n\t"
        :
        :
        : "memory"
    );
}
