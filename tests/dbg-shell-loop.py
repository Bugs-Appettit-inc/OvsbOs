#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: temporario; precisa de ISO sem autostart
"""Valida o loop do shell (ISO sem autostart — teste temporario):
  1. boot, espera o banner do shell
  2. digita "abc" char a char, fb a cada char (eco ao vivo?)
  3. backspace x1 (apaga o "c"?)
  4. Enter -> "unknown command" na linha de baixo
  5. 2 Enters vazios -> prompts em linhas separadas (sem "ovsb# ovsb#")
  6. "echo hi" + Enter -> "hello, world!" (cmd interno do shell)
Uso: python3 tests/dbg-shell-loop.py [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-shell.sock"
LOG = "build/serial-shell.log"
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
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            px[x, y] = (raw[o + 2], raw[o + 1], raw[o])
    im.save(path + ".png")

def key(q, code):
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": code}]}})

def type_str(q, s):
    for ch in s:
        if ch == "\n":
            key(q, "ret")
        elif ch == " ":
            key(q, "spc")
        else:
            key(q, ch)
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
    out = "prints/openbox/2026-12-05-shell-loop"
    for i, a in enumerate(sys.argv):
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    p = subprocess.Popen([
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    print("banner do shell:", wait_log(b"Ovsb Shell - ORRA Fase 5", 120))
    time.sleep(1)
    dump_fb(q, fb, out + "-0-prompt")
    # Eco ao vivo: um char por vez, fb a cada char.
    for ch in "abc":
        key(q, ch)
        time.sleep(0.6)
        dump_fb(q, fb, out + "-1-echo-" + ch)
    # Backspace: apaga o "c".
    key(q, "backspace")
    time.sleep(0.6)
    dump_fb(q, fb, out + "-2-backspace")
    # Enter: "ab" -> unknown command, numa linha nova.
    key(q, "ret")
    time.sleep(0.6)
    dump_fb(q, fb, out + "-3-enter")
    # 2 Enters vazios: prompts em linhas separadas.
    key(q, "ret"); time.sleep(0.4)
    key(q, "ret"); time.sleep(0.6)
    dump_fb(q, fb, out + "-4-empty-enters")
    # Comando interno do shell.
    type_str(q, "echo hi\n")
    time.sleep(0.6)
    dump_fb(q, fb, out + "-5-echo-hi")
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("unknown command (ab):", log.count("unknown command: ab"))
    print("hello, world!:", "hello, world!" in log)
    print("--- serial (ultimas 12) ---")
    print("\n".join(log.splitlines()[-12:]))

if __name__ == "__main__":
    main()
