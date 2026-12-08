#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
# SUITE-NOTE: veredito visual (cursor no fb)
"""Desktop X11: roda `xstart`, espera o desktop subir e despeja o fb
(SCANOUT_PIXELS via QMP pmemsave) + screendump, p/ ver se o Openbox
e o st desenharam janelas. Uso:
  python3 tests/dbg-desktop.py [--seconds N] [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-desktop.sock"
LOG = "build/serial-desktop.log"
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

def main():
    seconds = 90
    out = "prints/openbox/2026-12-04-desktop-fvwm3cfg-mouse"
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
    keymap = {c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789 \n"}
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "up"}]}})
    time.sleep(0.5)
    for ch in "orra\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    # espera "desktop iniciado" (ou ate seconds)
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
    time.sleep(5)  # deixa openbox/st desenharem
    # move o mouse p/ cima da barra de titulo (100,50 px) — HMP usa 0..0x7fff
    mx, my = int(100 * 32767 / 1280), int(50 * 32767 / 800)
    r = q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": f"mouse_move {mx} {my}"}})
    print("mouse_move:", r)
    time.sleep(3)
    # digita no st (o X entrega o teclado a janela focada)
    for ch in "echo hi\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    time.sleep(5)
    # despeja o fb
    fbdump = out + "-fb.bin"
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": fbdump}})
    q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.png"}})
    q.cmd({"execute": "quit"})
    p.wait()
    # analisa o fb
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
    print("pretos:", c.get((0, 0, 0), 0))
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (ultimas 12) ---")
    print("\n".join(log.splitlines()[-12:]))

if __name__ == "__main__":
    main()
