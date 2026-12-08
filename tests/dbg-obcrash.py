#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: trava (QEMU fica rodando; documentado no PROGRESS.md)
"""Reproduz o crash do openbox e despeja a memoria do .text dele
(0x10048000) via QMP pmemsave APOS o EXC (a maquina trava em cli;hlt
no handler, mas a RAM fica intacta). Uso:
  python3 tests/dbg-obcrash.py [--seconds N]"""
import json, os, socket, subprocess, sys, time

QMP_SOCK = "/tmp/orra-qmp-obcrash.sock"
LOG = "build/serial-obcrash.log"

class QMP:
    def __init__(self):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(QMP_SOCK); break
            except OSError:
                time.sleep(0.1)
        else:
            raise RuntimeError("sem QMP")
        self.f = self.s.makefile("rw", encoding="utf-8", newline="\n")
        self.f.readline()
    def cmd(self, c):
        self.f.write(json.dumps(c) + "\n")
        while True:
            r = json.loads(self.f.readline())
            if "return" in r or "error" in r:
                return r

def main():
    seconds = 60
    for i, a in enumerate(sys.argv):
        if a == "--seconds": seconds = int(sys.argv[i+1])
    try: os.unlink(QMP_SOCK)
    except FileNotFoundError: pass
    cmd = ["qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
           "-display", "none", "-serial", "file:" + LOG,
           "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
           "-qmp", "unix:" + QMP_SOCK + ",server,nowait"]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    for _ in range(300):
        try:
            if b"ovsb# " in open(LOG, "rb").read(): break
        except FileNotFoundError: pass
        time.sleep(0.2)
    time.sleep(1.0)
    def type_keys(keys):
        for ch in keys:
            if ch == "\n":
                q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
            else:
                q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
            time.sleep(0.05)
    type_keys("xstart\n")
    crashed = False
    t0 = time.time()
    while time.time() - t0 < seconds:
        try:
            log = open(LOG, "rb").read()
            if b"EXC vec=14" in log:
                crashed = True
                break
        except FileNotFoundError: pass
        time.sleep(0.5)
    print("crash EXC vec=14:", crashed)
    if crashed:
        time.sleep(2)  # deixa o handler terminar o dump
        # .text do openbox em volta do RIP da falha (0x10048b31)
        r = q.cmd({"execute": "pmemsave", "arguments": {"val": 0x10048000, "size": 0x1000, "filename": "/tmp/ob-text-mem.bin"}})
        print("pmemsave .text:", r)
        # stack do openbox (p/ ver o frame)
        r = q.cmd({"execute": "pmemsave", "arguments": {"val": 0x408f000, "size": 0x1000, "filename": "/tmp/ob-stack-mem.bin"}})
        print("pmemsave stack:", r)
    q.cmd({"execute": "quit"})
    p.wait()

if __name__ == "__main__":
    main()
