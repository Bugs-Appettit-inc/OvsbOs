#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
"""Validacao do acabamento da Fase 10 (dock azul + painel semi-3D +
menu Kickoff + pager 1-4 + notificacao): desktop vazio, balao de
boas-vindas (Schedule 15 s), notificacao de teste via D-Bus, RAM,
xinfo, Kickoff (abre/fecha/reabre p/ validar o ToggleKickoff) e
paginador (Ctrl+F3 -> mesa 3, Ctrl+F1 -> mesa 1), com print em cada
passo. Uso:
  python3 tests/dbg-fvwm3-acab.py [--seconds N] [--out prefix]
Socket QMP e log serial proprios (nao colidem com o dbg-fvwm3.py nem
com a suite): /tmp/qmp-fvwm3-acab.sock, build/serial-fvwm3-acab.log.
"""
import importlib.util
import json, os, re, socket, subprocess, sys, time
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-fvwm3-acab.sock"
LOG = "build/serial-fvwm3-acab.log"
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
    r = q.cmd({"execute": "screendump", "arguments": {"filename": out + "-screen.png"}})
    if "error" in r:
        print("SCREENDUMP FALHOU %s: %s" % (out, r["error"]))
    time.sleep(1)

def click(q, x, y):
    mouse_move(q, x, y)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.3)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(0.5)

def count_fvwmbuttons(q, out):
    # Conta instancias do FvwmButtons (Dock + Panel = 2; cada Kickoff
    # aberto soma 1). Decide se o ToggleKickoff fecha ou empilha.
    click(q, 300, 150)
    base.type_cmd(q, "grep -h \"(FvwmButtons)\" /proc/[0-9]*/stat | wc -l\n")
    time.sleep(3)
    shot(q, out)

def keys(q, *qcodes):
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": k} for k in qcodes]}})
    time.sleep(1.5)

def mouse_move(q, x, y):
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_move %d %d" % (x, y)}})
    time.sleep(1.5)

def main():
    seconds = 600
    out = "build/fvwm3-acab"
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
    t_desktop = time.time()
    time.sleep(5)
    base.wait_desktop_ready(q)

    # 1. desktop vazio (dock azul, painel, IconMan sem janela = sem
    # botao proprio).
    shot(q, out + "-a-desktop")
    # 1b. balao de boas-vindas (Schedule 15 s apos o fvwm subir): o
    # disparo nao casa com o "desktop iniciado" (o balao pode abrir
    # antes do harness detectar o desktop), entao espera o log
    # "NOTIFYD: popup 1" e fotografa na hora (o balao dura ~8 s).
    saw = False
    for _ in range(80):
        try:
            if b"NOTIFYD: popup 1" in open(LOG, "rb").read():
                saw = True
                break
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    print("balao boas-vindas visto no log:", saw)
    shot(q, out + "-a2-welcome")
    # 2. terminal (Ctrl+Alt+T) + foco.
    keys(q, "ctrl", "alt", "t")
    time.sleep(3)
    mouse_move(q, 300, 150)
    shot(q, out + "-a3-terminal")
    # 3. RAM por processo (rss em paginas de 4 KiB) — p/ o §4.
    base.type_cmd(q, "awk '{print $1, $2, $24}' /proc/[0-9]*/stat\n")
    time.sleep(4)
    shot(q, out + "-c-ram")
    # 4. arvore de janelas (Kickoff/DockStrip/Panel + _NET_CURRENT_DESKTOP).
    base.type_cmd(q, "xinfo\n")
    time.sleep(4)
    shot(q, out + "-d-xinfo")
    # 5. notificacao de teste via D-Bus (mesmo comando do sino).
    base.type_cmd(q, "dbus-send org.freedesktop.Notifications /org/freedesktop/Notifications org.freedesktop.Notifications.Notify s:OvsbOS u:0 s:pytin-32 s:'Teste de notificacao' s:'O sino funciona!' 'as:' 'a{sv}:' i:8000\n")
    time.sleep(2)
    shot(q, out + "-e-notify")
    time.sleep(7)
    # 6. menu Kickoff (Alt+F1): abre, fecha (toggle), reabre. Apos
    # cada estado conta as instancias do FvwmButtons p/ provar que o
    # toggle fecha (2 = Dock+Panel) em vez de empilhar (3, 4, ...).
    keys(q, "alt", "f1")
    time.sleep(3)
    shot(q, out + "-f-kickoff")
    keys(q, "alt", "f1")
    time.sleep(2)
    shot(q, out + "-f2-kickoff-closed")
    count_fvwmbuttons(q, out + "-f2b-count")
    keys(q, "alt", "f1")
    time.sleep(3)
    shot(q, out + "-f3-kickoff-reopen")
    count_fvwmbuttons(q, out + "-f3b-count")
    keys(q, "esc")
    time.sleep(1)
    # 7. paginador: Ctrl+F3 -> mesa 3 (o st some, o botao 3 fica azul).
    keys(q, "ctrl", "f3")
    time.sleep(2)
    shot(q, out + "-g-pager-desk3")
    # 7b. terminal na mesa 3 + xinfo (prova _NET_CURRENT_DESKTOP=2).
    keys(q, "ctrl", "alt", "t")
    time.sleep(3)
    mouse_move(q, 300, 150)
    base.type_cmd(q, "xinfo\n")
    time.sleep(4)
    shot(q, out + "-g2-xinfo-desk3")
    # 7c. volta p/ a mesa 1.
    keys(q, "ctrl", "f1")
    time.sleep(2)
    shot(q, out + "-g3-pager-desk1")
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (ultimas 15) ---")
    print("\n".join(log.splitlines()[-15:]))
    print("--- sinais ---")
    print("NOTIFYD:", [l for l in log.splitlines() if "NOTIFYD: popup" in l])
    print("Message not understood:", log.count("Message not understood"))

if __name__ == "__main__":
    main()
