#!/usr/bin/env python3
"""dbg-sec.py — validacao do item 34 (seguranca, Fase 8).

Boot A: sectest (capabilities, namespaces UTS/mount, seccomp) +
  regressao rapida (init pid 1, mount /home no boot, echo).
  O resultado do sectest sai no st (nao vai p/ o serial): o
  proprio sectest espelha a saida em /home/sectest-result.txt
  (ext2) e o harness le o arquivo no host via debugfs depois do
  shutdown (mesmo molde do toolstest no dbg-tools.py).
Boot B: persistencia — o /home/sectest-result.txt continua la e
  o /home monta de novo (o exercicio de mount ns do sectest nao
  pode ter corrompido o disco nem desmontado o /home do pai).

Reusa o boot/QMP/servidores do dbg-init.py (mesmo QEMU: qemu-xhci +
usb-kbd + usb-mouse + pendrive usb-storage 16M, virtio-blk disco ext2
64M, AC97, virtio-net user).

Uso: python3 tests/dbg-sec.py [--only-a|--only-b] [--seconds N]
"""

import os
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
# dbg-init.py tem hifen no nome: importa pelo caminho do arquivo.
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "sec")
os.makedirs(OUT, exist_ok=True)
WAV_A = os.path.join(OUT, "sec-a.wav")
WAV_B = os.path.join(OUT, "sec-b.wav")


def sec_result():
    """Le /sectest-result.txt do disco ext2 (host, via debugfs).
    Devolve (linhas, resumo) ou (None, motivo)."""
    r = subprocess.run(["debugfs", "-R", "cat /sectest-result.txt", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        return None, f"debugfs rc={r.returncode} out={r.stdout[:200]!r} err={r.stderr[:200]!r}"
    lines = r.stdout.splitlines()
    summary = [l for l in lines if l.startswith("SECTEST ")]
    return lines, summary


def main():
    seconds = 240
    only = None
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        elif a == "--only-a":
            only = "a"
        elif a == "--only-b":
            only = "b"
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    if only in (None, "a"):
        base.mkdisk(False)

    stop = threading.Event()
    if only in (None, "a"):
        if os.path.exists(base.HOST_LOG):
            os.remove(base.HOST_LOG)
        for target in (base.http_server, base.udp_echo_server,
                       base.dns_server, base.dns_server_tcp):
            threading.Thread(target=target, args=(stop,), daemon=True).start()
        time.sleep(1)

    rc = 0
    if only in (None, "a"):
        print("=== BOOT A: sectest + regressao rapida ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return 1
        log = base.read_log()
        print("RESULTADO boot A (init pid 1):",
              "PASS" if "INIT: pid 1" in log else "FAIL", flush=True)
        print("RESULTADO boot A (/home montado no boot):",
              "PASS" if "[EXT2] mount OK" in log else "FAIL", flush=True)
        # O sectest e o 1o comando do st e a 1a tecla pode se
        # perder sob TCG — um echo curto absorve a tecla perdida
        # (mesmo molde do toolstest no dbg-tools.py).
        base.type_cmd(q, "echo ok\n")
        time.sleep(3)
        base.type_cmd(q, "sectest\n")
        # O sectest e rapido (forks + execs, sem rede): 90 s sob
        # TCG e generoso. A saida vai p/ o st; o harness confirma
        # no arquivo /home/sectest-result.txt apos o shutdown.
        time.sleep(90)
        base.dump_fb(q, fb, "-A-sectest")
        base.type_cmd(q, "echo hi\n")
        time.sleep(5)
        base.type_cmd(q, "sync\n")
        time.sleep(5)
        base.shutdown(p, q, xvfb, expect_exc=0)
        lines, summary = sec_result()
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
        print("=== BOOT B: persistencia do /home apos o sectest ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_B)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            return 1
        ok = base.wait_for("[EXT2] mount OK", 120)
        print("RESULTADO boot B (/home monta de novo):",
              "PASS" if ok else "FAIL", flush=True)
        if not ok:
            rc = 1
        base.shutdown(p, q, xvfb, expect_exc=0)
        lines, summary = sec_result()
        if lines is None:
            print("RESULTADO boot B (sectest-result.txt): FAIL -", summary, flush=True)
            rc = 1
        else:
            print("RESULTADO boot B (sectest-result.txt):",
                  "PASS" if summary and summary[0].startswith("SECTEST PASS") else "FAIL",
                  "-", summary, flush=True)
            if not summary or not summary[0].startswith("SECTEST PASS"):
                rc = 1

    print("DBG-SEC RC =", rc, flush=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
