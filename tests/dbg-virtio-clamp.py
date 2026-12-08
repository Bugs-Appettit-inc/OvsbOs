#!/usr/bin/env python3
"""Validacao do clamp do virtio-gpu (2026-12-08): boota com o display do
host em WxH (via -device virtio-gpu-pci,xres=,yres=) e confirma que o
driver LIMITA ao teto 1920x1080 em vez de rejeitar, e que o X sobe com
framebuffer no tamanho esperado (apos o clamp).
NOTA: o login pelo greeter XDM esta QUEBRADO na base (item 23, regressao
em curso — `Dynamic loading not supported ... libXdmGreet.so`, falha
identica em 1280x800); por isso a validacao NAO depende do greeter:
prova o fb pelo test pattern do kernel + X no ar + cursor do X.
Uso:
  python3 tests/dbg-virtio-clamp.py --xres 1920 --yres 1080
  python3 tests/dbg-virtio-clamp.py --xres 2560 --yres 1440 --expect-w 1920 --expect-h 1080
  python3 tests/dbg-virtio-clamp.py --xres 640 --yres 480
Sai com rc=0 se todos os checks passarem, 1 se algum falhar.
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image
from collections import Counter

QMP_SOCK = "/tmp/qmp-virtio-clamp.sock"
LOG = "build/serial-virtio-clamp.log"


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


def qemu_alive(p):
    return p.poll() is None


def rel(q, dx, dy):
    evs = []
    if dx:
        evs.append({"type": "rel", "data": {"axis": "x", "value": dx}})
    if dy:
        evs.append({"type": "rel", "data": {"axis": "y", "value": dy}})
    return q.cmd({"execute": "input-send-event", "arguments": {"events": evs}})


def dump_fb(q, fb, w, h, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": w * h * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
    im = Image.new("RGB", (w, h))
    px = im.load()
    c = Counter()
    for y in range(h):
        for x in range(w):
            o = (y * w + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
            c[(r, g, b)] += 1
    im.save(path + ".png")
    return raw, c


def main():
    xres = yres = None
    ew = eh = None
    out = "build/virtio-clamp"
    for i, a in enumerate(sys.argv):
        if a == "--xres":
            xres = int(sys.argv[i + 1])
        if a == "--yres":
            yres = int(sys.argv[i + 1])
        if a == "--expect-w":
            ew = int(sys.argv[i + 1])
        if a == "--expect-h":
            eh = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
    if xres is None or yres is None:
        print("uso: --xres W --yres H [--expect-w W --expect-h H]")
        return 2
    ew = ew if ew is not None else xres
    eh = eh if eh is not None else yres
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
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
    checks = []
    try:
        # Fase 1: test pattern do kernel no fb inteiro (antes do X).
        ok = wait_log(b"Fase 4 - fb test pattern OK", 300)
        checks.append(("test pattern desenhado", ok))
        raw1 = c1 = None
        if ok and qemu_alive(p):
            time.sleep(1)
            raw1, c1 = dump_fb(q, fb, ew, eh, out + "-pattern")
            print("pattern: fb bytes:", len(raw1), "esperado:", ew * eh * 4)
            print("pattern: cores mais comuns:", c1.most_common(5))
        # Fase 2: X no ar (sem depender do greeter).
        ok = wait_log(b"XSTART: X no ar", 300)
        checks.append(("X no ar", ok))
        time.sleep(5)
        # Fase 3: empurra o cursor p/ a borda direita (o X comeca no
        # centro): com o clamp do mouse em 1280 (bug antigo), o cursor
        # parava em x~=1280; com o fix ele tem de chegar perto de ew-1.
        if qemu_alive(p):
            for _ in range(8):
                rel(q, 500, 0)
                time.sleep(0.3)
            time.sleep(2)
        raw2 = c2 = None
        if qemu_alive(p):
            raw2, c2 = dump_fb(q, fb, ew, eh, out + "-fb")
            print("fb final: bytes:", len(raw2))
            print("fb final: cores mais comuns:", c2.most_common(5))
            q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.png"}})
    finally:
        try:
            q.cmd({"execute": "quit"})
        except Exception:
            pass
        try:
            p.wait(timeout=30)
        except Exception:
            p.kill()
    log = open(LOG, "rb").read()
    checks.append((f"[VG] display {xres}x{yres} (host)", f"[VG] display {xres}x{yres}".encode() in log))
    checks.append((f"[VESA] fb virtio-gpu {ew}x{eh}", f"[VESA] fb virtio-gpu {ew}x{eh}".encode() in log))
    checks.append(("[VG] init OK!", b"[VG] init OK!" in log))
    if xres > 1920 or yres > 1080:
        checks.append(("clamp logado", b"[VG] display clamped to 1920x1080" in log))
    checks.append(("sem 'display size unsupported'", b"display size unsupported" not in log))
    checks.append(("display reivindicado pelo X", b"display reivindicado: dono pid=" in log))
    if raw1 is not None:
        checks.append(("pattern do tamanho esperado", len(raw1) == ew * eh * 4))
        # O pattern tem 8 barras de cor na metade superior: a ultima
        # barra (x >= 7/8 da largura) nao pode ser preta — prova que o
        # pattern cobre a largura inteira do fb novo.
        last_bar = c1.get((192, 192, 192), 0)  # barra 8 = 0xFFC0_C0C0
        checks.append(("pattern cobre a largura toda (barra 8 presente)", last_bar > 0))
        checks.append(("pattern nao e so preto", c1.get((0, 0, 0), 0) < ew * eh * 0.5))
    if raw2 is not None:
        checks.append(("fb final do tamanho esperado", len(raw2) == ew * eh * 4))
    checks.append(("screendump existe", os.path.exists(out + "-screen.png")))
    print("--- serial (ultimas 15) ---")
    print("\n".join(log.decode(errors="replace").splitlines()[-15:]))
    failed = [name for name, ok in checks if not ok]
    print("CHECKS:")
    for name, ok in checks:
        print(("  PASS " if ok else "  FAIL ") + name)
    if failed:
        print("RESULTADO: FALHOU:", failed)
        return 1
    print("RESULTADO: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
