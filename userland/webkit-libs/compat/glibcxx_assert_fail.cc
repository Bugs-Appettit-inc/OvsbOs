// glibcxx_assert_fail.cc — compat p/ libs C++ do Alpine compiladas com
// GCC 13/14 (ICU 74.2): o libstdc++ delas referencia
// std::__glibcxx_assert_fail (símbolo do libstdc++ desde o GCC 12),
// que o libstdc++ do toolchain musl (GCC 11.2.1) NÃO tem. É só o
// handler de falha de _GLIBCXX_ASSERT — abortar é o comportamento
// correto. Injetado no libicui18n.a pelo 06-compat.sh (única .a que
// referencia o símbolo: libicui18n.a, 1 objeto).
#include <cstdio>
#include <cstdlib>

namespace std {
[[noreturn]] void __glibcxx_assert_fail(const char *file, int line,
                                        const char *function,
                                        const char *condition)
{
    std::fprintf(stderr, "libstdc++ assertion failed: %s:%d: %s: %s\n",
                 file, line, function, condition);
    std::abort();
}
} // namespace std
