#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
# SUITE-NOTE: veredito visual (iconifica/restaura no fb)
"""Testa o clique na barra de tarefas (FvwmIconMan):
  1. sobe o desktop, despeja o fb #0 (base: st visivel)
  2. move o mouse p/ a barra (em baixo, y~785) e clica:
     IconManClick deve ICONIFICAR o st -> fb #1 (st some)
  3. clica de novo na barra: de-iconifica -> fb #2 (st volta)
  4. confere o serial: 0 EXC, sem "Bad action".
Uso: python3 tests/dbg-iconman-click.py [--seconds N] [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-iconman-click.sock"
LOG = "build/serial-iconman-click.log"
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

def main():
    seconds = 120
    out = "prints/openbox/2026-12-05-desktop-iconman-click"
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
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Item 23: o xstart e servico do init agora (nao ha mais shell
    # "ovsb# " no boot) e o desktop para no greeter — loga como
    # root (o widget comeca no campo de nome) e espera o desktop.
    for _ in range(300):
        try:
            log = open(LOG, "rb").read()
            if b"XDM: greeter no ar" in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(0.2)
    time.sleep(1.0)
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "up"}]}})
    time.sleep(0.5)
    for ch in "orra\n":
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
    c0 = dump_fb(q, fb, out + "-0-base")
    print("fb0 pretos:", c0.get((0, 0, 0), 0))
    # O xfocus deixa o ponteiro em (247,169). A barra ocupa y=770..800 em
    # toda a largura. mouse_move do QMP e RELATIVO (mickeys, com
    # aceleracao ~2x do X): descer bastante garante cair na barra
    # (y trava em 799). x fica em 247 (dentro da barra, largura total).
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_move 0 450"}})
    time.sleep(1)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.3)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(2)
    c1 = dump_fb(q, fb, out + "-1-clicked")
    print("fb1 pretos:", c1.get((0, 0, 0), 0))
    # clica de novo na barra (ponteiro ja esta nela): de-iconifica o st
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.3)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(2)
    c2 = dump_fb(q, fb, out + "-2-reclicked")
    print("fb2 pretos:", c2.get((0, 0, 0), 0))
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("Bad action no log:", "Bad action" in log)
    print("Unknown function no log:", "Unknown function" in log)
    print("--- serial (ultimas 6) ---")
    print("\n".join(log.splitlines()[-6:]))

if __name__ == "__main__":
    main()
