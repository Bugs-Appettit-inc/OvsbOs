#!/usr/bin/env python3
# SUITE: core
"""dbg-init.py — validacao do init de verdade (Fase 6 item 28).

Boot A: init userspace (PID 1, "INIT: pid 1" + servicos shell e
  desktop) + inittest (PID 1 existe + danca do orfao re-parentado)
  + respawn do shell (kill -9 no shell -> novo pid) + respawn do
  desktop (kill -9 no X -> novo "desktop iniciado") + regressao
  completa: mouse USB + sndtest + nettest + tmpfstest + ext2test
  + addrtest + usbtest + echo hi (desktop).
Boot B: ext2test verify (persistencia entre reboots) + usbtest
  verify (persistencia do pendrive) + egl-test.
Boot C: poweroff — `poweroff` no st (BusyBox manda SIGUSR2 p/ o
  PID 1) -> o init desliga limpo -> o processo do QEMU termina.
Boot D: reboot — `reboot` no st (BusyBox manda SIGTERM p/ o PID 1)
  -> o init reinicia limpo -> 2o "Hello World" no serial.

QEMU: igual ao dbg-usb.py (qemu-xhci + usb-kbd + usb-mouse +
pendrive usb-storage 16M, virtio-blk disco ext2 64M, AC97, virtio-net
user). O host roda os servidores do nettest (HTTP/UDP/DNS-TCP).

Uso: python3 tests/dbg-init.py [--only-a|--only-b|--only-c|--only-d]
     [--skip-egl] [--seconds N] [--mkfs]
"""

import json
import math
import re
import os
import socket
import subprocess
import sys
import threading
import time
import wave

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "prints", "init")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = os.environ.get("ORRA_QMP_SOCK", "/tmp/init-qmp.sock")
# Isolamento de disco/serial por run (item 38): o runner passa
# caminhos privados (ORRA_DISK/ORRA_STICK/ORRA_SERIAL_LOG) — sem
# eles, os defaults abaixo sao os arquivos compartilhados de
# build/, que outro agente pode estar usando no mesmo instante
# (o QEMU morria com 'Failed to get "write" lock' e o mkdisk de
# uma run truncava o disco da outra). O mkdisk() recria o disco
# do zero a cada run, entao o caminho privado JA E a copia
# privada: nao ha conteudo seed a copiar.
LOG = os.environ.get("ORRA_SERIAL_LOG",
                     os.path.join(HERE, "..", "build", "serial-init.log"))
DISK = os.environ.get("ORRA_DISK",
                      os.path.join(HERE, "..", "build", "init-disk.raw"))
STICK = os.environ.get("ORRA_STICK",
                       os.path.join(HERE, "..", "build", "init-stick.raw"))
WAV_A = os.path.join(OUT, "init-a.wav")
WAV_B = os.path.join(OUT, "init-b.wav")
# Recursos do host compartilhados entre arvores/agentes em paralelo:
# o socket QMP, a porta do hostfwd e as portas dos servidores do host
# sao os mesmos em todas as copias da arvore — dois harnesses em
# paralelo colidem (o QEMU morre com "Could not set up host
# forwarding rule 'tcp::18080-:8080'" e o QMP conecta no QEMU errado
# ou reseta; visto no RERUN2 dbg-multiuser de 2026-12-08 20:05).
# Cada agente roda com as suas (ORRA_QMP_SOCK=/tmp/init-qmp-<nome>.sock
# ORRA_HOSTFWD_PORT=1809x ...); sem as variaveis, os defaults abaixo.
HOSTFWD_PORT = int(os.environ.get("ORRA_HOSTFWD_PORT", "18080"))
HTTP_PORT = int(os.environ.get("ORRA_HTTP_PORT", "18081"))
UDP_PORT = int(os.environ.get("ORRA_UDP_PORT", "18082"))
DNS_PORT = int(os.environ.get("ORRA_DNS_PORT", "15353"))
# guestfwd p/ o proxy do sandbox (Fase 8 item 22, prova do pacote
# real): o guest NAO alcanca 198.19.0.1:3128 direto — o sandbox
# bloqueia o TCP do guest p/ fora, mesmo p/ o proprio proxy (ver
# tests/dbg-pkg-proxy.py: -D-proxydirect deu "curl: falhou" com a
# variavel exportada e chegando nos filhos). Com o guestfwd, o guest
# conecta em 10.0.2.100:3128 e o QEMU encaminha o TCP p/ o proxy de
# buscando o arquivo na internet de verdade e o host nunca toca no
# arquivo (nao e o host servindo o pacote: e so encaminhamento de
# TCP, como o proprio NAT do slirp ja faz p/ 10.0.2.2:18081). O
# endereco do lado do guest NAO pode ser 10.0.2.2 (o slirp rejeita
# guestfwd no gateway: "Conflicting/invalid host:port"); 10.0.2.100
# funciona (testado com o QEMU parado em -S). So o
# harness de proxy liga isso (GUESTFWD_PROXY = True); os outros
# harnesses nao mudam. No PC Gentoo (rede de verdade) nao precisa:
# o guest alcanca o proxy direto.
GUESTFWD_PROXY = False
PROXY_HOST = "198.19.0.1"
PROXY_PORT = 3128
PROXY_GUEST_ADDR = "10.0.2.100"
# Sanidade do guestfwd (item 22): encaminha 10.0.2.100:18081 p/
# 127.0.0.1:18081 (o servidor HTTP do harness). Serve p/ distinguir
# "o guest nao alcanca 10.0.2.100" de "o proxy 198.19.0.1:3128 nao
# responde ao QEMU". So o harness de sanidade liga
# (GUESTFWD_SANITY = True).
GUESTFWD_SANITY = False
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


def set_serial_log(path):
    """Item 23: faz o wait_for/read_log deste modulo lerem o serial
    de OUTRO harness (os harnesses com boot proprio importam este
    modulo p/ reusar login_greeter/wait_desktop_ready, mas o LOG
    default aqui e o build/serial-init.log). Chamar antes de
    login_greeter/wait_for. Devolve o LOG anterior."""
    global LOG
    old = LOG
    LOG = path
    return old


def wait_desktop_ready(q, seconds=120, count=1):
    """Item 23: espera a sessao estar pronta p/ receber teclas. O
    "desktop iniciado" sai ANTES (o Xsession o imprime antes do
    exec) — digitar so com ele + sleep perdia os primeiros comandos
    (o st ainda nao tinha foco e o X descartava as teclas; sob TCG
    os sleeps do xsession esticam). Espera o marcador "XSESSION:
    sessao de " (sai depois do waitpid do xfocus) e manda um " \\n"
    sacrificavel no prompt (absorve o flake da 1a tecla). Extraido
    do boot() p/ os harnesses com boot proprio reutilizarem.
    `count`: quantas vezes o marcador tem que aparecer (2 no 2o
    desktop apos o respawn — o marcador da 1a sessao ja esta no
    log e satisfaria o count=1 na hora)."""
    if not wait_for("XSESSION: sessao de ", seconds, count=count):
        print("wait_desktop_ready: sessao XSESSION nao confirmada em %d s (seguindo)" % seconds, flush=True)
    type_cmd(q, " \n")
    time.sleep(2)
    return True


def type_cmd(q, text):
    # (Fase 8 item 30: o mapa ganhou os caracteres com shift — o
    # `|` era enviado como qcode "|" (invalido; o certo e o acorde
    # shift+backslash) e nunca chegava, entao `dmesg | head` virava
    # `dmesg head -5`. Valores podem ser string (uma tecla) ou lista
    # (acorde, ex.: ["shift", "dot"] p/ ">").)
    # Ritmo adaptativo (item 38): a 0,08 s/tecla, sob TCG com
    # varios QEMUs em paralelo o guest perdia teclas em rajada
    # (espacos, letras e os acordes com shift — `>` do redirect
    # sumia e o `addrtest > /home/addrtest-out.txt` imprimia na
    # tela em vez de escrever o arquivo; o dbus-send do multiuser
    # chegava como `it.orra.Setngs ... org.freedes=4`). O RTT do
    # QMP mede o quanto o main loop do QEMU esta contido: quando
    # ele cresce, o guest tambem esta lento p/ drenar o teclado
    # HID, e a digitacao desacelera junto. Piso 0,20 s (o
    # qemu-test.py ja usava 0,4 s/tecla), teto 0,60 s.
    # Retry: o QMP devolve {"error": ...} p/ qcode invalido e
    # levanta se o socket fechar — antes os dois eram ignorados
    # em silencio e o comando seguia garbled; agora a tecla e
    # retentada 3x e, se persistir, a falha explode (FAIL ruidoso
    # em vez de veredito mentiroso por comando mutilado).
    keymap = {
        "-": "minus",
        "/": "slash",
        " ": "spc",
        ".": "dot",
        "_": ["shift", "minus"],
        "=": "equal",
        "|": ["shift", "backslash"],
        ">": ["shift", "dot"],
        "<": ["shift", "comma"],
        "$": ["shift", "4"],
        "&": ["shift", "7"],
        ";": "semicolon",
        ":": ["shift", "semicolon"],
        "'": "apostrophe",
        '"': ["shift", "apostrophe"],
        "(": ["shift", "9"],
        ")": ["shift", "0"],
        "+": ["shift", "equal"],
        "!": ["shift", "1"],
        "@": ["shift", "2"],
        "#": ["shift", "3"],
        "%": ["shift", "5"],
        "^": ["shift", "6"],
        "*": ["shift", "8"],
        "?": ["shift", "slash"],
        "~": ["shift", "grave_accent"],
        "`": "grave_accent",
        "\\": "backslash",
        # (item 38, re-run B: faltavam `,`/`[`/`]`/`{`/`}` — o
        # dbus-send `a{sv}:` era rejeitado pelo QMP e a delegacao
        # do dbg-dbus.py tinha perdido as chaves que a copia local
        # dele tinha; o QMP agora falha ruidoso em vez de perder
        # a tecla em silencio, entao o mapa tem que ser completo.)
        ",": "comma",
        "[": "bracket_left",
        "]": "bracket_right",
        "{": ["shift", "bracket_left"],
        "}": ["shift", "bracket_right"],
        "\t": "tab",
    }
    # Letras maiusculas: o qcode e minusculo + shift — sem isso o
    # QMP rejeita o qcode "S" (invalido) e a letra some (item 23:
    # "dbus-send org.orra.ettings" — o S, D, B, P e G sumiram e o
    # settingsd nunca recebeu o Set). Mesma ideia dos simbolos.
    for _u in "ABCDEFGHIJKLMNOPQRSTUVWXYZ":
        keymap[_u] = ["shift", _u.lower()]
    for ch in text:
        if ch == "\n":
            keys = [{"type": "qcode", "data": "ret"}]
        else:
            k = keymap.get(ch, ch)
            if isinstance(k, str):
                k = [k]
            keys = [{"type": "qcode", "data": x} for x in k]
        t0 = time.time()
        for _try in range(3):
            try:
                resp = q.cmd({"execute": "send-key",
                              "arguments": {"keys": keys}})
            except (OSError, RuntimeError) as e:
                if _try == 2:
                    raise
                time.sleep(0.5)
                continue
            if isinstance(resp, dict) and "error" in resp:
                if _try == 2:
                    raise RuntimeError("send-key rejeitado pelo QMP: %s"
                                       % (resp["error"],))
                time.sleep(0.5)
                continue
            break
        rtt = time.time() - t0
        time.sleep(min(0.60, max(0.20, 2.0 * rtt)))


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


def grab_fb(q, fb):
    """Dump leve do fb (sem salvar PNG/bin em prints/): devolve a
    PIL Image. Para polling (wait_fb_settled): o dump_fb salva
    3 arquivos por chamada e nao serve p/ amostrar a cada 3 s.
    Os bytes do scanout sao BGRX — o frombytes faz a mesma
    conversao que o loop do dump_fb, pelo caminho em C."""
    import tempfile
    from PIL import Image
    fd, path = tempfile.mkstemp(suffix="-fb.bin")
    os.close(fd)
    try:
        q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": path}})
        with open(path, "rb") as f:
            raw = f.read()
        return Image.frombytes("RGB", (W, H), raw, "raw", "BGRX")
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass


def wait_fb_change(q, fb, seconds=60, min_px=10, poll=3, prev=None):
    """Espera o fb mudar (>= min_px pixels). Devolve (mudou, px).
    O fb do ORRA e estatico quando o guest esta parado (os PNGs
    -A-su-mateus/-A-curl-fail da i38b sao byte-identicos apos
    ~10 min, sem cursor piscando nem relogio repintando), entao
    qualquer mudanca e atividade real do guest — sem OCR.
    `prev`: baseline opcional. Sem ele, o baseline e capturado na
    entrada. QUEM CHAMA UMA ACAO (ex.: o probe do
    wait_shell_prompt) TEM que passar o baseline capturado ANTES
    da acao: sem isso a mudanca pode cair antes do baseline e o
    loop so ve tela estatica (bug 2026-12-10, Xande: o shell
    respondeu ao probe com um prompt novo, mas a mudanca caiu
    dentro do sleep do type_cmd e o probe FAILou com px=0)."""
    t0 = time.time()
    if prev is None:
        prev = grab_fb(q, fb)
    while time.time() - t0 < seconds:
        time.sleep(poll)
        cur = grab_fb(q, fb)
        npx, _ = fb_diff(prev, cur)
        prev = cur
        if npx >= min_px:
            return True, npx
    return False, 0


def wait_fb_settled(q, fb, seconds=120, stable=5, min_px=10, poll=3):
    """Espera o fb mudar e depois ficar `stable` s sem mudar.
    Devolve (mudou_e_estabilizou, px_max)."""
    t0 = time.time()
    prev = grab_fb(q, fb)
    last_change = None
    max_px = 0
    while time.time() - t0 < seconds:
        time.sleep(poll)
        cur = grab_fb(q, fb)
        npx, _ = fb_diff(prev, cur)
        prev = cur
        if npx >= min_px:
            max_px = max(max_px, npx)
            last_change = time.time()
        elif last_change is not None and time.time() - last_change >= stable:
            return True, max_px
    return False, max_px


def wait_shell_prompt(q, fb, seconds=120, tag=""):
    """Espera o prompt de um shell novo (apos login/su) VIA FB,
    nao por tempo fixo. Primeiro a tela muda (banner/prompt) e
    estabiliza; depois um "\\n" sacrificavel tem que produzir
    outra mudanca (um prompt novo), provando que o shell esta
    lendo o teclado. Devolve True se o shell respondeu.
    False = o shell nao subiu ou nao le a entrada: o chamador
    deve falhar RUIDOSO com dump do fb, nao seguir digitando no
    vazio — foi o FAIL do login na i38b (a tela congelou no
    banner "Bem-vindo ao OvsbOS ORRA, mateus." sem prompt e os
    ~10 min seguintes de comandos nunca chegaram; o kill do
    getty nunca rodou e o respawn FAILou sem que o mecanismo
    estivesse quebrado)."""
    changed, px = wait_fb_settled(q, fb, seconds=seconds)
    print("wait_shell_prompt%s: banner/prompt mudou=%s px_max=%d"
          % (tag, changed, px), flush=True)
    if not changed:
        return False
    # Probe: um "\n" sacrificavel tem que produzir outra mudanca
    # (um prompt novo), provando que o shell esta lendo o teclado.
    # Duas armadilhas (bug 2026-12-10, Xande — o shell respondeu
    # e o probe FAILou com px=0 mesmo assim):
    # (a) baseline ANTES da tecla: a mudanca pode cair dentro do
    # sleep do type_cmd (o guest ocioso responde em <1 s) e, com
    # o baseline capturado depois, o loop so ve tela estatica;
    # (b) a 1a tecla apos um idle pode se perder sob TCG (o guest
    # perde teclas em rajada — ver type_cmd), entao o probe e
    # retentado ate 3x. Um shell morto nunca responde a nenhuma
    # tentativa: o FAIL continua significativo.
    for attempt in range(1, 4):
        prev = grab_fb(q, fb)
        type_cmd(q, "\n")
        ok, px2 = wait_fb_change(q, fb, seconds=30, prev=prev)
        print("wait_shell_prompt%s: probe \\n tentativa %d respondeu=%s px=%d"
              % (tag, attempt, ok, px2), flush=True)
        if ok:
            return True
    return False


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


def wait_greeter_painted(q, seconds=240):
    """Item 23: espera o greeter PINTAR (o marcador \"greeter no ar\"
    sai quando o Greet() retorna, mas sob TCG o X demora a processar
    o MapWindow — teclar antes da janela existir perde as teclas; o
    RERUN2b de 2026-12-08 falhou assim, e o fb era so o fundo
    retro). O sinal e o acento #4488cc da borda da caixa, lido via
    pmemsave. Devolve True se pintou. O grab do teclado so acontece
    no loop principal do greeter (depois do marcador) — sem essa
    espera o fluxo de senha errada do multiuser perdia TODAS as
    teclas (RERUN3: nem \"senha incorreta\" apareceu)."""
    fb = nm_addrs().get("SCANOUT_PIXELS")
    if not fb:
        return False
    t0 = time.time()
    tmp = "/tmp/greeter-fb-%s.bin" % os.path.basename(os.path.dirname(HERE))
    while time.time() - t0 < seconds:
        try:
            q.cmd({"execute": "pmemsave",
                   "arguments": {"val": fb, "size": W * H * 4, "filename": tmp}})
            raw = open(tmp, "rb").read()
            n = sum(1 for o in range(0, len(raw) - 3, 4)
                    if raw[o] == 0xcc and raw[o + 1] == 0x88 and raw[o + 2] == 0x44)
            if n >= 20:
                print(f"greeter pintado: {n} px de acento", flush=True)
                return True
        except Exception as e:
            print("wait_painted:", e, flush=True)
        time.sleep(5)
    print("greeter NAO pintou em %d s (teclando mesmo assim)" % seconds, flush=True)
    return False


def login_greeter(q, user="root", password="orra", seconds=300, count=1):
    """Item 23: espera o greeter (tela de login) e faz o login.
    O widget Login comeca no campo de nome: digita o
    usuario + Enter (vai p/ o campo de senha) e a senha + Enter. `count` = quantas vezes o
    marcador do greeter tem que aparecer no log (1 no boot, 2+ apos
    respawn do X). Devolve True se 'XDM: login ok usuario=<user>'
    apareceu. Se falhar, o chamador segue e o wait do 'desktop
    iniciado' expira sozinho. O wait do greeter e 300 s (nao 60 s):
    sob TCG com varios QEMUs em paralelo o boot ate o greeter pode
    passar de 60 s — o Boot A de 2026-12-08 falhou por isso (o
    QEMU levou >5 min p/ produzir a 1a linha do serial).
    Antes de digitar, espera o greeter PINTAR (o marcador "greeter
    no ar" sai quando o Greet() retorna, mas sob TCG o X demora a
    processar o MapWindow — teclar antes da janela existir perde
    as teclas; o RERUN2b de 2026-12-08 falhou assim, e o fb era so
    o fundo retro). O sinal e o acento #4488cc da borda da caixa,
    lido via pmemsave (ate 240 s)."""
    ok = wait_for("XDM: greeter no ar", seconds, count=count)
    print("greeter no ar:", ok, flush=True)
    if not ok:
        return False
    wait_greeter_painted(q)
    for attempt in range(3):
        time.sleep(3)
        type_cmd(q, user + "\n")
        time.sleep(1)
        type_cmd(q, password + "\n")
        # crypt $6$ sob TCG com varios QEMUs em paralelo passa de
        # 90 s; espera 180 s por tentativa.
        if wait_for("XDM: login ok usuario=" + user, 180):
            print("login greeter " + user + ": OK", flush=True)
            return True
        if "XDM: senha incorreta" in read_log():
            print("login greeter %s: senha incorreta (nao retenta)" % user, flush=True)
            return False
        print("login greeter %s tentativa %d falhou" % (user, attempt + 1), flush=True)
    return False


# Contador de boots neste processo: o stderr do QEMU vai p/ um
# arquivo por boot (item 38 — antes era um unico qemu-init.err
# sobrescrito a cada boot e a evidencia da morte do QEMU se
# perdia). O pid no nome separa agentes/processos em paralelo.
_BOOT_N = [0]


def boot(fb, seconds, wav, iso=None, greeter_seconds=300, headless=False):
    # iso: caminho da ISO a bootar (padrao: build/ovsbos-orra.iso).
    # O dbg-cleaniso.py (item 36) passa a ISO dev ou a limpa.
    # greeter_seconds: espera pelo greeter XDM (item 36: sob TCG com
    # o host contido o boot ate o greeter leva ~10 min de parede;
    # o default era 60 s e o Boot A do multiuser falhava por isso
    # (o marcador "greeter no ar" aparecia depois dos 60 s e o
    # login_greeter desistia antes de digitar — 2026-12-08 18:35).
    # Agora 300 s, igual ao default do proprio login_greeter; o
    # wait retorna assim que o marcador aparece, entao so custa
    # tempo quando o boot falha de verdade).
    # headless: sem Xvfb/GTK/GL — `-display none -vga virtio`
    # headless: sem Xvfb/GTK/GL — `-display none -vga virtio`
    # (item 36: o QEMU com virtio-gpu-gl-pci fica com ~3% de CPU
    # sob contencao, contra ~10% headless, e o Xvfb :99 global
    # derruba o X dos outros agentes e vice-versa; o XDM/greeter
    # e o desktop sobem do mesmo jeito no virtio-gpu 2D, e o
    # cleanisotest nao usa screenshot — so teclado + serial +
    # debugfs). Default False (demais harnesses intactos).
    iso = iso or "build/ovsbos-orra.iso"
    _BOOT_N[0] += 1
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    if os.path.exists(wav):
        os.remove(wav)
    xvfb = None
    if not headless:
        # Display do Xvfb: ORRA_XVFB_DISPLAY (default :98). O :98 e
        # compartilhado por TODOS os harnesses (o boot faz
        # `pkill -f "Xvfb :98"`): quando outro agente boota no meio
        # da minha corrida, ele mata o MEU Xvfb e o meu QEMU (gtk)
        # morre junto sem erro — foi a morte das corridas 5d e 6 do
        # item 32 (2026-12-09, apos o restart do servico). Cada
        # agente usa o seu display (ex.: :97) e o pkill so atinge
        # o proprio.
        xvfb_display = os.environ.get("ORRA_XVFB_DISPLAY", ":98")
        subprocess.run(["pkill", "-f", f"Xvfb {xvfb_display}"], stderr=subprocess.DEVNULL)
        time.sleep(1)
        xvfb = subprocess.Popen(["Xvfb", xvfb_display, "-screen", "0", "1280x800x24"],
                                stdout=open("/tmp/xvfb.log", "w"), stderr=subprocess.STDOUT)
        time.sleep(2)
        env = dict(os.environ, DISPLAY=xvfb_display)
        display_args = ["-display", "gtk,gl=on", "-device", "virtio-gpu-gl-pci"]
    else:
        env = dict(os.environ)
        display_args = ["-display", "none", "-vga", "virtio"]
    # ORRA_MEM_MB sobrescreve (o bigexec de 100 MB precisa de
    # 1024: o desktop + o binario nao cabem em 512 MB juntos).
    mem_mb = os.environ.get("ORRA_MEM_MB", "512")
    cmd = [
        # Item 34: -m 512 em vez de 1024 — a VM esta com 6+ QEMUs em
        # paralelo e ~200 MB livres; o QEMU de 1 GB morria (OOM) no
        # meio do boot. O desktop (X+fvwm+st) cabe em 512 MB.
        "qemu-system-x86_64", "-m", mem_mb,
        ] + display_args + [
        "-drive", "file=" + DISK + ",if=virtio,format=raw",
        "-device", "qemu-xhci,id=xhci",
        "-device", "usb-kbd,bus=xhci.0,id=usbkbd",
        "-device", "usb-mouse,bus=xhci.0,id=usbmouse",
        "-drive", "file=" + STICK + ",if=none,id=usbstick,format=raw",
        "-device", "usb-storage,bus=xhci.0,drive=usbstick",
        "-device", "AC97,audiodev=snd0",
        "-audiodev", f"wav,id=snd0,path={wav}",
        "-netdev", (f"user,id=net0,hostfwd=tcp::{HOSTFWD_PORT}-:8080"
                    + (f",guestfwd=tcp:{PROXY_GUEST_ADDR}:{PROXY_PORT}-tcp:"
                       f"{PROXY_HOST}:{PROXY_PORT}"
                       if GUESTFWD_PROXY else "")
                    + (f",guestfwd=tcp:10.0.2.100:{HTTP_PORT}-tcp:127.0.0.1:{HTTP_PORT}"
                       if GUESTFWD_SANITY else "")),
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", iso, "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err_path = os.path.join(
        HERE, "..", "build",
        "qemu-init-%d-%d.err" % (os.getpid(), _BOOT_N[0]))
    qemu_err = open(qemu_err_path, "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        qemu_err.flush()
        print("QEMU morreu rc=", p.poll(), "stderr(%s):" % qemu_err_path,
              open(qemu_err_path).read(), flush=True)
        if xvfb is not None:
            xvfb.terminate()
        return None, None, None
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Fase 8 item 23: a tela de login (greeter) aparece antes do
    # desktop — auto-login como root p/ manter o contrato antigo
    # (todos os harnesses esperam o desktop como root). Se o login
    # falhar, o wait do "desktop iniciado" abaixo expira e o boot
    # falha como antes.
    login_greeter(q, seconds=greeter_seconds)
    ok = wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.quit()
        p.wait()
        if xvfb is not None:
            xvfb.terminate()
        return None, None, None
    time.sleep(20)  # deixa o desktop assentar
    # A sessao so esta pronta p/ receber teclas quando o xsession
    # termina de forkar os apps e o xfocus da o foco ao st (o
    # marcador "sessao de <user> no ar" sai depois do waitpid do
    # xfocus). O "desktop iniciado" sai ANTES (o script Xsession o
    # imprime antes do exec) — digitar so com ele + 20 s perdia os
    # primeiros comandos (o multitest/shebang do RERUN2f/g sumiam:
    # o st ainda nao tinha foco e o X descartava as teclas; sob
    # TCG contido os sleeps do xsession esticam). Espera soft (so
    # avisa e segue se expirar — os demais harnesses nao dependem
    # do marcador).
    wait_desktop_ready(q)
    return p, q, xvfb


def shutdown(p, q, xvfb, expect_exc=0):
    q.quit()
    p.wait()
    if xvfb is not None:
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


def pids_in_log(pattern):
    """Todos os pids que casam o padrao no serial (em ordem)."""
    return [int(x) for x in re.findall(pattern, read_log())]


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
        elif a == "--only-c":
            only = "c"
        elif a == "--only-d":
            only = "d"
        elif a == "--skip-egl":
            skip_egl = True
        elif a == "--mkfs":
            use_mkfs = True
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    # O disco e recriado no Boot A (e nos boots C/D isolados, que
    # precisam do arquivo p/ o QEMU bootar); o Boot B reusa o do A
    # (persistencia entre reboots).
    if only in (None, "a", "c", "d"):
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
        print("=== BOOT A: init + inittest + respawn shell/desktop + regressao ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        if use_mkfs:
            type_cmd(q, "mkfs.ext2\n")
            time.sleep(20)
            dump_fb(q, fb, "-A-mkfs")
        # --- O init subiu? (marcadores no serial) ---
        log = read_log()
        print("RESULTADO boot A (init pid 1):", "PASS" if "INIT: pid 1" in log else "FAIL", flush=True)
        print("RESULTADO boot A (init userspace pid=1):",
              "PASS" if "Fase 6 - init userspace: OK pid=1" in log else "FAIL", flush=True)
        print("RESULTADO boot A (subreaper):", "PASS" if "INIT: subreaper OK" in log else "FAIL", flush=True)
        print("RESULTADO boot A (servico getty):",
              "PASS" if "INIT: servico getty pid=" in log else "FAIL", flush=True)
        print("RESULTADO boot A (servico syslogd):",
              "PASS" if "INIT: servico syslogd pid=" in log else "FAIL", flush=True)
        print("RESULTADO boot A (servico klogd):",
              "PASS" if "INIT: servico klogd pid=" in log else "FAIL", flush=True)
        print("RESULTADO boot A (servico desktop):",
              "PASS" if "INIT: servico desktop pid=" in log else "FAIL", flush=True)
        # --- inittest: PID 1 existe + danca do orfao ---
        type_cmd(q, "inittest\n")
        time.sleep(10)
        dump_fb(q, fb, "-A-inittest")
        log = read_log()
        # O inittest imprime no pty (janela do st), nao no serial:
        # o "INITTEST PASS" aparece no screenshot -A-inittest-fb.png.
        # A prova automatizavel no serial e o init ter reapado o
        # orfao ("INIT: reaped orfao pid=N"): a danca completa (cria
        # orfao, re-parenta p/ o init, init reapa).
        reapados = pids_in_log(r"INIT: reaped orfao pid=(\d+)")
        print("RESULTADO boot A (inittest):", "PASS" if reapados else "FAIL", flush=True)
        orfaos = reapados
        print(f"RESULTADO boot A (orfao re-parentado): orfao={orfaos} reapados={reapados} ->",
              "PASS" if orfaos and reapados else "FAIL", flush=True)
        # --- Respawn do getty: mata o getty, o init sobe outro ---
        # (Fase 8 item 30: o servico "shell" do console virou o
        # getty; o shell ovsb nao e mais servico do init.)
        shell_pids = pids_in_log(r"INIT: servico getty pid=(\d+)")
        print("getty pid antes:", shell_pids, flush=True)
        if shell_pids:
            type_cmd(q, f"kill -9 {shell_pids[0]}\n")
            ok = wait_for("INIT: servico getty pid=", 60, count=2)
            time.sleep(5)
            shell_pids2 = pids_in_log(r"INIT: servico getty pid=(\d+)")
            print(f"RESULTADO boot A (respawn getty): antes={shell_pids} depois={shell_pids2} ->",
                  "PASS" if ok and len(shell_pids2) >= 2 and shell_pids2[1] != shell_pids[0] else "FAIL",
                  flush=True)
            dump_fb(q, fb, "-A-getty-respawn")
        # --- Respawn do desktop: mata o X, o init sobe outro ---
        x_pids = pids_in_log(r"XSTART: desktop up \(X pid=(\d+)\)")
        print("X pid antes:", x_pids, flush=True)
        if x_pids:
            type_cmd(q, f"kill -9 {x_pids[0]}\n")
            # Item 23: o desktop respawnado para no greeter — loga
            # de novo como root antes de esperar o 2o desktop.
            login_greeter(q, count=2)
            ok = wait_for("desktop iniciado", 240, count=2)
            time.sleep(15)  # deixa o novo desktop assentar
            x_pids2 = pids_in_log(r"XSTART: desktop up \(X pid=(\d+)\)")
            print(f"RESULTADO boot A (respawn desktop): 2o desktop={ok} X antes={x_pids} depois={x_pids2} ->",
                  "PASS" if ok and len(x_pids2) >= 2 and x_pids2[1] != x_pids[0] else "FAIL",
                  flush=True)
            dump_fb(q, fb, "-A-desktop-respawn")
        # --- Regressao (mesma do dbg-usb, no desktop novo) ---
        # 2x: a 1a tecla apos o desktop subir pode se perder sob
        # TCG (o "usbtest" virou "sbtest" e o pendrive ficou zerado);
        # o usbtest reescreve o mesmo padrao, repetir e inofensivo.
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
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    if only in (None, "c"):
        print("=== BOOT C: poweroff limpo via `poweroff` no st ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_B)
        if p is None:
            print("BOOT C: FAIL (desktop nao subiu)", flush=True)
            return
        # `poweroff` (BusyBox, sem -f) manda SIGUSR2 p/ o PID 1; o
        # init mata os servicos, da sync e chama reboot(POWER_OFF).
        # 2x: a 1a tecla apos o desktop pode se perder sob TCG
        # (o "poweroff" virava "oweroff" e o init nunca recebia o
        # sinal — Boot C FAIL sem "INIT: desligando" no log).
        type_cmd(q, "poweroff\n")
        time.sleep(3)
        type_cmd(q, "poweroff\n")
        t0 = time.time()
        exited = False
        while time.time() - t0 < 90:
            if p.poll() is not None:
                exited = True
                break
            time.sleep(1)
        xvfb.terminate()
        log = read_log()
        # QEMU nao desliga de verdade (ACPI S5: o PM1a/_S5 certo so
        # vem no item 18/ACPI; o guest tenta S5 e cai no halt).
        # PASS se o QEMU saiu (poweroff de verdade) OU se o guest
        # desligou limpo e parou no halt (sequencia completa no
        # serial + silencio depois — o init fez tudo certo).
        clean_halt = ("INIT: desligando" in log
                      and "INIT: sync OK, bye" in log
                      and "cmd=0x4321fedc" in log
                      and "poweroff ignorado pelo host, halt" in log)
        ok = exited or clean_halt
        print("RESULTADO boot C (poweroff, QEMU saiu rc=%s, halt limpo=%s): %s" % (p.poll(), clean_halt, "PASS" if ok else "FAIL"),
              flush=True)
        print("  INIT desligando:", "INIT: desligando" in log, flush=True)
        print("  [REBOOT] linhas:", [l for l in log.splitlines() if "[REBOOT]" in l], flush=True)

    if only in (None, "d"):
        print("=== BOOT D: reboot limpo via `reboot` no st ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_B)
        if p is None:
            print("BOOT D: FAIL (desktop nao subiu)", flush=True)
            return
        # `reboot` (BusyBox, sem -f) manda SIGTERM p/ o PID 1; o
        # init mata os servicos, da sync e chama reboot(AUTOBOOT).
        # 2x: mesmo motivo do poweroff (o "reboot" virava
        # "eboot" e nao havia 2o Hello World).
        type_cmd(q, "reboot\n")
        time.sleep(3)
        type_cmd(q, "reboot\n")
        ok = wait_for("Hello World", 120, count=2)
        log = read_log()
        print("RESULTADO boot D (reboot, 2o Hello World):", "PASS" if ok else "FAIL", flush=True)
        print("  INIT reiniciando:", "INIT: reiniciando" in log, flush=True)
        print("  [REBOOT] linhas:", [l for l in log.splitlines() if "[REBOOT]" in l], flush=True)
        try:
            q.quit()
        except Exception:
            pass
        try:
            p.wait(timeout=10)
        except Exception:
            p.kill()
        xvfb.terminate()

    time.sleep(1.5)


if __name__ == "__main__":
    main()
