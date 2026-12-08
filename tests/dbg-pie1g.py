#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: debug do spin do hello-pie (item 8, resolvido)
"""Debug do spin do hello-pie (static-PIE): boota o ORRA, roda
`busybox sh -c /bin/hello-pie` e captura os registradores via QMP
(info registers + disassembly do PC) enquanto gira."""
import json, os, socket, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BUILD = os.path.join(ROOT, "build")
serial = os.path.join(BUILD, "serial-pie.log")
qmp_sock = os.path.join(BUILD, "qmp.sock")
for f in (serial, qmp_sock):
    try: os.unlink(f)
    except FileNotFoundError: pass

cmd = ["qemu-system-x86_64", "-cdrom", os.path.join(BUILD, "ovsbos-orra.iso"),
       "-serial", f"file:{serial}", "-m", "1024", "-display", "none",
       "-vga", "virtio",
       "-qmp", f"unix:{qmp_sock},server,nowait"]
p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    time.sleep(8)
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(10)
    s.connect(qmp_sock)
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
    keys = "busybox sh -c /bin/hello-pie\n"
    for ch in keys:
        qcode = {"\n": "ret", " ": "spc", "/": "slash", "-": "minus"}.get(ch, ch)
        ex("send-key", {"keys": [{"type": "qcode", "data": qcode}]})
        time.sleep(0.35)
    time.sleep(6)
    for hmp in ("info registers", "x/20i $pc", "info status"):
        r = ex("human-monitor-command", {"command-line": hmp})
        print(f"===== {hmp} =====")
        print(r.get("return", r))
    s.close()
finally:
    p.terminate()
    try: p.wait(timeout=5)
    except Exception: p.kill()
print("===== serial (tail) =====")
print(open(serial, errors="replace").read()[-2000:])
