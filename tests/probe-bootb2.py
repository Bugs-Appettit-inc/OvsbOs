#!/usr/bin/env python3
"""probe-bootb2.py — sonda focada (item 23): no Boot B o Enter nunca
executa (probe-bootb: texto chega, Enter some, mesmo apos 30 s).
Testa se Enters repetidos com gaps longos eventualmente entram:
boot, digita 'echo ENTER-OK' (sem Enter), depois 5 Enters com 3 s
de gap, dump. Se executar, o fix e retry de Enter com gap longo.
Uso: ORRA_HOSTFWD_PORT=18082 ORRA_QMP_SOCK=/tmp/init-qmp-xande.sock python3 tests/probe-bootb2.py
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
    p, q, xvfb = base.boot(fb, seconds=240, wav=os.path.join(OUT, "probe-bootb2.wav"))
    try:
        base.type_cmd(q, " echo ENTER-OK")
        time.sleep(2)
        for i in range(5):
            base.type_cmd(q, "\n")
            time.sleep(3)
            print(f"enter {i + 1} enviado", flush=True)
        base.dump_fb(q, fb, "-bb2")
        print("PROBE: fim — ver o PNG -bb2", flush=True)
    finally:
        try:
            base.shutdown(p, q, xvfb)
        except Exception as e:
            print("PROBE: shutdown falhou:", e, flush=True)


if __name__ == "__main__":
    main()
