// userland/apps/xsession.c — sessao grafica do usuario (Fase 8 item 23).
//
// Executado pelo Xsession do XDM (como o usuario logado — o XDM ja
// fez setgid/setuid/initgroups antes). Le /tmp/.xlogin ("uid gid
// nome home", escrito pelo Xsession), monta o env da sessao e forka
// os apps do desktop (dbus-daemon, audiod, fvwm, xwallpaper,
// settingsd, notifyd, st, xfocus) com os mesmos intervalos da
// antiga sessao do xstart — menos o X (ja esta no ar) e o lockd
// (o Xstartup o sobe como root depois do login).
//
// Ao terminar de forkar tudo, escreve /tmp/.xsession-up (o
// harness espera o "desktop iniciado" do Xsession) e ESPERA o
// fvwm terminar — o xdm considera a sessao terminada quando o
// processo da sessao sai, e sair 0 aqui matava o desktop no
// nascimento (o Xreset rodava e o X morria; fix do RERUN2c). Os
// outros apps ficam orfaos p/ o init (subreaper) e o Xreset os
// mata pela lista /tmp/.xsession-pids quando a sessao termina.
//
// Corrida da 1a tecla (item 23, porte do XDM): o fvwm usa
// SloppyFocus (o foco segue o mouse; o ponteiro nasce no centro
// da tela, fora da janela do st), e o xfocus existe justamente p/
// dar o foco inicial ao st (XWarpPointer + XSetInputFocus, com
// retentativas ate 3 s). Antes, o xsession escrevia o
// .xsession-up IMEDIATAMENTE depois de forkar o xfocus, e o
// harness digitava antes do xfocus terminar — a 1a tecla se
// perdia. Agora o xsession espera o xfocus terminar (waitpid)
// antes de escrever o .xsession-up.
//
// Env da sessao: PATH, HOME=<home do usuario>, USER, LOGNAME,
// SHELL=/bin/sh, TERM=linux, DISPLAY=:0, DBUS_SESSION_BUS_ADDRESS
// e XAUTHORITY (o cookie do servidor, herdado do Xsession — sem
// ele o fvwm/st nao abrem o display :0, porque o X do xdm sobe
// com -auth; o fluxo antigo com xlogin nao tinha -auth e por isso
// nao precisava).
//
// Base 0x36400000.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>

static char *g_envp[16];
static char g_home_env[160];
static char g_user_env[80];
static char g_logname_env[80];
static char g_xauth_env[256];

static pid_t spawn(const char *path, char *const argv[]) {
    pid_t pid = fork();
    if (pid == 0) {
        execve(path, argv, g_envp);
        _exit(1);
    }
    if (pid < 0) {
        printf("XSESSION: fork de %s falhou\n", path);
        fflush(stdout);
        return -1;
    }
    // Registra o pid p/ o Xreset: quando a sessao termina, o
    // Xreset mata os apps da sessao (dbus-daemon, audiod e
    // settingsd nao sao clientes X e sobreviveriam como orfaos
    // segurando o barramento — a sessao seguinte nasceria sem
    // eles).
    FILE *pf = fopen("/tmp/.xsession-pids", "a");
    if (pf) {
        fprintf(pf, "%d\n", (int)pid);
        fclose(pf);
    }
    return pid;
}

// Estado de um processo em /proc/<pid>/stat (campo 3: R/S/D/Z).
// Devolve '?' se o /proc nao tiver o pid (ja morreu / nao existe).
static char proc_state(pid_t pid) {
    char path[32];
    snprintf(path, sizeof(path), "/proc/%d/stat", (int)pid);
    FILE *f = fopen(path, "r");
    if (!f) return '?';
    char buf[512];
    if (!fgets(buf, sizeof(buf), f)) { fclose(f); return '?'; }
    fclose(f);
    char *rp = strrchr(buf, ')');
    if (!rp || rp[1] != ' ') return '?';
    return rp[2];
}

int main(void) {
    FILE *f = fopen("/tmp/.xlogin", "r");
    if (!f) {
        printf("XSESSION: sem /tmp/.xlogin\n");
        return 1;
    }
    int uid = -1, gid = -1;
    char name[64] = {0};
    char home[128] = {0};
    int n = fscanf(f, "%d %d %63s %127s", &uid, &gid, name, home);
    fclose(f);
    if (n != 4 || uid < 0 || name[0] == 0 || home[0] == 0) {
        printf("XSESSION: /tmp/.xlogin invalido\n");
        return 1;
    }
    // HOME gravavel (Fase 10, Geany): o root tem home "/" (passwd) e
    // a raiz do initramfs e so-leitura — o mkdir de $HOME/.config
    // falha e o Geany abre o dialogo "Configuration directory could
    // not be created" na startup e sai sem abrir o editor. Se o
    // $HOME nao aceitar escrita, cai p/ /tmp/home-<nome> (tmpfs):
    // o Geany usa $HOME/.config/geany e o fontconfig $HOME/.cache.
    // No pendrive o /home e montado (ext2) e o $HOME normal e
    // gravavel — o fallback so vale no live (ISO sem disco). Mesmo
    // padrao do login.c do console (mkdir + chown da home).
    {
        char htest[256];
        mkdir(home, 0755);
        int writable = 0;
        if (snprintf(htest, sizeof(htest), "%s/.orra-hometest", home) < (int)sizeof(htest)) {
            FILE *tf = fopen(htest, "w");
            if (tf) {
                fputs("x", tf);
                fclose(tf);
                remove(htest);
                writable = 1;
            }
        }
        if (!writable) {
            char hfb[160];
            snprintf(hfb, sizeof(hfb), "/tmp/home-%s", name);
            mkdir(hfb, 0755);
            if (snprintf(htest, sizeof(htest), "%s/.orra-hometest", hfb) < (int)sizeof(htest)) {
                FILE *tf = fopen(htest, "w");
                if (tf) {
                    fputs("x", tf);
                    fclose(tf);
                    remove(htest);
                    printf("XSESSION: HOME %s sem escrita, usando %s\n", home, hfb);
                    fflush(stdout);
                    strncpy(home, hfb, sizeof(home) - 1);
                    home[sizeof(home) - 1] = 0;
                } else {
                    printf("XSESSION: HOME %s sem escrita e fallback %s falhou (seguindo com %s)\n",
                           home, hfb, home);
                    fflush(stdout);
                }
            }
        }
    }
    snprintf(g_home_env, sizeof(g_home_env), "HOME=%s", home);
    snprintf(g_user_env, sizeof(g_user_env), "USER=%s", name);
    snprintf(g_logname_env, sizeof(g_logname_env), "LOGNAME=%s", name);
    int ei = 0;
    g_envp[ei++] = "PATH=/bin:/usr/bin:/home/bin";
    g_envp[ei++] = g_home_env;
    g_envp[ei++] = g_user_env;
    g_envp[ei++] = g_logname_env;
    g_envp[ei++] = "SHELL=/bin/sh";
    g_envp[ei++] = "TERM=linux";
    g_envp[ei++] = "DISPLAY=:0";
    g_envp[ei++] = "DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/dbus-session";
    // XAUTHORITY (Fase 8 item 23): o Xsession do XDM herda do xdm o
    // cookie do servidor (setUserEnv poe XAUTHORITY=<authfile> no
    // env da sessao) e o exec p/ ca preserva o env — repassa p/ os
    // apps do desktop. Sem ele o X (que o xdm sobe com -auth)
    // rejeita fvwm/st/etc. com "can't open display :0".
    {
        const char *xa = getenv("XAUTHORITY");
        if (xa && xa[0]) {
            snprintf(g_xauth_env, sizeof(g_xauth_env), "XAUTHORITY=%s", xa);
            g_envp[ei++] = g_xauth_env;
        } else {
            printf("XSESSION: sem XAUTHORITY no env (display pode recusar)\n");
            fflush(stdout);
        }
    }
    g_envp[ei++] = NULL;

    printf("XSESSION: subindo sessao de %s (uid %d)\n", name, uid);
    fflush(stdout);

    // D-Bus de sessao primeiro (os servicos pedem o nome no boot).
    {
        char *argv[] = { "/bin/dbus-daemon", NULL };
        spawn("/bin/dbus-daemon", argv);
    }
    sleep(1);
    // Audio (o audiod como o usuario abre o /dev/dsp 0666).
    {
        char *argv[] = { "/bin/audiod", NULL };
        spawn("/bin/audiod", argv);
    }
    sleep(1);
    // WM — o pid e guardado: o xsession ESPERA o fvwm terminar
    // (ver o fim do main). Sem isso a sessao morria no nascimento.
    // Fase 10 (Toca no fvwm3): tenta o fvwm3 primeiro; se ele nao
    // subir (pid <= 0), cai no fvwm 2.6.9, que continua intacto.
    pid_t fvwm_pid = -1;
    {
        char *argv[] = { "/bin/fvwm3", NULL };
        fvwm_pid = spawn("/bin/fvwm3", argv);
    }
    if (fvwm_pid <= 0) {
        char *argv[] = { "/bin/fvwm", NULL };
        fvwm_pid = spawn("/bin/fvwm", argv);
        printf("XSESSION: fvwm3 nao subiu, fallback p/ fvwm 2.6.9\n");
    }
    printf("XSESSION: fvwm pid=%d\n", (int)fvwm_pid);
    fflush(stdout);
    sleep(2);
    // Papel de parede.
    {
        char *argv[] = { "/bin/xwallpaper", "/wallpaper.png", "fill", NULL };
        spawn("/bin/xwallpaper", argv);
    }
    sleep(1);
    // Servicos do desktop.
    {
        char *argv[] = { "/bin/settingsd", NULL };
        spawn("/bin/settingsd", argv);
    }
    sleep(1);
    {
        char *argv[] = { "/bin/notifyd", NULL };
        spawn("/bin/notifyd", argv);
    }
    sleep(1);
    // Terminal.
    pid_t st_pid = -1;
    {
        char *argv[] = { "/bin/st", NULL };
        st_pid = spawn("/bin/st", argv);
    }
    printf("XSESSION: st pid=%d\n", (int)st_pid);
    fflush(stdout);
    sleep(2);
    // Diagnostico (Fase 10): o st nao aparecia no desktop fvwm3
    // (t3/t4) — diz se ele morreu antes do xfocus.
    if (st_pid > 0) {
        int wst = 0;
        pid_t r = waitpid(st_pid, &wst, WNOHANG);
        printf("XSESSION: st pid=%d waitpid WNOHANG ret=%d status=%d errno=%d\n",
               (int)st_pid, (int)r, wst, errno);
        fflush(stdout);
    }
    // Foco inicial — espera terminar (ver o comentario no topo:
    // sem isso a 1a tecla digitada no st se perde). Espera
    // LIMITADA (Fase 10, t5): o xfocus travava (nunca voltava) e
    // o xsession ficava preso no waitpid para sempre — a sessao
    // nunca marcava .xsession-up e o harness desistia. Espera no
    // maximo 10 s, imprime o estado do st e do xfocus
    // (/proc/<pid>/stat: R rodando, S dormindo, D dormindo sem
    // poder ser interrompido, Z zumbi) e segue mesmo assim: a
    // sessao nao pode depender do foco p/ existir.
    pid_t focus_pid = -1;
    {
        char *argv[] = { "/bin/xfocus", NULL };
        focus_pid = spawn("/bin/xfocus", argv);
    }
    if (focus_pid > 0) {
        int st = 0;
        pid_t r = -1;
        for (int i = 0; i < 10 && r < 0; i++) {
            r = waitpid(focus_pid, &st, WNOHANG);
            if (r < 0) break;
            if (r == 0) sleep(1);
        }
        printf("XSESSION: xfocus pid=%d wait ret=%d status=%d estado=%c (st pid=%d estado=%c)\n",
               (int)focus_pid, (int)r, st, proc_state(focus_pid),
               (int)st_pid, proc_state(st_pid));
        fflush(stdout);
    }

    // RAM (Fase 10): dump de /proc/*/stat no log serial — pid,
    // comm e rss (paginas de 4 KiB). O harness nao tem terminal
    // p/ rodar o awk quando o st nao abre, entao o proprio
    // xsession imprime os numeros uma vez, depois do foco.
    {
        pid_t rp = fork();
        if (rp == 0) {
            char *argv[] = { "/bin/sh", "-c",
                "awk '{print $1, $2, $24}' /proc/[0-9]*/stat", NULL };
            execve("/bin/sh", argv, g_envp);
            _exit(1);
        }
        if (rp > 0) { int wst = 0; waitpid(rp, &wst, 0); }
    }
    printf("XSESSION: fim do dump de RAM\n");
    fflush(stdout);
    // Sonda X (Fase 10): o st fica vivo sem janela e o xfocus nao
    // volta — roda o xinfo (cliente X que imprime a arvore de
    // janelas + _NET_ACTIVE_WINDOW no log serial) p/ dizer se um
    // cliente X novo conecta nesse ponto e se o st chegou a criar
    // janela (e onde/mapeada ou nao). Espera no maximo 10 s.
    {
        pid_t xp = fork();
        if (xp == 0) {
            char *argv[] = { "/bin/xinfo", NULL };
            execve("/bin/xinfo", argv, g_envp);
            _exit(1);
        }
        if (xp > 0) {
            int wst = 0;
            pid_t r = -1;
            for (int i = 0; i < 10 && r == 0; i++) {
                r = waitpid(xp, &wst, WNOHANG);
                if (r == 0) sleep(1);
            }
            printf("XSESSION: xinfo pid=%d wait ret=%d status=%d\n",
                   (int)xp, (int)r, wst);
            fflush(stdout);
        }
    }

    FILE *up = fopen("/tmp/.xsession-up", "w");
    if (up) {
        fputs("up\n", up);
        fclose(up);
    }
    printf("XSESSION: sessao de %s no ar\n", name);
    fflush(stdout);
    // A sessao VIVE enquanto o WM viver (Fase 8 item 23, fix do
    // RERUN2c): o xdm considera a sessao terminada quando o
    // processo da sessao (este xsession) sai — e o `return 0` aqui
    // matava o desktop no nascimento: o Xreset rodava, o X morria
    // e o greeter nao voltava (o pai do xdm nao recria o display
    // sozinho). Esperar o fvwm e a semantica do .xsession classico
    // (`exec fvwm`): quando o X morre o fvwm morre, o xsession sai
    // e o xdm reinicia o display com o greeter. Se o fvwm nem
    // subiu (spawn falhou), sai 1 p/ o greeter voltar logo.
    if (fvwm_pid <= 0) {
        printf("XSESSION: fvwm nao subiu, encerrando a sessao\n");
        fflush(stdout);
        return 1;
    }
    {
        int st = 0;
        int wret = waitpid(fvwm_pid, &st, 0);
        printf("XSESSION: waitpid(fvwm=%d) ret=%d status=%d errno=%d\n",
               (int)fvwm_pid, wret, st, errno);
        fflush(stdout);
    }
    printf("XSESSION: fvwm terminou, encerrando a sessao\n");
    fflush(stdout);
    return 0;
}
