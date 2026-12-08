#!/bin/bash
# Regressao completa pos-item 37 (splash). Roda cada harness em
# sequencia e marca DONE no log; se a VM reiniciar, re-rodar este
# script pula os ja concluidos.
LOG=/home/hatch/workspace/ovsbk-orra-i37/prints/splash/regress.log
cd /home/hatch/workspace/ovsbk-orra-i37
for h in dbg-splash dbg-init dbg-proc dbg-windows dbg-tools dbg-login dbg-dbus dbg-audio dbg-desktop dbg-usb dbg-pkg dbg-dns dbg-net; do
  if grep -q "^DONE $h " "$LOG" 2>/dev/null; then echo "SKIP $h (ja feito)"; continue; fi
  echo "=== START $h $(date +%H:%M:%S) ===" >> "$LOG"
  python3 tests/$h.py >> "$LOG" 2>&1
  rc=$?
  echo "DONE $h rc=$rc $(date +%H:%M:%S)" >> "$LOG"
  echo "DONE $h rc=$rc"
done
echo "REGRESSAO COMPLETA"
