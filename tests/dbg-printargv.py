#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: printargv: fim
"""printargv: boota, espera o prompt do shell (apos o xstart do
autostart falhar e devolver o teclado), digita `printargv` e mostra
o argv que chegou no execve. Uso:
  python3 tests/dbg-printargv.py [--seconds N]
"""
import json, os, socket, subprocess, sys, time

QMP_SOCK = "/tmp/qmp-printargv.sock"
LOG = "build/serial-printargv.log"

class QMP:
    def __init__(self):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(QMP_SOCK)
                break
            except OSError:
                time.sleep(0.1)
        else:
            raise RuntimeError("sem QMP")
        self.f = self.s.makefile("rw", encoding="utf-8", newline="\n")
        self.f.readline()
    def cmd(self, c):
        self.f.write(json.dumps(c) + "\n")
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                return {}
            d = json.loads(line)
            if "return" in d or "error" in d:
                return d

def main():
    seconds = 120
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Espera o prompt do shell (apos o xstart do autostart).
    t0 = time.time()
    while time.time() - t0 < seconds:
        try:
            log = open(LOG, "rb").read()
            if b"ovsb# " in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    time.sleep(1.0)
    keymap = {c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789 \n"}
    for ch in "printargv\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    t0 = time.time()
    while time.time() - t0 < 30:
        try:
            log = open(LOG, "rb").read()
            if b"printargv: fim" in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode("utf-8", "replace")
    for line in log.splitlines():
        if "printargv" in line or "Unrecognized" in line or "EXC vec" in line or "SEGFAULT" in line:
            print(line)
    print("--- EXC count:", log.count("EXC vec"))

if __name__ == "__main__":
    main()
