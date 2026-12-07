# dbus-lite.c - Biblioteca cliente D-Bus mínima, protocolo de fio real (Item 31)

**Caminho do Código:** `userland/dbus/dbus-lite.c`, `userland/dbus/dbus-lite.h`
**Linguagem:** C (compilado como C++ pelo `g++` musl, como o resto do userland)
**Depende de:** sockets AF_UNIX do kernel ([socket.rs](../../../kernel/docs/kernel/socket.rs.md)), `do_write`/`do_read` ([syscall.rs](../../../kernel/docs/kernel/syscall.rs.md))
**É dependência de:** [dbus-daemon.c](../apps/dbus-daemon.c.md) (daemon), [settingsd.c](../apps/settingsd.c.md), [notifyd.c](../apps/notifyd.c.md), [lockd.c](../apps/lockd.c.md), [dbus-send.c](../apps/dbus-send.c.md), [dbustest.c](../apps/dbustest.c.md)

## 📌 Responsabilidade
- Cliente D-Bus próprio e mínimo, mas com o **protocolo de fio real** (little-endian, como o `libdbus`): montar e parsear mensagens, AUTH EXTERNAL, HELLO, chamadas síncronas, sinais e match rules — sem portar o `libdbus`/`dbus-daemon` de verdade (grandes demais para o ORRA agora). Um cliente real futuro (ex.: WebKitGTK, item 20) fala com o barramento sem mudar nada no fio.
- Endereço do barramento de sessão: `unix:path=/tmp/dbus-session` (`DBUS_SESSION_BUS_ADDRESS`, exportado pelo `xstart` para os filhos do desktop). Sem system bus (fora do escopo).

## ⚙️ Detalhes de Implementação
- **`DBuf` (writer):** alinhamento relativo ao início da mensagem (os campos começam no offset 16 e o corpo alinha a 8 — alinhar relativo ao buffer dá o mesmo layout). Tipos: `y b n q i u x t d s o g`, arrays, structs, variantes, dict entries.
- **`dmsg_assemble` / `dmsg_parse`:** montagem e parse com auto-validação (o montador re-parseia a mensagem que acabou de montar e falha se ela for inválida — prova o próprio montador). Limite: mensagem máx 64 KiB.
- **`DConn`:** `dbus_connect` (AUTH EXTERNAL com uid em hex + BEGIN + HELLO, retry 5 s), `dbus_read_msg`, `dbus_send`, `dbus_call` (síncrona), `dbus_wait_signal`, `dbus_request_name`, `dbus_add_match`, `dbus_call_noargs`. Cursor de leitura do corpo (`dcur_*`, incl. `dcur_array_string`, `dcur_dict_string`).
- **Fila `pending`:** sinais que chegam durante um `dbus_call` (antes do reply) são guardados (máx 4) em vez de descartados, e o `dbus_wait_signal` os drena primeiro. Sem isso, um sinal emitido pelo serviço antes do reply (ex.: o notifyd emite `NotificationClosed` antes de responder o `CloseNotification`) se perdia e o `dbus_wait_signal` dava timeout.
- **Ordem de chegada:** o `dbus_wait_signal` devolve os sinais na ordem de chegada — o chamador filtra por `member` (o primeiro pode ser um sinal antigo guardado, ex.: o `NameAcquired` que o daemon manda após o HELLO; ver `dbustest.c`).
- **`dbus_write_all` / `dbus_read_exact`:** loops de escrita/leitura em chunks de 4096 bytes, porque o `do_write` do kernel retorna após o primeiro write parcial (e limita a 4096).

## 🔗 Interligações
- **Conexão com Kernel:** sockets AF_UNIX stream (`socket.rs`); `getsockopt(SO_PEERCRED)` no daemon prova uid/pid do peer.
- **Conexão com Userland:** é a base de todo o item 31 — daemon, os 3 serviços, o `dbus-send` e o `dbustest` usam só ela.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** mensagem máx 64 KiB; sem fd passing; sem big-endian; só AUTH EXTERNAL; sem ativação de serviços (nome sem dono → erro `ServiceUnknown` no daemon).
- **Validado no QEMU 2026-12-07** (`tests/dbg-dbus.py`, Boot A): `DBUSTEST PASS 23/23` (barramento + serviços + sinal).
