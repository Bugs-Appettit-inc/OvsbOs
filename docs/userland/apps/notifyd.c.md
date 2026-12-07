# notifyd.c - Serviço de notificações via D-Bus (Item 31)

**Caminho do Código:** `userland/apps/notifyd.c`, binário `/bin/notifyd` (base `0x34A00000`), nome `org.freedesktop.Notifications`, caminho `/org/freedesktop/Notifications`, lançado pelo `xstart`
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md), [dbus-daemon.c](dbus-daemon.c.md) (barramento), libX11 (`apps/xapp.h` + `font16.h`, sem `XDrawString`), `syslog()` via `/dev/log` (item 30)
**É dependência de:** nenhum (serviço folha; clientes futuros notificam por ele)

## 📌 Responsabilidade
- Implementar `org.freedesktop.Notifications`: receber `Notify` e mostrar um popup no desktop; fechar por clique, expiração ou `CloseNotification`, emitindo `NotificationClosed(id, razão)`.

## ⚙️ Detalhes de Implementação
- **Métodos:** Notify (8 args `susssasa{sv}i`), CloseNotification, GetCapabilities → `["body"]`, GetServerInformation → `("orra-notifyd", "OvsbOS", "1.0", "1.2")`. Ações e hints são aceitos e ignorados; a capability `actions` NÃO é anunciada (para não fingir suporte).
- **Popup:** 400×96 no canto inferior direito da tela X (640×480: x=230, y=344), janela override-redirect, **nunca rouba o foco** (nunca `XSetInputFocus`); fundo `0x1E1E24`, borda e barra lateral azuis `0x4488CC`; resumo + corpo (2 linhas, 44 colunas cada); até 3 popups simultâneos (o mais antigo fecha para dar lugar, razão 4).
- **Fechamento:** clique → razão 2; expiração (`expire_timeout`, padrão 5000 ms, 0 = nunca) → razão 1; `CloseNotification` → razão 3. Cada fechamento emite `NotificationClosed` **antes** do reply (o cliente precisa guardar o sinal que chega no meio da chamada — ver `dbus-lite.c`, fila `pending`).
- **Log:** cada notificação vai para o syslog via `syslog()` (`/dev/log`).

## 🔗 Interligações
- **Conexão com Userland:** fala com o `dbus-daemon`; desenha com `xapp.h`/`font16.h` no X.

## 💡 Notas e Débitos Técnicos
- **Bug real corrigido (2026-12-07):** double-free do buffer do popup — o `XDestroyImage` libera `image->data`, e o `popup_close` fazia `free(p->px)` depois dele, corrompendo o heap (segfault no `get_meta` do musl no primeiro `CloseNotification`). Fix: `p->xi->data = NULL` antes do `XDestroyImage` (mesmo padrão do `imgview.c`).
- **Quirk do X:** a janela de um cliente morto não some do framebuffer sozinha (o Xfbdev desenha direto no fb e não repinta) — um popup fica visível até algo redesenhar por cima, mesmo com o `notifyd` morto.
- **Validado no QEMU 2026-12-07** (`tests/dbg-dbus.py`, Boot A): Notify via `dbustest` (id) e via `dbus-send` (popup verificado por contagem de pixels: azul=785, fundo=20842 na região do popup), `GetCapabilities`/`GetServerInformation`, sinal `NotificationClosed`.
