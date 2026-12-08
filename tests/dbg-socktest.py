#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
# SUITE-NOTE: sonda diagnostica do socket do X
"""Diagnostico Sonda: roda `xstart`, espera o desktop, roda `socktest` no
shell (vira o shell em cliente X: sonda do socket do X) e
despeja o fb. Uso:
  python3 tests/dbg-socktest.py [--seconds N] [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-socktest.sock"
LOG = "build/serial-socktest.log"
W, H = 1280, 800

def nm_addrs():
    out = subprocess.run(["nm", "build/kernel.elf"], capture_output=True, text=True).stdout
    addrs = {}
    for line in out.splitlines():
        m = re.match(r"([0-9a-f]+) [a-zA-Z] .*virtio_gpu(\d+)(SCANOUT_PIXELS)$", line)
        if m:
            addrs[m.group(3)] = int(m.group(1), 16)
    return addrs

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

def type_str(q, s):
    keymap = {c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789 \n"}
    for ch in s:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)

def wait_log(needle, timeout):
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            if needle in open(LOG, "rb").read():
                return True
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    return False

def main():
    seconds = 90
    out = "build/socktest"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb))
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    try:
        os.unlink(LOG)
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
    print("prompt:", wait_log(b"ovsb# ", 60))
    time.sleep(1.0)
    type_str(q, "xstart\n")
    ok = wait_log(b"desktop iniciado", seconds)
    print("desktop iniciado:", ok)
    time.sleep(5)
    type_str(q, "socktest\n")
    ok2 = wait_log(b"socktest: OK", 60)
    print("socktest OK:", ok2)
    time.sleep(3)
    fbdump = out + "-fb.bin"
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": fbdump}})
    q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.png"}})
    q.cmd({"execute": "quit"})
    p.wait()
    raw = open(fbdump, "rb").read()
    print("fb bytes:", len(raw))
    im = Image.new("RGB", (W, H))
    px = im.load()
    from collections import Counter
    c = Counter()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
            c[(r, g, b)] += 1
    im.save(out + "-fb.png")
    print("cores mais comuns:", c.most_common(8))
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (socktest) ---")
    i = log.find("socktest:")
    print(log[i:] if i >= 0 else "(sem socktest no log)")
    print("--- serial (ultimas 8) ---")
    print("\n".join(log.splitlines()[-8:]))

if __name__ == "__main__":
    main()
