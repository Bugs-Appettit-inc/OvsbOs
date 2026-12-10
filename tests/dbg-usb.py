#!/usr/bin/env python3
# SUITE: core
"""dbg-usb.py — validacao do USB xHCI (Fase 5 item 17).

Boot A: usbtest (lista 3 dispositivos por ioctl + STOR PASS do
  pendrive + tecla HID via /dev/usbhid; a tecla vem do QMP
  send-key) + passo do mouse USB (input-send-event + diff do fb)
  + sndtest + nettest + tmpfstest + ext2test completo + addrtest
  + echo hi (desktop).
Boot B: ext2test verify (persistencia entre reboots) + usbtest
  verify (persistencia do pendrive) + egl-test.

QEMU: qemu-xhci + usb-kbd + usb-mouse + pendrive usb-storage
(16M, BOT+SCSI via /dev/usbblk), virtio-blk (disco ext2 64M),
AC97 (wav p/ prova de audio no host), virtio-net (user, hostfwd
p/ o TCP do nettest).

A prova do USB esta no framebuffer (st): o harness salva os PNGs
e o agente confere "USBTEST PASS devs=3 key=<c>" + "USBTEST STOR
PASS cap=32768" no -A-usb, o diff do ponteiro no -A-mouse-* e
"USBTEST STOR VERIFY PASS" no -B-usbverify. O serial log traz a
enumeracao do kernel ([USB] dev slot=...) e o host confere o
padrao LCG nos setores 100..107 do usb-stick.raw.

Uso: python3 tests/dbg-usb.py [--only-a|--only-b] [--skip-egl]
     [--seconds N] [--mkfs]
"""

import json
import math
import os
import socket
import subprocess
import sys
import threading
import time
import wave

import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)), "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "prints", "usb")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/usb-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-usb.log")
DISK = os.path.join(HERE, "..", "build", "usb-disk.raw")
STICK = os.path.join(HERE, "..", "build", "usb-stick.raw")
WAV_A = os.path.join(OUT, "usb-a.wav")
WAV_B = os.path.join(OUT, "usb-b.wav")
# Portas por agente (mesma convencao do dbg-init.py): sem as
# variaveis ORRA_*, os defaults abaixo. O hostfwd 18080 fixo colidia
# com o QEMU do agente do item 21 (ovsbk-orra-i21) e o boot morria
# com "Could not set up host forwarding rule" (reval pos-item-23).
HOSTFWD_PORT = int(os.environ.get("ORRA_HOSTFWD_PORT", "18080"))
HTTP_PORT = int(os.environ.get("ORRA_HTTP_PORT", "18081"))
UDP_PORT = int(os.environ.get("ORRA_UDP_PORT", "18082"))
DNS_PORT = int(os.environ.get("ORRA_DNS_PORT", "15353"))
HOST_LOG = os.path.join(OUT, "host-servers.log")
# O scanout real e 640x400 (stride 640): o dump 1280x800 "dobra" a
# tela (duas metades com linhas intercaladas). Confirmado nos fb.bin
# do tmpfs e do net — o 640x400 decodifica limpo.
W, H = 640, 400


def hlog(msg):
    line = f"[{time.strftime('%H:%M:%S')}] {msg}\n"
    with open(HOST_LOG, "a") as f:
        f.write(line)
    print("HOST:", msg, flush=True)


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

    def quit(self):
        """Manda o QEMU sair; se o QMP ja morreu (o QEMU saiu sozinho),
        nao e erro — o chamador ja esta no caminho de falha."""
        try:
            self.cmd({"execute": "quit"})
        except (BrokenPipeError, OSError):
            pass


def wait_for(marker, seconds, count=1):
    t0 = time.time()
    while time.time() - t0 < seconds:
        if read_log().count(marker) >= count:
            return True
        time.sleep(2)
    return False


def type_cmd(q, text):
    # Delega p/ a implementacao unica em tests/dbg-init.py (item 38):
    # a copia local nao tinha os acordes com shift (>, |, $, ...) e
    # digitava a 0,08 s/tecla sem retry — o redirect sumia e o QMP
    # rejeitava o qcode invalido em silencio. Ritmo adaptativo +
    # retry agora vivem num so lugar.
    return base.type_cmd(q, text)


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
    return im


def fb_diff(im1, im2):
    """Pixels diferentes entre dois fb (RGB 640x400).
    Devolve (n, bbox) — bbox = (x0, y0, x1, y1) ou None se igual."""
    from PIL import ImageChops
    d = ImageChops.difference(im1.convert("RGB"), im2.convert("RGB"))
    bbox = d.getbbox()
    if bbox is None:
        return 0, None
    h = d.convert("L").histogram()
    return sum(h[1:]), bbox


def stick_check():
    """Confere no host o padrao LCG que o usbtest escreveu nos
    setores 100..107 do pendrive (Boot A). O padrao e o do
    blktest.c/usbtest.c: seed (s+1)*2654435761, LCG 64-bit
    x = x*1103515245+12345, byte = (x>>16)&0xFF."""
    if not os.path.exists(STICK):
        print("HOST stick: pendrive nao existe", flush=True)
        return False
    data = open(STICK, "rb").read()
    if len(data) < 108 * 512:
        print("HOST stick: arquivo curto", len(data), flush=True)
        return False
    mask = (1 << 64) - 1
    for s in range(100, 108):
        x = ((s + 1) * 2654435761) & mask
        for i in range(512):
            x = (x * 1103515245 + 12345) & mask
            want = (x >> 16) & 0xFF
            got = data[s * 512 + i]
            if got != want:
                print(f"HOST stick: setor {s} byte {i}: got={got} want={want}", flush=True)
                print("HOST stick verify: FAIL", flush=True)
                return False
    print("HOST stick verify: PASS (setores 100..107 com o padrao LCG)", flush=True)
    return True


# ---- Servidores do host (copiados do dbg-net.py) ----
# O nettest precisa deles: TCP faz HTTP GET p/ 10.0.2.2:18081, UDP
# ecoa em 10.0.2.2:18082, DNS (TCP, o UDP p/ o host e bloqueado
# neste sandbox) em 10.0.2.2:15353. Sem eles o TCP falha com
# ECONNREFUSED (-111) — o guest chega no host (DHCP+PING OK), mas
# nao ha ninguem ouvindo. O dbg-usb.py nasceu sem eles; o FAIL do
# nettest no Boot A era isso, nao regressao da rede.

def http_server(stop):
    """TCP 18081: responde HTTP/1.0 200 fixo e fecha (o guest pede GET /)."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", HTTP_PORT))
    srv.listen(4)
    srv.settimeout(1.0)
    hlog(f"HTTP server ouvindo em 0.0.0.0:{HTTP_PORT}")
    while not stop.is_set():
        try:
            c, a = srv.accept()
        except socket.timeout:
            continue
        except OSError:
            break
        data = c.recv(1024)
        hlog(f"HTTP request de {a}: {data[:40]!r}")
        c.sendall(b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\nHELLO")
        c.close()
        hlog("HTTP 200 enviado")
    srv.close()


def udp_echo_server(stop):
    """UDP 18082: devolve o que recebe (echo)."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    srv.bind(("0.0.0.0", UDP_PORT))
    srv.settimeout(1.0)
    hlog(f"UDP echo ouvindo em 0.0.0.0:{UDP_PORT}")
    while not stop.is_set():
        try:
            data, a = srv.recvfrom(2048)
        except socket.timeout:
            continue
        except OSError:
            break
        hlog(f"UDP echo de {a}: {data!r}")
        srv.sendto(data, a)
    srv.close()


def build_dns_resp(data):
    """Monta a resposta DNS A 93.184.216.34 p/ a query `data` (id e
    question ecoados, nome da resposta comprimido 0xC00C)."""
    qid = data[0:2]
    resp = qid + bytes.fromhex("8180")
    resp += (1).to_bytes(2, "big") + (1).to_bytes(2, "big")
    resp += (0).to_bytes(2, "big") + (0).to_bytes(2, "big")
    resp += data[12:]  # question ecoada
    resp += bytes.fromhex("c00c")  # nome comprimido (-> offset 12)
    resp += (1).to_bytes(2, "big") + (1).to_bytes(2, "big")
    resp += (60).to_bytes(4, "big") + (4).to_bytes(2, "big")
    resp += bytes([93, 184, 216, 34])
    return resp


def dns_server(stop):
    """UDP 15353: servidor DNS minimo — responde A com 93.184.216.34
    (example.com) p/ qualquer query, ecoando id e question, com o nome
    da resposta comprimido (ponteiro 0xC00C — exercita o parse do
    guest). O DNS embutido do slirp (10.0.2.3) nao funciona neste
    sandbox (UDP de saida bloqueado no host, EPERM)."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    srv.bind(("0.0.0.0", DNS_PORT))
    srv.settimeout(1.0)
    hlog(f"DNS server ouvindo em 0.0.0.0:{DNS_PORT}")
    while not stop.is_set():
        try:
            data, a = srv.recvfrom(2048)
        except socket.timeout:
            continue
        except OSError:
            break
        if len(data) < 12:
            continue
        resp = build_dns_resp(data)
        hlog(f"DNS query de {a}: id={data[0:2].hex()} -> A 93.184.216.34")
        srv.sendto(resp, a)
    srv.close()


def dns_server_tcp(stop):
    """TCP 15353: DNS-over-TCP (RFC 7766) — le 2 bytes de tamanho +
    query, responde 2 bytes de tamanho + resposta. E o caminho que o
    guest usa (o UDP p/ o host e bloqueado neste sandbox)."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", DNS_PORT))
    srv.listen(4)
    srv.settimeout(1.0)
    hlog(f"DNS-TCP ouvindo em 0.0.0.0:{DNS_PORT}")
    while not stop.is_set():
        try:
            c, a = srv.accept()
        except socket.timeout:
            continue
        except OSError:
            break
        try:
            c.settimeout(5)
            hdr = b""
            while len(hdr) < 2:
                chunk = c.recv(2 - len(hdr))
                if not chunk:
                    break
                hdr += chunk
            if len(hdr) != 2:
                continue
            n = int.from_bytes(hdr, "big")
            q = b""
            while len(q) < n:
                chunk = c.recv(n - len(q))
                if not chunk:
                    break
                q += chunk
            if len(q) != n or len(q) < 12:
                continue
            resp = build_dns_resp(q)
            hlog(f"DNS-TCP query de {a}: id={q[0:2].hex()} -> A 93.184.216.34")
            c.sendall(len(resp).to_bytes(2, "big") + resp)
        except OSError:
            pass
        finally:
            c.close()
    srv.close()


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
    # O pendrive e SEMPRE recriado (zerado) no Boot A: o padrao LCG
    # que o usbtest escreve nos setores 100..107 e a unica fonte
    # dele — o `usbtest verify` do Boot B prova a persistencia
    # entre reboots (se o stick viesse de um run antigo, o verify
    # passaria mesmo com o write do Boot A quebrado). truncate
    # sozinho nao zera um arquivo existente: remove antes.
    if os.path.exists(STICK):
        os.remove(STICK)
    subprocess.run(["truncate", "-s", "16M", STICK], check=True)
    print("pendrive criado (zerado):", STICK, os.path.getsize(STICK), "bytes", flush=True)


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


def login_greeter(q, user="root", password="orra", seconds=60, count=1):
    """Item 23: login pelo login_greeter compartilhado do
    tests/dbg-init.py (espera o greeter pintar + 3 tentativas +
    verify de 180 s). A versao antiga deste arquivo esperava o
    greeter so 60 s e digitava 1 s apos o marcador, sem esperar
    pintar — sob TCG o boot ate o greeter passa de 60 s e as
    teclas se perdiam."""
    base.set_serial_log(os.path.abspath(LOG))
    return base.login_greeter(q, user=user, password=password, count=count)

def boot(fb, seconds, wav):
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    if os.path.exists(wav):
        os.remove(wav)
    # Display proprio por run (item 38): o :98 fixo + pkill
    # matava o Xvfb de outros agentes (e o deles matava o
    # nosso QEMU gtk no meio do boot). O runner passa :96.
    xvfb_display = os.environ.get("ORRA_XVFB_DISPLAY", ":98")
    subprocess.run(["pkill", "-f", "Xvfb " + xvfb_display],
                   stderr=subprocess.DEVNULL)
    time.sleep(1)
    xvfb = subprocess.Popen(["Xvfb", xvfb_display, "-screen", "0", "1280x800x24"],
                            stdout=open("/tmp/xvfb.log", "w"), stderr=subprocess.STDOUT)
    time.sleep(2)
    env = dict(os.environ, DISPLAY=xvfb_display)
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
    # Item 23: greeter antes do desktop — auto-login como root.
    # Se o login falhar, o wait do "desktop iniciado" expira.
    login_greeter(q)
    ok = wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.quit()
        p.wait()
        xvfb.terminate()
        return None, None, None
    time.sleep(20)  # deixa o desktop assentar
    # Item 23: espera a sessao ficar pronta p/ receber teclas (o
    # marcador XSESSION sai depois do xfocus) + " \n" sacrificavel
    # — sem isso o 1o comando se perdia.
    base.set_serial_log(os.path.abspath(LOG))
    base.wait_desktop_ready(q)
    return p, q, xvfb


def shutdown(p, q, xvfb, expect_exc=0):
    q.quit()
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

    # Servidores do host (o Boot A precisa deles p/ o nettest).
    stop = threading.Event()
    if only != "b":
        if os.path.exists(HOST_LOG):
            os.remove(HOST_LOG)
        t_http = threading.Thread(target=http_server, args=(stop,), daemon=True)
        t_udp = threading.Thread(target=udp_echo_server, args=(stop,), daemon=True)
        t_dns = threading.Thread(target=dns_server, args=(stop,), daemon=True)
        t_dnstcp = threading.Thread(target=dns_server_tcp, args=(stop,), daemon=True)
        t_http.start()
        t_udp.start()
        t_dns.start()
        t_dnstcp.start()
        time.sleep(1)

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
        # usbtest: lista os dispositivos, testa o pendrive e espera
        # uma tecla no /dev/usbhid. A tecla ja vem na fila: as
        # teclas de "usbtest\n" chegam pelo USB e o poll do usbtest
        # devolve a mais antiga ('u') — NAO mandar tecla extra
        # depois, porque o usbtest ja saiu e ela cairia no shell
        # (foi o que gerou "xsndtest: not found" no Boot A).
        # Um echo curto ANTES absorve a 1a tecla, que pode se perder
        # sob TCG (o "usbtest" virou "sbtest" e o pendrive ficou
        # zerado). Digitar o usbtest 2x nao serve aqui (a 2a
        # digitacao cairia no shell / na fila do usbhid).
        type_cmd(q, "echo ok\n")
        time.sleep(3)
        type_cmd(q, "usbtest\n")
        time.sleep(15)
        dump_fb(q, fb, "-A-usb")
        # Mouse USB: move o ponteiro +100 px no X (input-send-event
        # broadcast rel x) e confere o diff do fb + a injecao HID
        # no serial ([USB] mouse inj). O broadcast tambem chega no
        # PS/2, mas a sonda provou um unico deslocamento de ~100 px
        # (bbox ~106) — se os dois caminhos movessem, seriam ~200.
        inj_antes = read_log().count("[USB] mouse inj")
        im_antes = dump_fb(q, fb, "-A-mouse-before")
        r = q.cmd({"execute": "input-send-event",
                   "arguments": {"events": [{"type": "rel", "data": {"axis": "x", "value": 100}}]}})
        print("input-send-event (mouse):", r, flush=True)
        time.sleep(3)
        im_depois = dump_fb(q, fb, "-A-mouse-after")
        npx, bbox = fb_diff(im_antes, im_depois)
        inj_depois = read_log().count("[USB] mouse inj")
        print(f"RESULTADO boot A (mouse): inj={inj_depois - inj_antes} px={npx} bbox={bbox}",
              flush=True)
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
        stick_ok = stick_check()
        print("RESULTADO boot A (stick):", "PASS" if stick_ok else "FAIL", flush=True)
        wav_ok, wav_msg = analyze_wav(WAV_A)
        print("RESULTADO boot A (audio):", "PASS" if wav_ok else "FAIL", "-", wav_msg, flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3 + STOR PASS)", flush=True)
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
        # usbtest verify: rele o padrao do pendrive (persistencia
        # entre reboots — o stick foi zerado no Boot A e o padrao
        # so existe la se o write do Boot A funcionou).
        type_cmd(q, "usbtest verify\n")
        time.sleep(15)
        dump_fb(q, fb, "-B-usbverify")
        print("RESULTADO boot B (usb-stor): ver o PNG -B-usbverify (USBTEST STOR VERIFY PASS)", flush=True)
        if not skip_egl:
            type_cmd(q, "egl-test\n")
            time.sleep(120)
            dump_fb(q, fb, "-B-egl")
        shutdown(p, q, xvfb)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
