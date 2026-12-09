#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: RESULTADO input: PASS
"""Valida entrada no desktop ORRA passo a passo:
  1. sobe o desktop (xstart), despeja o fb #1 (janela visivel?)
  2. move o mouse p/ dentro da janela do st (200,100), despeja fb #2
     (cursor moveu? janela continua?)
  3. digita "echo hi" + Enter, despeja fb #3 (texto DENTRO da janela?)
  4. confere o serial: o shell NAO pode ter recebido as teclas
     ("unknown command" depois de "desktop iniciado") — e o st TEM
     que ter recebido (marcador /home/input-ok.txt lido no host
     via debugfs).
Uso: python3 tests/dbg-input.py [--seconds N] [--out prefix]

Item 23: o login usa o login_greeter do tests/dbg-init.py (espera o
greeter pintar + 3 tentativas + verify de 180 s) — a versao antiga
deste arquivo digitava "orra" como NOME DE USUARIO 1 s apos o
marcador, sem esperar pintar, e o login nunca acontecia. O SUITE-OK
antigo ("...? True") tambem estava invertido: True era o VAZAMENTO
das teclas p/ o console (bug), nao o PASS — o veredito agora e a
linha "RESULTADO input: PASS" (marcador no disco E sem vazamento).
"""
import importlib.util
import json, os, re, socket, subprocess, sys, time
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

QMP_SOCK = "/tmp/qmp-input.sock"
LOG = "build/serial-input.log"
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

def dump_fb(q, fb_addr, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb_addr, "size": W * H * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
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
    im.save(path + ".png")
    return c

def main():
    seconds = 120
    out = "prints/openbox/2026-12-04-desktop-input"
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
    # Disco p/ o marcador /home/input-ok.txt (o init monta /home
    # dele no boot; o marcador prova que o st recebeu as teclas).
    base.mkdisk(False)
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none",
        "-drive", "file=" + base.DISK + ",if=virtio,format=raw",
        "-serial", "file:" + LOG,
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
        print("RESULTADO input: FAIL (desktop nao subiu)", flush=True)
        return
    time.sleep(5)
    # A sessao so aceita teclas depois do xfocus (o marcador
    # XSESSION): sem isso as teclas se perdiam.
    base.wait_desktop_ready(q)
    c1 = dump_fb(q, fb, out + "-1-base")
    print("fb1 cores:", c1.most_common(4), "pretos:", c1.get((0, 0, 0), 0))
    # Clica na janela do st (o xfocus ja pos o ponteiro em (247,169),
    # dentro dela): o clique faz o fvwm dar o foco ao st (o foco estava
    # indo p/ a janela do proprio fvwm 0x20001a — o EnterNotify do warp
    # nao bastou). Sem o clique, as teclas vao p/ a janela do fvwm.
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.2)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(1)
    c2 = dump_fb(q, fb, out + "-2-mouse")
    print("fb2 cores:", c2.most_common(4), "pretos:", c2.get((0, 0, 0), 0))
    # Digita no st: "echo hi" p/ ver no fb + o marcador no disco
    # (a prova legivel por maquina de que o st recebeu as teclas).
    # 2x: a 1a tecla apos o desktop pode se perder sob TCG (o
    # "echo hi" virava "cho hi" e o marcador nao era escrito).
    base.type_cmd(q, "echo hi\n")
    time.sleep(3)
    base.type_cmd(q, "echo INPUT-OK > /home/input-ok.txt\n")
    time.sleep(3)
    base.type_cmd(q, "echo INPUT-OK > /home/input-ok.txt\n")
    time.sleep(3)
    base.type_cmd(q, "sync\n")
    time.sleep(3)
    c3 = dump_fb(q, fb, out + "-3-typed")
    print("fb3 cores:", c3.most_common(4), "pretos:", c3.get((0, 0, 0), 0))
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    after = log.split("desktop iniciado")[-1]
    print("EXC no log:", log.count("EXC"))
    leaked = "unknown command" in after
    print("shell recebeu as teclas (unknown command apos desktop)?", leaked)
    r = subprocess.run(["debugfs", "-R", "cat /input-ok.txt", base.DISK],
                       capture_output=True, text=True)
    got_marker = "INPUT-OK" in (r.stdout or "")
    print("marcador /home/input-ok.txt no disco:", got_marker, repr(r.stdout or ""), flush=True)
    print("--- serial (ultimas 8) ---")
    print("\n".join(log.splitlines()[-8:]))
    # PASS = o st recebeu (marcador) E o console nao recebeu (sem
    # vazamento). O "echo hi" no fb3 e a prova visual.
    print("RESULTADO input:", "PASS" if (got_marker and not leaked) else "FAIL",
          "(marcador=%s vazamento=%s)" % (got_marker, leaked), flush=True)

if __name__ == "__main__":
    main()
