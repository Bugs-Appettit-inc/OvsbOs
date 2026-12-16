# drivers/xhci.rs — xHCI (USB 3.0) + `/dev/usbblk`

Driver do host xHCI: enumeração, anéis de comando/evento, transferências
bulk (BOT — Bulk-Only Transport) para pendrives, e a API de setores do
kernel (`usbblk_*`). O `/dev/usbblk` do userland (`usbblk_read/write_user`)
e o backend de bloco do ext2 (`block.rs`, backend `UsbBlk`) usam a mesma
API de kernel (`usbblk_read/write_sectors`).

## API de setores (kernel)

- `usbblk_read_sectors(lba, nsec, dst)` / `usbblk_write_sectors(lba, nsec, src)`:
  buffers do kernel, adquirem o `XhciGuard` (`XHCI_BUSY`, `AtomicBool` com
  yield cooperativo) e chamam as versões `_locked`, que repartem em
  pedaços de 8 setores (o buffer BOT tem 4 KiB).
- `usbblk_sync()`: SCSI SYNCHRONIZE CACHE(10) (`0x35`), best-effort —
  pede ao pendrive para descarregar o cache de escrita. `block::flush()`
  registra a falha no serial e devolve 0 (os WRITE(10) já completaram);
  sem o sync, um arquivo pode se perder ao tirar o pendrive.
- `usbblk_ready()` / `usbblk_capacity_sectors()` / `usbblk_capacity_bytes()`:
  estado do primeiro pendrive detectado na enumeração.

## BOT (Bulk-Only Transport)

`bot_transfer` = CBW → data stage → CSW. O `bulk_transfer` espera o
evento de conclusão no anel de eventos (`poll_events_locked()`); o
`cmd_exec` faz o mesmo para comandos de controle.

### Espera com yield em lote (Fase 11)

`bulk_transfer` e `cmd_exec` faziam `yield_or_spin()` (scheduler()) a
CADA poll — 5 M de iterações custavam ~5 min de parede sob TCG. Agora o
yield só acontece a cada 1024 polls (`if i & 1023 == 0`); um timeout
custa segundos, não minutos. `now_ms()` congela durante uma syscall
(IRQ0 só dispara com IF=1 em ring 3), então o limite é por iterações,
não por tempo.

### Teto de 50 M de polls (Fase 11)

O teto subiu de 5 M para 50 M de polls (~30 s) em `bulk_transfer` e
`cmd_exec`: 5 M (~3 s com yields em lote) disparava espuriamente sob
carga do host (o QMP já ficou sem resposta por ~10 s). Tradeoff: um
pendrive morto de verdade custa ~30 s por tentativa × 10 tentativas
do init.

### Recuperação BOT — `bot_reset` (Fase 11)

Causa raiz (run 2 do teste do pendrive): uma transferência lenta →
timeout → a sessão BOT ficava envenenada (o device no meio do comando,
o próximo CBW fora de sincronia) → TODAS as transferências seguintes
falhavam (cascata). O mount do boot A falhava e o boot B nem remontava.

Fix: `bot_transfer` virou wrapper — chama `bot_transfer_once` (corpo
antigo); em erro, chama `bot_reset(slot)` e devolve o erro original.
`bot_reset` faz Bulk-Only Mass Storage Reset (setup
`[0x21, 0xFF, 0, 0, iface, 0, 0, 0]`) + Clear Feature ENDPOINT_HALT
(setup `[0x02, 0x01, 0, 0, ep, 0, 0, 0]`) nos dois bulk endpoints,
best-effort (erros ignorados). `ctrl_transfer` não adquire o
`XhciGuard` (quem adquire são os pontos de entrada públicos), então
chamar de dentro do `bot_transfer` (guard segurado) é seguro. O TRB
do comando que deu timeout pode completar depois (stale) — inofensivo:
a próxima transferência espera outro `pa`.

`UsbDev` ganhou o campo `ms_iface: u8` (número da interface BOT,
registrado na enumeração a partir do descritor de interface
`bInterfaceNumber` quando a interface BOT é detectada), usado pelo
reset como `wIndex`.

Validação: run 3 do `tests/dbg-usbhome.py` (ISO com o fix) montou no
boot A e remontou no boot B, 0 timeouts em cascata; os timeouts
isolados que ainda aparecem sob carga são recuperados pelo reset
(log `[USB] BOT reset slot=1`).

## Diagnóstico

`dump_state` (estendido na Fase 11): imprime `mmio/op/rt/db/cr3/
v2p(mmio)`, registradores, `cons/cyc`, `evt[0..3]`, `evt_next@cons`,
`out_trb[3]`; a linha de timeout do bulk inclui
`pa/last_xfer/out_prod/out_cyc/in_prod/in_cyc`. Útil para distinguir
"o HC nunca processou o CBW" (evento não chegou, anel vazio) de
"o device não respondeu".

## Notas e débitos

- Só o primeiro pendrive é usado (`/dev/usbblk`); segundo pendrive
  não tem dispositivo.
- O `poll()` (thread kpoll) também adquire o `XhciGuard` e drena o
  mesmo anel de eventos — as esperas de bulk e o poll competem pelo
  guard; sob carga isso alonga as transferências.
- O `ms_iface` é 0 se a enumeração não encontrou interface BOT (o
  reset vira no-op efetivo nesse caso).
