#!/usr/bin/env python3
# SUITE: core
"""Harness do DNS de verdade (correcao do teste manual, pre-requisito
do item 22) — prova DNS real SEM o stub no host.

Diferenca p/ o tests/dbg-net.py: aqui o stub DNS 10.0.2.2:15353 NAO
e iniciado (nem UDP nem TCP) — o harness prova que nada escuta na
15353 antes do boot e o guest resolve example.com pelo DNS do DHCP
(slirp 10.0.2.3, via TCP neste sandbox) e pelo fallback 8.8.8.8.
So o servidor HTTP 18081 e iniciado (o passo TCP do nettest e o
WEB do appstest precisam dele; HTTP nao e DNS).

Boot A: dnstest + nettest + appstest + regressao (usbtest/mouse,
sndtest, tmpfstest, ext2test, addrtest, echo, mount /home) +
web http://example.com por ultimo. Boot B: ext2test verify +
usbtest verify + egl-test. PNGs em prints/init/ (OUT do dbg-init.py).

O que o agente confere nos PNGs:
  -A-dns:  "DNSTEST tcp-dhcp OK 198.18.53.3" e "DNSTEST DONE ok=2/6"
  -A-net:  "NETTEST PASS" (o passo DNS agora e o resolver real)
  -A-apps: "APPSTEST PASS 5/5" (o WEB usa o resolver real; o HTTP
           18081 serve a pagina ORRA, como no dbg-apps.py)
  -A-web:  "WEB FAIL fetch http://example.com" (o HTTP p/ o host
           real falha neste sandbox — ECONNREFUSED -111 — porque o
           egress barra TCP p/ fora; o escopo aqui e o DNS, e o
           HTTP real funciona numa rede normal)
  -A-web2: o st de volta apos o Esc, com a linha
           "web: DNS example.com -> 198.18.53.3"
  -A-usb:  "USBTEST PASS devs=3" + "STOR PASS"
  -A-snd:  "SNDTEST PASS"
  -A-tmpfs / -A-ext2test / -A-addr / -A-echo / -A-mounthome: PASS
  -B-verify / -B-usbverify / -B-egl: como no dbg-audio.py

Uso: python3 tests/dbg-dns.py [--seconds N] [--only-a|--only-b]
       [--skip-egl]
"""
import importlib.util
import os
import socket
import sys
import threading
import time

SPEC = importlib.util.spec_from_file_location(
    "dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)),
                             "dbg-init.py"))
base = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(base)


def stub_off_check():
    """Prova que o stub DNS 10.0.2.2:15353 nao existe: nada escuta
    na 15353 do host (TCP). Devolve True se nada responde."""
    try:
        s = socket.create_connection(("127.0.0.1", 15353), timeout=2)
        s.close()
        return False  # alguem escuta — o stub estaria ligado
    except OSError:
        return True


# Pagina HTTP do host (mesma do tests/dbg-apps.py): o WEB do
# appstest exige "200" E "ORRA" no corpo — o http_server do
# dbg-init.py responde "HELLO" (o nettest so precisa do "200").
PAGE1 = (b"<html><head><title>ORRA teste</title></head><body>"
         b"<h1>ORRA - pagina de teste</h1>"
         b"<p>Este e o navegador de texto do OvsbOS ORRA. Se voce le "
         b"isto, o DNS, o TCP, o HTTP e o parse HTML funcionam.</p>"
         b"<p>Links: <a href=\"/pagina2\">segunda pagina</a> e "
         b"<a href=\"http://orra.test:18081/\">voltar ao inicio</a>.</p>"
         b"</body></html>")


def http_server_orra(stop):
    """TCP 18081: serve a pagina ORRA (p/ o nettest e o appstest)."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", 18081))
    srv.listen(4)
    srv.settimeout(1.0)
    base.hlog("HTTP server (ORRA) ouvindo em 0.0.0.0:18081")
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
            base.hlog(f"HTTP request de {a}: {data[:60]!r}")
            resp = (b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n"
                    b"Content-Length: " + str(len(PAGE1)).encode() +
                    b"\r\n\r\n" + PAGE1)
            c.sendall(resp)
        except OSError:
            pass
        finally:
            c.close()
        base.hlog("HTTP 200 enviado")
    srv.close()


def main():
    seconds = 240
    only = None
    skip_egl = False
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        elif a == "--only-a":
            only = "a"
        elif a == "--only-b":
            only = "b"
        elif a == "--skip-egl":
            skip_egl = True
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    if only in (None, "a"):
        base.mkdisk(False)

    # --- o stub NAO existe aqui: so o HTTP 18081 sobe ---
    print("RESULTADO (stub DNS 15353 desligado):",
          "PASS" if stub_off_check() else "FAIL (alguem escuta na 15353!)",
          flush=True)
    stop = threading.Event()
    if only in (None, "a"):
        if os.path.exists(base.HOST_LOG):
            os.remove(base.HOST_LOG)
        threading.Thread(target=http_server_orra, args=(stop,),
                         daemon=True).start()
        time.sleep(1)

    if only in (None, "a"):
        print("=== BOOT A: DNS real + regressao ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, base.WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        log = base.read_log()
        print("RESULTADO boot A (desktop):",
              "PASS" if "desktop iniciado" in log else "FAIL", flush=True)
        # --- 1. dnstest: prova do DNS real (cadeia DHCP-UDP ->
        # DHCP-TCP -> 8.8.8.8-UDP -> 8.8.8.8-TCP) ---
        # FLAG (item 23): espaco inicial — a 1a tecla apos o desktop
        # subir pode se perder sob TCG e o `dnstest` virava `nstest:
        # not found`, entao o passo nunca rodava de fato. O espaco
        # inicial e absorvido pelo flake (o shell ignora espaco no
        # comeco da linha) e o comando chega inteiro.
        base.type_cmd(q, " dnstest\n")
        time.sleep(25)
        base.dump_fb(q, fb, "-A-dns")
        print("RESULTADO boot A (dnstest): ver o PNG -A-dns "
              "('DNSTEST tcp-dhcp OK 198.18.53.3' e 'DONE ok=2/6')",
              flush=True)
        # --- 2. nettest: passo DNS agora e o resolver real ---
        base.type_cmd(q, "nettest\n")
        time.sleep(20)
        base.dump_fb(q, fb, "-A-net")
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)",
              flush=True)
        # --- 3. appstest: WEB usa o resolver real ---
        base.type_cmd(q, "appstest\n")
        time.sleep(20)
        base.dump_fb(q, fb, "-A-apps")
        print("RESULTADO boot A (appstest): ver o PNG -A-apps "
              "(APPSTEST PASS 5/5)", flush=True)
        # --- regressao (mesma ordem do dbg-audio.py) ---
        base.type_cmd(q, "usbtest\n")
        time.sleep(15)
        base.dump_fb(q, fb, "-A-usb")
        inj_antes = base.read_log().count("[USB] mouse inj")
        im_antes = base.dump_fb(q, fb, "-A-mouse-before")
        q.cmd({"execute": "input-send-event",
               "arguments": {"events": [{"type": "rel", "data": {"axis": "x", "value": 100}}]}})
        time.sleep(3)
        im_depois = base.dump_fb(q, fb, "-A-mouse-after")
        npx, bbox = base.fb_diff(im_antes, im_depois)
        inj_depois = base.read_log().count("[USB] mouse inj")
        print(f"RESULTADO boot A (mouse): inj={inj_depois - inj_antes} px={npx} bbox={bbox}",
              flush=True)
        base.type_cmd(q, "sndtest\n")
        time.sleep(30)
        base.dump_fb(q, fb, "-A-snd")
        base.type_cmd(q, "tmpfstest\n")
        time.sleep(60)
        base.dump_fb(q, fb, "-A-tmpfs")
        base.type_cmd(q, "ext2test\n")
        ok = base.wait_for("[EXT2] mount OK", 120, count=2)
        print("boot A: 2x mount OK:", ok, flush=True)
        ok2 = base.wait_for("[EXT2] umount OK", 60)
        print("boot A: umount OK:", ok2, flush=True)
        time.sleep(15)
        base.dump_fb(q, fb, "-A-ext2test")
        base.type_cmd(q, "addrtest\n")
        time.sleep(25)
        base.dump_fb(q, fb, "-A-addr")
        base.type_cmd(q, "echo hi\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-A-echo")
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-A-mounthome")
        # --- 4. web POR ULTIMO: resolve um host real (o HTTP falha no
# sandbox) --- o web abre uma janela X e rouba o foco; o Esc
# que o fecha come o 1o caractere do comando seguinte (na 1a
# rodada o 'usbtest' virou 'sbtest: not found'). Por isso o
# web roda depois de toda a regressao, logo antes do shutdown.
        base.type_cmd(q, "web http://example.com\n")
        time.sleep(20)
        base.dump_fb(q, fb, "-A-web")
        print("RESULTADO boot A (web): ver o PNG -A-web "
              "('WEB FAIL fetch http://example.com' — o HTTP p/ fora "
              "falha no sandbox, esperado; o escopo e o DNS)",
              flush=True)
        q.cmd({"execute": "send-key",
               "arguments": {"keys": [{"type": "qcode", "data": "esc"}]}})
        time.sleep(15)
        base.dump_fb(q, fb, "-A-web2")
        print("RESULTADO boot A (web-dns): ver o PNG -A-web2 (o st "
              "de volta, com 'web: DNS example.com -> 198.18.53.3')",
              flush=True)
        base.shutdown(p, q, xvfb, expect_exc=1)
        host_ok = base.host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        stick_ok = base.stick_check()
        print("RESULTADO boot A (stick):", "PASS" if stick_ok else "FAIL", flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3 + STOR PASS)", flush=True)
        print("RESULTADO boot A (snd): ver o PNG -A-snd (SNDTEST PASS)", flush=True)
        stop.set()

    if only in (None, "b"):
        print("=== BOOT B: persistencia + egl-test ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, base.WAV_B)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            return
        base.type_cmd(q, "ext2test verify\n")
        ok = base.wait_for("[EXT2] mount OK", 120)
        print("boot B: mount OK:", ok, flush=True)
        time.sleep(20)
        base.dump_fb(q, fb, "-B-verify")
        base.type_cmd(q, "usbtest verify\n")
        time.sleep(15)
        base.dump_fb(q, fb, "-B-usbverify")
        print("RESULTADO boot B (usb-stor): ver o PNG -B-usbverify (USBTEST STOR VERIFY PASS)", flush=True)
        if not skip_egl:
            base.type_cmd(q, "egl-test\n")
            time.sleep(120)
            base.dump_fb(q, fb, "-B-egl")
        base.shutdown(p, q, xvfb)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
