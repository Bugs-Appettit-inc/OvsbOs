#!/usr/bin/env python3
# SUITE: core
"""dbg-windows.py — validacao do item 35 (Fase 6): tudo em janelas.

Boot A: (1) /bin/gb (fb) barrado com o desktop no ar (mmap negado
  pelo display reivindicado); (2) gbx abre a janela do Game Boy no X
  (rosto do dmg-acid2, escala 3x na tela 640x480); (3) teclas chegam
  pela janela (log /tmp/gbx-keys) e o Esc sai limpo; (4) matar o
  shell (pid do log do init) com o desktop no ar: o shell renasce sem
  mapear o fb0 (fix do `m > 0`) e o desktop segue; (5) regressao
  completa: mouse USB + sndtest + nettest + tmpfstest + ext2test +
  addrtest + usbtest + echo hi (desktop).
Boot B: ext2test verify (persistencia entre reboots) + usbtest
  verify (persistencia do pendrive) + egl-test. O egl-test continua
  PASS, mas o passo 11 (copia do triangulo p/ o fb0) e pulado com o
  display reivindicado — o triangulo segue provado pelo readback do
  passo 10 (impresso no st).

QEMU: igual ao dbg-proc.py (qemu-xhci + usb-kbd + usb-mouse +
pendrive usb-storage 16M, virtio-blk disco ext2 64M, AC97, virtio-net
user). O host roda os servidores do nettest (HTTP/UDP/DNS-TCP).

Uso: python3 tests/dbg-windows.py [--only-a|--only-b]
     [--skip-egl] [--seconds N] [--mkfs]
"""

import json
import math
import os
import re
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
OUT = os.path.join(HERE, "..", "prints", "win")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/win-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-win.log")
DISK = os.path.join(HERE, "..", "build", "win-disk.raw")
STICK = os.path.join(HERE, "..", "build", "win-stick.raw")
WAV_A = os.path.join(OUT, "win-a.wav")
WAV_B = os.path.join(OUT, "win-b.wav")
WAV_C = os.path.join(OUT, "win-c.wav")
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


def count_dmg(im):
    """Pixels com as cores exatas da paleta DMG do Game Boy."""
    dmg = {(0x9B, 0xBC, 0x0F), (0x8B, 0xAC, 0x0F), (0x30, 0x62, 0x30), (0x0F, 0x38, 0x0F)}
    px = im.load()
    n = 0
    for y in range(H):
        for x in range(W):
            if px[x, y] in dmg:
                n += 1
    return n


def dmg_bbox(im):
    """bbox dos pixels DMG (x0, y0, x1, y1) ou None."""
    dmg = {(0x9B, 0xBC, 0x0F), (0x8B, 0xAC, 0x0F), (0x30, 0x62, 0x30), (0x0F, 0x38, 0x0F)}
    px = im.load()
    x0, y0, x1, y1 = W, H, -1, -1
    for y in range(H):
        for x in range(W):
            if px[x, y] in dmg:
                if x < x0: x0 = x
                if x > x1: x1 = x
                if y < y0: y0 = y
                if y > y1: y1 = y
    if x1 < 0:
        return None
    return (x0, y0, x1, y1)


def send_key(q, key):
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": key}]}})


def shell_pid():
    """Pid do shell (servico do init) lido do serial."""
    m = re.search(r"INIT: servico shell pid=(\d+)", read_log())
    return int(m.group(1)) if m else None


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


# ---- Servidores do host (copiados do dbg-init.py) ----
# O nettest precisa deles: TCP faz HTTP GET p/ 10.0.2.2:18081, UDP
# ecoa em 10.0.2.2:18082, DNS (TCP, o UDP p/ o host e bloqueado
# neste sandbox) em 10.0.2.2:15353. Sem eles o TCP falha com
# ECONNREFUSED (-111) — o guest chega no host (DHCP+PING OK), mas
# nao ha ninguem ouvindo.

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
    guest)."""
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
    query, responde 2 bytes de tamanho + resposta."""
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
        # id=usbstor: o Boot C tira e recoloca o pendrive por QMP
        # (device_del/device_add precisam do id — o dbg-init nao tinha).
        "-device", "usb-storage,bus=xhci.0,drive=usbstick,id=usbstor",
        "-device", "AC97,audiodev=snd0",
        "-audiodev", f"wav,id=snd0,path={wav}",
        "-netdev", f"user,id=net0,hostfwd=tcp::{HOSTFWD_PORT}-:8080",
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-win.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:", open("/tmp/qemu-win.err").read(), flush=True)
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
    # No boot B/C o addrtest nao roda: 0 esperado.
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
    # O disco e recriado no Boot A (e no Boot C isolado, que precisa
    # do arquivo p/ o QEMU bootar); o Boot B reusa o do A
    # (persistencia entre reboots).
    if only in (None, "a"):
        mkdisk(use_mkfs)

    # Servidores do host (so o Boot A precisa deles p/ o nettest).
    stop = threading.Event()
    if only in (None, "a"):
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

    if only in (None, "a"):
        print("=== BOOT A: janelas (item 35) + regressao ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        if use_mkfs:
            type_cmd(q, "mkfs.ext2\n")
            time.sleep(20)
            dump_fb(q, fb, "-A-mkfs")
        # O claim tem que estar ativo antes de qualquer teste de janela.
        claimed = wait_for("[VESA] display reivindicado", 60)
        print("RESULTADO boot A (claim):", "PASS" if claimed else "FAIL",
              "(o xstart reivindicou o display p/ o X)", flush=True)
        # --- Regressao 1: usbtest + mouse PRIMEIRO. O /dev/usbhid tem
        # fila de 16 reports: se os testes de janela (que digitam muito
        # no st) rodassem antes, a fila transbordaria e o head viraria
        # um release (usage 0) — o usbtest falharia com "no-usage"
        # sem ser bug do kernel (foi o que aconteceu na 1a run deste
        # harness). Digitado primeiro, o head e o press do 'u' de
        # "usbtest", como no dbg-proc.py.
        # 2x: a 1a tecla apos o desktop pode se perder sob TCG
        # (o "usbtest" virou "sbtest" e o pendrive ficou zerado).
        type_cmd(q, "usbtest\n")
        time.sleep(3)
        type_cmd(q, "usbtest\n")
        time.sleep(15)
        dump_fb(q, fb, "-A-usb")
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
        # --- 1. /bin/gb (fb) barrado com o desktop no ar ---
        im_base = dump_fb(q, fb, "-A-base")
        dmg_base = count_dmg(im_base)
        type_cmd(q, "/bin/gb\n")
        time.sleep(10)
        im_denied = dump_fb(q, fb, "-A-gb-denied")
        dmg_denied = count_dmg(im_denied)
        npx_denied, _ = fb_diff(im_base, im_denied)
        print(f"RESULTADO boot A (gb-fb-negado): dmg_base={dmg_base} "
              f"dmg_depois={dmg_denied} px_diff={npx_denied} — ver o PNG "
              f"-A-gb-denied ('gb: mmap fb falhou' no st, sem pintura verde)",
              flush=True)
        # --- 2. gbx: janela do Game Boy no X ---
        type_cmd(q, "gbx\n")
        time.sleep(25)
        im_gbx = dump_fb(q, fb, "-A-gbx")
        dmg_gbx = count_dmg(im_gbx)
        bbox_gbx = dmg_bbox(im_gbx)
        print(f"RESULTADO boot A (gbx-janela): dmg_px={dmg_gbx} bbox={bbox_gbx} "
              f"— ver o PNG -A-gbx (rosto do dmg-acid2 + barra 'Game Boy - dmg-acid2.gb')",
              flush=True)
        # --- 3. Teclas na janela + Esc sai limpo ---
        for k in ("z", "x", "up", "left", "ret"):
            send_key(q, k)
            time.sleep(1)
        send_key(q, "esc")
        time.sleep(15)
        # O log de teclas do gbx (/tmp/gbx-keys): 12 linhas esperadas
        # (5 teclas x press+release + Esc press = 11 linhas; o Esc
        # so loga o press). `wc -l` numa linha so, facil de
        # conferir no PNG — e o `cat` em seguida mostra o conteudo.
        # (QMP descarta qcodes maiusculos: nada de "GBX-SAIU".)
        # O 1o Enter e sacrificial: a 1a tecla apos a transicao de
        # foco (gbx morrendo -> st) se perde — sem ele o `busybox`
        # virava `usybox` ("not found", 2a run deste harness).
        type_cmd(q, "\n")
        time.sleep(3)
        type_cmd(q, "busybox wc -l /tmp/gbx-keys\n")
        time.sleep(8)
        dump_fb(q, fb, "-A-gbx-keys")
        print("RESULTADO boot A (gbx-keys): ver o PNG -A-gbx-keys "
              "('11 /tmp/gbx-keys' esperado)", flush=True)
        type_cmd(q, "busybox cat /tmp/gbx-keys\n")
        time.sleep(8)
        im_quit = dump_fb(q, fb, "-A-gbx-quit")
        dmg_quit = count_dmg(im_quit)
        print(f"RESULTADO boot A (gbx-teclas+esc): dmg_depois_esc={dmg_quit} "
              f"— ver o PNG -A-gbx-quit (janela sumiu, KEY z/x/up/left/return/esc)",
              flush=True)
        # --- 4. Matar o shell com o desktop no ar: ele renasce sem
        # mapear o fb0 (fix do `m > 0` no _start do shell) e o desktop
        # segue. O pid vem do log do init.
        spid = shell_pid()
        print("shell pid (log do init):", spid, flush=True)
        if spid:
            type_cmd(q, f"kill -9 {spid}\n")
            time.sleep(10)
            print("RESULTADO boot A (shell-respawn): shell morto e renascido — "
                  "ver o PNG -A-echo no fim (desktop segue) e o serial "
                  "('[VESA] display liberado' NAO pode aparecer: o claim "
                  "e do xstart, nao do shell)", flush=True)
        # --- Regressao 2: som, rede, tmpfs, ext2, isolamento ---
        type_cmd(q, "sndtest\n")
        time.sleep(30)
        dump_fb(q, fb, "-A-snd")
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

    if only in (None, "b"):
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
        type_cmd(q, "usbtest verify\n")
        time.sleep(15)
        dump_fb(q, fb, "-B-usbverify")
        print("RESULTADO boot B (usb-stor): ver o PNG -B-usbverify (USBTEST STOR VERIFY PASS)", flush=True)
        if not skip_egl:
            type_cmd(q, "egl-test\n")
            time.sleep(120)
            dump_fb(q, fb, "-B-egl")
        shutdown(p, q, xvfb)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS; egl-test OK "
              "no st — o passo 11 e pulado com o display reivindicado, o "
              "triangulo segue provado pelo readback do passo 10)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
