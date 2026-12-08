#!/usr/bin/env python3
"""dbg-sec-console.py — validacao do item 34 (seguranca, Fase 8) via CONSOLE.

Variante do dbg-sec-light.py p/ quando o greeter do XDM esta quebrado
na base (xdm estatico nao faz dlopen do libXdmGreet.so — regressao do
item 23): sem desktop, o teste roda no shell do console (getty ->
login -> sh), digitado via QMP send-key. O sectest nao precisa do
desktop — so de um shell. O resultado sai em /home/sectest-result.txt,
lido via debugfs apos o shutdown (mesmo molde do dbg-sec.py).

So funciona com a ISO de teste que tem o servico desktop desligado
(userland/init.c, TEST-ONLY — reverter antes do merge).

Uso: python3 tests/dbg-sec-console.py [--only-a|--only-b] [--seconds N]
"""

import inspect
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)
# Socket QMP por copia (ver dbg-sec-light.py): o /tmp/init-qmp.sock
# e compartilhado e some no meio da corrida.
base.QMP_SOCK = os.path.join(HERE, "..", "build", "qmp-sec-light.sock")
_spec2 = importlib.util.spec_from_file_location("dbg_sec_light", os.path.join(HERE, "dbg-sec-light.py"))
light = importlib.util.module_from_spec(_spec2)
_spec2.loader.exec_module(light)

# A senha do root vive num so lugar (default do login_greeter) — nao
# copiada aqui; o harness so a digita via QMP, como o login_greeter.
PASSWORD = inspect.signature(base.login_greeter).parameters["password"].default


def boot_console(seconds, iso="build/ovsbos-orra.iso"):
    """Boot minimo sem desktop: so disco + VGA + CD + serial + QMP.
    Nao espera greeter nem desktop — o login e no console (getty).
    `iso`: caminho da ISO (a de teste tem o desktop desligado)."""
    for f in (base.QMP_SOCK, base.LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    cmd = [
        "qemu-system-x86_64", "-m", "512",
        "-vga", "virtio", "-display", "none",
        "-drive", "file=" + base.DISK + ",if=virtio,format=raw",
        "-serial", "file:" + base.LOG,
        "-cdrom", iso, "-boot", "d",
        "-qmp", "unix:" + base.QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open(os.path.join(HERE, "..", "build", "qemu-sec-console.err"), "w")
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL,
                         stderr=qemu_err, cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:",
              open(os.path.join(HERE, "..", "build", "qemu-sec-console.err")).read(),
              flush=True)
        return None, None
    q = base.QMP()
    q.cmd({"execute": "qmp_capabilities"})
    if not base.wait_for("INIT: pid 1", 900):
        print("kernel nao subiu em 900 s", flush=True)
        try:
            q.cmd({"execute": "quit"})
        except Exception:
            pass
        try:
            p.wait(timeout=10)
        except Exception:
            p.kill()
        return None, None
    print("kernel no ar (INIT: pid 1)", flush=True)
    return p, q


def console_login(q):
    """getty -> login root -> shell. Devolve True se o prompt apareceu."""
    if not base.wait_for("login:", 120):
        print("CONSOLE: sem prompt 'login:'", flush=True)
        return False
    time.sleep(2)
    base.type_cmd(q, "root\n")
    if not base.wait_for("Password", 60):
        print("CONSOLE: sem prompt 'Password'", flush=True)
        return False
    time.sleep(1)
    base.type_cmd(q, PASSWORD + "\n")
    if base.wait_for("ovsb#", 60):
        print("CONSOLE: shell no ar (ovsb#)", flush=True)
        return True
    # O prompt pode nao ir p/ o serial — segue cego; o arquivo de
    # resultado e que decide se o sectest rodou.
    print("CONSOLE: prompt nao visto no serial, seguindo cego", flush=True)
    time.sleep(5)
    return True


def main():
    seconds = 900
    only = None
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        elif a == "--only-a":
            only = "a"
        elif a == "--only-b":
            only = "b"
    addrs = base.nm_addrs()
    print("SCANOUT_PIXELS =", hex(addrs["SCANOUT_PIXELS"]), flush=True)
    if only in (None, "a"):
        base.mkdisk(False)

    rc = 0
    if only in (None, "a"):
        print("=== BOOT A (console): sectest + regressao rapida ===", flush=True)
        p, q = boot_console(seconds)
        if p is None:
            print("BOOT A: FAIL (kernel nao subiu)", flush=True)
            return 1
        log = base.read_log()
        print("RESULTADO boot A (init pid 1):",
              "PASS" if "INIT: pid 1" in log else "FAIL", flush=True)
        print("RESULTADO boot A (/home montado no boot):",
              "PASS" if "[EXT2] mount OK" in log else "FAIL", flush=True)
        if not console_login(q):
            print("BOOT A: FAIL (login no console)", flush=True)
            light.shutdown_light(p, q)
            return 1
        base.type_cmd(q, "echo ok\n")
        time.sleep(3)
        base.type_cmd(q, "sectest\n")
        time.sleep(90)
        base.dump_fb(q, addrs["SCANOUT_PIXELS"], "-A-sectest-console")
        base.type_cmd(q, "echo hi\n")
        time.sleep(5)
        base.type_cmd(q, "sync\n")
        time.sleep(5)
        light.shutdown_light(p, q)
        lines, summary = light.sec_result()
        if lines is None:
            print("RESULTADO boot A (sectest): FAIL -", summary, flush=True)
            rc = 1
        else:
            fails = [l for l in lines if " FAIL" in l]
            done = any(l.startswith("SECTEST PASS") or l.startswith("SECTEST FAIL")
                       for l in lines)
            print(f"RESULTADO boot A (sectest): {'PASS' if not fails and done else 'FAIL'} "
                  f"({len(lines)} linhas)", flush=True)
            for l in lines:
                print("  SEC:", l, flush=True)
            if fails or not done:
                rc = 1

    if only in (None, "b"):
        print("=== BOOT B (console): persistencia do /home apos o sectest ===", flush=True)
        p, q = boot_console(seconds)
        if p is None:
            print("BOOT B: FAIL (kernel nao subiu)", flush=True)
            return 1
        ok = base.wait_for("[EXT2] mount OK", 120)
        print("RESULTADO boot B (/home monta de novo):",
              "PASS" if ok else "FAIL", flush=True)
        if not ok:
            rc = 1
        light.shutdown_light(p, q)
        lines, summary = light.sec_result()
        if lines is None:
            print("RESULTADO boot B (sectest-result.txt): FAIL -", summary, flush=True)
            rc = 1
        else:
            print("RESULTADO boot B (sectest-result.txt):",
                  "PASS" if summary and summary[0].startswith("SECTEST PASS") else "FAIL",
                  "-", summary, flush=True)
            if not summary or not summary[0].startswith("SECTEST PASS"):
                rc = 1

    print("DBG-SEC-CONSOLE RC =", rc, flush=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
