#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: RESULTADO printargv: PASS
"""printargv: mostra o argv que chegou no execve (regressao do
tratamento de argv no execve).

Item 23: a versao antiga esperava o prompt "ovsb# " (que nao existe
mais no boot) e procurava "printargv: fim" no SERIAL (a saida vai
p/ o st, nao p/ o serial). Agora usa o boot compartilhado do
tests/dbg-init.py (login no greeter + desktop), roda o printargv
no st com a saida redirecionada p/ /home/printargv-out.txt e
confere o arquivo no host via debugfs. Roda 2x (a 1a tecla pode
se perder sob TCG; a saida e deterministica).
Uso: python3 tests/dbg-printargv.py [--seconds N]
"""
import importlib.util
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "printargv")
os.makedirs(OUT, exist_ok=True)
WAV = os.path.join(OUT, "printargv-a.wav")


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", "cat %s" % path, base.DISK],
                       capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""


def main():
    seconds = 240
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    base.mkdisk(False)
    p, q, xvfb = base.boot(fb, seconds, WAV)
    if p is None:
        print("RESULTADO printargv: FAIL (desktop nao subiu)", flush=True)
        return
    # 2x: a 1a tentativa pode perder teclas sob TCG; o redirect
    # trunca e a 2a execucao reescreve a mesma saida.
    base.type_cmd(q, "printargv > /home/printargv-out.txt\n")
    time.sleep(10)
    base.type_cmd(q, "printargv > /home/printargv-out.txt\n")
    time.sleep(10)
    base.type_cmd(q, "sync\n")
    time.sleep(5)
    base.dump_fb(q, fb, "-A-argv")
    base.shutdown(p, q, xvfb, expect_exc=0)
    out = debugfs_cat("/printargv-out.txt")
    print("printargv-out.txt:", repr(out), flush=True)
    ok = "printargv: fim" in out
    print("RESULTADO printargv:", "PASS" if ok else "FAIL", flush=True)


if __name__ == "__main__":
    main()
