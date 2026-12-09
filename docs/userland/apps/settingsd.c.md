# settingsd.c - Serviço de configurações via D-Bus (Item 31)

**Caminho do Código:** `userland/apps/settingsd.c`, binário `/bin/settingsd` (base `0x34800000`), nome `org.orra.Settings`, caminho `/org/orra/Settings`, lançado pelo `xstart`
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md), [dbus-daemon.c](dbus-daemon.c.md) (barramento)
**É dependência de:** nenhum (serviço folha; clientes futuros leem/escrevem chaves por ele)

## 📌 Responsabilidade
- Guardar as configurações do desktop como pares chave→valor string, com leitura/escrita via D-Bus (interface padrão `org.freedesktop.DBus.Properties`) e persistência em disco.

## ⚙️ Detalhes de Implementação
- **Interface `org.freedesktop.DBus.Properties`** sobre `org.orra.Settings`: Get/Set/GetAll, só valores string (variante `s`). Também `Ping` e `Introspect` (XML estático).
- **Persistência:** `$HOME/.orra-settings` quando o HOME é uma home de usuário (item 23 — cada usuário tem as suas configurações; o settingsd roda como o usuário logado, então o arquivo nasce com o dono certo), senão o legado `/home/etc/orra-settings` (ext2, sobrevive ao reboot) com fallback `/tmp/orra-settings` (mesmo padrão do overlay de shadow do item 30: `/home/etc/shadow` → `/tmp/shadow` → `/etc/shadow`).
- **Sinal:** cada Set emite `PropertiesChanged` no barramento.
- **Chaves usadas:** `wallpaper` (`/wallpaper.png`, escrita pelo `dbustest`), `tema` (`escuro`, escrita pelo harness via `dbus-send`), `display.resolution` (`1280x800`, Fase 9 item 39 — escrita pelo `display-set`; o `settingsd` nao valida o valor, so guarda a string).

## 🔗 Interligações
- **Conexão com Userland:** fala só com o `dbus-daemon`; lido/escrito pelo `dbustest` e pelo `dbus-send`.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só valores string (sem int/bool/listas); sem validação de chave (qualquer string vira chave); sem cache — cada Get lê o mapa em memória, cada Set reescreve o arquivo inteiro.
- **Validado no QEMU 2026-12-07** (`tests/dbg-dbus.py`): Boot A (`Properties.Set/Get wallpaper`, `GetAll`, arquivo persistido) e Boot B (o arquivo no disco ext2 contém `wallpaper=/wallpaper.png` e `tema=escuro` após o reboot).
