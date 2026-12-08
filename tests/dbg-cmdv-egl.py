#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
# SUITE-NOTE: variante do harness egl-test
"""egl-test com virgl (Fase 1 do roadmap): boota com virtio-gpu-gl-pci,
espera o desktop (autostart), digita `egl-test` no st (o ash roda
/bin/egl-test via PATH) e despeja o fb p/ ver o "egl-test OK" na janela
do st. O egl-test valida o DRM com o novo backing em frames fisicos
(pa_base) — se o mmap do BO estiver quebrado, ele falha.
Uso: python3 tests/dbg-egl-fb.py [--seconds N]
"""
import json, os, re, socket, subprocess, sys, time

os.chdir(os.environ.get("OVSB_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
QMP_SOCK = "/tmp/qmp-cmdv-egl.sock"
LOG = "build/serial-cmdv-egl.log"
OUT = "build/cmdv-egl"
W, H = 1280, 800

def nm_addrs():
    out = subprocess.run(["nm", "build/kernel.elf"], capture_output=True, text=True).stdout
    d = {}
    for line in out.splitlines():
        m = re.match(r"([0-9a-f]+) [a-zA-Z] .*virtio_gpu(\d+)(SCANOUT_PIXELS)$", line)
        if m:
            d[m.group(3)] = int(m.group(1), 16)
    return d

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
    seconds = 180
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb))
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    subprocess.run(["pkill", "-f", "Xvfb :98"], stderr=subprocess.DEVNULL)
    time.sleep(1)
    xvfb = subprocess.Popen(["Xvfb", ":98", "-screen", "0", "1280x800x24"],
                            stdout=open("/tmp/xvfb.log", "w"), stderr=subprocess.STDOUT)
    time.sleep(2)
    env = dict(os.environ, DISPLAY=":98")
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-display", "gtk,gl=on", "-device", "virtio-gpu-gl-pci",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Item 23: o desktop para no greeter — loga como root (o widget
    # comeca no campo de nome) antes de esperar o desktop.
    t0 = time.time()
    while time.time() - t0 < seconds:
        try:
            log = open(LOG, "rb").read()
            if b"XDM: greeter no ar" in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(1.0)
    time.sleep(1.0)
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "up"}]}})
    time.sleep(0.5)
    for ch in "orra\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.08)
    # espera o desktop subir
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
    keymap = {c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789\n"}
    # QMP qcodes: o hifen e "minus", a barra e "slash" e o espaco e
    # "spc" — passar "-", "/" ou " " como qcode faz o QEMU descartar
    # a tecla (o ash recebe "binegltest" e diz "not found").
    keymap["-"] = "minus"
    keymap["/"] = "slash"
    keymap[" "] = "spc"
    # 1) command -v egl-test: o que o ash acha do egl-test.
    for ch in "command -v egl-test\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": keymap[ch]}]}})
        time.sleep(0.08)
    time.sleep(10)
    # 2) egl-test via PATH.
    for ch in "egl-test\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": keymap[ch]}]}})
        time.sleep(0.08)
    time.sleep(25)
    # despeja o fb (SCANOUT_PIXELS) e o screendump
    fbdump = OUT + "-fb.bin"
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": fbdump}})
    q.cmd({"execute": "screendump", "arguments": {"filename": OUT + "-screen.png"}})
    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    from PIL import Image
    raw = open(fbdump, "rb").read()
    print("fb bytes:", len(raw))
    im = Image.new("RGB", (W, H))
    px = im.load()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(OUT + "-fb.png")
    print("fb salvo:", OUT + "-fb.png")
    log = open(LOG, "rb").read().decode("utf-8", "replace")
    print("EXC count:", log.count("EXC vec"))
    print("SEGFAULT count:", log.count("SEGFAULT"))

if __name__ == "__main__":
    main()
