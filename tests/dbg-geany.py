#!/usr/bin/env python3
"""Validacao do Geany no OVSB (Fase 10, editor de texto):
- abre pelo dock ("Editor de texto", celula 110x92 em (85,244))
- janela do Geany aparece com /tmp/notas.txt
- digita texto, salva com Ctrl+S
- prova o save: abre o Terminal do dock e faz `cat /tmp/notas.txt`
Uso: python3 tests/dbg-geany.py [--seconds N] [--out prefix]
QMP e log serial proprios: /tmp/qmp-geany.sock, build/serial-geany.log.
Molde: tests/dbg-fvwm3-acab4.py (mouse relativo em passos de 3 px,
send-key, screendump). Display none (sem Xvfb, sem colisao com os
outros harnesses).
"""
import importlib.util
import json, os, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-geany.sock"
LOG = "build/serial-geany.log"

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
    r = q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.png"}})
    if "error" in r:
        print("SCREENDUMP FALHOU %s: %s" % (out, r["error"]))
    time.sleep(1)

def _move(q, dx, dy):
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_move %d %d" % (dx, dy)}})
    time.sleep(0.03)

def mouse_abs(q, x, y):
    for _ in range(40):
        _move(q, -50, -50)
    cx, cy = 0, 0
    while cx != x or cy != y:
        dx = max(-3, min(3, x - cx))
        dy = max(-3, min(3, y - cy))
        _move(q, dx, dy)
        cx += dx
        cy += dy

def click(q, x, y):
    mouse_abs(q, x, y)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.3)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(0.5)

def keys(q, *qcodes):
    q.cmd({"execute": "send-key", "arguments": [{"type": "qcode", "data": k} for k in qcodes]})
    time.sleep(1.5)

def esc(q):
    keys(q, "esc")
    time.sleep(1)

def main():
    seconds = 900
    out = "build/geany"
    iso = "build/ovsbos-orra.iso"
    boot_only = False
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
        if a == "--iso":
            iso = sys.argv[i + 1]
        if a == "--boot-only":
            boot_only = True
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    base.set_serial_log(os.path.abspath(LOG))
    qemu_data = os.path.join(os.path.expanduser("~"), "workspace", "qemu-x86", "usr", "share", "qemu")
    cmd = [
        "qemu-system-x86_64", "-L", qemu_data, "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", iso, "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    base.login_greeter(q)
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
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        return
    time.sleep(5)
    base.wait_desktop_ready(q)
    # 0. desktop vazio.
    shot(q, out + "-0-desktop")
    if boot_only:
        print("BOOT-ONLY: desktop no ar, encerrando", flush=True)
        q.cmd({"execute": "quit"})
        p.wait()
        log = open(LOG, "rb").read().decode(errors="replace")
        print("--- serial (ultimas 10) ---")
        print("\n".join(log.splitlines()[-10:]))
        print("segfault:", log.lower().count("segfault"))
        return
    # 1. dock "Editor de texto" (85,244) -> Geany abre com /tmp/notas.txt.
    #    Binario de 39 MB + GTK sob TCG: espera longa antes do print.
    click(q, 85, 244)
    time.sleep(30)
    shot(q, out + "-1-open")
    time.sleep(20)
    shot(q, out + "-1b-open")
    # 2. foca a area do editor e digita duas linhas.
    click(q, 640, 400)
    time.sleep(1)
    base.type_cmd(q, "geany no orra\nsegunda linha de teste")
    time.sleep(2)
    shot(q, out + "-2-typed")
    # 3. salva com Ctrl+S.
    keys(q, "ctrl", "s")
    time.sleep(3)
    shot(q, out + "-3-saved")
    # 4. prova o save: Terminal do dock (85,152) + cat /tmp/notas.txt.
    click(q, 85, 152)
    time.sleep(5)
    base.type_cmd(q, "cat /tmp/notas.txt\n")
    time.sleep(2)
    shot(q, out + "-4-cat")
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (ultimas 20) ---")
    print("\n".join(log.splitlines()[-20:]))
    print("--- sinais ---")
    print("geany:", [l for l in log.splitlines() if "geany" in l.lower()][:10])
    print("segfault:", log.lower().count("segfault"))
    print("FATAL/Abort:", [l for l in log.splitlines() if "FATAL" in l or "Abort" in l][:10])

if __name__ == "__main__":
    main()
