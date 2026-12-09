#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: desktop iniciado: True
"""Desktop X11: roda `xstart`, espera o desktop subir e despeja o fb
(SCANOUT_PIXELS via QMP pmemsave) + screendump, p/ ver se o fvwm
e o st desenharam janelas. Uso:
  python3 tests/dbg-desktop.py [--seconds N] [--out prefix]

Item 23: o login usa o login_greeter do tests/dbg-init.py (espera o
greeter pintar + 3 tentativas + verify de 180 s) — a versao antiga
deste arquivo digitava "orra" como NOME DE USUARIO (a senha) 1 s
apos o marcador, sem esperar pintar, e o login nunca acontecia
("login ok no log: False", desktop nao subia). Depois do desktop,
espera a sessao ficar pronta (wait_desktop_ready) antes de digitar.
"""
import importlib.util
import json, os, re, socket, subprocess, sys, time
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-desktop.sock"
LOG = "build/serial-desktop.log"
# O scanout real e 640x400 (stride 640): o dump 1280x800 "dobra" a
# tela (duas metades com linhas intercaladas). Confirmado nos fb.bin
# do tmpfs e do net — o 640x400 decodifica limpo.
W, H = 640, 400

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
    out = "build/desktop"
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
    # O login_greeter do dbg-init le o serial pelo LOG dele
    # (build/serial-init.log) — aponta p/ o log DESTE harness.
    base.set_serial_log(os.path.abspath(LOG))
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
    # root pelo login_greeter compartilhado (espera pintar + retry)
    # e espera o desktop.
    base.login_greeter(q)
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
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        return
    time.sleep(5)  # deixa fvwm/st desenharem
    # A sessao so aceita teclas depois do xfocus (o marcador
    # XSESSION): sem isso o "echo hi" se perdia.
    base.wait_desktop_ready(q)
    # digita no st (o X entrega o teclado a janela focada)
    base.type_cmd(q, "echo hi\n")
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
