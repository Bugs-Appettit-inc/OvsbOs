#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: diagnostico do TLS da thread (crash antigo do X)
"""Boot ORRA, run xstart, wait for the thread EXC, then dump guest RAM
around the thread TLS (0x10944770) and FS_BASE via QMP."""
import json, os, re, socket, struct, subprocess, sys, time

QMP_SOCK = "/tmp/qmp-dump.sock"
LOG = "build/serial-dump.log"
TLS_ADDR = 0x10944770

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

def main():
    try: os.unlink(QMP_SOCK)
    except FileNotFoundError: pass
    p = subprocess.Popen([
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        q = QMP()
        q.cmd({"execute": "qmp_capabilities"})
        for _ in range(300):
            try:
                if b"ovsb# " in open(LOG, "rb").read():
                    break
            except FileNotFoundError:
                pass
            time.sleep(0.2)
        time.sleep(1.0)
        for ch in "xstart":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
            time.sleep(0.15)
        q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        found = False
        for _ in range(150):
            time.sleep(1)
            try:
                if b"EXC vec=14" in open(LOG, "rb").read():
                    found = True
                    break
            except FileNotFoundError:
                pass
        print("EXC found:", found, flush=True)
        if not found:
            print(open(LOG, errors="ignore").read()[-1500:])
            return
        time.sleep(1)
        r = q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "info registers"}})
        out = r.get("return", "")
        for line in out.splitlines():
            if line.strip().startswith(("FS", "RIP", "RSP", "RDX", "RAX")):
                print("REG:", line.strip(), flush=True)
        r = q.cmd({"execute": "pmemsave", "arguments": {"val": TLS_ADDR, "size": 4096, "filename": "/tmp/tls-dump.bin"}})
        print("pmemsave tls:", r, flush=True)
        blob = open("/tmp/tls-dump.bin", "rb").read()
        for off in (0x0, 0x8, 0x30, 0x80, 0x100):
            print(f"tls+0x{off:x} = 0x{struct.unpack_from('<Q', blob, off)[0]:016x}", flush=True)
        # dump a wider window: first 8 qwords of the TLS page
        print("tls page qwords 0..7:", [f"0x{struct.unpack_from('<Q', blob, i*8)[0:1][0]:x}" if False else hex(struct.unpack_from('<Q', blob, i*8)[0]) for i in range(8)], flush=True)
    finally:
        p.terminate()
        try: p.wait(timeout=5)
        except Exception: p.kill()

main()
