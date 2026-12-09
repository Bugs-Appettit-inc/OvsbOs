#!/usr/bin/env python3
"""probe-egl.py — sonda focada (item 23): o egl-test nao mostra saida
no Boot B do dbg-multiuser (RERUN7/9/10: prompt novo, sem 'egl-test
OK' e sem triangulo). Testa direto: boot, digita 'egl-test' + 3
Enters com 3 s de gap (o padrao que entra, sonda probe-bootb2),
espera 60 s, dump. Se imprimir 'egl-test OK', o problema era so a
digitacao/timing do harness; se nao imprimir nada, e regressao do
egl-test na ISO nova.
Uso: ORRA_HOSTFWD_PORT=18082 ORRA_QMP_SOCK=/tmp/init-qmp-xande.sock python3 tests/probe-egl.py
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
    p, q, xvfb = base.boot(fb, seconds=240, wav=os.path.join(OUT, "probe-egl.wav"))
    try:
        base.type_cmd(q, " egl-test")
        time.sleep(2)
        for _ in range(3):
            base.type_cmd(q, "\n")
            time.sleep(3)
        time.sleep(60)
        base.dump_fb(q, fb, "-egl")
        print("PROBE: fim — ver o PNG -egl", flush=True)
    finally:
        try:
            base.shutdown(p, q, xvfb)
        except Exception as e:
            print("PROBE: shutdown falhou:", e, flush=True)


if __name__ == "__main__":
    main()
