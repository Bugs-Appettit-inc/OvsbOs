#!/usr/bin/env python3
# SUITE: extra
# SUITE-NOTE: veredito visual (diffs de fb p/ mouse + digitação)
"""Valida os fixes de 2026-12-05 (ovsb# por cima do desktop + mouse):
  1. boot sem digitar: desktop sobe sozinho
  2. shell estacionado: NENHUM "ovsb# " no serial apos "desktop iniciado"
     (antes havia 1: o shell imprimia o prompt no fb por cima do X)
  3. mouse relativo (input-send-event, igual ao SDL com grab no PC):
     +600x, +200y, -600x, -200y (volta ao centro do st) — o cursor
     (I-beam/seta) tem que acompanhar; prova via diff dos dumps
  4. digita "echo hi" no st (foco volta p/ o st) e confere o texto
Uso: python3 tests/dbg-validate-fixes.py [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-validate.sock"
LOG = "build/serial-validate.log"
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

def cursor_bbox(raw):
    """Localiza o cursor (pixels brancos isolados fora de texto): retorna
    o bbox do maior aglomerado de pixels quase-brancos fora da barra
    de tarefas (y<740) e fora do texto do st (usa diff externo)."""
    return None

def diff_bbox(a, b):
    import numpy as np
    d = np.abs(a.astype(int) - b.astype(int)).sum(axis=2) > 30
    ys, xs = np.where(d)
    if len(xs) == 0:
        return (0, None)
    return (int(d.sum()), (int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max())))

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

def type_str(q, s):
    for ch in s:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch == " ":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "spc"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)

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
    out = "prints/openbox/2026-12-05-fix-val"
    for i, a in enumerate(sys.argv):
        if a == "--out":
            out = sys.argv[i + 1]
    import numpy as np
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
    # 2. shell estacionado?
    log = open(LOG, "rb").read()
    after = log.split(b"desktop iniciado")[-1]
    print("ovsb# no serial apos desktop iniciado:", after.count(b"ovsb# "), "(esperado 0)", flush=True)
    # 3. mouse relativo: direita 600, baixo 200, esquerda 600, cima 200
    for _ in range(4):
        rel(q, 150, 0); time.sleep(0.4)
    time.sleep(2)
    raw2 = dump_fb(q, fb, out + "-2-right")
    print("move +600x diff:", diff_bbox(np.array(Image.open(out + "-1-base.png")), np.array(Image.open(out + "-2-right.png"))), flush=True)
    for _ in range(2):
        rel(q, 0, 100); time.sleep(0.4)
    time.sleep(2)
    raw3 = dump_fb(q, fb, out + "-3-down")
    print("move +200y diff:", diff_bbox(np.array(Image.open(out + "-2-right.png")), np.array(Image.open(out + "-3-down.png"))), flush=True)
    for _ in range(4):
        rel(q, -150, 0); time.sleep(0.4)
    time.sleep(2)
    raw4 = dump_fb(q, fb, out + "-4-left")
    print("move -600x diff:", diff_bbox(np.array(Image.open(out + "-3-down.png")), np.array(Image.open(out + "-4-left.png"))), flush=True)
    for _ in range(2):
        rel(q, 0, -100); time.sleep(0.4)
    time.sleep(2)
    raw5 = dump_fb(q, fb, out + "-5-back")
    print("move -200y diff:", diff_bbox(np.array(Image.open(out + "-4-left.png")), np.array(Image.open(out + "-5-back.png"))), flush=True)
    # 4. digita no st (ponteiro de volta no centro do st)
    type_str(q, "echo hi\n")
    time.sleep(5)
    raw6 = dump_fb(q, fb, out + "-6-typed")
    print("typed diff:", diff_bbox(np.array(Image.open(out + "-5-back.png")), np.array(Image.open(out + "-6-typed.png"))), flush=True)
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("ovsb# total no serial:", log.count("ovsb# "))
    print("mouse PS/2:", [l for l in log.splitlines() if "mouse PS/2" in l])
    print("--- serial (ultimas 6) ---")
    print("\n".join(log.splitlines()[-6:]))

if __name__ == "__main__":
    main()
