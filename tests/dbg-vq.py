#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: diagnostico da fila virtio-gpu (resolvido)
"""Diagnostico da fila virtio-gpu: boota, roda xfbdev, espera o primeiro
[vG] vq_wait timeout e despeja a memoria da fila de controle via QMP
pmemsave. Interpreta desc/avail/used + struct CTRLQ (last_used, free_top).

Uso: python3 tests/dbg-vq.py [--seconds N] [--keys "xfbdev\n"]
Enderecos (CTRLQ_MEM, CTRLQ, SCANOUT_PIXELS) lidos de `nm build/kernel.elf`
a cada execucao, porque o layout BSS muda a cada build.
"""
import json, os, re, socket, struct, subprocess, sys, time

QMP_SOCK = "/tmp/qmp-vq.sock"
LOG = "build/serial-dbg-vq.log"
QSIZE = 256

def nm_addrs():
    out = subprocess.check_output(["nm", "build/kernel.elf"], text=True)
    addrs = {}
    for line in out.splitlines():
        m = re.match(r"([0-9a-f]+) [a-zA-Z] .*virtio_gpu(\d+)(CTRLQ_MEM|SCANOUT_PIXELS|CTRLQ)$", line)
        if m:
            addrs[m.group(3)] = int(m.group(1), 16)
    for k in ("CTRLQ_MEM", "CTRLQ", "SCANOUT_PIXELS"):
        if k not in addrs:
            raise RuntimeError("simbolo nao achado no nm: " + k)
    return addrs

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

def parse_queue(qmem, ctrlq):
    desc_off = 0
    avail_off = QSIZE * 16  # 4096
    used_off = (avail_off + 4 + QSIZE * 2 + 3) & ~3  # 4612
    avail_flags, avail_idx = struct.unpack_from("<HH", qmem, avail_off)
    avail_ring = struct.unpack_from("<256H", qmem, avail_off + 4)
    used_flags, used_idx = struct.unpack_from("<HH", qmem, used_off)
    used_ring = []
    for i in range(QSIZE):
        eid, elen = struct.unpack_from("<II", qmem, used_off + 4 + i * 8)
        used_ring.append((eid, elen))
    print(f"avail: flags={avail_flags} idx={avail_idx} (posted={avail_idx})")
    print(f"used:  flags={used_flags} idx={used_idx} (completed={used_idx})")
    print(f"pendentes (avail-used) = {(avail_idx - used_idx) & 0xFFFF}")
    # descritores postados mas nao completados
    pend = (avail_idx - used_idx) & 0xFFFF
    for k in range(min(pend, 8)):
        ai = (used_idx + k) % QSIZE
        head = avail_ring[ai]
        daddr, dlen, dflags, dnext = struct.unpack_from("<QIHH", qmem, desc_off + head * 16)
        print(f"  pend[{k}] avail_slot={ai} head_desc={head} addr=0x{daddr:x} len={dlen} flags={dflags} next={dnext}")
        if dflags & 1 and dnext < QSIZE:
            raddr, rlen, rflags, rnext = struct.unpack_from("<QIHH", qmem, desc_off + dnext * 16)
            print(f"      resp desc={dnext} addr=0x{raddr:x} len={rlen} flags={rflags}")
    # struct VirtQueue: imprime os primeiros u64s crus (o rustc pode
    # reordenar campos; os ponteiros desc/avail/used identificam o layout)
    qwords = struct.unpack_from("<10Q", ctrlq, 0)
    print("CTRLQ u64[0..10]:", [hex(x) for x in qwords])
    # last_used: procura um u16 igual a used_idx ou used_idx-1 perto do
    # inicio do struct (campos size/next_desc/last_used/notify_off)
    u16s = struct.unpack_from("<32H", ctrlq, 24)
    print("CTRLQ u16[24..56]:", list(u16s))
    # descritores: lista todos com next invalido (>=256) e os 4 primeiros
    bad_next = []
    for di in range(QSIZE):
        _a, _l, _f, _n = struct.unpack_from("<QIHH", qmem, desc_off + di * 16)
        if _f != 0 and _n >= QSIZE:
            bad_next.append((di, hex(_a), _l, _f, _n))
    print(f"descs com next invalido: {bad_next[:8]} (total {len(bad_next)})")
    # ultimos heads postados (avail) e ultimas completions (used)
    print("avail_ring ultimos 8:", [avail_ring[(avail_idx - 1 - k) % QSIZE] for k in range(8)])
    print("used_ring ultimos 4:", [(used_ring[(used_idx - 1 - k) % QSIZE]) for k in range(4)])

def main():
    seconds = 45
    keys = "xfbdev\n"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--keys":
            keys = sys.argv[i + 1]
    addrs = nm_addrs()
    print("addrs:", {k: hex(v) for k, v in addrs.items()})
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
    keymap = {c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789 \n"}
    for ch in keys:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    # espera o primeiro timeout do vq_wait (ou ate seconds)
    t0 = time.time()
    saw_timeout = False
    while time.time() - t0 < seconds:
        try:
            log = open(LOG, "rb").read()
            if b"vq_wait timeout" in log:
                saw_timeout = True
                break
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    print("timeout visto:", saw_timeout)
    # dump 1: fila + struct
    for tag in ("1", "2"):
        q.cmd({"execute": "pmemsave", "arguments": {"val": addrs["CTRLQ_MEM"], "size": 16384, "filename": f"/tmp/vq-mem-{tag}.bin"}})
        q.cmd({"execute": "pmemsave", "arguments": {"val": addrs["CTRLQ"], "size": 1200, "filename": f"/tmp/vq-ctrlq-{tag}.bin"}})
        qmem = open(f"/tmp/vq-mem-{tag}.bin", "rb").read()
        ctrlq = open(f"/tmp/vq-ctrlq-{tag}.bin", "rb").read()
        print(f"--- dump {tag} ---")
        parse_queue(qmem, ctrlq)
        if tag == "1":
            time.sleep(5)
    # fb: confirma o stipple no inicio do SCANOUT_PIXELS
    q.cmd({"execute": "pmemsave", "arguments": {"val": addrs["SCANOUT_PIXELS"], "size": 1280 * 800 * 4, "filename": "/tmp/vq-fb.bin"}})
    data = open("/tmp/vq-fb.bin", "rb").read()
    black = white = other = 0
    for i in range(0, len(data), 4):
        b, g, r, a = data[i], data[i+1], data[i+2], data[i+3]
        if r < 30 and g < 30 and b < 30:
            black += 1
        elif r > 225 and g > 225 and b > 225:
            white += 1
        else:
            other += 1
    print(f"fb SCANOUT_PIXELS: pretos={black} brancos={white} outros={other}")
    r = q.cmd({"execute": "screendump", "arguments": {"filename": "build/screen-dbg-vq.png"}})
    print("screendump:", r)
    q.cmd({"execute": "quit"})
    p.wait()

if __name__ == "__main__":
    main()
