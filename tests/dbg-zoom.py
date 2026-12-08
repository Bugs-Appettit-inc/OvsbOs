#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
# SUITE-NOTE: zoom do st (atalho interno, sem pty/ash)
"""Teste de zoom do st (atalho interno, sem pty/ash):
  1. sobe o desktop (xstart), despeja o fb #1 (fonte normal)
  2. envia Ctrl+Shift+PageUp (TERMMOD+Prior -> zoom +1 no st)
  3. despeja o fb #2 (fonte maior?)
Se o zoom funcionar, o st RECEBE e processa KeyPress (o caminho X do
teclado ate o cliente esta ok) e o problema do "echo hi" nao aparecer
esta no ash/pty — nao no X nem no foco. Se nao funcionar, o st nao esta
recebendo as teclas (foco/XIM).
Uso: python3 tests/dbg-zoom.py [--seconds N] [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-zoom.sock"
LOG = "build/serial-zoom.log"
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

def dump_fb(q, fb_addr, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb_addr, "size": W * H * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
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
    im.save(path + ".png")
    return c

def white_in_window(c, raw):
    # pixels brancos (texto) dentro da janela do st (x 5..489, y 23..315)
    n = 0
    for y in range(23, 315):
        for x in range(5, 489):
            o = (y * W + x) * 4
            if raw[o] > 200 and raw[o + 1] > 200 and raw[o + 2] > 200:
                n += 1
    return n

def main():
    seconds = 120
    out = "prints/openbox/2026-12-04-desktop-zoom"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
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
    for _ in range(300):
        try:
            log = open(LOG, "rb").read()
            if b"ovsb# " in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(0.2)
    time.sleep(1.0)
    for ch in "xstart\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    t0 = time.time()
    ok = False
    while time.time() - t0 < seconds:
        try:
            log = open(LOG, "rb").read()
            if b"desktop iniciado" in log:
                ok = True
                break
        except FileNotFoundError:
            pass
        time.sleep(1.0)
    print("desktop iniciado:", ok)
    time.sleep(5)
    c1 = dump_fb(q, fb, out + "-1-normal")
    raw1 = open(out + "-1-normal.bin", "rb").read()
    print("fb1 brancos na janela:", white_in_window(c1, raw1))
    # Ctrl+Shift+PageUp = zoom +1 no st (TERMMOD+Prior)
    q.cmd({"execute": "send-key", "arguments": {"keys": [
        {"type": "qcode", "data": "ctrl"},
        {"type": "qcode", "data": "shift"},
        {"type": "qcode", "data": "pgup"},
    ]}})
    time.sleep(3)
    c2 = dump_fb(q, fb, out + "-2-zoom")
    raw2 = open(out + "-2-zoom.bin", "rb").read()
    print("fb2 brancos na janela:", white_in_window(c2, raw2))
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("--- serial (ultimas 6) ---")
    print("\n".join(log.splitlines()[-6:]))

if __name__ == "__main__":
    main()
