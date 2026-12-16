#!/usr/bin/env python3
"""Validacao do acabamento da Fase 10, parte 2 (itens novos): balao de
boas-vindas (F9), Kickoff, Central, Monitor, Sobre, Executar (Alt+F2
+ sugestoes), AteLogo (Desligar...) e pager — um print por item.
Uso: python3 tests/dbg-fvwm3-acab2.py [--seconds N] [--out prefix]
Socket QMP e log serial proprios: /tmp/qmp-fvwm3-acab2.sock,
build/serial-fvwm3-acab2.log. O mouse do QEMU e relativo: antes de
cada clique o ponteiro vai p/ (0,0) com um movimento grande negativo
(e o X trava na borda), depois move ate o alvo — posicionamento
absoluto confiavel.
"""
import importlib.util
import json, os, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-fvwm3-acab2.sock"
LOG = "build/serial-fvwm3-acab2.log"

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

def mouse_abs(q, x, y):
    # Leva p/ (0,0) e depois ate o alvo (movimento relativo).
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_move -2000 -2000"}})
    time.sleep(0.5)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_move %d %d" % (x, y)}})
    time.sleep(1.0)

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
    # Digita via send-key (um qcode por caractere; espaco = spc).
    for ch in text:
        qc = {" ": "spc", "/": "slash", "-": "minus", ".": "dot"}.get(ch, ch)
        q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": qc}]}})
        time.sleep(0.25)

def main():
    seconds = 600
    out = "build/fvwm3-acab2"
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

    # 1. desktop vazio (dock azul + painel semi-3D).
    shot(q, out + "-a-desktop")
    # 2. balao de boas-vindas (F9 dispara sob demanda; dura 6 s).
    keys(q, "f9")
    time.sleep(1)
    shot(q, out + "-b-welcome")
    time.sleep(6)
    # 3. Kickoff (Alt+F1). Itens em x=195; y=396 terminal, 442 editor,
    # 488 monitor, 534 xinfo, 580 central, 626 executar, 672 sobre,
    # 726 desligar (o Kickoff abre em (4,293), 352x463).
    keys(q, "alt", "f1")
    time.sleep(3)
    shot(q, out + "-c-kickoff")
    # 4. Central (clica no item "Central de Configurações").
    click(q, 195, 580)
    time.sleep(3)
    shot(q, out + "-d-central")
    keys(q, "alt", "f4")
    time.sleep(2)
    # 5. Monitor.
    keys(q, "alt", "f1")
    time.sleep(2)
    click(q, 195, 488)
    time.sleep(3)
    shot(q, out + "-e-monitor")
    keys(q, "alt", "f4")
    time.sleep(2)
    # 6. Sobre.
    keys(q, "alt", "f1")
    time.sleep(2)
    click(q, 195, 672)
    time.sleep(3)
    shot(q, out + "-f-sobre")
    keys(q, "alt", "f4")
    time.sleep(2)
    # 7. Executar (Alt+F2) + digita "mon" p/ ver as sugestoes.
    keys(q, "alt", "f2")
    time.sleep(3)
    shot(q, out + "-g-executar")
    mouse_abs(q, 300, 25)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.3)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(0.5)
    type_text(q, "mon")
    time.sleep(2)
    shot(q, out + "-g2-executar-mon")
    keys(q, "alt", "f4")
    time.sleep(2)
    # 8. AteLogo (rodape "Desligar..." do Kickoff).
    keys(q, "alt", "f1")
    time.sleep(2)
    click(q, 195, 726)
    time.sleep(3)
    shot(q, out + "-h-atelogo")
    keys(q, "alt", "f4")
    time.sleep(2)
    # 9. Pager: Ctrl+F3 -> mesa 3 (botao 3 azul), Ctrl+F1 -> mesa 1.
    keys(q, "ctrl", "f3")
    time.sleep(2)
    shot(q, out + "-i-pager-desk3")
    keys(q, "ctrl", "f1")
    time.sleep(2)
    shot(q, out + "-i2-pager-desk1")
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
