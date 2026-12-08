#!/usr/bin/env python3
"""dbg-net-quick.py — boot rapido so com o nettest (debug do item 15).
Boota, espera o desktop, digita nettest, espera 45 s, salva o fb
(640x400, stride real) e o serial, desliga. Uso:
  python3 tests/dbg-net-quick.py [--seconds N]
"""
import json
import os
import socket
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "prints", "net")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/netq-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-netq.log")
DISK = os.path.join(HERE, "..", "build", "netq-disk.raw")
HTTP_PORT = 18081
UDP_PORT = 18082
DNS_PORT = 15353
HOSTFWD_PORT = 18080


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
    keymap = {"-": "minus", "/": "slash", " ": "spc", ".": "dot",
              "_": "shift-minus", "=": "equal"}
    for ch in text:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": keymap[ch]}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.08)


def dump_fb(q, fb, suffix):
    # O scanout real e 640x400 (stride 640): o dump 1280x800 do harness
    # antigo "dobra" a tela. Aqui decodifica com 640x400.
    fbdump = os.path.join(OUT, suffix + "-fb.bin")
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": 640 * 400 * 4, "filename": fbdump}})
    from PIL import Image
    raw = open(fbdump, "rb").read()
    im = Image.new("RGB", (640, 400))
    px = im.load()
    for y in range(400):
        for x in range(640):
            o = (y * 640 + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(os.path.join(OUT, suffix + "-fb.png"))
    print("fb salvo:", os.path.join(OUT, suffix + "-fb.png"), flush=True)


def http_server(stop):
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", HTTP_PORT))
    srv.listen(4)
    srv.settimeout(1.0)
    print("HOST: HTTP ouvindo", HTTP_PORT, flush=True)
    while not stop.is_set():
        try:
            c, a = srv.accept()
        except socket.timeout:
            continue
        except OSError:
            break
        data = c.recv(1024)
        print("HOST: HTTP request", repr(data[:40]), flush=True)
        c.sendall(b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\nHELLO")
        c.close()
        print("HOST: HTTP 200 enviado", flush=True)
    srv.close()


def udp_echo_server(stop):
    srv = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    srv.bind(("0.0.0.0", UDP_PORT))
    srv.settimeout(1.0)
    print("HOST: UDP echo ouvindo", UDP_PORT, flush=True)
    while not stop.is_set():
        try:
            data, a = srv.recvfrom(2048)
        except socket.timeout:
            continue
        except OSError:
            break
        print("HOST: UDP echo", repr(data), "de", a, flush=True)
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
    """UDP 15353: servidor DNS minimo (ver dbg-net.py)."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    srv.bind(("0.0.0.0", DNS_PORT))
    srv.settimeout(1.0)
    print("HOST: DNS ouvindo", DNS_PORT, flush=True)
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
        print("HOST: DNS query de", a, "id=", data[0:2].hex(), "-> A 93.184.216.34", flush=True)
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
    print("HOST: DNS-TCP ouvindo", DNS_PORT, flush=True)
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
            print("HOST: DNS-TCP query de", a, "id=", q[0:2].hex(), "-> A 93.184.216.34", flush=True)
            c.sendall(len(resp).to_bytes(2, "big") + resp)
        except OSError:
            pass
        finally:
            c.close()
    srv.close()





def login_greeter(q, user="root", password="orra", seconds=60, count=1):
    """Item 23: espera o greeter (tela de login) e faz o login. A
    selecao padrao e mateus; p/ root manda Up (sem wrap: o Up trava
    no indice 0, entao repetir e seguro). `count` = quantas vezes o
    marcador do greeter tem que aparecer no log (1 no boot, 2+ apos
    respawn do X). Devolve True se 'XLOGIN: login ok usuario=<user>'
    apareceu. Se falhar, o chamador segue e o wait do 'desktop
    iniciado' expira sozinho."""
    ok = wait_for("XLOGIN: tela de login no ar", seconds, count=count)
    print("greeter no ar:", ok, flush=True)
    if not ok:
        return False
    for attempt in range(2):
        time.sleep(1)
        if user == "root":
            q.cmd({"execute": "send-key",
                   "arguments": {"keys": [{"type": "qcode", "data": "up"}]}})
            time.sleep(0.5)
        type_cmd(q, password + "\n")
        if wait_for("XLOGIN: login ok usuario=" + user, 60):
            print("login greeter " + user + ": OK", flush=True)
            return True
        print("login greeter %s tentativa %d falhou" % (user, attempt + 1), flush=True)
    return False


def main():
    seconds = 240
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    fb = nm_addrs()["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "64M", DISK], check=True)
    subprocess.run(["mke2fs", "-t", "ext2", "-F", "-q", DISK], check=True)
    stop = threading.Event()
    t_http = threading.Thread(target=http_server, args=(stop,), daemon=True)
    t_udp = threading.Thread(target=udp_echo_server, args=(stop,), daemon=True)
    t_dns = threading.Thread(target=dns_server, args=(stop,), daemon=True)
    t_dnstcp = threading.Thread(target=dns_server_tcp, args=(stop,), daemon=True)
    t_http.start()
    t_udp.start()
    t_dns.start()
    t_dnstcp.start()
    time.sleep(1)
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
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
        "-netdev", f"user,id=net0,hostfwd=tcp::{HOSTFWD_PORT}-:8080",
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-quick.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    import time as _t
    _t.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:", open("/tmp/qemu-quick.err").read(), flush=True)
        xvfb.terminate()
        stop.set()
        return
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
        stop.set()
        return
    time.sleep(20)
    type_cmd(q, "nettest\n")
    time.sleep(5)
    dump_fb(q, fb, "-Q-net")
    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    log = read_log()
    print("EXC count:", log.count("EXC vec"), flush=True)
    print("NETDBG:", flush=True)
    for l in log.splitlines():
        if "NETDBG" in l:
            print("  ", l, flush=True)
    stop.set()
    time.sleep(1)


if __name__ == "__main__":
    main()
