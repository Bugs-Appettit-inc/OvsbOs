#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: diagnostico do flush do virtio-gpu (resolvido)
"""Diagnostico do flush (ISO com log [VG] flush# / tick 1M):
  Fase A: 60 s parado apos o desktop -> screendump A + pmemsave A
  Fase B: rajada de entrada (teclas + mouse) -> 20 s -> screendump B
  Compara: flushes aconteceram? (linhas [VG] flush# / tick 1M / skip)
  O screendump muda entre A e B?
Uso: python3 tests/dbg-flush-diag.py [--out prefix]
"""
import json, os, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-flush.sock"
LOG = "build/serial-flush.log"
W, H = 1280, 800

def nm_addrs():
    out = subprocess.run(["nm", "build/kernel.elf"], capture_output=True, text=True).stdout
    import re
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

def is_test_pattern(path):
    im = Image.open(path).convert("RGB")
    px = im.load()
    white = sum(1 for x in range(480, 800, 7) for y in range(360, 440, 7)
                if px[x, y] == (255, 255, 255))
    total = ((800 - 480) // 7) * ((440 - 360) // 7)
    return white > total * 0.9

def shot(q, fb, out, tag):
    dump_fb(q, fb, out + "-" + tag + "-pmem")
    q.cmd({"execute": "screendump", "arguments": {"filename": out + "-" + tag + "-screen.ppm"}})
    Image.open(out + "-" + tag + "-screen.ppm").convert("RGB").save(out + "-" + tag + "-screen.png")
    print(tag, "pmem=padrao?", is_test_pattern(out + "-" + tag + "-pmem.png"),
          "screen=padrao?", is_test_pattern(out + "-" + tag + "-screen.png"), flush=True)

def log_counts():
    log = open(LOG, "rb").read().decode(errors="replace")
    return {
        "flush#": log.count("[VG] flush#"),
        "flush_count=": log.count("flush count="),
        "skip": log.count("flush skip"),
        "tick1M": log.count("tick 1M syscalls"),
        "FLUSH_fail": log.count("[VG] FLUSH"),
        "vq_timeout": log.count("vq_wait timeout"),
        "EXC": log.count("EXC"),
    }

def wait_log(needle, timeout=300):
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

def type_str(q, s):
    for ch in s:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch == " ":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "spc"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)

def rel(q, dx, dy):
    evs = []
    if dx:
        evs.append({"type": "rel", "data": {"axis": "x", "value": dx}})
    if dy:
        evs.append({"type": "rel", "data": {"axis": "y", "value": dy}})
    q.cmd({"execute": "input-send-event", "arguments": {"events": evs}})

def main():
    out = "prints/openbox/2026-12-05-flush"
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
    print("desktop iniciado sozinho:", wait_log(b"desktop iniciado", 300), flush=True)
    print("contadores no boot:", log_counts(), flush=True)
    print("== Fase A: 60 s parado ==", flush=True)
    time.sleep(60)
    shot(q, fb, out, "A-idle60")
    print("contadores apos 60 s parado:", log_counts(), flush=True)
    print("== Fase B: rajada de entrada ==", flush=True)
    for _ in range(4):
        rel(q, 150, 0); time.sleep(0.3)
    for _ in range(2):
        rel(q, 0, 100); time.sleep(0.3)
    type_str(q, "echo hi\n")
    time.sleep(20)
    shot(q, fb, out, "B-input")
    print("contadores apos entrada:", log_counts(), flush=True)
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- linhas [VG] flush/tick (ultimas 20) ---")
    vg = [l for l in log.splitlines() if "[VG] flush" in l or "tick 1M" in l or "flush skip" in l]
    print("\n".join(vg[-20:]))
    print("--- serial (ultimas 8) ---")
    print("\n".join(log.splitlines()[-8:]))
    q.cmd({"execute": "quit"})
    p.wait()

if __name__ == "__main__":
    main()
