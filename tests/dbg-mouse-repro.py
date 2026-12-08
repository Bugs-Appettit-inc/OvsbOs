#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: repro dos bugs do PC do Mateus (resolvido)
"""Repro dos 2 bugs do PC do Mateus (2026-12-05 19:47) com o comando exato dele:
  qemu-system-x86_64 -cdrom build/ovsbos-orra.iso -m 1024 -vga virtio
  1. boot sem digitar nada; dump fb base
  2. mouse_move p/ (900,600) [fora do st, no wallpaper]; dump fb
  3. mouse_move p/ (200,500) [dentro do st, baixo]; dump fb
  4. digita "echo hi" sem clicar; dump fb
Analisa: posicao do cursor (pixel branco do I-beam) e texto "ovsb#" no wallpaper.
Uso: python3 tests/dbg-mouse-repro.py [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-mouserepro.sock"
LOG = "build/serial-mouserepro.log"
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

def white_pixels(raw, x0=0, y0=0, x1=W, y1=H):
    """pixels quase-brancos (cursor I-beam / barra branca) numa regiao."""
    pts = []
    for y in range(y0, y1):
        for x in range(x0, x1):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            if r > 230 and g > 230 and b > 230:
                pts.append((x, y))
    return pts

def bbox(pts):
    if not pts:
        return None
    xs = [p[0] for p in pts]; ys = [p[1] for p in pts]
    return (min(xs), min(ys), max(xs), max(ys), len(pts))

def type_str(q, s):
    for ch in s:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch == " ":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "spc"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)

def wait_log(needle, timeout=180):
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
    out = "prints/openbox/2026-12-05-mouse-repro"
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
    raw1 = dump_fb(q, fb, out + "-1-base")
    print("base: brancos totais:", bbox(white_pixels(raw1)), flush=True)
    # move 1: (900,600) - wallpaper, longe do st
    mx, my = int(900 * 32767 / 1280), int(600 * 32767 / 800)
    print("mouse_move 900,600:", q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": f"mouse_move {mx} {my}"}}), flush=True)
    time.sleep(3)
    raw2 = dump_fb(q, fb, out + "-2-moved900")
    print("apos move 900,600: brancos:", bbox(white_pixels(raw2)), flush=True)
    # move 2: (200,500) - dentro do st, embaixo
    mx, my = int(200 * 32767 / 1280), int(500 * 32767 / 800)
    print("mouse_move 200,500:", q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": f"mouse_move {mx} {my}"}}), flush=True)
    time.sleep(3)
    raw3 = dump_fb(q, fb, out + "-3-moved200")
    print("apos move 200,500: brancos:", bbox(white_pixels(raw3)), flush=True)
    # digita no st (foco deve voltar p/ st? xfocus ja deu foco; o mouse esta em 200,500 dentro do st)
    type_str(q, "echo hi\n")
    time.sleep(5)
    raw4 = dump_fb(q, fb, out + "-4-typed")
    print("apos typed: brancos:", bbox(white_pixels(raw4)), flush=True)
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("--- serial (ultimas 10) ---")
    print("\n".join(log.splitlines()[-10:]))

if __name__ == "__main__":
    main()
