#!/usr/bin/env python3
"""Validacao do acabamento da Fase 10, parte 3 (galaxia + joaninha +
botoes arredondados): diagnostico dos modulos (pgrep) + um print por
item — desktop (galaxia), balao (joaninha), Kickoff (joaninha),
Central/Monitor/Sobre (botoes redondos), Executar, AteLogo e pager
(botoes de tarefa redondos). Mouse em passos de 3 px; sleeps de 12 s.
Uso: python3 tests/dbg-fvwm3-acab5.py [--seconds N] [--out prefix]
Socket QMP e log serial proprios: /tmp/qmp-fvwm3-acab5.sock,
build/serial-fvwm3-acab5.log.
"""
import importlib.util
import json, os, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-fvwm3-acab5.sock"
LOG = "build/serial-fvwm3-acab5.log"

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
    # Vai p/ (0,0) em passos largos (o X trava na borda), depois
    # ate o alvo em passos de 3 px (abaixo do limiar de aceleracao
    # do X, 4 px — passos de 20 px estouravam o alvo em ~1.65x).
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
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": k} for k in qcodes]}})
    time.sleep(1.5)

def type_text(q, text):
    for ch in text:
        qc = {" ": "spc", "/": "slash", "-": "minus", ".": "dot"}.get(ch, ch)
        q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": qc}]}})
        time.sleep(0.25)

def esc(q):
    keys(q, "esc")
    time.sleep(1)

def main():
    seconds = 600
    out = "build/fvwm3-acab5"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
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
    time.sleep(5)
    base.wait_desktop_ready(q)

    # DIAGNOSTICO (acab4: Panel/Dock/Kickoff nunca apareceram): clica
    # no terminal de startup e lista os processos fvwm. Se FvwmButtons
    # Panel/Dock nao estiverem na lista, o Module falhou; se estiverem
    # e nao aparecerem na tela, e problema de mapeamento/geometria.
    click(q, 300, 150)
    type_text(q, "pgrep -ai fvwm")
    keys(q, "ret")
    time.sleep(3)
    shot(q, out + "-diag-ps")

    # 0. calibracao do mouse: vai p/ o centro (640,400) e fotografa.
    mouse_abs(q, 640, 400)
    time.sleep(1)
    shot(q, out + "-0-calib")
    # 1. desktop vazio (dock azul + painel semi-3D).
    shot(q, out + "-a-desktop")
    # 2. balao de boas-vindas (F9 dispara sob demanda; dura 6 s).
    keys(q, "f9")
    time.sleep(1)
    shot(q, out + "-b-welcome")
    time.sleep(6)
    # 3. Kickoff (Alt+F1).
    keys(q, "alt", "f1")
    time.sleep(3)
    shot(q, out + "-c-kickoff")
    esc(q)
    time.sleep(1)
    # 4. Central (dock: Configurações, celula 110x92 em (85,336)).
    click(q, 85, 336)
    time.sleep(12)
    shot(q, out + "-d-central")
    keys(q, "alt", "f4")
    time.sleep(2)
    esc(q)
    # 5. Monitor (dock: Meu computador, celula em (85,60)).
    click(q, 85, 60)
    time.sleep(12)
    shot(q, out + "-e-monitor")
    keys(q, "alt", "f4")
    time.sleep(2)
    esc(q)
    # 6. Sobre (dock: Sobre o OvsbOS, celula em (85,428)).
    click(q, 85, 428)
    time.sleep(12)
    shot(q, out + "-f-sobre")
    keys(q, "alt", "f4")
    time.sleep(2)
    esc(q)
    # 7. Executar (Alt+F2) + digita "mon" p/ ver as sugestoes.
    keys(q, "alt", "f2")
    time.sleep(12)
    shot(q, out + "-g-executar")
    click(q, 300, 29)
    type_text(q, "mon")
    time.sleep(2)
    shot(q, out + "-g2-executar-mon")
    keys(q, "alt", "f4")
    time.sleep(2)
    esc(q)
    # 8. AteLogo (Ctrl+Alt+Del).
    keys(q, "ctrl", "alt", "delete")
    time.sleep(12)
    shot(q, out + "-h-atelogo")
    keys(q, "alt", "f4")
    time.sleep(2)
    esc(q)
    # 9. Pager: clique no botao desk2 (1100,780) -> botao 3 azul.
    click(q, 1100, 780)
    time.sleep(3)
    shot(q, out + "-i-pager-click3")
    keys(q, "ctrl", "f3")
    time.sleep(3)
    shot(q, out + "-i-pager-desk3")
    keys(q, "ctrl", "f1")
    time.sleep(3)
    shot(q, out + "-i2-pager-desk1")
    # 10. desktop final (dock tem que estar vivo no fim).
    time.sleep(2)
    shot(q, out + "-j-final")
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (ultimas 20) ---")
    print("\n".join(log.splitlines()[-20:]))
    print("--- sinais ---")
    print("NOTIFYD:", [l for l in log.splitlines() if "NOTIFYD: popup" in l])
    print("Message not understood:", log.count("Message not understood"))
    print("segfault:", log.lower().count("segfault"))
    print("FvwmScript:", [l for l in log.splitlines() if "FvwmScript" in l][:10])

if __name__ == "__main__":
    main()
