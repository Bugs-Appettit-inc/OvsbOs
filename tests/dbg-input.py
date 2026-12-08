#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: shell recebeu as teclas \(unknown command apos desktop\)\? True
"""Valida entrada no desktop ORRA passo a passo:
  1. sobe o desktop (xstart), despeja o fb #1 (janela visivel?)
  2. move o mouse p/ dentro da janela do st (200,100), despeja fb #2
     (cursor moveu? janela continua?)
  3. digita "echo hi" + Enter, despeja fb #3 (texto DENTRO da janela?)
  4. confere o serial: o shell NAO pode ter recebido as teclas
     ("unknown command" depois de "desktop iniciado").
Uso: python3 tests/dbg-input.py [--seconds N] [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-input.sock"
LOG = "build/serial-input.log"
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
    out = "prints/openbox/2026-12-04-desktop-input"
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
    c1 = dump_fb(q, fb, out + "-1-base")
    print("fb1 cores:", c1.most_common(4), "pretos:", c1.get((0, 0, 0), 0))
    # Clica na janela do st (o xfocus ja pos o ponteiro em (247,169),
    # dentro dela): o clique faz o fvwm dar o foco ao st (o foco estava
    # indo p/ a janela do proprio fvwm 0x20001a — o EnterNotify do warp
    # nao bastou). Sem o clique, as teclas vao p/ a janela do fvwm.
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.2)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(1)
    c2 = dump_fb(q, fb, out + "-2-mouse")
    print("fb2 cores:", c2.most_common(4), "pretos:", c2.get((0, 0, 0), 0))
    # digita no st (o qcode do espaco e "spc", nao " ")
    for ch in "echo hi\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch == " ":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "spc"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    time.sleep(5)
    c3 = dump_fb(q, fb, out + "-3-typed")
    print("fb3 cores:", c3.most_common(4), "pretos:", c3.get((0, 0, 0), 0))
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    after = log.split("desktop iniciado")[-1]
    print("EXC no log:", log.count("EXC"))
    print("shell recebeu as teclas (unknown command apos desktop)?", "unknown command" in after)
    print("--- serial (ultimas 8) ---")
    print("\n".join(log.splitlines()[-8:]))

if __name__ == "__main__":
    main()
