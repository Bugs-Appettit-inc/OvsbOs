#!/usr/bin/env python3
# SUITE: extra
# SUITE-NOTE: ferramenta de diagnostico (pmemsave do fb + stipple)
"""Le o framebuffer do ORRA via QMP pmemsave e verifica o stipple do X.
Uso: python3 tests/dbg-fb.py [--seconds N] [--keys "xfbdev\n"]
O fb virtio-gpu (scanout em BSS) esta em 0x9d6f1b8 (ver [VESA] buf= no log),
1280x800x32 = 4096000 bytes. QEMU: -m 1024, -vga virtio.
"""
import json, os, socket, subprocess, sys, time

FB_PHYS = 0x9E5F1B8  # atualizado 2026-12-04: mudou com o TMP_MAX_SIZE 64K
FB_SIZE = 1280 * 800 * 4
QMP_SOCK = "/tmp/qmp-fb.sock"
DUMP = "/tmp/fb-dump.bin"

def qmp_connect():
    for _ in range(100):
        try:
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            s.connect(QMP_SOCK)
            return s
        except FileNotFoundError:
            time.sleep(0.1)
    raise RuntimeError("sem QMP")

def qmp_cmd(s, cmd):
    s.sendall((json.dumps(cmd) + "\n").encode())
    buf = b""
    while b"\n" not in buf:
        buf += s.recv(65536)
    return json.loads(buf.decode())

def main():
    seconds = 60
    keys = "xfbdev\n"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--keys":
            keys = sys.argv[i + 1]
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:build/serial-dbg-fb.log",
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    s = qmp_connect()
    qmp_cmd(s, {"execute": "qmp_capabilities"})
    # espera o shell subir (prompt no log serial) antes de digitar
    for _ in range(300):
        try:
            log = open("build/serial-dbg-fb.log", "rb").read()
            if b"Ovsb Shell" in log:
                break
        except FileNotFoundError:
            pass
        time.sleep(0.2)
    # envia as teclas (usa send-key por caractere; minusculas apenas)
    keymap = {}
    for c in "abcdefghijklmnopqrstuvwxyz0123456789 \n":
        keymap[c] = c
    for ch in keys:
        if ch == "\n":
            qmp_cmd(s, {"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            qmp_cmd(s, {"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    time.sleep(seconds)
    r = qmp_cmd(s, {"execute": "pmemsave", "arguments": {"val": FB_PHYS, "size": FB_SIZE, "filename": DUMP}})
    print("pmemsave:", r)
    qmp_cmd(s, {"execute": "quit"})
    p.wait()
    # analisa o dump
    data = open(DUMP, "rb").read()
    print("dump bytes:", len(data))
    import struct
    # stipple -retro: xadrez preto/branco 2x2? conta px pretos/brancos e
    # verifica padrao xadrez nas primeiras linhas
    black = white = other = 0
    for i in range(0, len(data), 4):
        b, g, r, a = data[i], data[i+1], data[i+2], data[i+3]
        if r < 30 and g < 30 and b < 30:
            black += 1
        elif r > 225 and g > 225 and b > 225:
            white += 1
        else:
            other += 1
    print(f"px pretos={black} brancos={white} outros={other} total={len(data)//4}")
    # primeira linha (y=0): amostra de 16 px
    row0 = [struct.unpack_from("<I", data, i*4)[0] for i in range(16)]
    print("linha0 px0..15:", [hex(x) for x in row0])

if __name__ == "__main__":
    main()
