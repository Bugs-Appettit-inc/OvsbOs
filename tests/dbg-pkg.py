#!/usr/bin/env python3
# SUITE: core
"""Harness do gerenciador de pacotes (Fase 8 item 22).

O repo e um servidor HTTP no host (10.0.2.2:18081, mesma porta do
nettest/appstest): /repo/INDEX + /repo/ola-1.0.orra, montados
na hora com tools/mkpkg.py a partir de userland/build/ola-pkg.
A raiz (/) serve a pagina ORRA (p/ o nettest e o appstest, como no
dbg-dns.py).

Boot A: dnstest + nettest + appstest + regressao (usbtest/mouse,
sndtest, tmpfstest, ext2test, addrtest, echo, mount /home) +
pkgtest (8 passos) + `pkg list` e ola no st. Boot B:
persistencia (pkg list mostra ola 1.0, /home/bin/ola roda) +
ext2test verify + usbtest verify + egl-test.

A prova do pacote REAL (binario de verdade da internet de
verdade, pedido pelo usuario) NAO roda neste harness: ela vive em
tests/dbg-pkg-proxy.py. No sandbox o guest nao alcanca a internet
(TCP direto recusado com -111; o proxy 198.19.0.1:3128 tambem nao
e alcancavel do guest, nem via guestfwd — ver PROGRESS.md, item
22). No PC Gentoo (rede de verdade) o comando e:
  curl -o /home/bin/toybox http://landley.net/toybox/bin/toybox-x86_64
  chmod 755 /home/bin/toybox
  toybox --version   (esperado: toybox 0.8.15)

ORDEM IMPORTANTE: o ext2test roda ANTES do pkgtest — o `pkg`
monta /home sozinho se precisar, e o ext2test falha se /home ja
estiver montado quando ele comeca (o 1o mount dele espera 0).

O que o agente confere nos PNGs:
  -A-dns:  "DNSTEST tcp-dhcp OK ..." e "DNSTEST DONE ok=2/6"
  -A-net:  "NETTEST PASS"
  -A-apps: "APPSTEST PASS 5/5"
  -A-usb:  "USBTEST PASS devs=3" + "STOR PASS"
  -A-snd:  "SNDTEST PASS"
  -A-tmpfs / -A-ext2test / -A-addr / -A-echo / -A-mounthome: PASS
  -A-pkgtest: "PKGTEST PASS 8/8"
  -A-pkglist: "ola 1.0" no `pkg list`
  -A-ola: "Ola do pacote ORRA!" no st
  -B-verify / -B-usbverify / -B-pkglist / -B-ola / -B-egl

Uso: python3 tests/dbg-pkg.py [--seconds N] [--only-a|--only-b]
       [--skip-egl]
"""
import importlib.util
import os
import shutil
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

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..")
REPO_DIR = os.path.join(ROOT, "build", "repo")
STAGE_DIR = os.path.join(ROOT, "build", "repo-staging")

PAGE1 = (b"<html><head><title>ORRA teste</title></head><body>"
         b"<h1>ORRA - pagina de teste</h1>"
         b"<p>Este e o navegador de texto do OvsbOS ORRA. Se voce le "
         b"isto, o DNS, o TCP, o HTTP e o parse HTML funcionam.</p>"
         b"<p>Links: <a href=\"/pagina2\">segunda pagina</a> e "
         b"<a href=\"http://orra.test:18081/\">voltar ao inicio</a>.</p>"
         b"</body></html>")


def build_repo():
    """Monta o pacote ola-1.0.orra + INDEX em build/repo/."""
    ola_bin = os.path.join(ROOT, "userland", "build", "ola-pkg")
    if not os.path.exists(ola_bin):
        print("REPO: falta userland/build/ola-pkg (rode `make iso` antes)",
              flush=True)
        return False
    if os.path.exists(STAGE_DIR):
        shutil.rmtree(STAGE_DIR)
    os.makedirs(os.path.join(STAGE_DIR, "bin"))
    os.makedirs(os.path.join(STAGE_DIR, "share"))
    shutil.copy(ola_bin, os.path.join(STAGE_DIR, "bin", "ola"))
    os.chmod(os.path.join(STAGE_DIR, "bin", "ola"), 0o755)
    with open(os.path.join(STAGE_DIR, "share", "ola.txt"), "w") as f:
        f.write("Ola do pacote ola 1.0\n")
    os.makedirs(REPO_DIR, exist_ok=True)
    r = subprocess.run(
        [sys.executable, os.path.join(ROOT, "tools", "mkpkg.py"),
         STAGE_DIR, "ola", "1.0", "Programa de exemplo do gerenciador",
         "-o", os.path.join(REPO_DIR, "ola-1.0.orra")],
        capture_output=True, text=True)
    print("mkpkg:", r.stdout.strip(), r.stderr.strip(), flush=True)
    if r.returncode != 0:
        return False
    with open(os.path.join(REPO_DIR, "INDEX"), "w") as f:
        f.write(r.stdout.strip() + "\n")
    print("REPO: INDEX =", open(os.path.join(REPO_DIR, "INDEX")).read().strip(),
          flush=True)
    return True


def http_server_repo(stop):
    """TCP 18081: / serve a pagina ORRA; /repo/* serve o repo."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", 18081))
    srv.listen(4)
    srv.settimeout(1.0)
    base.hlog("HTTP server (ORRA + repo) ouvindo em 0.0.0.0:18081")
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
            line = data.split(b"\r\n")[0] if data else b""
            parts = line.split(b" ")
            path = parts[1].decode(errors="replace") if len(parts) > 1 else "/"
            if path.startswith("/repo/"):
                fname = os.path.join(REPO_DIR, path[len("/repo/"):])
                if os.path.isfile(fname):
                    body = open(fname, "rb").read()
                    resp = (b"HTTP/1.0 200 OK\r\nContent-Type: "
                            b"application/octet-stream\r\nContent-Length: "
                            + str(len(body)).encode() + b"\r\n\r\n" + body)
                    c.sendall(resp)
                    base.hlog(f"HTTP 200 repo {path} ({len(body)} bytes)")
                else:
                    c.sendall(b"HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                    base.hlog(f"HTTP 404 repo {path}")
            else:
                resp = (b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n"
                        b"Content-Length: " + str(len(PAGE1)).encode() +
                        b"\r\n\r\n" + PAGE1)
                c.sendall(resp)
                base.hlog("HTTP 200 enviado (pagina ORRA)")
        except OSError:
            pass
        finally:
            c.close()
    srv.close()


def pkg_host_check():
    """Confere no host o que o pkg instalou no disco ext2 (Boot A):
    /bin/ola, /share/ola.txt e /etc/pkgdb/ola via debugfs."""
    ok = True

    def debugfs(cmd):
        r = subprocess.run(["debugfs", "-R", cmd, base.DISK],
                           capture_output=True, text=True)
        return r.stdout

    ls_bin = debugfs("ls -l /bin")
    print("debugfs ls /bin:\n" + ls_bin, flush=True)
    if "ola" not in ls_bin:
        print("HOST pkg: falta ola em /bin", flush=True)
        ok = False
    txt = debugfs("cat /share/ola.txt")
    print("debugfs cat /share/ola.txt:", repr(txt), flush=True)
    if "pacote ola" not in txt:
        print("HOST pkg: ola.txt diverge", flush=True)
        ok = False
    db = debugfs("cat /etc/pkgdb/ola")
    print("debugfs cat /etc/pkgdb/ola:\n" + db, flush=True)
    if "version=1.0" not in db or "/home/bin/ola" not in db:
        print("HOST pkg: pkgdb/ola diverge", flush=True)
        ok = False
    print("HOST pkg verify:", "PASS" if ok else "FAIL", flush=True)
    return ok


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
        if not build_repo():
            print("REPO: FAIL (nao montei o pacote)", flush=True)
            return

    stop = threading.Event()
    if only in (None, "a"):
        if os.path.exists(base.HOST_LOG):
            os.remove(base.HOST_LOG)
        threading.Thread(target=http_server_repo, args=(stop,),
                         daemon=True).start()
        time.sleep(1)

    if only in (None, "a"):
        print("=== BOOT A: pacotes + regressao ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, base.WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        log = base.read_log()
        print("RESULTADO boot A (desktop):",
              "PASS" if "desktop iniciado" in log else "FAIL", flush=True)
        # --- regressao antes do pkgtest (o ext2test precisa rodar
        # com /home desmontado; o pkg montaria /home antes dele) ---
        base.type_cmd(q, "dnstest\n")
        time.sleep(25)
        base.dump_fb(q, fb, "-A-dns")
        print("RESULTADO boot A (dnstest): ver o PNG -A-dns "
              "('DNSTEST tcp-dhcp OK ...' e 'DONE ok=2/6')", flush=True)
        base.type_cmd(q, "nettest\n")
        time.sleep(20)
        base.dump_fb(q, fb, "-A-net")
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)",
              flush=True)
        base.type_cmd(q, "appstest\n")
        time.sleep(20)
        base.dump_fb(q, fb, "-A-apps")
        print("RESULTADO boot A (appstest): ver o PNG -A-apps "
              "(APPSTEST PASS 5/5)", flush=True)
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
        # --- o item 22: pkgtest (8 passos) ---
        base.type_cmd(q, "pkgtest\n")
        time.sleep(120)
        base.dump_fb(q, fb, "-A-pkgtest")
        print("RESULTADO boot A (pkgtest): ver o PNG -A-pkgtest "
              "('PKGTEST PASS 8/8')", flush=True)
        # --- prova manual no st: pkg list + ola pelo nome ---
        base.type_cmd(q, "pkg list\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-A-pkglist")
        print("RESULTADO boot A (pkg list): ver o PNG -A-pkglist "
              "('ola 1.0')", flush=True)
        base.type_cmd(q, "ola\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-A-ola")
        print("RESULTADO boot A (ola): ver o PNG -A-ola "
              "('Ola do pacote ORRA!')", flush=True)
        base.shutdown(p, q, xvfb, expect_exc=1)
        host_ok = base.host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        pkg_ok = pkg_host_check()
        print("RESULTADO boot A (pkg host):", "PASS" if pkg_ok else "FAIL", flush=True)
        stick_ok = base.stick_check()
        print("RESULTADO boot A (stick):", "PASS" if stick_ok else "FAIL", flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3 + STOR PASS)", flush=True)
        print("RESULTADO boot A (snd): ver o PNG -A-snd (SNDTEST PASS)", flush=True)
        stop.set()

    if only in (None, "b"):
        print("=== BOOT B: persistencia do pacote + egl-test ===", flush=True)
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
        # O pacote sobreviveu ao reboot? (pkg list monta /home
        # sozinho; o ola roda pelo PATH com /home/bin.)
        base.type_cmd(q, "pkg list\n")
        time.sleep(15)
        base.dump_fb(q, fb, "-B-pkglist")
        print("RESULTADO boot B (pkg list): ver o PNG -B-pkglist ('ola 1.0')", flush=True)
        base.type_cmd(q, "ola\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-B-ola")
        print("RESULTADO boot B (ola): ver o PNG -B-ola ('Ola do pacote ORRA!')", flush=True)
        if not skip_egl:
            base.type_cmd(q, "egl-test\n")
            time.sleep(120)
            base.dump_fb(q, fb, "-B-egl")
        base.shutdown(p, q, xvfb)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / ola 1.0 / triangulo)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
