#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: repro do cenario do PC do Mateus (resolvido)
"""Reproduz o cenario do Mateus no PC dele, com o comando exato dele:
  qemu-system-x86_64 -cdrom build/ovsbos-orra.iso -m 1024 -vga virtio
Passos (simulando o usuario, sem o harness de sempre):
  1. boot, despeja o fb #1 (tela de boot: padrao de teste + shell?)
  2. Enter 3x, despeja o fb #2 (o prompt repete na mesma linha?)
  3. digita "xstart", espera "desktop iniciado", despeja o fb #3
  4. digita "echo hi" SEM clicar na janela, despeja o fb #4
     (a digitacao aparece DENTRO da janela do st?)
  5. controle: clica na janela e digita "echo bye", despeja o fb #5
Uso: python3 tests/dbg-user-repro.py [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-user-repro.sock"
LOG = "build/serial-user-repro.log"
W, H = 1280, 800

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

def type_str(q, s):
    for ch in s:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch == " ":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "spc"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)

def wait_log(needle, timeout=120):
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            log = open(LOG, "rb").read()
            if needle in log:
                return True
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    return False

def main():
    out = "prints/openbox/2026-12-05-user-repro"
    for i, a in enumerate(sys.argv):
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb))
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    # Comando exato do Mateus (+ display none/serial/QMP p/ observar).
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    print("boot: esperando ovsb# ...", wait_log(b"ovsb# ", 120))
    time.sleep(1.0)
    c1 = dump_fb(q, fb, out + "-1-boot")
    print("fb1 cores:", c1.most_common(4))
    # Passo 2: Enter 3x (o bug do prompt repetido).
    for _ in range(3):
        q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        time.sleep(0.3)
    time.sleep(1)
    c2 = dump_fb(q, fb, out + "-2-enter")
    print("fb2 cores:", c2.most_common(4))
    # Passo 3: xstart (como o usuario faria).
    type_str(q, "xstart\n")
    print("desktop iniciado:", wait_log(b"desktop iniciado", 120))
    time.sleep(5)
    c3 = dump_fb(q, fb, out + "-3-desktop")
    print("fb3 cores:", c3.most_common(4), "pretos:", c3.get((0, 0, 0), 0))
    # Passo 4: digita SEM clicar (o caso do usuario).
    type_str(q, "echo hi\n")
    time.sleep(5)
    c4 = dump_fb(q, fb, out + "-4-typed-noclick")
    print("fb4 cores:", c4.most_common(4), "pretos:", c4.get((0, 0, 0), 0))
    # Passo 5: controle — clica na janela e digita de novo.
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.2)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(1)
    type_str(q, "echo bye\n")
    time.sleep(5)
    c5 = dump_fb(q, fb, out + "-5-typed-click")
    print("fb5 cores:", c5.most_common(4), "pretos:", c5.get((0, 0, 0), 0))
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("--- serial (ultimas 10) ---")
    print("\n".join(log.splitlines()[-10:]))

if __name__ == "__main__":
    main()
