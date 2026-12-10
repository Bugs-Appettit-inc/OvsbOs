# mouse.rs - Decodificador PS/2 (lógica pura)

**Caminho do Código:** `[src/kernel/mouse.rs]`
**Linguagem:** Rust
**Depende de:** nada (sem I/O, sem alocação) — só `spin::Mutex`
**É dependência de:** [main.rs](main.rs) (`selftest` no boot); futuro driver i8042 (Fase 4)

## 📌 Responsabilidade
- Portar a **lógica pura** do `mouse.zig` do Redondo: máquina de estados do
  pacote PS/2 de 3 bytes, interpretação de flags/botões, clamp de coordenadas
  e o buffer circular de bytes crus.
- Não faz I/O: o controlador i8042 (`inb`/`outb`, comandos AUX) fica fora e
  entra na Fase 4. O módulo recebe bytes prontos via `process_byte()`.

## ⚙️ Detalhes de Implementação
- `Mouse::process_byte(b)` — máquina de 3 estágios: o bit 3 (`SYNC_BIT`) do
  primeiro byte é o sincronizador; sem ele o byte é ignorado (mas vai ao buffer
  cru). Os dois bytes seguintes são sempre aceitos.
- `apply_packet()` — bits 6/7 do primeiro byte indicam overflow: o estado **não**
  muda, `overflow` liga e `overflow_count` incrementa. Caso contrário:
  `dx`/`dy` em complemento de dois (bit 4/5 = sinal), `x += dx`, `y -= dy`,
  com clamp em `[0, screen_w-1]` / `[0, screen_h-1]` (o tamanho do display
  real, via `set_screen_size()` — o default e `SCREEN_WIDTH/HEIGHT` =
  1280x800) **so p/ o estado interno** (`get_state`/selftest). O delta
  devolvido no `MousePacket` e CRU, sem clamp: o evdev e RELATIVO e quem
  owns o ponteiro e o X, que faz o clamp dele. Antes o delta era calculado
  DA POSICAO LIMITADA — e quando ela batia na borda e o ponteiro do X ainda
  estava no meio da tela, o delta zerava e o cursor congelava na "parede
  invisivel" (bug 2026-12-10, repro `tests/dbg-mouse-wall.py`: fase lenta
  +800 so moveu +639; fix: devolver `dx`/`-dy` crus). O clamp no teto
  antigo ja tinha causado o mesmo sintoma em x=1280 num display maior
  (2026-12-08).
- `set_screen_size(w, h)` — chamado pelo driver virtio-gpu apos o clamp
  do display; valores invalidos sao ignorados; a posicao atual e
  re-limitada ao novo tamanho. O `selftest()` roda ANTES do virtio-gpu,
  entao sempre ve o default 1280x800 (`pacote1 x=650 y=395`).
- `MouseState` expõe `x`, `y`, `buttons`, `overflow`, `present`, `overflow_count`.
- `read_raw()` devolve os bytes crus na ordem de chegada (buffer circular de 256).
- Estado global `MOUSE`, protegido por `spin::Mutex` (kernel single-thread).

## 🔗 Interligações
- **Conexão com Kernel:** `main.rs` roda `mouse::MOUSE.selftest()` no boot, que
  imprime no serial o resultado de pacotes conhecidos.
- **Conexão com Userland:** no futuro, o compositor lê o estado via syscall; o
  driver i8042 (Fase 4) chama `process_byte` com os bytes AUX.

## 💡 Notas e Débitos Técnicos
- Validado em host contra o `mouse.zig` do Redondo: 6 casos (pacote simples,
  overflow `0xC8`, bytes sem sync, dx negativo, dy negativo, clamp) + raw buffer
  reproduzem **exatamente** o estado do Zig.
- Armadilha documentada: o byte de overflow precisa do bit de sync — `0xC0`
  sozinho **não** inicia pacote; usar `0xC8` (sync | overflow).
- Pendente (Fase 4): `mouse_poll()` com `inb`/`outb` no i8042 e o reset AUX
  (`0xFF`, `0xF6`, `0xF4`), e a chamada a `virtio_gpu_cursor_move`.
