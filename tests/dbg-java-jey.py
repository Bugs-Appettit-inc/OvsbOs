#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: RESULTADO java-jey: PASS
"""Java nosso no OVSB: /bin/java (HotSpot 27 do Jey, ring 3 separado)
roda com desktop de pe e imprime JAVA OVSB OK (Hello, streams,
threads, churn JIT/G1, arquivo /tmp), rc=0, EXC 0 no serial.
ISO com JAVA_JEY=1 via ORRA_JAVA_ISO; disco ext2 proprio com o
script de corrida; saida lida no host via debugfs.
Uso: ORRA_MEM_MB=2048 python3 tests/dbg-java-jey.py [--seconds N]
"""
import importlib.util
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location(
    "dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

ROOT = os.path.dirname(HERE)
STAGE = os.path.join(ROOT, "build", "java-jey-stage")
DISK = os.environ.get("ORRA_JAVA_DISK",
                      os.path.join(ROOT, "build", "java-jey-disk.img"))
ISO = os.environ.get("ORRA_JAVA_ISO", "/tmp/java-ovsb.iso")
WAV = "/tmp/java-jey.wav"
RUN_SH = """#!/bin/sh
/bin/java > /home/java-out.txt 2>&1
echo "java rc=$?" > /home/java-rc.txt
/bin/java jey.app.OvsbMain segundo >> /home/java-out.txt 2>&1
echo "java2 rc=$?" >> /home/java-rc.txt
sync
"""


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", "cat %s" % path, DISK],
                       capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""


def mkdisk():
    os.makedirs(STAGE, exist_ok=True)
    with open(os.path.join(STAGE, "run-java.sh"), "w") as f:
        f.write(RUN_SH)
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "256M", DISK], check=True)
    r = subprocess.run(["mke2fs", "-t", "ext2", "-d", STAGE,
                        "-F", "-q", DISK], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    if not os.path.exists(base.STICK):
        subprocess.run(["truncate", "-s", "16M", base.STICK], check=True)


def main():
    seconds = 900
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    mkdisk()
    base.DISK = DISK
    p, q, xvfb = base.boot(0, seconds, WAV, iso=ISO, headless=True)
    if p is None:
        print("RESULTADO java-jey: FAIL (desktop nao subiu)", flush=True)
        return
    for _attempt in range(2):
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(3)
        base.type_cmd(q, "sh /home/run-java.sh\n")
        rc = ""
        started = False
        for i in range(60):
            time.sleep(20)
            rc = debugfs_cat("/java-rc.txt")
            if "java2 rc=" in rc:
                break
            if not started:
                r = subprocess.run(
                    ["debugfs", "-R", "stat /java-out.txt", DISK],
                    capture_output=True, text=True)
                started = r.returncode == 0
            if not started and i >= 8:
                print("sem sinal em 180s, re-digitando", flush=True)
                break
            if i % 6 == 5:
                out = debugfs_cat("/java-out.txt")
                print("java-out parcial:", repr(out[-300:]), flush=True)
        if "java2 rc=" in rc:
            break
    base.type_cmd(q, "sync\n")
    time.sleep(3)
    log = base.shutdown(p, q, xvfb, expect_exc=0)
    out = debugfs_cat("/java-out.txt")
    rc = debugfs_cat("/java-rc.txt")
    print("java-out.txt:", repr(out[-2000:]), flush=True)
    print("java-rc.txt:", repr(rc), flush=True)
    exc = log.count("EXC vec")
    print("EXC count:", exc, flush=True)
    ok = out.count("JAVA OVSB OK") >= 2 and "java rc=0" in rc and "java2 rc=0" in rc and exc == 0
    print("RESULTADO java-jey:", "PASS" if ok else "FAIL", flush=True)


if __name__ == "__main__":
    main()
