#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: repro do bug de render no PC (resolvido)
"""Reproducao do bug de renderizacao no PC: o QEMU mostra o padrao de
teste da Fase 4, mas o X esta no ar (xevtest funcionava).

Captura, no MESMO instante apos o boot:
  - pmemsave do fb (o que o X escreveu na memoria) e
  - screendump do QMP (o que o QEMU exibe na janela).
Se pmemsave = desktop e screendump = padrao de teste -> o caminho de
apresentacao (TRANSFER+FLUSH) esta quebrado, nao o X.
Tambem despeja do serial: falhas [VG], vq_wait timeout, EXC.
Uso: python3 tests/dbg-render-repro.py [--out prefix]
"""
import json, os, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-render.sock"
LOG = "build/serial-render.log"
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
    return raw

def is_test_pattern(path):
    """O padrao da Fase 4 tem o retangulo branco central (x 480..800,
    y 360..440 todo branco) e barras coloridas no topo. Retorna True
    se o dump for o padrao (desktop ausente)."""
    im = Image.open(path).convert("RGB")
    px = im.load()
    white = sum(1 for x in range(480, 800, 7) for y in range(360, 440, 7)
                if px[x, y] == (255, 255, 255))
    total = ((800 - 480) // 7) * ((440 - 360) // 7)
    return white > total * 0.9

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

def main():
    out = "prints/openbox/2026-12-05-render"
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
    time.sleep(10)
    raw = dump_fb(q, fb, out + "-pmem")
    print("pmemsave = padrao de teste?", is_test_pattern(out + "-pmem.png"), flush=True)
    r = q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.ppm"}})
    print("screendump:", r, flush=True)
    if os.path.exists(out + "-screen.ppm"):
        Image.open(out + "-screen.ppm").convert("RGB").save(out + "-screen.png")
        print("screendump = padrao de teste?", is_test_pattern(out + "-screen.png"), flush=True)
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    for needle in ["[VG] FLUSH", "[VG] vq_wait timeout", "vq_wait timeout",
                   "TRANSFER", "CURSOR", "[VG] init OK", "Pclose"]:
        hits = [l for l in log.splitlines() if needle in l]
        print(f"{needle!r}: {len(hits)} ocorrencias; ultimas: {hits[-3:]}")
    q.cmd({"execute": "quit"})
    p.wait()
    print("--- serial (ultimas 15) ---")
    print("\n".join(log.splitlines()[-15:]))

if __name__ == "__main__":
    main()
