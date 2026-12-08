#!/usr/bin/env python3
"""dbg-sec-regress.py — regressao do item 34 via CONSOLE (sem desktop).

O greeter do XDM esta quebrado na base (xdm estatico nao faz dlopen
do libXdmGreet.so — regressao do item 23), entao os harnesses de
desktop (dbg-init/dbg-proc/dbg-tools/dbg-login/...) nao conseguem
logar. Esta regressao roda no console (getty -> login -> sh), com a
ISO de teste (desktop desligado, build/ovsbos-orra-i34-test.iso), os
testes das areas que o item 34 tocou:

  logintest — setuid/setgid/caps no login/su/sudo (o item 34 mudou o
    setuid e o enforcement por capability; a regressao do item 30
    achou o su que nao trocava de usuario em silencio).
  proctest — /proc (o item 34 acrescentou linhas ao status) e /sys.
  toolstest — VFS/mount/umount e userland geral (o item 34 mudou o
    mount p/ por-namespace e o perm_ok p/ CAP_DAC_OVERRIDE).

Cada um espelha o resultado em /home/*-result.txt (lido via debugfs
apos o shutdown); o proctest so imprime na tela — o harness tira um
screenshot do framebuffer p/ leitura visual.

Uso: python3 tests/dbg-sec-regress.py [--seconds N]
"""

import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)
_spec2 = importlib.util.spec_from_file_location("dbg_sec_console", os.path.join(HERE, "dbg-sec-console.py"))
console = importlib.util.module_from_spec(_spec2)
_spec2.loader.exec_module(console)
_spec3 = importlib.util.spec_from_file_location("dbg_sec_light", os.path.join(HERE, "dbg-sec-light.py"))
light = importlib.util.module_from_spec(_spec3)
_spec3.loader.exec_module(light)

TEST_ISO = os.path.join(HERE, "..", "build", "ovsbos-orra-i34-test.iso")


def read_result(name):
    r = subprocess.run(["debugfs", "-R", f"cat /{name}", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        return None
    return r.stdout.splitlines()


def main():
    seconds = 900
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    addrs = base.nm_addrs()
    print("SCANOUT_PIXELS =", hex(addrs["SCANOUT_PIXELS"]), flush=True)
    base.mkdisk(False)
    rc = 0
    print("=== REGRESSAO (console): logintest + proctest + toolstest ===", flush=True)
    p, q = console.boot_console(seconds, iso=TEST_ISO)
    if p is None:
        print("REGRESSAO: FAIL (kernel nao subiu)", flush=True)
        return 1
    log = base.read_log()
    print("RESULTADO (init pid 1):", "PASS" if "INIT: pid 1" in log else "FAIL", flush=True)
    print("RESULTADO (/home montado):", "PASS" if "[EXT2] mount OK" in log else "FAIL", flush=True)
    if not console.console_login(q):
        print("REGRESSAO: FAIL (login no console)", flush=True)
        light.shutdown_light(p, q)
        return 1
    base.type_cmd(q, "echo ok\n")
    time.sleep(3)
    # logintest (setuid/sudo/su — area tocada pelo item 34).
    base.type_cmd(q, "logintest\n")
    time.sleep(120)
    # proctest (/proc status — area tocada pelo item 34).
    base.type_cmd(q, "proctest\n")
    time.sleep(30)
    base.dump_fb(q, addrs["SCANOUT_PIXELS"], "-R-proc")
    # toolstest (VFS/mount/umount — area tocada pelo item 34).
    base.type_cmd(q, "toolstest\n")
    time.sleep(300)
    base.dump_fb(q, addrs["SCANOUT_PIXELS"], "-R-tools")
    base.type_cmd(q, "sync\n")
    time.sleep(5)
    light.shutdown_light(p, q)
    log = base.read_log()
    exc = log.count("KSTACK-OVERFLOW") + log.count("EXC vec")
    print("RESULTADO (sem overflow/excecao no serial):",
          "PASS" if exc == 0 else f"FAIL ({exc})", flush=True)
    if exc:
        rc = 1
    for name, tag in (("logintest-result.txt", "LOGINTEST"),
                      ("toolstest-result.txt", "toolstest")):
        lines = read_result(name)
        if lines is None:
            print(f"RESULTADO ({name}): FAIL - sem arquivo", flush=True)
            rc = 1
            continue
        fails = [l for l in lines if " FAIL" in l]
        done = any("PASS" in l and ("fim" in l or l.startswith(tag + " PASS") or l.startswith("toolstest: PASS"))
                   for l in lines)
        print(f"RESULTADO ({name}): {'PASS' if not fails and done else 'FAIL'} "
              f"({len(lines)} linhas)", flush=True)
        for l in lines:
            if "FAIL" in l or l.startswith(tag) or l.startswith("toolstest: PASS"):
                print("  ", l, flush=True)
        if fails or not done:
            rc = 1
    # proctest: saida na tela (screenshot) e/ou no serial.
    if "PROCTEST PASS" in log:
        print("RESULTADO (proctest): PASS (no serial)", flush=True)
    else:
        print("RESULTADO (proctest): ver o PNG -R-proc (PROCTEST PASS 22/22 esperado)",
              flush=True)
    print("DBG-SEC-REGRESS RC =", rc, flush=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
