#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: RESULTADO addrtest: PASS
"""addrtest: valida o isolamento de espacos de endereco (TESTE1:
o pai nao ve a escrita do filho; TESTE2: o filho dereferencia NULL
e morre com 139, o pai sobrevive).

Item 23: a versao antiga esperava o prompt "ovsb# " (que nao existe
mais no boot — o console e o getty e o teclado e do greeter) e
procurava "addrtest: fim" no SERIAL (a saida vai p/ o st, nao p/ o
serial). Agora usa o boot compartilhado do tests/dbg-init.py
(login no greeter + desktop), roda o addrtest no st com a saida
redirecionada p/ /home/addrtest-out.txt e confere o arquivo no
host via debugfs. O addrtest e deterministico, entao roda 2x (a 1a
tecla pode se perder sob TCG).
Uso: python3 tests/dbg-addrtest.py [--seconds N]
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

OUT = os.path.join(HERE, "..", "prints", "addrtest")
os.makedirs(OUT, exist_ok=True)
WAV = os.path.join(OUT, "addrtest-a.wav")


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
        print("RESULTADO addrtest: FAIL (desktop nao subiu)", flush=True)
        return
    # 2x: a 1a tentativa pode perder teclas sob TCG; o redirect
    # trunca e a 2a execucao reescreve a mesma saida.
    base.type_cmd(q, "addrtest > /home/addrtest-out.txt\n")
    time.sleep(25)
    base.type_cmd(q, "addrtest > /home/addrtest-out.txt\n")
    time.sleep(25)
    base.type_cmd(q, "sync\n")
    time.sleep(5)
    base.dump_fb(q, fb, "-A-addr")
    base.shutdown(p, q, xvfb, expect_exc=1)
    out = debugfs_cat("/addrtest-out.txt")
    print("addrtest-out.txt:", repr(out), flush=True)
    ok = "addrtest: TESTE1 PASS" in out and "addrtest: TESTE2 PASS" in out \
        and "addrtest: fim" in out
    print("RESULTADO addrtest:", "PASS" if ok else "FAIL", flush=True)


if __name__ == "__main__":
    main()
