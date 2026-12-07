# dbus-daemon.c - Daemon do barramento de sessão D-Bus (Item 31)

**Caminho do Código:** `userland/apps/dbus-daemon.c`, binário `/bin/dbus-daemon` (base `0x34200000`), lançado pelo `xstart` após o X
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md) (montagem/parse/escrita), sockets AF_UNIX ([socket.rs](../../../kernel/docs/kernel/socket.rs.md)), `SO_PEERCRED`
**É dependência de:** [settingsd.c](settingsd.c.md), [notifyd.c](notifyd.c.md), [lockd.c](lockd.c.md), [dbus-send.c](dbus-send.c.md), [dbustest.c](dbustest.c.md) (todos falam com ele)

## 📌 Responsabilidade
- O barramento de sessão: aceitar clientes em `unix:path=/tmp/dbus-session`, autenticar, atribuir nomes únicos (`:1.N`), rotear method calls/replies por nome de destino e broadcast de sinais por match rules — protocolo de fio D-Bus real (little-endian).

## ⚙️ Detalhes de Implementação
- **Single-threaded, `poll()`** sobre o ouvinte + até 16 clientes. `client_feed` processa o buffer por cliente em loop (várias mensagens num mesmo `read()` são todas processadas; o resto do buffer é preservado com `memmove`).
- **AUTH:** lê o byte NUL inicial + a linha `AUTH EXTERNAL <uid hex>`, confere o uid via `SO_PEERCRED` (`getsockopt` no fd aceito), responde `OK <guid>`; depois `BEGIN` (estados: 0 = auth, 1 = BEGIN, 2 = mensagens binárias).
- **HELLO** atribui `:1.N` e manda `NameAcquired` para o próprio cliente.
- **Métodos `org.freedesktop.DBus`:** Hello, RequestName (1 PrimaryOwner / 3 Exists / 4 AlreadyOwner), ReleaseName (1/2/3), ListNames, NameHasOwner, GetNameOwner, GetId, AddMatch/RemoveMatch, GetConnectionUnixUser/ProcessID. O próprio barramento (`org.freedesktop.DBus`) é tratado como nome com dono (special-case em NameHasOwner/GetNameOwner/GetConnectionUnixUser/ProcessID).
- **Roteamento:** method calls/replies são reencaminhados por nome de destino com o campo SENDER reescrito (`dmsg_clone_with_sender`); sinais sem destino fazem broadcast para os clientes cujas match rules casam (`type`/`sender`/`path`/`interface`/`member`); `NameOwnerChanged` é broadcast quando um nome muda de dono. Nome sem dono → erro `ServiceUnknown` (sem ativação de serviços).
- **Erros:** `UnknownMethod`, `NameHasNoOwner`, etc.

## 🔗 Interligações
- **Conexão com Kernel:** socket AF_UNIX stream + `SO_PEERCRED` (uid/pid reais do peer); o bind reaproveita um ouvinte velho cujo dono morreu (ver `socket.rs`).
- **Conexão com Userland:** é o centro do item 31 — sem ele nenhum serviço existe; o `xstart` o lança antes dos serviços.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só o barramento de sessão (sem system bus); sem ativação; sem fd passing; até 16 clientes.
- **Validado no QEMU 2026-12-07** (`tests/dbg-dbus.py`, Boot A): `DBUSTEST PASS 23/23`, incl. roteamento, ListNames com os 3 serviços e erros `ServiceUnknown`/`UnknownMethod`.
