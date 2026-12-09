#!/usr/bin/env python3
# SUITE: core
"""dbg-tcpext.py — teste de mecanismo do fix do TCP externo (2026-12-08).

O fix (kernel/src/kernel/net.rs):
  Fix 1: tcp_tick RTX_SYN retransmite SYN PURO p/ cliente em
    SYN_SENT (antes mandava sempre SYN|ACK com ack=0 — o libslirp
    descarta com RST sem criar o socket de saida).
  Fix 2: ip_send_raw roteia via cfg.gateway quando o destino esta
    fora da sub-rede (antes fazia ARP p/ o IP externo direto e o
    primeiro SYN era descartado).

O que este harness prova NESTE sandbox (sem tcpdump aqui):
  - O guest completa o handshake TCP p/ um host externo de verdade
    (landley.net): o slirp cria o socket de saida e o middlebox do
    sandbox aceita a conexao (o handshake e instantaneo — o
    sandbox aceita qualquer TCP e so bloqueia o trafego com uma
    mensagem de politica). Antes do fix o connect() morria com
    -111 (RST do slirp) e nenhum socket de saida existia.
  - Evidencia dupla: (a) no guest, o `dnstest` (passo http-real) e
    o `curl` passam do connect — a falha (se houver) muda p/ a
    camada HTTP (resposta de politica, nao HTTP); (b) no host, o
    loop de `ss -tnp` registra o socket do QEMU p/ o IP do
    landley.net:80 em ESTABLISHED/SYN-SENT durante o curl.
  - O download do toybox NAO pode completar aqui (o middlebox
    devolve texto de politica em vez do binario) — a prova completa
    do pacote real continua sendo o teste ao vivo no Gentoo.

Passos no guest (st, como root):
  -T-dns:  `dnstest` (6 passos; o http-real mostra o IP resolvido)
  -T-curl1 / -T-curl2: `curl http://landley.net/` 2x seguidas
  -T-big:  `curl -o /tmp/toybox http://landley.net/toybox/bin/toybox-x86_64`
  -T-ls:   `ls -l /tmp/toybox`

Uso: python3 tests/dbg-tcpext.py
"""
import importlib.util
import os
import socket
import subprocess
import sys
import threading
import time

SPEC = importlib.util.spec_from_file_location(
    "dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)),
                             "dbg-init.py"))
base = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(base)

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                   "..", "prints", "tcpext")
os.makedirs(OUT, exist_ok=True)
SS_LOG = os.path.join(OUT, "ss.log")


def resolve_landley():
    try:
        return socket.getaddrinfo("landley.net", 80, socket.AF_INET)[0][4][0]
    except Exception:
        return "?"


def ss_poll(stop, target_ip):
    """Loop de `ss -tnp`: registra qualquer socket do QEMU p/ :80
    (qualquer peer) e qualquer linha com o IP-alvo. Amostra a cada
    0,1 s — o socket do slirp p/ o landley.net existe enquanto o
    guest faz o HTTP (connect + GET + resposta)."""
    with open(SS_LOG, "w") as f:
        f.write(f"alvo landley.net = {target_ip}\n")
        f.flush()
        while not stop.is_set():
            try:
                r = subprocess.run(["ss", "-tnp"], capture_output=True,
                                   text=True, timeout=5)
                for line in r.stdout.splitlines():
                    if "qemu" not in line:
                        continue
                    if (":80" in line or target_ip in line
                            or "ESTAB" in line or "SYN-SENT" in line):
                        f.write(f"{time.strftime('%H:%M:%S')} {line.strip()}\n")
                        f.flush()
            except Exception:
                pass
            time.sleep(0.1)


def main():
    target = resolve_landley()
    print("landley.net resolve p/", target, "(host)", flush=True)
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    # So o HTTP do host (18081): o passo TCP do nettest precisa
    # dele. O stub DNS 15353 fica DESLIGADO de proposito (o DNS
    # tem que ser o de verdade, via slirp).
    srv_stop = threading.Event()
    t_http = threading.Thread(target=base.http_server, args=(srv_stop,),
                              daemon=True)
    t_http.start()
    time.sleep(1)
    base.mkdisk(False)
    p, q, xvfb = base.boot(fb, 240, base.WAV_A)
    if p is None:
        print("BOOT: FAIL (desktop nao subiu)", flush=True)
        return
    log = base.read_log()
    print("RESULTADO (desktop):",
          "PASS" if "desktop iniciado" in log else "FAIL", flush=True)

    # Captura de pacotes no netdev do guest (QMP object-add
    # filter-dump): ve na hora se o SYN do guest sai, se o slirp
    # responde SYN+ACK e se ha RST. O pcap vai p/ prints/tcpext/
    # no fim da run.
    r = q.cmd({"execute": "object-add", "arguments": {
        "qom-type": "filter-dump", "id": "f1", "netdev": "net0",
        "file": "/tmp/cap-tcpext.pcap"}})
    print("filter-dump object-add:", r, flush=True)

    # ss-poll desde JA (cobre o http-real do dnstest tambem).
    stop = threading.Event()
    t = threading.Thread(target=ss_poll, args=(stop, target), daemon=True)
    t.start()
    print("ss-poll ligado (log em prints/tcpext/ss.log)", flush=True)

    # Espaco inicial em todo comando: o flake da 1a tecla (item 23)
    # come o 1o caractere digitado — o espaco e absorvido e o ash
    # ignora whitespace inicial. Sem isso o `dnstest` vira `nstest`.
    base.type_cmd(q, " dnstest\n")
    time.sleep(60)
    base.dump_fb(q, fb, "-T-dns")
    print("RESULTADO (dnstest): ver o PNG -T-dns "
          "(http-real: OK ou sem resposta, e o IP resolvido)", flush=True)

    base.type_cmd(q, " nettest\n")
    time.sleep(60)
    base.dump_fb(q, fb, "-T-net")
    print("RESULTADO (nettest): ver o PNG -T-net "
          "(NETTEST PASS esperado — TCP p/ o host)", flush=True)

    # IP literal (sem DNS): o 104.20.23.154 e o IP real do
    # landley.net; o middlebox aceita TCP p/ ele na hora.
    base.type_cmd(q, " curl http://104.20.23.154/\n")
    time.sleep(40)
    base.dump_fb(q, fb, "-T-lit")
    print("RESULTADO (lit): ver o PNG -T-lit", flush=True)

    base.type_cmd(q, " curl http://landley.net/\n")
    time.sleep(40)
    base.dump_fb(q, fb, "-T-curl1")
    print("RESULTADO (curl1): ver o PNG -T-curl1", flush=True)

    base.type_cmd(q, " curl http://landley.net/\n")
    time.sleep(40)
    base.dump_fb(q, fb, "-T-curl2")
    print("RESULTADO (curl2): ver o PNG -T-curl2", flush=True)

    base.type_cmd(q, " curl -o /tmp/toybox http://landley.net/toybox/bin/toybox-x86_64\n")
    time.sleep(60)
    base.dump_fb(q, fb, "-T-big")
    print("RESULTADO (big): ver o PNG -T-big", flush=True)

    base.type_cmd(q, " ls -l /tmp/toybox\n")
    time.sleep(10)
    base.dump_fb(q, fb, "-T-ls")
    print("RESULTADO (ls): ver o PNG -T-ls", flush=True)

    stop.set()
    t.join(timeout=5)
    print("ss.log:", open(SS_LOG).read()[:3000], flush=True)
    srv_stop.set()
    base.shutdown(p, q, xvfb, expect_exc=0)
    # O pcap sai do /tmp (efemero) p/ prints/tcpext/ (persiste).
    try:
        import shutil
        shutil.copy("/tmp/cap-tcpext.pcap",
                    os.path.join(OUT, "cap.pcap"))
        print("pcap copiado p/ prints/tcpext/cap.pcap",
              os.path.getsize(os.path.join(OUT, "cap.pcap")),
              "bytes", flush=True)
    except Exception as e:
        print("pcap NAO copiado:", e, flush=True)
    print("RESULTADO: ver os PNGs -T-* e o ss.log", flush=True)


if __name__ == "__main__":
    main()
