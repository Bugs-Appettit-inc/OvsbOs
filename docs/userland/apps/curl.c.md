# curl.c - Ferramenta de download estilo curl (Item 22)

**Caminho do Código:** `userland/apps/curl.c`, binário `/bin/curl` (base `0x35800000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [http_get.h](http_get.h.md) (GET em streaming), `userland/apps/dns_resolve.h` (resolver real)
**É dependência de:** [pkgtest.c](pkgtest.c.md) (passo 1: baixa o .orra), [pkg.c](pkg.c.md) (mesmo cliente HTTP, mas com lógica própria de download)

## 📌 Responsabilidade
- Baixar uma URL HTTP e jogar o corpo no stdout ou num arquivo (`-o`): o "dar curl" que o usuário pediu. É a ferramenta de download do item 22; o `pkg` usa o mesmo cliente por baixo.

## ⚙️ Detalhes de Implementação
- **Uso:** `curl [-o arquivo] <url>`. O corpo vai para o stdout (ou o arquivo); o status vai para o stderr (`curl: <url> -> <code> <n> bytes`) — stdout limpo para pipe.
- **Exit codes:** 0 = OK (HTTP 200), 1 = erro de uso/rede, 22 = HTTP != 200 (como o `curl -f` de verdade). Com `-o`, o arquivo parcial é apagado tanto quando o status != 200 quanto quando a rede falha (correção do item 30, 2026-12-08: antes, na falha de rede o parcial vazio de 0 bytes ficava no disco).
- **Sem HTTPS**: `https://` é rejeitado com erro claro ("sem TLS no ORRA ainda") — sem fingir que funciona.

## 🔗 Interligações
- **Conexão com Kernel:** socket TCP + DNS via `getsockopt` SO_ORRA_DNS (ver `http_get.h`).
- **Conexão com Userland:** o `pkg` não chama o `curl` (usa o `http_get.h` direto); o `pkgtest` chama o `/bin/curl` para provar a ferramenta sozinha.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só HTTP; sem redirects (3xx não é seguido); sem chunked; sem `-O` (nome remoto), sem progresso, sem resume.
- **Validado no QEMU 2026-12-07** (`tests/dbg-pkg.py`, Boot A): `curl -o /tmp/ola.orra http://10.0.2.2:18081/repo/ola-1.0.orra` — 40.960 bytes, HTTP 200.
