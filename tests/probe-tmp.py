#!/usr/bin/env python3
"""probe-tmp.py — sonda focada (item 23): por que o redirect do shell
para /tmp falha com EROFS, e como o flake de tecla se comporta.

Boot A root (auto-login do boot() do dbg-init.py) e, no st:
  1. `> /tmp/p1; echo redir-rc=$?`        (redirect cria arquivo)
  2. `touch /tmp/p2; echo touch-rc=$?`    (applet cria arquivo)
  3. `echo hi > /tmp/p3; cat /tmp/p3`     (redirect com conteudo)
  4. `ls -l /tmp/`                        (o que existe no tmpfs)
  5. `echo bbb dbus-send`                 (o 'b' sobrevive sem espaco?)
  6. ` who` + ` dbus-send ... Get ...`    (espaco inicial absorve?)
Tudo com espaco inicial exceto o item 5, para isolar o flake.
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
        # 1-4: probes de /tmp com espaco inicial (absorve o flake)
        base.type_cmd(q, " > /tmp/p1; echo redir-rc=$?\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-p1")
        base.type_cmd(q, " touch /tmp/p2; echo touch-rc=$?\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-p2")
        base.type_cmd(q, " echo hi > /tmp/p3; echo echo-rc=$?; cat /tmp/p3\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-p3")
        base.type_cmd(q, " ls -l /tmp/\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-ls")
        # 5: flake do 'b' sem protecao
        base.type_cmd(q, "echo bbb dbus-send\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-bbb")
        # 6: espaco inicial absorve? (who + dbus-send Get real)
        base.type_cmd(q, " who\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-who")
        base.type_cmd(q, " dbus-send org.orra.Settings /org/orra/Settings org.freedesktop.DBus.Properties.Get s:org.orra.Settings s:tema\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-get")
        print("PROBE: fim — ver os PNGs em prints/probe/", flush=True)
    finally:
        try:
            base.shutdown(p, q, xvfb)
        except Exception as e:
            print("PROBE: shutdown falhou:", e, flush=True)


if __name__ == "__main__":
    main()
