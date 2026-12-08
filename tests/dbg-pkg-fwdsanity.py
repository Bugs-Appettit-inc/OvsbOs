#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: item 22 PAUSADO; sanidade do guestfwd
"""Sanidade do guestfwd (Fase 8 item 22).

O guest nao alcancou 10.0.2.100:3128 via guestfwd (run 3 do
dbg-pkg-proxy.py: "curl: falhou"). Duas causas possiveis:
(a) o guest nao alcanca 10.0.2.100 (ARP do ORRA / slirp nao
responde pelo endereco encaminhado) ou (b) o QEMU nao alcanca o
proxy 198.19.0.1:3128. Este harness distingue as duas: encaminha
10.0.2.100:18081 -> 127.0.0.1:18081 (o servidor HTTP do harness,
que o guest JA alcanca via 10.0.2.2:18081) e pede a pagina ORRA
por 10.0.2.100:18081, sem proxy.

  -S-page:    `curl http://10.0.2.100:18081/` (200 + pagina ORRA
              = o guest alcanca 10.0.2.100; a causa e o leg do proxy)
  -S-control: `curl http://10.0.2.2:18081/` (controle, caminho
              conhecido que funciona)

Uso: python3 tests/dbg-pkg-fwdsanity.py
"""
import importlib.util
import os
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


base = load("dbg_init", os.path.join(HERE, "dbg-init.py"))
pkg = load("dbg_pkg", os.path.join(HERE, "dbg-pkg.py"))


def main():
    base.GUESTFWD_SANITY = True
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    base.mkdisk(False)
    if not pkg.build_repo():
        print("REPO: FAIL", flush=True)
        return
    stop = threading.Event()
    threading.Thread(target=pkg.http_server_repo, args=(stop,),
                     daemon=True).start()
    time.sleep(1)
    p, q, xvfb = base.boot(fb, 240, base.WAV_A)
    if p is None:
        print("BOOT: FAIL (desktop nao subiu)", flush=True)
        stop.set()
        return
    log = base.read_log()
    print("RESULTADO (desktop):",
          "PASS" if "desktop iniciado" in log else "FAIL", flush=True)
    base.type_cmd(q, "curl http://10.0.2.100:18081/\n")
    time.sleep(40)
    base.dump_fb(q, fb, "-S-page")
    print("RESULTADO (page): ver o PNG -S-page "
          "('-> 200' + pagina ORRA = guestfwd funciona)", flush=True)
    base.type_cmd(q, "curl http://10.0.2.2:18081/\n")
    time.sleep(40)
    base.dump_fb(q, fb, "-S-control")
    print("RESULTADO (control): ver o PNG -S-control "
          "('-> 200', caminho conhecido)", flush=True)
    base.shutdown(p, q, xvfb, expect_exc=0)
    stop.set()
    print("RESULTADO: ver os PNGs -S-*", flush=True)


if __name__ == "__main__":
    main()
