#!/usr/bin/env python3
"""acab6 — boot unico de fechamento (ordem 10:43): congelar o escopo.
ISO 13:53 (galaxia + joaninha + botoes redondos + linha do Sobre
corrigida). Nao clica em nada nem testa item nenhum: so boota,
loga, espera o desktop e fica fotografando ate a dock azul e o
painel aparecerem (deteccao por pixels), no max 20 min. O print
final e build/fvwm3-acab6-final-screen.png.
Uso: python3 tests/dbg-fvwm3-acab6.py [--poll-seconds N]
QMP e log serial proprios: /tmp/qmp-fvwm3-acab6.sock,
build/serial-fvwm3-acab6.log.
"""
import importlib.util
import json, os, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-fvwm3-acab6.sock"
LOG = "build/serial-fvwm3-acab6.log"
OUT = "build/fvwm3-acab6-final-screen.png"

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

def shot(q, out):
    r = q.cmd({"execute": "screendump", "arguments": {"filename": out}})
    if "error" in r:
        print("SCREENDUMP FALHOU %s: %s" % (out, r["error"]))
    time.sleep(1)

def is_blue(px):
    r, g, b = px
    return b > 150 and g > 80 and r < 140 and b > r + 50

def detect(path):
    """Devolve (dock_ok, panel_ok, detalhe). Amostra a faixa azul
    da dock na margem esquerda (x=7, sem icones) e os botoes do
    painel (tarefa do terminal + pager 1, ambos azuis quando o
    desktop esta no ar)."""
    from PIL import Image
    im = Image.open(path).convert("RGB")
    w, h = im.size
    if (w, h) != (1280, 800):
        print("shot com tamanho inesperado:", (w, h))
    dock_pts = [(7, 100), (7, 200), (7, 300), (7, 400), (7, 500), (7, 650)]
    dock_hits = sum(1 for x, y in dock_pts if is_blue(im.getpixel((x, y))))
    dock_ok = dock_hits >= 4
    task_pts = [(200, 780), (230, 780), (260, 780), (290, 780), (320, 780)]
    task_hits = sum(1 for x, y in task_pts if is_blue(im.getpixel((x, y))))
    pager1 = is_blue(im.getpixel((1020, 780)))
    panel_ok = task_hits >= 3 or pager1
    det = ("dock %d/6 azuis %s | tarefa %d/5 azuis | pager1 %s | "
           "px(7,200)=%s px(250,780)=%s px(1020,780)=%s"
           % (dock_hits, [im.getpixel(p) for p in dock_pts[:2]],
              task_hits, pager1,
              im.getpixel((7, 200)), im.getpixel((250, 780)),
              im.getpixel((1020, 780))))
    return dock_ok, panel_ok, det

def main():
    poll_seconds = 1200
    for i, a in enumerate(sys.argv):
        if a == "--poll-seconds":
            poll_seconds = int(sys.argv[i + 1])
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    base.set_serial_log(os.path.abspath(LOG))
    qemu_data = os.path.join(os.path.expanduser("~"), "workspace", "qemu-x86", "usr", "share", "qemu")
    cmd = [
        "qemu-system-x86_64", "-L", qemu_data, "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    base.login_greeter(q, seconds=900)
    t0 = time.time()
    ok = False
    while time.time() - t0 < 900:
        try:
            log = open(LOG, "rb").read()
            if b"desktop iniciado" in log:
                ok = True
                break
        except FileNotFoundError:
            pass
        time.sleep(1.0)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        return
    time.sleep(5)
    base.wait_desktop_ready(q)
    # Poll: fotografia a cada 60 s ate dock+panel aparecerem.
    t1 = time.time()
    n = 0
    found = False
    while time.time() - t1 < poll_seconds:
        n += 1
        poll = "build/fvwm3-acab6-poll-%02d-screen.png" % n
        shot(q, poll)
        try:
            dock_ok, panel_ok, det = detect(poll)
        except Exception as e:
            print("poll %d: detect falhou: %s" % (n, e), flush=True)
            dock_ok, panel_ok, det = False, False, "?"
        print("poll %d (+%ds): dock=%s panel=%s | %s"
              % (n, int(time.time() - t1), dock_ok, panel_ok, det), flush=True)
        if dock_ok and panel_ok:
            found = True
            break
        time.sleep(60)
    shot(q, OUT)
    print("dock+panel detectados:", found, "polls:", n, flush=True)
    print("print final:", os.path.abspath(OUT), flush=True)
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (ultimas 15) ---")
    print("\n".join(log.splitlines()[-15:]))
    print("--- sinais ---")
    print("NOTIFYD:", [l for l in log.splitlines() if "NOTIFYD: popup" in l])
    print("Message not understood:", log.count("Message not understood"))
    print("segfault:", log.lower().count("segfault"))
    print("FvwmIconMan:", [l for l in log.splitlines() if "FvwmIconMan" in l][:5])

if __name__ == "__main__":
    main()
