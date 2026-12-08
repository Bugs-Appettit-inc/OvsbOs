// OvsbOS ORRA - pkgtest (Fase 8 item 22).
//
// Teste de ponta a ponta do gerenciador de pacotes: baixa o pacote
// `hello` do repositorio do harness (http://10.0.2.2:18081/repo/),
// instala do arquivo local, roda o programa instalado, confere o
// arquivo de dados, lista, instala pelo nome (via INDEX), remove e
// reinstala (deixa instalado p/ o Boot B provar a persistencia).
//
// Imprime "PKGTEST <n>/8 <passo> OK" a cada passo e no fim
// "PKGTEST PASS 8/8" ou "PKGTEST FAIL <passo> <detalhe>".
//
// Base 0x35C00000 (livre: pkg 0x35A00000, hello-pkg 0x35E00000).
// Compilado como o mixer (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <errno.h>
#include <sys/stat.h>
#include <sys/wait.h>

#define REPO "http://10.0.2.2:18081/repo/"
#define PKG_URL REPO "hello-1.0.orra"
#define PKG_TMP "/tmp/hello.orra"
#define HELLO_BIN "/home/bin/hello"
#define HELLO_TXT "/home/share/hello.txt"

static char *g_envp[] = {
    "PATH=/bin:/usr/bin:/home/bin",
    "HOME=/tmp",
    "TERM=linux",
    0
};

static int g_pass = 0;

// Roda `argv` (caminho absoluto) e captura o stdout em `out`
// (ate outsz-1 bytes). Devolve o exit code, ou -1 (nao rodou).
static int run_capture(char **argv, char *out, size_t outsz) {
    int pfd[2];
    if (pipe(pfd) != 0) return -1;
    pid_t pid = fork();
    if (pid < 0) {
        close(pfd[0]);
        close(pfd[1]);
        return -1;
    }
    if (pid == 0) {
        close(pfd[0]);
        dup2(pfd[1], 1);
        close(pfd[1]);
        execve(argv[0], argv, g_envp);
        _exit(127);
    }
    close(pfd[1]);
    size_t got = 0;
    for (;;) {
        if (got >= outsz - 1) break;
        ssize_t m = read(pfd[0], out + got, outsz - 1 - got);
        if (m <= 0) break;
        got += (size_t)m;
    }
    out[got] = 0;
    close(pfd[0]);
    int status = 0;
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {}
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    return -1;
}

// Roda `argv` sem capturar (saida vai p/ o terminal). Devolve o
// exit code, ou -1.
static int run_plain(char **argv) {
    pid_t pid = fork();
    if (pid < 0) return -1;
    if (pid == 0) {
        execve(argv[0], argv, g_envp);
        _exit(127);
    }
    int status = 0;
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {}
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    return -1;
}

static int check_file_contains(const char *path, const char *want) {
    FILE *f = fopen(path, "r");
    if (!f) return 0;
    char buf[512];
    size_t n = fread(buf, 1, sizeof(buf) - 1, f);
    fclose(f);
    buf[n] = 0;
    return strstr(buf, want) != NULL;
}

static void step_ok(int n, const char *what) {
    g_pass++;
    printf("PKGTEST %d/8 %s OK\n", n, what);
    fflush(stdout);
}

static int fail(const char *step, const char *detail) {
    printf("PKGTEST FAIL %s %s\n", step, detail);
    fflush(stdout);
    return 1;
}

int main(void) {
    printf("PKGTEST: gerenciador de pacotes — repo %s\n", REPO);
    fflush(stdout);
    char out[4096];
    int rc;

    // 1) curl baixa o .orra do repo.
    {
        char *argv[] = { "/bin/curl", "-o", PKG_TMP, PKG_URL, 0 };
        rc = run_plain(argv);
        struct stat st;
        if (rc != 0) return fail("curl", "exit != 0");
        if (stat(PKG_TMP, &st) != 0 || st.st_size < 4096)
            return fail("curl", "arquivo pequeno ou sumiu");
        step_ok(1, "curl");
    }

    // 2) pkg install do arquivo local.
    {
        char *argv[] = { "/bin/pkg", "install", PKG_TMP, 0 };
        rc = run_plain(argv);
        if (rc != 0) return fail("install-local", "exit != 0");
        step_ok(2, "install-local");
    }

    // 3) o programa instalado roda e imprime a saudacao.
    {
        char *argv[] = { HELLO_BIN, 0 };
        rc = run_capture(argv, out, sizeof(out));
        if (rc != 0) return fail("hello", "exit != 0");
        if (!strstr(out, "Ola do pacote ORRA"))
            return fail("hello", out);
        step_ok(3, "hello");
    }

    // 4) o arquivo de dados do pacote esta no lugar.
    if (!check_file_contains(HELLO_TXT, "pacote hello"))
        return fail("share", "hello.txt sem o texto");
    step_ok(4, "share");

    // 5) pkg list mostra hello 1.0.
    {
        char *argv[] = { "/bin/pkg", "list", 0 };
        rc = run_capture(argv, out, sizeof(out));
        if (rc != 0) return fail("list", "exit != 0");
        if (!strstr(out, "hello 1.0")) return fail("list", out);
        step_ok(5, "list");
    }

    // 6) pkg install pelo nome (via INDEX do repo).
    {
        char *argv[] = { "/bin/pkg", "install", "hello", 0 };
        rc = run_plain(argv);
        if (rc != 0) return fail("install-nome", "exit != 0");
        step_ok(6, "install-nome");
    }

    // 7) pkg remove tira tudo (binario some, list nao mostra mais).
    {
        char *argv[] = { "/bin/pkg", "remove", "hello", 0 };
        rc = run_plain(argv);
        if (rc != 0) return fail("remove", "exit != 0");
        if (access(HELLO_BIN, F_OK) == 0)
            return fail("remove", "binario continua la");
        if (access(HELLO_TXT, F_OK) == 0)
            return fail("remove", "share continua la");
        char *argv2[] = { "/bin/pkg", "list", 0 };
        rc = run_capture(argv2, out, sizeof(out));
        if (rc != 0) return fail("remove", "list falhou");
        if (strstr(out, "hello")) return fail("remove", out);
        step_ok(7, "remove");
    }

    // 8) reinstala pelo nome — deixa instalado p/ o Boot B provar
    // que o pacote sobrevive ao reboot (disco ext2).
    {
        char *argv[] = { "/bin/pkg", "install", "hello", 0 };
        rc = run_plain(argv);
        if (rc != 0) return fail("reinstall", "exit != 0");
        step_ok(8, "reinstall");
    }

    printf("PKGTEST PASS 8/8\n");
    fflush(stdout);
    return 0;
}
