#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: repro do crash antigo do xstart; desktop hoje sobe por autostart
"""Reproduz o crash do xstart: boota, digita xstart, espera, screendump.
Uso: python3 tests/dbg-xstart.py [--seconds N] [--keys "xstart\n"]
"""
import json, os, socket, subprocess, sys, time

QMP_SOCK = "/tmp/qmp-xstart.sock"

def qmp_connect():
    for _ in range(100):
        try:
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            s.connect(QMP_SOCK)
            return s
        except FileNotFoundError:
            time.sleep(0.1)
    raise RuntimeError("sem QMP")

class QMP:
    def __init__(self):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(QMP_SOCK)
                break
            except FileNotFoundError:
                time.sleep(0.1)
        else:
            raise RuntimeError("sem QMP")
        self.f = self.s.makefile("rb")
        self.f.readline()  # saudacao
    def cmd(self, c):
        self.s.sendall((json.dumps(c) + "\n").encode())
        return json.loads(self.f.readline().decode())

def main():
    seconds = 90
    keys = "xstart\n"
    logfile = "build/serial-xstart-repro.log"
    shot = "build/screen-xstart-repro.png"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--keys":
            keys = sys.argv[i + 1]
        if a == "--log":
            logfile = sys.argv[i + 1]
        if a == "--shot":
            shot = sys.argv[i + 1]
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + logfile,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    for _ in range(300):
        try:
            log = open(logfile, "rb").read()
            if b"ovsb# " in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(0.2)
    time.sleep(1.0)
    keymap = {}
    for c in "abcdefghijklmnopqrstuvwxyz0123456789 \n":
        keymap[c] = c
    def type_keys(keys):
        for ch in keys:
            if ch == "\n":
                q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
            elif ch in keymap:
                q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
            time.sleep(0.05)
    type_keys(keys)
    # se o comando nao ecoou no serial em 5 s, digita de novo (tecla
    # perdida antes do shell comecar a ler o teclado)
    time.sleep(5)
    try:
        log = open(logfile, "rb").read()
        if keys.strip().encode() not in log:
            print("comando nao ecoou; redigitando")
            type_keys(keys)
    except FileNotFoundError:
        pass
    time.sleep(seconds)
    r = q.cmd({"execute": "screendump", "arguments": {"filename": shot}})
    print("screendump:", r)
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(logfile, "rb").read().decode(errors="replace")
    print("--- tail do serial ---")
    print("\n".join(log.splitlines()[-25:]))

if __name__ == "__main__":
    main()
