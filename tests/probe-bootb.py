#!/usr/bin/env python3
"""probe-bootb.py — sonda focada (item 23): no Boot B o texto chega
mas o Enter nunca executa (RERUN7/8/9: 'egl-test' fica na linha,
cursor parado, mesmo apos 120 s). Hipotese: o desktop acabou de
subir e o st ainda nao tem foco / o shell ainda nao leu — um sleep
antes de digitar resolve. Testa: boot, sleep 30 s, 'echo BOOTB-OK'
+ Enter, dump.
Uso: ORRA_HOSTFWD_PORT=18082 ORRA_QMP_SOCK=/tmp/init-qmp-xande.sock python3 tests/probe-bootb.py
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
    p, q, xvfb = base.boot(fb, seconds=240, wav=os.path.join(OUT, "probe-bootb.wav"))
    try:
        # Sem sleep (como o Boot B faz hoje): digita e ve se executa.
        base.type_cmd(q, " echo NO-SLEEP-OK\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-bb-nosleep")
        # Com sleep de 30 s: digita de novo.
        time.sleep(30)
        base.type_cmd(q, " echo WITH-SLEEP-OK\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-bb-sleep")
        print("PROBE: fim — ver os PNGs -bb-nosleep e -bb-sleep", flush=True)
    finally:
        try:
            base.shutdown(p, q, xvfb)
        except Exception as e:
            print("PROBE: shutdown falhou:", e, flush=True)


if __name__ == "__main__":
    main()
