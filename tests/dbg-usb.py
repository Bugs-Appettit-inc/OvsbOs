#!/usr/bin/env python3
"""dbg-usb.py — validacao do USB xHCI (Fase 5 item 17).

Boot A: usbtest (lista 3 dispositivos por ioctl + tecla HID via
  /dev/usbhid; a tecla vem do QMP send-key) + sndtest + nettest +
  tmpfstest + ext2test completo + addrtest + echo hi (desktop).
Boot B: ext2test verify (persistencia entre reboots) + egl-test.

QEMU: qemu-xhci + usb-kbd + usb-mouse + pendrive usb-storage
(16M, listado na enumeracao — sem BOT, nao e usavel), virtio-blk
(disco ext2 64M), AC97 (wav p/ prova de audio no host),
virtio-net (user, hostfwd p/ o TCP do nettest).

A prova do USB esta no framebuffer (st): o harness salva os PNGs
e o agente confere "USBTEST PASS devs=3 key=<c>" no -A-usb.
O serial log traz a enumeracao do kernel ([USB] dev slot=...).

Uso: python3 tests/dbg-usb.py [--only-a|--only-b] [--skip-egl]
     [--seconds N] [--mkfs]
"""

import json
import math
import os
import socket
import subprocess
import sys
import time
import wave

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "prints", "usb")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/usb-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-usb.log")
DISK = os.path.join(HERE, "..", "build", "usb-disk.raw")
STICK = os.path.join(HERE, "..", "build", "usb-stick.raw")
WAV_A = os.path.join(OUT, "usb-a.wav")
WAV_B = os.path.join(OUT, "usb-b.wav")
HOSTFWD_PORT = 18080
# O scanout real e 640x400 (stride 640): o dump 1280x800 "dobra" a
# tela (duas metades com linhas intercaladas). Confirmado nos fb.bin
# do tmpfs e do net — o 640x400 decodifica limpo.
W, H = 640, 400


def read_log():
    try:
        with open(LOG, "rb") as f:
            return f.read().decode(errors="replace")
    except FileNotFoundError:
        return ""


def nm_addrs():
    r = subprocess.run(
        ["nm", "build/kernel.elf"], capture_output=True, text=True, cwd=os.path.join(HERE, "..")
    )
    out = {}
    for line in r.stdout.splitlines():
        p = line.split()
        if len(p) == 3 and p[2].endswith("SCANOUT_PIXELS"):
            out["SCANOUT_PIXELS"] = int(p[0], 16)
    return out


class QMP:
    def __init__(self):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(QMP_SOCK)
                break
            except OSError:
                time.sleep(0.2)
        self.f = self.s.makefile("rw")
        self.f.readline()

    def cmd(self, obj):
        self.f.write(json.dumps(obj) + "\n")
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                raise RuntimeError("QMP fechado")
            d = json.loads(line)
            if "return" in d or "error" in d:
                return d


def wait_for(marker, seconds, count=1):
    t0 = time.time()
    while time.time() - t0 < seconds:
        if read_log().count(marker) >= count:
            return True
        time.sleep(2)
    return False


def type_cmd(q, text):
    keymap = {
        "-": "minus",
        "/": "slash",
        " ": "spc",
        ".": "dot",
        "_": "shift-minus",
        "=": "equal",
    }
    for ch in text:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": keymap[ch]}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.08)


def send_key(q, key):
    """Uma tecla solta (vai p/ o PS/2 e p/ o USB ao mesmo tempo)."""
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": key}]}})
    time.sleep(0.3)


def dump_fb(q, fb, suffix):
    fbdump = os.path.join(OUT, suffix + "-fb.bin")
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": fbdump}})
    q.cmd({"execute": "screendump", "arguments": {"filename": os.path.join(OUT, suffix + "-screen.png")}})
    from PIL import Image
    raw = open(fbdump, "rb").read()
    im = Image.new("RGB", (W, H))
    px = im.load()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(os.path.join(OUT, suffix + "-fb.png"))
    print("fb salvo:", os.path.join(OUT, suffix + "-fb.png"), flush=True)


def mkdisk(use_mkfs=False):
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "64M", DISK], check=True)
    if use_mkfs:
        print("disco zerado (sem mke2fs):", DISK, os.path.getsize(DISK), "bytes", flush=True)
        return
    r = subprocess.run(["mke2fs", "-t", "ext2", "-F", "-q", DISK],
                       capture_output=True, text=True)
    print("mke2fs rc:", r.returncode, (r.stderr or "").strip().splitlines()[-1:], flush=True)
    assert r.returncode == 0
    print("disco criado:", DISK, os.path.getsize(DISK), "bytes", flush=True)
    if not os.path.exists(STICK):
        subprocess.run(["truncate", "-s", "16M", STICK], check=True)
        print("pendrive criado:", STICK, os.path.getsize(STICK), "bytes", flush=True)


# ---- Analise do WAV (prova de audio no host, igual ao dbg-snd) ----

def goertzel_power(samples, freq, fs):
    """Potencia (Goertzel) de `freq` nos samples (mono, int16)."""
    n = len(samples)
    if n == 0:
        return 0.0
    coeff = 2.0 * math.cos(2.0 * math.pi * freq / fs)
    s1 = 0.0
    s2 = 0.0
    for x in samples:
        s0 = x + coeff * s1 - s2
        s2 = s1
        s1 = s0
    power = s1 * s1 + s2 * s2 - coeff * s1 * s2
    return power / (n * n)


def analyze_wav(path):
    """Classifica blocos de 0,5 s do WAV como 440 Hz / 880 Hz /
    silencio e confere a ordem (440 antes de 880).
    Devolve (ok, relatorio)."""
    if not os.path.exists(path):
        return False, "WAV nao existe (o guest nao abriu o audio)"
    try:
        w = wave.open(path, "rb")
    except Exception as e:
        return False, f"WAV ilegivel: {e}"
    nch = w.getnchannels()
    sw = w.getsampwidth()
    fs = w.getframerate()
    nframes = w.getnframes()
    raw = w.readframes(nframes)
    w.close()
    if nframes == 0 or sw != 2:
        return False, f"WAV vazio ou formato inesperado ({nframes} frames, {sw} bytes/amostra)"
    import struct
    total = nframes * nch
    vals = struct.unpack("<%dh" % total, raw)
    mono = [(vals[i] + (vals[i + 1] if nch > 1 else vals[i])) // 2
            for i in range(0, total, nch)]
    block = fs // 2  # 0,5 s
    timeline = []
    for start in range(0, len(mono) - block + 1, block):
        seg = mono[start:start + block]
        rms = math.sqrt(sum(x * x for x in seg) / len(seg))
        if rms < 500:
            timeline.append(("silencio", rms, 0.0, 0.0))
            continue
        p440 = goertzel_power(seg, 440, fs)
        p880 = goertzel_power(seg, 880, fs)
        label = "440Hz" if p440 >= p880 else "880Hz"
        timeline.append((label, rms, p440, p880))
    t440 = sum(1 for t in timeline if t[0] == "440Hz") * 0.5
    t880 = sum(1 for t in timeline if t[0] == "880Hz") * 0.5
    idx440 = [i for i, t in enumerate(timeline) if t[0] == "440Hz"]
    idx880 = [i for i, t in enumerate(timeline) if t[0] == "880Hz"]
    order_ok = bool(idx440 and idx880 and max(idx440) < min(idx880))
    print(f"WAV: {nframes} frames, {fs} Hz, {nch} ch, duracao {nframes / fs:.2f} s", flush=True)
    for i, (label, rms, p440, p880) in enumerate(timeline):
        print(f"  bloco {i} ({i * 0.5:.1f}-{(i + 1) * 0.5:.1f} s): {label} rms={rms:.0f}",
              flush=True)
    print(f"WAV resumo: 440Hz={t440:.1f} s, 880Hz={t880:.1f} s, ordem 440->880: {order_ok}",
          flush=True)
    ok = t440 >= 1.0 and t880 >= 0.5 and order_ok
    if not ok:
        return False, f"440Hz={t440:.1f} s (quer >= 1,0), 880Hz={t880:.1f} s (quer >= 0,5), ordem={order_ok}"
    return True, f"440Hz {t440:.1f} s -> 880Hz {t880:.1f} s, ordem OK"


def boot(fb, seconds, wav):
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    if os.path.exists(wav):
        os.remove(wav)
    subprocess.run(["pkill", "-f", "Xvfb :99"], stderr=subprocess.DEVNULL)
    time.sleep(1)
    xvfb = subprocess.Popen(["Xvfb", ":99", "-screen", "0", "1280x800x24"],
                            stdout=open("/tmp/xvfb.log", "w"), stderr=subprocess.STDOUT)
    time.sleep(2)
    env = dict(os.environ, DISPLAY=":99")
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-display", "gtk,gl=on", "-device", "virtio-gpu-gl-pci",
        "-drive", "file=" + DISK + ",if=virtio,format=raw",
        "-device", "qemu-xhci,id=xhci",
        "-device", "usb-kbd,bus=xhci.0,id=usbkbd",
        "-device", "usb-mouse,bus=xhci.0,id=usbmouse",
        "-drive", "file=" + STICK + ",if=none,id=usbstick,format=raw",
        "-device", "usb-storage,bus=xhci.0,drive=usbstick",
        "-device", "AC97,audiodev=snd0",
        "-audiodev", f"wav,id=snd0,path={wav}",
        "-netdev", f"user,id=net0,hostfwd=tcp::{HOSTFWD_PORT}-:8080",
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-usb.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:", open("/tmp/qemu-usb.err").read(), flush=True)
        xvfb.terminate()
        return None, None, None
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    ok = wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        return None, None, None
    time.sleep(20)  # deixa o desktop assentar
    return p, q, xvfb


def shutdown(p, q, xvfb, expect_exc=0):
    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    log = read_log()
    # EXC esperado: 1 no boot A (segfault DELIBERADO do addrtest TESTE2).
    # No boot B o addrtest nao roda: 0 esperado.
    print(f"EXC count: {log.count('EXC vec')} ({expect_exc} esperado)", flush=True)
    print("SEGFAULT count:", log.count("SEGFAULT"), flush=True)
    print("[USB] linhas:", [l for l in log.splitlines() if "[USB]" in l], flush=True)
    print("[EXT2] mount OK count:", log.count("[EXT2] mount OK"), flush=True)
    print("[EXT2] umount OK count:", log.count("[EXT2] umount OK"), flush=True)
    print("[EXT2] erros no serial:",
          [l for l in log.splitlines() if "[EXT2]" in l and ("FAIL" in l or "ERR" in l or "timeout" in l)],
          flush=True)
    return log


def host_check():
    """Confere no host o que o ext2test escreveu (boot A)."""
    ok = True
    r = subprocess.run(["e2fsck", "-n", DISK], capture_output=True, text=True)
    print("e2fsck -n rc:", r.returncode, flush=True)
    print((r.stdout or "").strip().splitlines()[-3:], flush=True)
    if r.returncode != 0:
        ok = False

    def debugfs(cmd):
        r = subprocess.run(["debugfs", "-R", cmd, DISK], capture_output=True, text=True)
        return r.stdout

    ls = debugfs("ls -l /testdir")
    print("debugfs ls /testdir:\n" + ls, flush=True)
    for name in ("mundo.txt", "big.bin", "rel.txt", "rel2.txt"):
        if name not in ls:
            print("HOST: falta", name, "em /testdir", flush=True)
            ok = False
    if "sub2" not in ls:
        print("HOST: falta sub2 em /testdir", flush=True)
        ok = False
    mundo = debugfs("cat /testdir/mundo.txt")
    print("debugfs cat mundo.txt:", repr(mundo), flush=True)
    if mundo != "hello":
        print("HOST: mundo.txt diverge (esperado 'hello')", flush=True)
        ok = False
    if os.path.exists("/tmp/ext2-big.bin"):
        os.remove("/tmp/ext2-big.bin")
    r = subprocess.run(["debugfs", "-R", "dump /testdir/big.bin /tmp/ext2-big.bin", DISK],
                       capture_output=True, text=True)
    if not os.path.exists("/tmp/ext2-big.bin"):
        print("HOST: debugfs nao conseguiu extrair big.bin", flush=True)
        ok = False
        print("HOST disk verify:", "PASS" if ok else "FAIL", flush=True)
        return ok
    data = open("/tmp/ext2-big.bin", "rb").read()
    print("debugfs big.bin:", len(data), "bytes", flush=True)
    if len(data) != 65536:
        print("HOST: big.bin com tamanho errado", flush=True)
        ok = False
    elif data[8192:8197] != b"PATCH":
        print("HOST: PATCH nao esta em 8192", flush=True)
        ok = False
    print("HOST disk verify:", "PASS" if ok else "FAIL", flush=True)
    return ok


def main():
    seconds = 240
    only = None
    skip_egl = False
    use_mkfs = False
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        elif a == "--only-a":
            only = "a"
        elif a == "--only-b":
            only = "b"
        elif a == "--skip-egl":
            skip_egl = True
        elif a == "--mkfs":
            use_mkfs = True
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    if only != "b":
        mkdisk(use_mkfs)

    if only != "b":
        print("=== BOOT A: usbtest + sndtest + nettest + tmpfstest + ext2test + addrtest + desktop ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        if use_mkfs:
            type_cmd(q, "mkfs.ext2\n")
            time.sleep(20)
            dump_fb(q, fb, "-A-mkfs")
        # usbtest: lista os dispositivos e espera uma tecla no
        # /dev/usbhid. As teclas de "usbtest\n" ja vao p/ o USB
        # tambem (a fila HID entrega a mais antiga); manda uma
        # tecla a mais depois de ele comecar, p/ exercitar o
        # caminho ao vivo.
        type_cmd(q, "usbtest\n")
        time.sleep(8)
        send_key(q, "x")
        time.sleep(10)
        dump_fb(q, fb, "-A-usb")
        # sndtest: 2 s a 440 Hz + SYNC + 1 s a 880 Hz + SYNC.
        type_cmd(q, "sndtest\n")
        time.sleep(30)
        dump_fb(q, fb, "-A-snd")
        # nettest: DHCP+ping+TCP+UDP+DNS+accept (~10 s).
        type_cmd(q, "nettest\n")
        time.sleep(20)
        dump_fb(q, fb, "-A-net")
        type_cmd(q, "tmpfstest\n")
        time.sleep(60)
        dump_fb(q, fb, "-A-tmpfs")
        type_cmd(q, "ext2test\n")
        ok = wait_for("[EXT2] mount OK", 120, count=2)
        print("boot A: 2x mount OK:", ok, flush=True)
        ok2 = wait_for("[EXT2] umount OK", 60)
        print("boot A: umount OK:", ok2, flush=True)
        time.sleep(15)
        dump_fb(q, fb, "-A-ext2test")
        type_cmd(q, "addrtest\n")
        time.sleep(25)
        dump_fb(q, fb, "-A-addr")
        type_cmd(q, "echo hi\n")
        time.sleep(10)
        dump_fb(q, fb, "-A-echo")
        shutdown(p, q, xvfb, expect_exc=1)
        host_ok = host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        wav_ok, wav_msg = analyze_wav(WAV_A)
        print("RESULTADO boot A (audio):", "PASS" if wav_ok else "FAIL", "-", wav_msg, flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3)", flush=True)
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)", flush=True)

    if only != "a":
        print("=== BOOT B: persistencia entre reboots + egl-test ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_B)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            return
        type_cmd(q, "ext2test verify\n")
        ok = wait_for("[EXT2] mount OK", 120)
        print("boot B: mount OK:", ok, flush=True)
        time.sleep(20)
        dump_fb(q, fb, "-B-verify")
        if not skip_egl:
            type_cmd(q, "egl-test\n")
            time.sleep(120)
            dump_fb(q, fb, "-B-egl")
        shutdown(p, q, xvfb)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
