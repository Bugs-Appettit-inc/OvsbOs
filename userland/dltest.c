// dltest.c — teste de dlopen de .so de plugin em runtime (MATE Etapa 1).
// Carrega /lib/libdlplug.so, resolve simbolos (funcao + dado + TLS),
// chama as funcoes, faz dlclose e recarrega. Cada passo imprime o
// resultado; qualquer falha imprime "dltest FAIL <passo>" e sai com 1.
// Saida esperada: "dltest OK" e exit 0.
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>

typedef int (*add_fn)(int, int);
typedef const char *(*name_fn)(void);
typedef int (*use_libc_fn)(const char *);
typedef int (*bump_tls_fn)(void);

static int fails = 0;

static void check(const char *step, int ok) {
    printf("dltest %-12s %s\n", step, ok ? "OK" : "FAIL");
    if (!ok) fails++;
}

int main(void) {
    printf("dltest start\n");

    dlerror();
    void *h = dlopen("/lib/libdlplug.so", RTLD_NOW | RTLD_LOCAL);
    if (!h) {
        printf("dltest FAIL dlopen: %s\n", dlerror());
        return 1;
    }
    printf("dltest dlopen      OK\n");

    dlerror();
    add_fn f_add = (add_fn)dlsym(h, "plugin_add");
    name_fn f_name = (name_fn)dlsym(h, "plugin_name");
    use_libc_fn f_use = (use_libc_fn)dlsym(h, "plugin_use_libc");
    bump_tls_fn f_tls = (bump_tls_fn)dlsym(h, "plugin_bump_tls");
    int *p_counter = (int *)dlsym(h, "plugin_counter");
    int *p_ctor = (int *)dlsym(h, "plugin_ctor_ran");
    const char *err = dlerror();
    if (err) {
        printf("dltest FAIL dlsym: %s\n", err);
        return 1;
    }
    printf("dltest dlsym       OK\n");

    check("add", f_add(40, 2) == 42);
    check("name", strcmp(f_name(), "dlplug-mate-etapa1") == 0);
    check("data", p_counter && *p_counter == 41);
    check("ctor", p_ctor && *p_ctor == 1);
    check("libc", f_use("hello") == 5);
    // TLS: duas chamadas na mesma thread -> 1, 2.
    check("tls", f_tls() == 1 && f_tls() == 2);
    // Escrita no dado exportado atravessa a relocacao.
    *p_counter = 43;
    check("data-write", *p_counter == 43);

    if (dlclose(h) != 0) {
        printf("dltest FAIL dlclose: %s\n", dlerror());
        return 1;
    }
    printf("dltest dlclose     OK\n");

    // Recarrega: o modulo volta com o estado inicial (contador 41,
    // TLS zerado) — prova que o unload liberou e o reload relocou.
    h = dlopen("/lib/libdlplug.so", RTLD_NOW | RTLD_LOCAL);
    if (!h) {
        printf("dltest FAIL reload: %s\n", dlerror());
        return 1;
    }
    dlerror();
    f_add = (add_fn)dlsym(h, "plugin_add");
    p_counter = (int *)dlsym(h, "plugin_counter");
    f_tls = (bump_tls_fn)dlsym(h, "plugin_bump_tls");
    err = dlerror();
    if (err) {
        printf("dltest FAIL reload-dlsym: %s\n", err);
        return 1;
    }
    check("reload-add", f_add(1, 1) == 2);
    check("reload-data", p_counter && *p_counter == 41);
    check("reload-tls", f_tls() == 1);
    if (dlclose(h) != 0) {
        printf("dltest FAIL reload-dlclose: %s\n", dlerror());
        return 1;
    }
    printf("dltest reload      OK\n");

    if (fails) {
        printf("dltest FAIL (%d checks)\n", fails);
        return 1;
    }
    printf("dltest OK\n");
    return 0;
}
