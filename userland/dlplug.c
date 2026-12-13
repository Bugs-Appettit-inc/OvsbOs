// dlplug.c — plugin .so de teste p/ dlopen (MATE Etapa 1, docs/mate-no-ovsb.md §6).
// Exercita o que os applets do mate-panel e as extensoes da Caja vao
// precisar: simbolo de funcao, simbolo de dado, chamada a libc de
// dentro da .so (relocacao PLT), construtor (.init_array) e TLS.
// Compilado como .so musl dinamica: o DT_NEEDED e' "libc.so", que o
// ld-musl resolve p/ ele mesmo (o loader E' a libc no musl).
#include <stdlib.h>
#include <string.h>

int plugin_counter = 41;
int plugin_ctor_ran = 0;

__thread int plugin_tls_counter = 0;

__attribute__((constructor))
static void plugin_init(void) {
    plugin_ctor_ran = 1;
}

int plugin_add(int a, int b) {
    return a + b;
}

const char *plugin_name(void) {
    return "dlplug-mate-etapa1";
}

// Chamada a libc de dentro da .so (malloc/free via strdup + strlen).
int plugin_use_libc(const char *s) {
    char *c = strdup(s);
    if (!c) return -1;
    int n = (int)strlen(c);
    free(c);
    return n;
}

// TLS: cada chamada incrementa o contador thread-local.
int plugin_bump_tls(void) {
    return ++plugin_tls_counter;
}
