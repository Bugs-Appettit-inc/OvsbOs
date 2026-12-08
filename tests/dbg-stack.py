#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: diagnostico da stack da thread (crash antigo do X)
"""Boot ORRA, run xstart, wait for the thread EXC, dump the thread stack
region 0x56f77000-0x56f7d000 and read the child-stack-top qword (the
__clone arg = pthread struct pointer) plus ptid/ctid."""
import json, os, socket, struct, subprocess, time

QMP_SOCK = "/tmp/qmp-dump.sock"
LOG = "build/serial-dump.log"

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
            return
        time.sleep(1)
        # ATENCAO: a stack da thread e 0x56f7af8 (7 digitos hex, ~91 MB),
        # nao 0x56f7xxxx (8 digitos). Base correta: 0x56f0000.
        base = 0x56f0000
        q.cmd({"execute": "pmemsave", "arguments": {"val": base, "size": 0x10000, "filename": "/tmp/stack2.bin"}})
        blob = open("/tmp/stack2.bin", "rb").read()
        def qw(addr):
            return struct.unpack_from("<Q", blob, addr - base)[0]
        for addr in (0x56f7af8, 0x56f7b00, 0x56f7b08, 0x56f7b10, 0x56f7b18, 0x56f7b20, 0x56f7b28, 0x56f7b30, 0x56f7b38, 0x56f7b40, 0x56f7b48, 0x56f7b50, 0x56f7b58, 0x56f7b60, 0x56f7b68, 0x56f7b70):
            print(f"  [0x{addr:x}] = 0x{qw(addr):016x}", flush=True)
        # canary scan over this wider region
        can = struct.pack("<Q", 0x44276bb6789f8e8)
        idx = 0
        hits = []
        while True:
            i = blob.find(can, idx)
            if i < 0: break
            hits.append(hex(base + i)); idx = i + 1
        print("canary at:", hits, flush=True)
    finally:
        p.terminate()
        try: p.wait(timeout=5)
        except Exception: p.kill()

main()
