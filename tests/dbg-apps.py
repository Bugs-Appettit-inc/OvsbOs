#!/usr/bin/env python3
# SUITE: core
"""dbg-apps.py — validacao do item 20 (Fase 7): Apps.

Boot A: (1) appstest headless (WAV/PNG/FS/WEB/VID) no st;
  (2) fm — lista /bin, navega p/ dentro e volta; (3) ext2test (monta
  /home, regressao); (4) imgview — abre /wallpaper.png, inverte,
  salva em /home/wallpaper-edit.bmp (conferido no host via debugfs);
  (5) wavplay — toca a melodia 44,1 kHz (resample p/ 48 kHz);
  (6) web — busca http://orra.test:18081/ (DNS-over-TCP + HTTP do
  host), renderiza o texto e segue o link [1] p/ /pagina2;
  (7) vidplay — toca /video/test.ovv + /video/test.wav (frames mudam
  no fb, audio no WAV do host); (8) regressao completa: usbtest +
  mouse, sndtest, nettest, tmpfstest, addrtest, echo hi.
Boot B: ext2test verify (persistencia entre reboots) + usbtest
  verify + egl-test.

QEMU: igual ao dbg-windows.py (qemu-xhci + usb-kbd + usb-mouse +
pendrive usb-storage 16M, virtio-blk disco ext2 64M, AC97, virtio-net
user). O host roda os servidores do nettest (HTTP/DNS-TCP/UDP-echo) —
o HTTP serve uma pagina HTML de verdade (a do nettest servia so
"HELLO") e o DNS-TCP responde 10.0.2.2 p/ qualquer nome (o
orra.test do navegador resolve p/ o host).

Uso: python3 tests/dbg-apps.py [--only-a|--only-b]
     [--skip-egl] [--seconds N] [--mkfs]
"""

import json
import math
import os
import re
import socket
import struct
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
OUT = os.path.join(HERE, "..", "prints", "apps")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/apps-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-apps.log")
DISK = os.path.join(HERE, "..", "build", "apps-disk.raw")
STICK = os.path.join(HERE, "..", "build", "apps-stick.raw")
WAV_A = os.path.join(OUT, "apps-a.wav")
WAV_B = os.path.join(OUT, "apps-b.wav")
HOSTFWD_PORT = 18080
HTTP_PORT = 18081
UDP_PORT = 18082
DNS_PORT = 15353
HOST_LOG = os.path.join(OUT, "host-servers.log")
# O scanout real e 640x400 (stride 640): o dump 1280x800 "dobra" a
# tela (duas metades com linhas intercaladas). Confirmado nos fb.bin
# do tmpfs e do net — o 640x400 decodifica limpo.
W, H = 640, 400

PAGE1 = (b"<html><head><title>ORRA teste</title></head><body>"
         b"<h1>ORRA - pagina de teste</h1>"
         b"<p>Este e o navegador de texto do OvsbOS ORRA. Se voce le "
         b"isto, o DNS, o TCP, o HTTP e o parse HTML funcionam.</p>"
         b"<p>Links: <a href=\"/pagina2\">segunda pagina</a> e "
         b"<a href=\"http://orra.test:18081/\">voltar ao inicio</a>.</p>"
         b"</body></html>")
PAGE2 = (b"<html><head><title>ORRA pagina 2</title></head><body>"
         b"<h1>SEGUNDA PAGINA ORRA</h1>"
         b"<p>Voce seguiu o link 1. O navegador resolveu o href "
         b"relativo contra a URL atual e buscou /pagina2.</p>"
         b"<p><a href=\"/\">voltar</a></p>"
         b"</body></html>")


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


def send_key(q, key):
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": key}]}})


def shell_pid():
    """Pid do shell (servico do init) lido do serial."""
    m = re.search(r"INIT: servico shell pid=(\d+)", read_log())
    return int(m.group(1)) if m else None


def stick_check():
    """Confere no host o padrao LCG que o usbtest escreveu nos
    setores 100..107 do pendrive (Boot A)."""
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


# ---- Servidores do host (copiados do dbg-windows.py, com HTTP HTML) ----

def http_server(stop):
    """TCP 18081: serve a pagina HTML de teste (o nettest so precisa
    do '200' na primeira linha; o navegador precisa do corpo)."""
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
        try:
            c.settimeout(5)
            data = c.recv(1024)
            hlog(f"HTTP request de {a}: {data[:60]!r}")
            body = PAGE2 if b"GET /pagina2" in data else PAGE1
            resp = (b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n"
                    b"Content-Length: " + str(len(body)).encode() +
                    b"\r\n\r\n" + body)
            c.sendall(resp)
            hlog(f"HTTP 200 enviado ({len(body)} bytes)")
        except OSError:
            pass
        finally:
            c.close()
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
    """Monta a resposta DNS A 10.0.2.2 p/ a query `data` (id e question
    ecoados, nome da resposta comprimido 0xC00C). O 10.0.2.2 e o host:
    o orra.test do navegador resolve p/ o servidor HTTP do host.
    (O nettest so exige um IP nao-nulo — o 93.184.216.34 do
    dbg-windows.py vira 10.0.2.2 aqui.)"""
    qid = data[0:2]
    resp = qid + bytes.fromhex("8180")
    resp += (1).to_bytes(2, "big") + (1).to_bytes(2, "big")
    resp += (0).to_bytes(2, "big") + (0).to_bytes(2, "big")
    resp += data[12:]  # question ecoada
    resp += bytes.fromhex("c00c")  # nome comprimido (-> offset 12)
    resp += (1).to_bytes(2, "big") + (1).to_bytes(2, "big")
    resp += (60).to_bytes(4, "big") + (4).to_bytes(2, "big")
    resp += bytes([10, 0, 2, 2])
    return resp


def dns_server(stop):
    """UDP 15353: servidor DNS minimo."""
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
        hlog(f"DNS query de {a}: id={data[0:2].hex()} -> A 10.0.2.2")
        srv.sendto(resp, a)
    srv.close()


def dns_server_tcp(stop):
    """TCP 15353: DNS-over-TCP (RFC 7766)."""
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
            hlog(f"DNS-TCP query de {a}: id={q[0:2].hex()} -> A 10.0.2.2")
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
    if os.path.exists(STICK):
        os.remove(STICK)
    subprocess.run(["truncate", "-s", "16M", STICK], check=True)
    print("pendrive criado (zerado):", STICK, os.path.getsize(STICK), "bytes", flush=True)


# ---- Analise do WAV (prova de audio no host) ----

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


def analyze_audio(path):
    """Classifica blocos de 0,5 s do WAV capturado (sndtest + wavplay
    + vidplay) por frequencia dominante entre 440/550/660/880 Hz.
    Esperado na linha do tempo (Boot A, nesta ordem):
      wavplay: 440 1s, 660 1s, 880 1s, 550 1s (melodia 44,1 kHz
        reamostrada p/ 48 kHz — prova do resampler);
      vidplay: 440 2,5s, 880 2,5s (audio do video);
      sndtest: 440 2s, 880 1s (regressao).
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
            timeline.append("silencio")
            continue
        powers = {f: goertzel_power(seg, f, fs) for f in (440, 550, 660, 880)}
        label = max(powers, key=powers.get)
        timeline.append(label)
    # Colapsa repeticoes e tira silencios p/ ler a sequencia.
    seq = []
    for t in timeline:
        if t == "silencio":
            continue
        if not seq or seq[-1] != t:
            seq.append(t)
    counts = {f: timeline.count(f) for f in (440, 550, 660, 880)}
    print(f"WAV: {nframes} frames, {fs} Hz, {nch} ch, duracao {nframes / fs:.2f} s", flush=True)
    print(f"  blocos: 440Hz={counts[440]} 550Hz={counts[550]} 660Hz={counts[660]} 880Hz={counts[880]}", flush=True)
    print(f"  sequencia (colapsada): {seq}", flush=True)
    ok = (counts[660] >= 1 and counts[550] >= 1 and
          counts[440] >= 6 and counts[880] >= 4 and
          660 in seq and 550 in seq and seq.index(660) < seq.index(550))
    msg = (f"440={counts[440]} 550={counts[550]} 660={counts[660]} "
           f"880={counts[880]} seq={seq}")
    return ok, msg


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
        "-device", "usb-storage,bus=xhci.0,drive=usbstick,id=usbstor",
        "-device", "AC97,audiodev=snd0",
        "-audiodev", f"wav,id=snd0,path={wav}",
        "-netdev", f"user,id=net0,hostfwd=tcp::{HOSTFWD_PORT}-:8080",
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-apps.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:", open("/tmp/qemu-apps.err").read(), flush=True)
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
        q.cmd({"execute": "quit"})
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
    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    log = read_log()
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
    """Confere no host o que o ext2test escreveu (boot A) + o BMP
    que o imgview salvou (inversao do /wallpaper.png)."""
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

    # O BMP do imgview: /home/wallpaper-edit.bmp tem que ser o
    # /wallpaper.png invertido (comparacao por pixels, nao por bytes
    # — o header BMP do PIL difere do escritor do imgview).
    r = subprocess.run(["debugfs", "-R", "dump /wallpaper-edit.bmp /tmp/wallpaper-edit.bmp", DISK],
                       capture_output=True, text=True)
    if not os.path.exists("/tmp/wallpaper-edit.bmp"):
        print("HOST: falta /home/wallpaper-edit.bmp (imgview nao salvou?)", flush=True)
        ok = False
    else:
        from PIL import Image, ImageOps
        got = Image.open("/tmp/wallpaper-edit.bmp").convert("RGB")
        want = ImageOps.invert(
            Image.open(os.path.join(HERE, "..", "userland", "build", "wallpaper.png")).convert("RGB"))
        if got.size != want.size:
            print(f"HOST: BMP salvo com tamanho errado: {got.size} vs {want.size}", flush=True)
            ok = False
        else:
            diff = sum(1 for a, b in zip(got.getdata(), want.getdata()) if a != b)
            print(f"HOST: BMP salvo {got.size}, pixels diferentes do invertido esperado: {diff}", flush=True)
            if diff != 0:
                print("HOST: BMP diverge do esperado", flush=True)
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
    if only in (None, "a"):
        mkdisk(use_mkfs)

    # Servidores do host (so o Boot A precisa deles p/ o nettest e o web).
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
        print("=== BOOT A: apps (item 20) + regressao ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        if use_mkfs:
            type_cmd(q, "mkfs.ext2\n")
            time.sleep(20)
            dump_fb(q, fb, "-A-mkfs")
        claimed = wait_for("[VESA] display reivindicado", 60)
        print("RESULTADO boot A (claim):", "PASS" if claimed else "FAIL",
              "(o xstart reivindicou o display p/ o X)", flush=True)
        # --- Regressao 1: usbtest + mouse PRIMEIRO (fila do usbhid,
        # ver dbg-windows.py). ---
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
        # --- 1. appstest headless (motores dos apps) ---
        type_cmd(q, "appstest\n")
        time.sleep(20)
        dump_fb(q, fb, "-A-appstest")
        print("RESULTADO boot A (appstest): ver o PNG -A-appstest "
              "('APPSTEST PASS 5/5' esperado: WAV/PNG/FS/WEB/VID)", flush=True)
        # --- 2. fm: lista /bin, navega, volta ---
        type_cmd(q, "fm /bin\n")
        time.sleep(15)
        im_fm = dump_fb(q, fb, "-A-fm")
        print("RESULTADO boot A (fm-bin): ver o PNG -A-fm (janela 'fm - /bin' "
              "com a lista de arquivos)", flush=True)
        for _ in range(3):
            send_key(q, "down")
            time.sleep(1)
        dump_fb(q, fb, "-A-fm-down")
        send_key(q, "esc")
        time.sleep(8)
        type_cmd(q, "\n")  # sacrificial: 1a tecla apos a troca de foco se perde
        time.sleep(3)
        type_cmd(q, "fm\n")
        time.sleep(15)
        dump_fb(q, fb, "-A-fm-root")
        print("RESULTADO boot A (fm-root): ver o PNG -A-fm-root (janela 'fm - /')",
              flush=True)
        send_key(q, "ret")  # Enter: entra no 1o dir (bin, dirs primeiro)
        time.sleep(8)
        dump_fb(q, fb, "-A-fm-enter")
        send_key(q, "backspace")  # volta p/ /
        time.sleep(8)
        dump_fb(q, fb, "-A-fm-back")
        send_key(q, "esc")
        time.sleep(8)
        type_cmd(q, "\n")
        time.sleep(3)
        print("RESULTADO boot A (fm-nav): ver os PNGs -A-fm-enter ('fm - /bin') "
              "e -A-fm-back ('fm - /' de novo)", flush=True)
        # --- 3. ext2test (monta /home — o imgview salva la) + regressao ---
        type_cmd(q, "ext2test\n")
        ok = wait_for("[EXT2] mount OK", 120, count=2)
        print("boot A: 2x mount OK:", ok, flush=True)
        ok2 = wait_for("[EXT2] umount OK", 60)
        print("boot A: umount OK:", ok2, flush=True)
        time.sleep(15)
        dump_fb(q, fb, "-A-ext2test")
        # --- 4. imgview: abre o PNG, inverte, salva em /home ---
        type_cmd(q, "imgview /wallpaper.png /home/wallpaper-edit.bmp\n")
        time.sleep(15)
        im_img = dump_fb(q, fb, "-A-img")
        print("RESULTADO boot A (imgview): ver o PNG -A-img (janela com o "
              "wallpaper.png)", flush=True)
        send_key(q, "i")  # inverte
        time.sleep(5)
        im_inv = dump_fb(q, fb, "-A-img-inv")
        npx_inv, _ = fb_diff(im_img, im_inv)
        print(f"RESULTADO boot A (imgview-invert): px_diff={npx_inv} "
              "(a imagem tem que mudar)", flush=True)
        send_key(q, "s")  # salva
        time.sleep(5)
        im_save = dump_fb(q, fb, "-A-img-save")
        print("RESULTADO boot A (imgview-save): ver o PNG -A-img-save "
              "('imgview: salvo /home/wallpaper-edit.bmp' no st)", flush=True)
        # Fecha o imgview com verify: o esc unico se perdeu na
        # passada anterior (a janela ficou aberta e o "wavplay"
        # foi digitado dentro dela — o wavplay nunca rodou).
        send_key(q, "esc")
        time.sleep(8)
        im_closed = dump_fb(q, fb, "-A-img-closed")
        npx_closed, _ = fb_diff(im_save, im_closed)
        print(f"imgview fechado? px_diff vs save={npx_closed}", flush=True)
        if npx_closed < 1000:
            send_key(q, "esc")
            time.sleep(8)
            dump_fb(q, fb, "-A-img-closed2")
        type_cmd(q, "\n")
        time.sleep(3)
        # --- 5. wavplay: melodia 44,1 kHz (resample p/ 48 kHz) ---
        # 2x: tocar 2x nao quebra a analise do host (a melodia se
        # repete; os criterios sao contagens minimas + 660 antes
        # de 550) e cobre o caso do comando se perder.
        type_cmd(q, "wavplay\n")
        time.sleep(25)
        dump_fb(q, fb, "-A-wav")
        type_cmd(q, "wavplay\n")
        time.sleep(25)
        dump_fb(q, fb, "-A-wav2")
        print("RESULTADO boot A (wavplay): ver os PNGs -A-wav/-A-wav2 ('WAVPLAY PASS' "
              "no st; o audio e conferido no host)", flush=True)
        # --- 6. web: DNS + HTTP + render + link [1] ---
        type_cmd(q, "web\n")
        time.sleep(25)
        dump_fb(q, fb, "-A-web")
        print("RESULTADO boot A (web): ver o PNG -A-web (pagina 'ORRA - "
              "pagina de teste' com os links [1] e [2])", flush=True)
        send_key(q, "1")  # segue o link 1 -> /pagina2
        time.sleep(15)
        dump_fb(q, fb, "-A-web2")
        print("RESULTADO boot A (web-link): ver o PNG -A-web2 ('SEGUNDA "
              "PAGINA ORRA')", flush=True)
        send_key(q, "esc")  # fecha o web (2x: o esc unico se perde sob TCG)
        time.sleep(3)
        send_key(q, "esc")
        time.sleep(8)
        type_cmd(q, "\n")
        time.sleep(3)
        # --- 7. vidplay: video + audio (frames mudam no fb) ---
        type_cmd(q, "vidplay\n")
        time.sleep(8)
        im_vid1 = dump_fb(q, fb, "-A-vid1")
        time.sleep(10)
        im_vid2 = dump_fb(q, fb, "-A-vid2")
        npx_vid, bbox_vid = fb_diff(im_vid1, im_vid2)
        print(f"RESULTADO boot A (vidplay-frames): px_diff={npx_vid} bbox={bbox_vid} "
              "(o video tem que mudar entre os dumps)", flush=True)
        time.sleep(15)
        dump_fb(q, fb, "-A-vid")
        print("RESULTADO boot A (vidplay): ver o PNG -A-vid ('VIDPLAY PASS' "
              "no st; o audio e conferido no host)", flush=True)
        # Fecha o vidplay (2x) e roda de novo: na passada anterior
        # a janela ficou aberta e o "sndtest" foi digitado dentro
        # dela — o sndtest nunca rodou. Tocar 2x nao quebra a
        # analise do host (contagens minimas, sem checagem de ordem
        # para 440/880).
        send_key(q, "esc")
        time.sleep(3)
        send_key(q, "esc")
        time.sleep(8)
        type_cmd(q, "\n")
        time.sleep(3)
        type_cmd(q, "vidplay\n")
        time.sleep(33)
        dump_fb(q, fb, "-A-vid2")
        send_key(q, "esc")
        time.sleep(3)
        send_key(q, "esc")
        time.sleep(8)
        type_cmd(q, "\n")
        time.sleep(3)
        # --- Regressao 2: som, rede, tmpfs, isolamento, desktop ---
        # sndtest 2x (direto no /dev/dsp; 2 execucoes nao quebram
        # a analise — contagens minimas, sem ordem 440/880).
        type_cmd(q, "sndtest\n")
        time.sleep(30)
        dump_fb(q, fb, "-A-snd")
        type_cmd(q, "sndtest\n")
        time.sleep(30)
        dump_fb(q, fb, "-A-snd2")
        type_cmd(q, "nettest\n")
        time.sleep(20)
        dump_fb(q, fb, "-A-net")
        type_cmd(q, "tmpfstest\n")
        time.sleep(60)
        dump_fb(q, fb, "-A-tmpfs")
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
        wav_ok, wav_msg = analyze_audio(WAV_A)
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
