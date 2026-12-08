#!/usr/bin/env python3
"""Experimento focado: com o X no ar (greeter morto — item 23), move o
mouse e ve se o cursor do X acompanha. Uso:
  python3 tests/dbg-virtio-mouseprobe.py --xres 1920 --yres 1080 --out build/mprobe-1920
Imprime a posicao do cursor (cluster de pixels brancos fora do stipple)
antes e depois do movimento.
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-mprobe.sock"
LOG = "build/serial-mprobe.log"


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


def wait_log(needle, timeout):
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


def dump_fb(q, fb, w, h, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": w * h * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
    im = Image.new("RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            o = (y * w + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(path + ".png")
    return im


def find_cursor(im):
    # O fundo do X e stipple (25% branco em grade regular); o cursor e
    # um cluster de brancos FORA da grade. Acha brancos que nao estao
    # na grade (x+y)%2==0 com passo 2... o stipple do X e 2x2 (1 branco
    # em 4): brancos em (x%2==0 e y%2==0). O cursor tem brancos fora.
    w, h = im.size
    px = im.load()
    xs, ys = [], []
    for y in range(h):
        for x in range(w):
            if px[x, y] == (255, 255, 255) and not (x % 2 == 0 and y % 2 == 0):
                xs.append(x)
                ys.append(y)
    if not xs:
        return None
    return (min(xs), min(ys), max(xs), max(ys), len(xs))


def main():
    xres = yres = None
    out = "build/mprobe"
    for i, a in enumerate(sys.argv):
        if a == "--xres":
            xres = int(sys.argv[i + 1])
        if a == "--yres":
            yres = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
    fb = nm_addrs()["SCANOUT_PIXELS"]
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-device", f"virtio-gpu-pci,xres={xres},yres={yres}",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    try:
        print("X no ar:", wait_log(b"XSTART: X no ar", 300), flush=True)
        # Espera o X terminar de subir (o greeter morre em seguida) + 10 s.
        wait_log(b"xdm error", 120)
        time.sleep(10)
        im0 = dump_fb(q, fb, xres, yres, out + "-before")
        print("cursor antes:", find_cursor(im0), flush=True)
        # 1) relativo (PS/2, como o SDL com grab): +4000 p/ a direita.
        for _ in range(8):
            r = q.cmd({"execute": "input-send-event", "arguments": {"events": [{"type": "rel", "data": {"axis": "x", "value": 500}}]}})
            if "error" in r:
                print("input-send-event ERRO:", r, flush=True)
            time.sleep(0.3)
        time.sleep(3)
        im1 = dump_fb(q, fb, xres, yres, out + "-after-rel")
        print("cursor apos rel +4000:", find_cursor(im1), flush=True)
        # 2) absoluto (HMP mouse_move, 0..32767 -> display): canto direito.
        r = q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_move 30000 16000"}})
        print("mouse_move:", r, flush=True)
        time.sleep(3)
        im2 = dump_fb(q, fb, xres, yres, out + "-after-abs")
        print("cursor apos mouse_move 30000,16000:", find_cursor(im2), flush=True)
    finally:
        try:
            q.cmd({"execute": "quit"})
        except Exception:
            pass
        try:
            p.wait(timeout=30)
        except Exception:
            p.kill()
    return 0


if __name__ == "__main__":
    sys.exit(main())
