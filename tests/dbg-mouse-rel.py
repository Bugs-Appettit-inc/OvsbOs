#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: repro 2 do bug do mouse (resolvido)
"""Repro 2 do bug do mouse: usa QMP input-send-event REL (movimento relativo,
igual ao que o SDL com grab manda no PC do Mateus) em vez de mouse_move
absoluto, p/ ver se o cursor acompanha. Tambem testa click (botao).
  1. boot sem digitar; dump base
  2. rel (+150, 0) x4 (direita); dump
  3. rel (0, +100) x2 (baixo); dump
  4. rel (-150, 0) x4 (esquerda, volta); dump
  5. click esquerdo no centro do st (rel ate la + btn); digita "echo hi"; dump
Uso: python3 tests/dbg-mouse-rel.py [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-mouserel.sock"
LOG = "build/serial-mouserel.log"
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
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(path + ".png")
    return raw

def rel(q, dx, dy):
    evs = []
    if dx:
        evs.append({"type": "rel", "data": {"axis": "x", "value": dx}})
    if dy:
        evs.append({"type": "rel", "data": {"axis": "y", "value": dy}})
    r = q.cmd({"execute": "input-send-event", "arguments": {"events": evs}})
    if "error" in r:
        print("input-send-event ERRO:", r, flush=True)
    return r

def wait_log(needle, timeout=240):
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            log = open(LOG, "rb").read()
            if needle in log:
                return True
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    return False

def main():
    out = "prints/openbox/2026-12-05-mouse-rel"
    for i, a in enumerate(sys.argv):
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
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
    print("desktop iniciado sozinho:", wait_log(b"desktop iniciado", 240), flush=True)
    time.sleep(5)
    dump_fb(q, fb, out + "-1-base")
    print("base ok", flush=True)
    for _ in range(4):
        rel(q, 150, 0)
        time.sleep(0.5)
    time.sleep(2)
    dump_fb(q, fb, out + "-2-right600")
    print("apos +600x ok", flush=True)
    for _ in range(2):
        rel(q, 0, 100)
        time.sleep(0.5)
    time.sleep(2)
    dump_fb(q, fb, out + "-3-down200")
    print("apos +200y ok", flush=True)
    for _ in range(4):
        rel(q, -150, 0)
        time.sleep(0.5)
    time.sleep(2)
    dump_fb(q, fb, out + "-4-left600")
    print("apos -600x ok", flush=True)
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))

if __name__ == "__main__":
    main()
