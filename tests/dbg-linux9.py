#!/usr/bin/env python3
# SUITE: extra
# SUITE-ARGS: /bin/linuxtest linux9 25
# SUITE-NOTE: o LINUXTEST OK so aparece na janela do st (pty), nao no serial
"""Valida o item 9 (camada Linux §8) digitando no ash do st.
Roda /bin/linuxtest (ou o comando passado) e tira screendump do fb.
Uso: dbg-linux9.py "<comando>" <tag> [espera_segundos]
A saida do programa vai p/ o st (framebuffer) — o PNG em
prints/<tag>-fb-final.png mostra o resultado; o log serial mostra
EXC (tem que ser 0) e "desktop iniciado".
As primeiras teclas apos o desktop subir se perdem no PS/2 (artefato
do harness sob TCG); por isso digita o comando 2x: a 1a "aquece" a
entrada e a 2a chega inteira.
"""
import os, socket, subprocess, sys, time

WS = os.environ.get("OVSB_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CMD = sys.argv[1]
TAG = sys.argv[2]
WAIT = int(sys.argv[3]) if len(sys.argv) > 3 else 25
LOG = f"{WS}/build/serial-{TAG}.log"
QMP_SOCK = f"/tmp/qmp-{TAG}.sock"
FB = f"/tmp/fb-{TAG}"

def type_cmd(q, cmd):
    for ch in cmd + "\n":
        qcode = {"\n": "ret", " ": "spc", "/": "slash", "-": "minus"}.get(ch, ch)
        q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": qcode}]}})
        time.sleep(0.05)

class QMP:
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.connect(path)
        self.f = self.s.makefile("rw")
        self.f.readline()
    def cmd(self, obj):
        import json
        self.f.write(json.dumps(obj) + "\n"); self.f.flush()
        while True:
            line = self.f.readline()
            if not line: raise RuntimeError("qmp fechou")
            d = json.loads(line)
            if "return" in d or "error" in d: return d

def dump_fb(q, tag):
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": f"screendump {FB}-{tag}.ppm"}})
    time.sleep(1)
    from PIL import Image
    Image.open(f"{FB}-{tag}.ppm").save(f"{WS}/prints/{TAG}-fb-{tag}.png")

def main():
    p = subprocess.Popen(["qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
                          "-display", "none", "-serial", "file:" + LOG,
                          "-cdrom", f"{WS}/build/ovsbos-orra.iso", "-boot", "d",
                          "-qmp", "unix:" + QMP_SOCK + ",server,nowait"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        try:
            q = QMP(QMP_SOCK); break
        except FileNotFoundError:
            time.sleep(0.2)
    q.cmd({"execute": "qmp_capabilities"})
    t0 = time.time()
    while time.time() - t0 < 240:
        try:
            if b"desktop iniciado" in open(LOG, "rb").read(): break
        except FileNotFoundError: pass
        time.sleep(1)
    time.sleep(5)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.2)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(1)
    type_cmd(q, CMD)          # 1a tentativa (aquece a entrada)
    time.sleep(3)
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ctrl"}, {"type": "qcode", "data": "c"}]}})
    time.sleep(0.5)
    type_cmd(q, CMD)          # 2a tentativa (caminho aquecido)
    time.sleep(WAIT)
    dump_fb(q, "final")
    q.cmd({"execute": "quit"}); p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("SIGNAL no log:", [l for l in log.splitlines() if l.startswith("SIGNAL")])
    print("--- serial (ultimas 12) ---")
    print("\n".join(log.splitlines()[-12:]))

if __name__ == "__main__":
    main()
