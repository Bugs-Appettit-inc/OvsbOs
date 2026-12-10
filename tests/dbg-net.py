#!/usr/bin/env python3
# SUITE: core
"""dbg-net.py — validacao da rede virtio-net + pilha TCP/IP (Fase 4 item 15).

Boot A: nettest (DHCP, ping ICMP, TCP HTTP, UDP loopback,
  DNS-over-TCP, listen/accept por loopback) + tmpfstest + ext2test
  completo + addrtest + echo hi (desktop).
Boot B: ext2test verify (persistencia entre reboots) + egl-test.

O resultado do nettest sai no st (framebuffer): o harness salva os PNGs
do fb e o agente confere "NETTEST PASS" neles. O serial mostra EXC/
SEGFAULT e os marcadores [EXT2]. Os servidores do host (HTTP 18081,
DNS 15353 UDP+TCP, UDP echo 18082) rodam em threads e logam em
prints/net/host-*.log.

NOTA DO SANDBOX: a VM bloqueia todo UDP de saida do host (EPERM ate
no loopback), entao o slirp nao entrega datagramas do guest ao host
(o DNS do slirp em 10.0.2.3 devolve ICMP Net Unreachable e o eco UDP
p/ o host nao chega). Por isso o UDP e validado por eco p/ o proprio
IP (loopback no kernel) e o DNS por TCP (RFC 7766); o fio p/ o host
ja esta provado pelo DHCP e pelo TCP HTTP. O hostfwd nao entrega o
SYN durante a janela de LISTEN (provado em q21/q22), entao o ACCEPT
tambem e por loopback.

Uso: python3 tests/dbg-net.py [--only-a|--only-b] [--skip-egl]
     [--seconds N] [--mkfs]
"""

import json
import os
import socket
import subprocess
import sys
import threading
import time

import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)), "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "prints", "net")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/net-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-net.log")
DISK = os.path.join(HERE, "..", "build", "net-disk.raw")
# O scanout real e 640x400 (stride 640): o dump 1280x800 "dobra" a
# tela (duas metades com linhas intercaladas). Confirmado nos fb.bin
# do tmpfs e do net — o 640x400 decodifica limpo.
W, H = 640, 400

# Portas por agente (mesma convencao do dbg-init.py): sem as
# variaveis ORRA_*, os defaults abaixo. O hostfwd 18080 fixo colidia
# com o QEMU do agente do item 21 (ovsbk-orra-i21) e o boot morria
# com "Could not set up host forwarding rule" (reval pos-item-23).
HOSTFWD_PORT = int(os.environ.get("ORRA_HOSTFWD_PORT", "18080"))
HTTP_PORT = int(os.environ.get("ORRA_HTTP_PORT", "18081"))
UDP_PORT = int(os.environ.get("ORRA_UDP_PORT", "18082"))
DNS_PORT = int(os.environ.get("ORRA_DNS_PORT", "15353"))
HOST_LOG = os.path.join(OUT, "host-servers.log")


def read_log():
    try:
        with open(LOG, "rb") as f:
            return f.read().decode(errors="replace")
    except FileNotFoundError:
        return ""


def hlog(msg):
    line = f"[{time.strftime('%H:%M:%S')}] {msg}\n"
    with open(HOST_LOG, "a") as f:
        f.write(line)
    print("HOST:", msg, flush=True)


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


# ---- Servidores do host ----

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





def login_greeter(q, user="root", password="orra", seconds=60, count=1):
    """Item 23: login pelo login_greeter compartilhado do
    tests/dbg-init.py (espera o greeter pintar + 3 tentativas +
    verify de 180 s). A versao antiga deste arquivo esperava o
    greeter so 60 s e digitava 1 s apos o marcador, sem esperar
    pintar — sob TCG o boot ate o greeter passa de 60 s e as
    teclas se perdiam."""
    base.set_serial_log(os.path.abspath(LOG))
    return base.login_greeter(q, user=user, password=password, count=count)

def boot(fb, seconds):
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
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
        "-netdev", f"user,id=net0,hostfwd=tcp::{HOSTFWD_PORT}-:8080",
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-net.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:", open("/tmp/qemu-net.err").read(), flush=True)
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
    # EXC esperado: 1 no boot A (segfault DELIBERADO do addrtest TESTE2).
    # No boot B o addrtest nao roda: 0 esperado.
    print(f"EXC count: {log.count('EXC vec')} ({expect_exc} esperado)", flush=True)
    print("SEGFAULT count:", log.count("SEGFAULT"), flush=True)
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

    # Servidores do host (sempre: o boot A precisa deles).
    if os.path.exists(HOST_LOG):
        os.remove(HOST_LOG)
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

    if only != "b":
        print("=== BOOT A: nettest + tmpfstest + ext2test + addrtest + desktop ===", flush=True)
        p, q, xvfb = boot(fb, seconds)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            stop.set()
            return
        if use_mkfs:
            type_cmd(q, "mkfs.ext2\n")
            time.sleep(20)
            dump_fb(q, fb, "-A-mkfs")
        # nettest (o ACCEPT e por loopback; sem conector hostfwd).
        # 20 s: o nettest leva ~10 s quando passa (DHCP+ping+TCP+UDP+
        # DNS+accept); 8 s era curto e pegava o teste no meio.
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
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)", flush=True)

    if only != "a":
        print("=== BOOT B: persistencia entre reboots + egl-test ===", flush=True)
        p, q, xvfb = boot(fb, seconds)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            stop.set()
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

    stop.set()
    time.sleep(1.5)


if __name__ == "__main__":
    main()
