#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
"""Validacao do fvwm3 estilo Toca: desktop, arvore de janelas (xinfo),
RAM (awk em /proc/*/stat), menu (Alt+F1), console (Alt+F2) e dialogo
de desligar (Ctrl+Alt+Del), com print em cada passo. Uso:
  python3 tests/dbg-fvwm3.py [--seconds N] [--out prefix]
"""
import importlib.util
import json, os, re, socket, subprocess, sys, time
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-fvwm3.sock"
LOG = "build/serial-fvwm3.log"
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

def shot(q, out):
    q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.png"}})
    time.sleep(1)

def keys(q, *qcodes):
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": k} for k in qcodes]}})
    time.sleep(1.5)

def mouse_move(q, x, y):
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_move %d %d" % (x, y)}})
    time.sleep(1.5)

def main():
    seconds = 300
    out = "build/fvwm3"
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
    base.set_serial_log(os.path.abspath(LOG))
    # QEMU restaurado em ~/workspace/qemu-x86/ (o do apt some no
    # reinicio da VM — ver AGENTS.md). Precisa de -L p/ o data dir
    # (BIOS) e de QEMU_MODULE_DIR + LD_LIBRARY_PATH no ambiente.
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
    print("desktop iniciado:", ok)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        return
    time.sleep(5)
    base.wait_desktop_ready(q)

    # 1. desktop como esta
    shot(q, out + "-a-desktop")
    # 1b. abre um terminal (Ctrl+Alt+T) e poe o mouse em cima dele
    # (SloppyFocus: o foco segue o ponteiro) — testa se o st abre e
    # da um terminal p/ os comandos seguintes.
    keys(q, "ctrl", "alt", "t")
    time.sleep(3)
    mouse_move(q, 300, 150)
    shot(q, out + "-a2-terminal")
    # 2. arvore de janelas (onde estao Panel/Dock/IconMan/Pager/TocaClock?)
    base.type_cmd(q, "xinfo\n")
    time.sleep(4)
    shot(q, out + "-b-xinfo")
    # 3. RAM por processo (rss em paginas de 4 KiB)
    base.type_cmd(q, "awk '{print $1, $2, $24}' /proc/[0-9]*/stat\n")
    time.sleep(4)
    shot(q, out + "-c-ram")
    # 4. menu do Pytin (Alt+F1)
    keys(q, "alt", "f1")
    time.sleep(3)
    shot(q, out + "-d-menu")
    keys(q, "esc")
    # 5. console Executar (Alt+F2); sai com Ctrl+D (EOF) — "quit"
    # mataria o fvwm (builtin). Ver FvwmConsole.adoc, secao EXITING.
    keys(q, "alt", "f2")
    time.sleep(3)
    shot(q, out + "-e-console")
    keys(q, "ctrl", "d")
    # 6. dialogo de desligar (Ctrl+Alt+Del)
    keys(q, "ctrl", "alt", "delete")
    time.sleep(3)
    shot(q, out + "-f-atelogo")
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (ultimas 15) ---")
    print("\n".join(log.splitlines()[-15:]))

if __name__ == "__main__":
    main()
