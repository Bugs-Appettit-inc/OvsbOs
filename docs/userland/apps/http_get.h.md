# http_get.h - Cliente HTTP minimo em streaming (Item 22)

**Caminho do Código:** `userland/apps/http_get.h`, header-only (sem .c)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** `userland/apps/dns_resolve.h` (resolver real: DHCP-UDP → DHCP-TCP → 8.8.8.8-UDP → 8.8.8.8-TCP), sockets AF_INET ([socket.rs](../../../kernel/docs/kernel/socket.rs.md)), `select()` ([syscall.rs](../../../kernel/docs/kernel/syscall.rs.md))
**É dependência de:** [curl.c](curl.c.md) (download), [pkg.c](pkg.c.md) (INDEX + .orra)

## 📌 Responsabilidade
- Fazer GET HTTP/1.0 e despejar o corpo num fd em streaming — sem carregar o corpo inteiro na memória (o `http_get` do `web.c` tem MAX_BODY de 64 KiB; um pacote pode ser maior que isso).

## ⚙️ Detalhes de Implementação
- **`orra_http_get_to_fd(url, outfd, &code, &bytes)`**: parse da URL (só `http://` — `https://` é rejeitado), resolve o host (IP literal ou DNS real), conecta, envia `GET path HTTP/1.0` + `Host:`, lê o cabeçalho (até `\r\n\r\n`, máx 4 KiB), extrai o status e o `Content-Length` (se houver, escreve exatamente esses bytes sem esperar o EOF; sem ele, lê até o EOF). Escreve o corpo em chunks de 8 KiB com loop de write parcial.
- **Tolerância a stalls**: o timeout do `select()` no ORRA é medido em iterações do escalonador, não em tempo real (ver PROGRESS.md, item 32) — um select de 10 s pode voltar em ~1 ms com 0 ("timeout"). O loop tolera até 200 timeouts seguidos antes de desistir; sem isso um servidor lento (ou o TCG lento) truncava o download no primeiro select vazio.
- **Proxy HTTP** (`orra_http_proxy` + `orra_http_no_proxy`): se `http_proxy` (ou `HTTP_PROXY`) estiver definida (`http://host:port`, `http://host` — porta 3128 — ou `host:port`), o GET vai pelo proxy — conecta no proxy e manda `GET <url absoluta> HTTP/1.0` (forma absoluta, `Host:` da origem). `no_proxy`/`NO_PROXY` (lista por vírgula, nome exato ou sufixo) desvia hosts; IP literal privado (10/8, 172.16/12, 192.168/16, 127/8) nunca vai pelo proxy — o proxy não alcança a rede do slirp (o repo do harness em 10.0.2.2 ficaria inalcançável). O proxy é o caminho de rede de qualquer rede que exige proxy; sem a variável, o acesso é direto.
- **Sem redirecionamento** (3xx não é seguido) e sem chunked (HTTP/1.0 + Content-Length ou EOF) — limitações honestas, ver PROGRESS.md, item 22.

## 🔗 Interligações
- **Conexão com Kernel:** socket TCP + `select()` + `recv()`/`send()`; o DNS vem do `getsockopt` SO_ORRA_DNS (opção 6 do DHCP, correção do teste manual).
- **Conexão com Userland:** é o transporte do `curl` e do `pkg`; o `web.c` tem o próprio cliente (com limite de 64 KiB) e não usa este header.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só HTTP (sem TLS); sem redirects; sem chunked; cabeçalho máx 4 KiB.
- **Validado no QEMU 2026-12-07** (`tests/dbg-pkg.py`, Boot A): download do `ola-1.0.orra` (40.960 bytes) do servidor HTTP do host via `curl` e via `pkg`.
- **Proxy (a validar no guest, 2026-12-08):** `export http_proxy=http://198.19.0.1:3128` no shell do guest + `curl -o /home/bin/toybox http://landley.net/toybox/bin/toybox-x86_64` deve baixar o binário estático real da internet (777.976 bytes, HTTP 200, sem redirect) pelo proxy do sandbox; `toybox --version` roda no guest pela camada de compat Linux. Ver `tests/dbg-pkg.py` (passo do pacote real, Boot A).
