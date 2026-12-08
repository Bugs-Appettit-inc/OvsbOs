#!/usr/bin/env python3
# SUITE: extra
# SUITE-NOTE: variante de validacao de entrada no desktop
"""Roda xstart, espera o desktop subir, depois roda xinfo no shell
(arvore de janelas + WM check) e despeja o fb. Uso:
  python3 tests/dbg-xinfo-run.py [--seconds N] [--log F] [--out P]"""
import os, re, socket, subprocess, sys, time, json
from PIL import Image

QMP_SOCK = "/tmp/orra-qmp-xinfo.sock"
LOG = "build/serial-xinfo-run.log"
OUT = "prints/openbox/2026-12-04-xinfo"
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
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        for _ in range(100):
            try:
                self.s.connect(QMP_SOCK); break
            except FileNotFoundError:
                time.sleep(0.1)
        self.f = self.s.makefile("rw", buffering=1)
        self.f.readline()
    def cmd(self, c):
        self.f.write(json.dumps(c) + "\n")
        while True:
            r = json.loads(self.f.readline())
            if "return" in r or "error" in r:
                return r

def main():
    seconds = 30
    logfile = LOG
    out = OUT
    for i, a in enumerate(sys.argv):
        if a == "--seconds": seconds = int(sys.argv[i+1])
        if a == "--log": logfile = sys.argv[i+1]
        if a == "--out": out = sys.argv[i+1]
    try: os.unlink(QMP_SOCK)
    except FileNotFoundError: pass
    cmd = ["qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
           "-display", "none", "-serial", "file:" + logfile,
           "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
           "-qmp", "unix:" + QMP_SOCK + ",server,nowait"]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    for _ in range(300):
        try:
            if b"ovsb# " in open(logfile, "rb").read(): break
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
    # espera o desktop subir (st vivo)
    for _ in range(150):
        try:
            log = open(logfile, "rb").read()
            if b"desktop iniciado" in log: break
        except FileNotFoundError: pass
        time.sleep(0.2)
    time.sleep(8)
    type_keys("xinfo\n")
    time.sleep(seconds)
    # despeja o fb (SCANOUT_PIXELS via QMP pmemsave) + screendump
    fb = nm_addrs()["SCANOUT_PIXELS"]
    fbdump = out + "-fb.bin"
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": fbdump}})
    time.sleep(1)
    q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.png"}})
    q.cmd({"execute": "quit"})
    p.wait()
    raw = open(fbdump, "rb").read()
    im = Image.new("RGB", (W, H))
    px = im.load()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(out + "-fb.png")
    print("fb bytes:", len(raw))
    log = open(logfile, "rb").read().decode(errors="replace")
    print("--- xinfo ---")
    i = log.find("xinfo:")
    print(log[i:i+3000] if i >= 0 else "(sem saida xinfo)")
    print("--- tail ---")
    print("\n".join(log.splitlines()[-8:]))

if __name__ == "__main__":
    main()
