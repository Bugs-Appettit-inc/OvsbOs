#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: debug do spin do hello-pie (item 8, resolvido)
"""Debug do spin do hello-pie, parte 2: pmemsave das regioes
relevantes (imagem carregada, stack do usuario, RIP) p/ comparar
com o arquivo e inspecionar o auxv."""
import json, os, socket, subprocess, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BUILD = os.path.join(ROOT, "build")
serial = os.path.join(BUILD, "serial-pie2.log")
qmp_sock = os.path.join(BUILD, "qmp.sock")
for f in (serial, qmp_sock):
    try: os.unlink(f)
    except FileNotFoundError: pass

cmd = ["qemu-system-x86_64", "-cdrom", os.path.join(BUILD, "ovsbos-orra.iso"),
       "-serial", f"file:{serial}", "-m", "256", "-display", "none",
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
    for ch in "busybox sh -c /bin/hello-pie\n":
        qcode = {"\n": "ret", " ": "spc", "/": "slash", "-": "minus"}.get(ch, ch)
        ex("send-key", {"keys": [{"type": "qcode", "data": qcode}]})
        time.sleep(0.35)
    time.sleep(5)
    print("regs:", ex("human-monitor-command", {"command-line": "info registers"}).get("return", "")[:400])
    dumps = [
        ("pie-img0", 0x10000000, 0x1400),
        ("pie-img1", 0x10201e30, 0x1000),
        ("pie-rip", 0x1019c700, 0x100),
        ("pie-stack", 0x0403f000, 0x1000),
    ]
    for name, addr, size in dumps:
        fn = os.path.join("/tmp", f"{name}.bin")
        r = ex("pmemsave", {"val": addr, "size": size, "filename": fn})
        print(name, hex(addr), size, "->", r)
    s.close()
finally:
    p.terminate()
    try: p.wait(timeout=5)
    except Exception: p.kill()
