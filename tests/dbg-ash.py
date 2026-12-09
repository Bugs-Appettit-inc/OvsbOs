#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: RESULTADO ash: PASS
"""Testa o ash (busybox sh).

Item 23: a versao antiga bootava esperando o prompt "ovsb# " e
digitava "busybox sh" no console serial — esse prompt nao existe
mais (o console e o getty e o greeter segura o teclado no boot:
o "busybox sh" digitado caia no campo de usuario do greeter, com
"XDM: senha incorreta usuario=busybox sh" no serial). Agora usa o
boot compartilhado do tests/dbg-init.py (login no greeter +
desktop) e testa o ash DENTRO do st: cria um script em /tmp e o
roda explicitamente com `busybox sh` (se o binario travar — a
pendencia conhecida do DSR — o marcador nunca aparece) + uma
sessao interativa `busybox sh` + `echo hi` (prova visual no fb).
O veredito e o marcador /home/ash-hi.txt lido no host via
debugfs. O script e recriado/rodado 2x (a 1a tecla pode se perder
sob TCG).
Uso: python3 tests/dbg-ash.py [--seconds N]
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

OUT = os.path.join(HERE, "..", "prints", "ash")
os.makedirs(OUT, exist_ok=True)
WAV = os.path.join(OUT, "ash-a.wav")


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
        print("RESULTADO ash: FAIL (desktop nao subiu)", flush=True)
        return
    # `busybox sh` explicito sobre um script: se o ash travar na
    # partida (a pendencia do DSR), o marcador nunca aparece.
    # 2x: o printf tem caracteres com shift e a 1a tentativa pode
    # perder teclas sob TCG (o padrao do shebang do multiuser).
    for _attempt in range(2):
        base.type_cmd(q, "printf '#!/bin/sh\\necho hi > /home/ash-hi.txt\\n' > /tmp/ash-test.sh\n")
        time.sleep(3)
        base.type_cmd(q, "chmod +x /tmp/ash-test.sh && busybox sh /tmp/ash-test.sh\n")
        time.sleep(5)
    base.type_cmd(q, "sync\n")
    time.sleep(3)
    # Sessao interativa: `busybox sh` + `echo hi` + `exit` (o fb
    # mostra o ash interativo funcionando; o veredito e o marcador).
    base.type_cmd(q, "busybox sh\n")
    time.sleep(3)
    base.type_cmd(q, "echo hi\n")
    time.sleep(3)
    base.dump_fb(q, fb, "-A-ash")
    base.type_cmd(q, "exit\n")
    time.sleep(2)
    base.shutdown(p, q, xvfb, expect_exc=0)
    out = debugfs_cat("/ash-hi.txt")
    print("ash-hi.txt:", repr(out), flush=True)
    ok = "hi" in out
    print("RESULTADO ash:", "PASS" if ok else "FAIL", flush=True)


if __name__ == "__main__":
    main()
