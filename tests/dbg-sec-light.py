#!/usr/bin/env python3
"""dbg-sec-light.py — validacao do item 34 (seguranca, Fase 8), variante LEVE.

Mesmo teste do dbg-sec.py (boot A + boot B), mas com QEMU minimo:
-m 512, -vga virtio (sem GL/virgl, sem Xvfb), sem USB, sem audio,
sem rede. A VM esta com 6+ QEMUs em paralelo e ~200 MB livres — o
QEMU pesado do dbg-init.py (1 GB + GL) morria (OOM) no meio do boot.
A interacao e a mesma (login via greeter + st, cega; o resultado sai
em /home/sectest-result.txt, lido via debugfs apos o shutdown).

Uso: python3 tests/dbg-sec-light.py [--only-a|--only-b] [--seconds N]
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
# Socket QMP por copia: o /tmp/init-qmp.sock e COMPARTILHADO e o
# boot de outro agente apaga/recria ele no meio da nossa corrida
# (o QMP conectado continua valendo, mas nada mais alcanca o QEMU).
base.QMP_SOCK = os.path.join(HERE, "..", "build", "qmp-sec-light.sock")

OUT = os.path.join(HERE, "..", "prints", "sec")
os.makedirs(OUT, exist_ok=True)


def boot_light(seconds):
    """Boot minimo: so disco virtio-blk + VGA virtio + CD + serial + QMP."""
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
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + base.QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open(os.path.join(HERE, "..", "build", "qemu-sec-light.err"), "w")
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:",
              open(os.path.join(HERE, "..", "build", "qemu-sec-light.err")).read(),
              flush=True)
        return None, None
    q = base.QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Sob TCG com a VM lotada o GRUB leva varios minutos so p/
    # carregar o kernel — esperar o kernel subir ANTES de contar
    # o tempo do greeter, senao o wait do greeter expira com o
    # serial ainda em 0 bytes.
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
    base.login_greeter(q, seconds=900)
    ok = base.wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        try:
            q.cmd({"execute": "quit"})
        except Exception as e:
            print("quit falhou (QEMU ja morto?):", e, flush=True)
        try:
            p.wait(timeout=10)
        except Exception:
            p.kill()
        return None, None
    return p, q


def shutdown_light(p, q):
    try:
        q.cmd({"execute": "quit"})
    except Exception as e:
        print("quit falhou:", e, flush=True)
    try:
        p.wait(timeout=15)
    except Exception:
        p.kill()


def sec_result():
    r = subprocess.run(["debugfs", "-R", "cat /sectest-result.txt", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        return None, f"debugfs rc={r.returncode} out={r.stdout[:200]!r} err={r.stderr[:200]!r}"
    lines = r.stdout.splitlines()
    summary = [l for l in lines if l.startswith("SECTEST ")]
    return lines, summary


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
        print("=== BOOT A (light): sectest + regressao rapida ===", flush=True)
        p, q = boot_light(seconds)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return 1
        log = base.read_log()
        print("RESULTADO boot A (init pid 1):",
              "PASS" if "INIT: pid 1" in log else "FAIL", flush=True)
        print("RESULTADO boot A (/home montado no boot):",
              "PASS" if "[EXT2] mount OK" in log else "FAIL", flush=True)
        base.type_cmd(q, "echo ok\n")
        time.sleep(3)
        base.type_cmd(q, "sectest\n")
        time.sleep(90)
        base.dump_fb(q, addrs["SCANOUT_PIXELS"], "-A-sectest-light")
        base.type_cmd(q, "echo hi\n")
        time.sleep(5)
        base.type_cmd(q, "sync\n")
        time.sleep(5)
        shutdown_light(p, q)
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
        print("=== BOOT B (light): persistencia do /home apos o sectest ===", flush=True)
        p, q = boot_light(seconds)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            return 1
        ok = base.wait_for("[EXT2] mount OK", 120)
        print("RESULTADO boot B (/home monta de novo):",
              "PASS" if ok else "FAIL", flush=True)
        if not ok:
            rc = 1
        shutdown_light(p, q)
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

    print("DBG-SEC-LIGHT RC =", rc, flush=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
