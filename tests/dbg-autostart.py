#!/usr/bin/env python3
"""Valida o boot direto p/ o desktop (autostart) com o comando do Mateus:
  qemu-system-x86_64 -cdrom build/ovsbos-orra.iso -m 1024 -vga virtio
  1. boot SEM digitar nada: espera "desktop iniciado" no serial
     (o xstart e automatico agora) e despeja o fb #1 (desktop?)
  2. digita "echo hi" SEM clicar, despeja o fb #2 (texto no st?)
Uso: python3 tests/dbg-autostart.py [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-autostart.sock"
LOG = "build/serial-autostart.log"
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
    out = "prints/openbox/2026-12-05-autostart"
    for i, a in enumerate(sys.argv):
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb))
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
    # NADA digitado: o desktop tem que subir sozinho.
    print("desktop iniciado sozinho:", wait_log(b"desktop iniciado", 180))
    time.sleep(5)
    c1 = dump_fb(q, fb, out + "-1-desktop")
    print("fb1 cores:", c1.most_common(4), "pretos:", c1.get((0, 0, 0), 0))
    # Digita no st SEM clicar.
    type_str(q, "echo hi\n")
    time.sleep(5)
    c2 = dump_fb(q, fb, out + "-2-typed")
    print("fb2 cores:", c2.most_common(4), "pretos:", c2.get((0, 0, 0), 0))
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("shell recebeu teclas apos desktop (unknown command)?",
          "unknown command" in log.split("desktop iniciado")[-1])
    print("--- serial (ultimas 8) ---")
    print("\n".join(log.splitlines()[-8:]))

if __name__ == "__main__":
    main()
