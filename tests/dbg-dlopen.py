#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: debug do teste de dlopen (MATE Etapa 1), nao parte da suite
"""Teste de dlopen de .so de plugin (MATE Etapa 1): boota a ISO dev
no QEMU pelo fluxo provado do tests/dbg-init.py (headless, login no
greeter XDM como root, desktop com st em foco), roda /bin/dltest
com a saida num marcador em /home (disco persistente) e le o
marcador no host via debugfs depois do shutdown.
Uso: python3 tests/dbg-dlopen.py ; exit 0 se "dltest OK" no marcador.
Isolamento por run (item 38): ORRA_QMP_SOCK/ORRA_DISK/ORRA_STICK/
ORRA_SERIAL_LOG/ORRA_HOSTFWD_PORT/... privados — ver o lancamento.
A ISO testada e a copia em ~/workspace/dlopen-scratch/ (mesmo SHA
da build/ apos o `make dev`)."""
import importlib.util
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

SCRATCH = os.path.join(os.path.expanduser("~"), "workspace", "dlopen-scratch")
ISO = os.path.join(SCRATCH, "ovsbos-orra.iso")
WAV = os.path.join(SCRATCH, "dlopen-a.wav")


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", "cat %s" % path, base.DISK],
                       capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""


def main():
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    print("ISO =", ISO, "SHA:", subprocess.run(
        ["sha256sum", ISO], capture_output=True, text=True).stdout.split()[0], flush=True)
    base.mkdisk(False)
    p, q, xvfb = base.boot(fb, 600, WAV, iso=ISO, headless=True)
    if p is None:
        print("RESULTADO dlopen: FAIL (desktop nao subiu)", flush=True)
        return 1
    # Roda o dltest com a saida no marcador; o `st` ja esta em foco
    # apos o wait_desktop_ready do boot().
    # Retry 2x (item 38: a 1a tecla/comando pode se perder sob TCG
    # contido); o 2o marcador distingue "comando perdido" de "st morto".
    time.sleep(60)
    base.type_cmd(q, "/bin/dltest > /home/dltest-out.txt 2>&1; echo rc=$? >> /home/dltest-out.txt\n")
    time.sleep(30)
    base.type_cmd(q, "/bin/dltest > /home/dltest-out2.txt 2>&1; echo rc=$? >> /home/dltest-out2.txt\n")
    time.sleep(30)
    base.type_cmd(q, "sync\n")
    time.sleep(5)
    base.dump_fb(q, fb, "-A-dlopen")
    base.shutdown(p, q, xvfb, expect_exc=0)
    out = debugfs_cat("/dltest-out.txt")
    out2 = debugfs_cat("/dltest-out2.txt")
    print("dltest-out.txt:", repr(out), flush=True)
    print("dltest-out2.txt:", repr(out2), flush=True)
    ok = "dltest OK" in out or "dltest OK" in out2
    print("RESULTADO dlopen:", "PASS" if ok else "FAIL", flush=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
