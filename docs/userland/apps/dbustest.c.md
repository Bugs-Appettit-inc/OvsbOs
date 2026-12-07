# dbustest.c - Suite de teste do D-Bus + serviços (Item 31)

**Caminho do Código:** `userland/apps/dbustest.c`, binário `/bin/dbustest` (base `0x34400000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md), [dbus-daemon.c](dbus-daemon.c.md), [settingsd.c](settingsd.c.md), [notifyd.c](notifyd.c.md), [lockd.c](lockd.c.md)
**É dependência de:** `tests/dbg-dbus.py` (o harness roda ele no QEMU e lê o resultado)

## 📌 Responsabilidade
- Provar o barramento e os 3 serviços do item 31 de dentro do guest, com 23 checks, e escrever o resultado em `/dbustest-result.txt` (o harness lê o arquivo do disco ext2 via `debugfs`).

## ⚙️ Detalhes de Implementação
- **Checks do barramento (13):** connect+hello, unique-name `:1.`, GetId, ListNames, NameHasOwner (daemon=true, inexistente=false), GetNameOwner, RequestName=PrimaryOwner, ListNames com o nome próprio, ReleaseName=Released, GetConnectionUnixUser(self)=0, erro `ServiceUnknown`, erro `UnknownMethod`.
- **Checks dos serviços (10):** ListNames tem os 3 serviços, Notify → id, GetCapabilities tem `body`, GetServerInformation=`orra-notifyd`, Properties.Set/Get `wallpaper=/wallpaper.png`, GetAll tem `wallpaper`, settings persistido em arquivo, ScreenSaver GetActive=false, sinal `NotificationClosed`.
- **Sinal:** AddMatch + CloseNotification(id) → espera o `NotificationClosed` com o mesmo id. O `dbus_wait_signal` é chamado em loop (até 5× 1 s) pulando sinais com outro `member` — o primeiro sinal da fila pode ser o `NameAcquired` do HELLO, guardado pelo `dbus_call` (ver `dbus-lite.c`).
- **Saída:** imprime `DBUSTEST PASS n/23` ou `DBUSTEST FAIL n/23` no `st` e grava as linhas em `/dbustest-result.txt`.

## 🔗 Interligações
- **Conexão com Userland:** é o cliente de teste do barramento e dos 3 serviços; o harness `dbg-dbus.py` o executa e confere o resultado.

## 💡 Notas e Débitos Técnicos
- **Validado no QEMU 2026-12-07** (`tests/dbg-dbus.py`, Boot A): `DBUSTEST PASS 23/23`.
- O teste do sinal já falhou duas vezes por motivos diferentes antes de passar: (1) o `dbus_call` descartava sinais que chegavam antes do reply (fix: fila `pending` na lib); (2) o `dbus_wait_signal` devolvia primeiro o `NameAcquired` guardado (fix: loop filtrando por `member` aqui).
