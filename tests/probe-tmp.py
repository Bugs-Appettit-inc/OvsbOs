#!/usr/bin/env python3
"""probe-tmp.py — sonda focada (item 23): por que o redirect do shell
para /tmp/shebang-test.sh falha com EROFS no dbg-multiuser, se o
redirect simples (/tmp/p1) funciona.

Boot A root (auto-login do boot() do dbg-init.py) e, no st:
  1. ` sync` (a RERUN6 roda sync antes do shebang)
  2. ` > /tmp/shebang-test.sh; echo rc1=$?` (redirect simples, nome longo)
  3. ` printf '...' > /tmp/shebang-test.sh; echo rc2=$?` (o printf exato)
  4. ` cat /tmp/shebang-test.sh`
  5. ` chmod +x ... && /tmp/shebang-test.sh; cat /home/shebang-result.txt`
Tudo com espaco inicial (absorve o flake).
Uso: ORRA_HOSTFWD_PORT=18082 ORRA_QMP_SOCK=/tmp/init-qmp-xande.sock python3 tests/probe-tmp.py
"""
import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "probe")
os.makedirs(OUT, exist_ok=True)


def main():
    fb = base.nm_addrs()["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    p, q, xvfb = base.boot(fb, seconds=240, wav=os.path.join(OUT, "probe-tmp.wav"))
    try:
        base.type_cmd(q, " sync\n")
        time.sleep(4)
        base.type_cmd(q, " > /tmp/shebang-test.sh; echo rc1=$?\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-q1")
        base.type_cmd(q, " printf '#!/bin/sh\\necho shebang-ok > /home/shebang-result.txt\\n' > /tmp/shebang-test.sh; echo rc2=$?\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-q2")
        base.type_cmd(q, " cat /tmp/shebang-test.sh\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-q3")
        base.type_cmd(q, " chmod +x /tmp/shebang-test.sh && /tmp/shebang-test.sh; echo rc3=$?; cat /home/shebang-result.txt\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-q4")
        print("PROBE: fim — ver os PNGs -q1..-q4 em prints/init/", flush=True)
    finally:
        try:
            base.shutdown(p, q, xvfb)
        except Exception as e:
            print("PROBE: shutdown falhou:", e, flush=True)


if __name__ == "__main__":
    main()
