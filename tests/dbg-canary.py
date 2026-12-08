#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: diagnostico do canary da thread (crash antigo do X)
"""Boot ORRA, run xstart, wait for the thread EXC, then scan guest RAM
for the musl stack canary (0x44276bb6789f8e8) to locate the thread's
pthread struct. Dumps heap TLS region and thread stack region."""
import json, os, re, socket, struct, subprocess, sys, time

QMP_SOCK = "/tmp/qmp-dump.sock"
LOG = "build/serial-dump.log"
CANARY = struct.pack("<Q", 0x44276bb6789f8e8)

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

def scan(blob, base, label):
    idx = 0
    found = []
    while True:
        i = blob.find(CANARY, idx)
        if i < 0:
            break
        found.append(base + i)
        idx = i + 1
    print(f"{label}: canary at {[hex(a) for a in found]}", flush=True)
    return found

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
            return
        time.sleep(1)
        # heap TLS region
        q.cmd({"execute": "pmemsave", "arguments": {"val": 0x10944000, "size": 4096, "filename": "/tmp/heap.bin"}})
        blob = open("/tmp/heap.bin", "rb").read()
        scan(blob, 0x10944000, "heap 0x10944000")
        # thread stack region
        q.cmd({"execute": "pmemsave", "arguments": {"val": 0x56f78000, "size": 0x4000, "filename": "/tmp/stack.bin"}})
        blob = open("/tmp/stack.bin", "rb").read()
        scan(blob, 0x56f78000, "stack 0x56f78000")
        # dump qwords at the child stack top (0x56f7af8) and around ctid/ptid
        print("stack top qwords:", flush=True)
        for addr in (0x56f7af8, 0x56f7b00, 0x56f7b08, 0x56f7b20, 0x56f7b38, 0x56f7b68):
            off = addr - 0x56f78000
            print(f"  [0x{addr:x}] = 0x{struct.unpack_from('<Q', blob, off)[0]:016x}", flush=True)
        # dump the thread pthread struct candidate at 0x56f7b08 (new?) first 10 qwords
        print("qwords at 0x56f7b08:", [hex(struct.unpack_from('<Q', blob, 0x56f7b08 - 0x56f78000 + i*8)[0]) for i in range(10)], flush=True)
    finally:
        p.terminate()
        try: p.wait(timeout=5)
        except Exception: p.kill()

main()
