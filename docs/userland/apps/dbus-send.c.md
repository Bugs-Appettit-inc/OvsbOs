# dbus-send.c - CLI para chamar métodos D-Bus (Item 31)

**Caminho do Código:** `userland/apps/dbus-send.c`, binário `/bin/dbus-send` (base `0x34600000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md), [dbus-daemon.c](dbus-daemon.c.md) (barramento)
**É dependência de:** nenhum (ferramenta de linha de comando; usada pelos harnesses)

## 📌 Responsabilidade
- Chamar um método D-Bus pela linha de comando e imprimir o reply — o equivalente mínimo do `dbus-send` de verdade, para depurar e testar serviços sem escrever um cliente.

## ⚙️ Detalhes de Implementação
- **Uso:** `dbus-send DESTINO CAMINHO INTERFACE.METODO [ARGS...]`
- **Tipos de argumento:** `s:` (string), `u:` (uint32), `i:` (int32), `b:` (bool), `o:` (object path), `as:` (array de strings, valores separados por vírgula), `a{sv}:` (dict string→variante, pares `chave=valor`), `vs:` (variante string). Ex.: `dbus-send org.orra.Settings /org/orra/Settings org.freedesktop.DBus.Properties.Get s:org.orra.Settings s:tema`
- **Saída:** imprime o reply (um valor por linha, `reply[0]: ...`) ou o erro (`error: <nome>: <mensagem>`). Exit 0 em reply, 1 em erro/timeout.

## 🔗 Interligações
- **Conexão com Userland:** fala com o `dbus-daemon`; é a ferramenta que os harnesses (`tests/dbg-dbus.py`) usam para exercitar `settingsd`, `notifyd` e `lockd` pelo `st`.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** só os tipos listados acima (sem structs aninhadas, sem arrays de outros tipos, sem fd); uma chamada por execução; sem escuta de sinais.
- **Validado no QEMU 2026-12-07** (`tests/dbg-dbus.py`, Boot A): Notify (id 2), Properties.Set/Get (`tema=escuro`), Lock e GetActive (`false`) — todos via `dbus-send` digitado no `st`.
