#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: repro do spin do ET_DYN (item 8, resolvido)
"""Reproducao do spin do ET_DYN (item 8): boota o ORRA, roda um comando
dado (default: busybox sh -c /bin/hello-pie), amostra registradores
varias vezes e mostra o fim do serial."""
import json, os, socket, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BUILD = os.path.join(ROOT, "build")
CMD = sys.argv[1] if len(sys.argv) > 1 else "busybox sh -c /bin/hello-pie"
TAG = sys.argv[2] if len(sys.argv) > 2 else "dyn"
serial = os.path.join(BUILD, f"serial-{TAG}.log")
qmp_sock = os.path.join(BUILD, f"qmp-{TAG}.sock")
for f in (serial, qmp_sock):
    try: os.unlink(f)
    except FileNotFoundError: pass

p = subprocess.Popen(["qemu-system-x86_64", "-cdrom", os.path.join(BUILD, "ovsbos-orra.iso"),
                      "-serial", f"file:{serial}", "-m", "1024", "-display", "none",
                      "-vga", "virtio",
                      "-qmp", f"unix:{qmp_sock},server,nowait"],
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    s = None
    for _ in range(100):
        try:
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            s.settimeout(10); s.connect(qmp_sock); break
        except OSError:
            time.sleep(0.2)
    if s is None: raise RuntimeError("sem QMP")
    f = s.makefile("rw", encoding="utf-8")
    f.readline()
    def ex(c, args=None):
        m = {"execute": c}
        if args: m["arguments"] = args
        f.write(json.dumps(m) + "\n"); f.flush()
        while True:
            d = json.loads(f.readline())
            if "return" in d or "error" in d: return d
    ex("qmp_capabilities")
    # espera o prompt do shell
    for _ in range(600):
        try:
            if b"ovsb# " in open(serial, "rb").read(): break
        except FileNotFoundError: pass
        time.sleep(0.2)
    time.sleep(1)
    for ch in CMD + "\n":
        qcode = {"\n": "ret", " ": "spc", "/": "slash", "-": "minus"}.get(ch, ch)
        ex("send-key", {"keys": [{"type": "qcode", "data": qcode}]})
        time.sleep(0.3)
    for i in range(4):
        time.sleep(4)
        r = ex("human-monitor-command", {"command-line": "info registers"})
        out = r.get("return", r)
        regs = [l.strip() for l in out.splitlines()
                if l.strip().startswith(("RIP", "RSP", "RAX", "RBX", "RCX", "RDX", "RSI", "RDI", "RBP", "R8 ", "R9 ", "R10", "R11", "R12", "R13", "R14", "R15", "CS ", "EFER"))]
        print(f"===== amostra {i} =====")
        print("\n".join(regs))
        r = ex("human-monitor-command", {"command-line": "x/8i $pc"})
        print(r.get("return", r))
    s.close()
finally:
    p.terminate()
    try: p.wait(timeout=5)
    except Exception: p.kill()
print("===== serial (ultimas 60 linhas) =====")
print("\n".join(open(serial, errors="replace").read().splitlines()[-60:]))
