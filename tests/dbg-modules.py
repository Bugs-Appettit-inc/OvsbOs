#!/usr/bin/env python3
# Diagnostico focado (Frente X) — rodada mod7: xevtest grab com esperas
# LONGAS (a digitacao chega com 60-90 s de atraso sob TCG com varios
# QEMUs em paralelo — o mod6 falhou por esperar so 5 s).
# Fluxo (tudo no terminal st, que tem o foco):
#  1. roda `xevtest grab 180` -> espera 120 s -> shot (xevtest no ar?)
#  2. Ctrl+Alt+Del -> espera 30 s -> shot (o press do Delete aparece?
#     state=0xC?)
#  3. Delete sozinho -> espera 30 s -> shot
#  4. espera 60 s -> shot (saida acumulada)
# Uso: python3 tests/dbg-modules.py [--out build/fvwm3-mod7]
import importlib.util
import json, os, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-modules.sock"
LOG = "build/serial-modules.log"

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

def main():
    seconds = 300
    out = "build/fvwm3-mod"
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
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        return
    time.sleep(5)
    base.wait_desktop_ready(q)
    # 1. xevtest grab 180 s (espera longa p/ a digitacao chegar)
    base.type_cmd(q, "xevtest grab 180\n")
    time.sleep(120)
    shot(q, out + "-1-xevtest")
    # 2. Ctrl+Alt+Del (com o grab, o fvwm3 nao o ve — so o xevtest)
    keys(q, "ctrl", "alt", "delete")
    time.sleep(30)
    shot(q, out + "-2-cad")
    # 3. Delete sozinho
    keys(q, "delete")
    time.sleep(30)
    shot(q, out + "-3-del")
    # 4. saida acumulada
    time.sleep(60)
    shot(q, out + "-4-end")
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial (ultimas 12) ---")
    print("\n".join(log.splitlines()[-12:]))

if __name__ == "__main__":
    main()
