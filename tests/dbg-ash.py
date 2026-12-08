#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: 'hi' apareceu apos o ash\? True
"""Testa o ash (busybox sh) direto no console serial (sem X/st/pty):
  1. boota, espera o prompt ovsb#
  2. digita "busybox sh" + Enter (ash interativo no TTY serial)
  3. digita "echo hi" + Enter
  4. confere no serial se "hi" aparece (echo do ash + saida)
Se "hi" aparecer, o ash funciona no TTY serial — o problema do st
esta no st/pty (XIM ou pty). Se nao aparecer, o ash em si trava
(pendencia conhecida do DSR) e o problema e o ash.
Uso: python3 tests/dbg-ash.py [--seconds N]
"""
import json, os, socket, subprocess, sys, time

QMP_SOCK = "/tmp/qmp-ash.sock"
LOG = "build/serial-ash.log"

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

def send(q, text):
    for ch in text:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch == " ":
            # O qcode do espaco e "spc", nao " ".
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "spc"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)

def main():
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    for _ in range(300):
        try:
            log = open(LOG, "rb").read()
            if b"ovsb# " in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(0.2)
    time.sleep(1.0)
    print("digitando 'busybox sh'...")
    send(q, "busybox sh\n")
    time.sleep(3)
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial apos 'busybox sh' (ultimas 6) ---")
    print("\n".join(log.splitlines()[-6:]))
    print("digitando 'echo hi'...")
    send(q, "echo hi\n")
    time.sleep(3)
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("--- serial final (ultimas 10) ---")
    print("\n".join(log.splitlines()[-10:]))
    after = log.split("busybox sh")[-1]
    print("EXC no log:", log.count("EXC"))
    # "hi" numa linha propria (a saida do echo), nao dentro de "echohi".
    print("'hi' apareceu apos o ash?", "\nhi\n" in after)

if __name__ == "__main__":
    main()
