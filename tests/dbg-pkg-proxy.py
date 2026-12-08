#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: item 22 PAUSADO; prova do pacote real, rede externa
"""Prova do pacote real (Fase 8 item 22) — ROTA 2 (Gentoo).

VEREDITO (2026-12-08, sandbox): a rota 1 (proxy do sandbox) esta
MORTA — provado em 3 runs, nao e chute:
  run 1 (sem guestfwd): `echo $http_proxy` mostrou a variavel
    chegando nos filhos, mas `curl http://198.19.0.1:3128/` deu
    "curl: falhou" — o sandbox bloqueia o TCP do guest p/ fora,
    mesmo p/ o proprio proxy (o direto tambem falha com -111, como
    o dnstest http-real ja mostrava).
  run 2 (guestfwd 10.0.2.2:3128): o QEMU rejeitou ("Conflicting/
    invalid host:port") — o slirp nao aceita guestfwd no gateway.
  run 3 (guestfwd 10.0.2.100:3128): o QEMU aceitou a regra, mas o
    guest nao alcanca 10.0.2.100 ("curl: falhou" ate p/ um GET no
    proprio proxy). O teste de sanidade (dbg-pkg-fwdsanity.py)
    provou a causa: `curl http://10.0.2.100:18081/` falha enquanto
    `curl http://10.0.2.2:18081/` retorna 200 — o guest so alcanca
    o gateway 10.0.2.2; qualquer outro 10.0.2.x e inalcançavel
    (o ARP p/ enderecos que nao sao o gateway nao e respondido).
  Ou seja: neste sandbox o guest so fala com 10.0.2.2. Nao ha
  caminho de rede p/ a internet — nem direto, nem via proxy, nem
  via guestfwd. Nao foi inventada nenhuma encenacao (o host nunca
  serviu o arquivo nem baixou o binario p/ o guest).

ROTA 2 — TESTE AO VIVO NO PC GENTOO (rede de verdade, sem
sandbox): rodar este harness la (ou os comandos na mao, no st):
  curl -o /home/bin/toybox http://landley.net/toybox/bin/toybox-x86_64
  chmod 755 /home/bin/toybox
  toybox --version   (esperado: toybox 0.8.15)
O alvo e HTTP puro, sem redirect, com Content-Length (o ORRA nao
tem TLS nem segue 3xx): landley.net/toybox/bin/toybox-x86_64
(toybox 0.8.15, ELF estatico, 777.976 bytes — abaixo do teto de
8 MiB do execve do ext2). Se a rede do Gentoo exigir proxy, antes:
  export http_proxy=http://<proxy-da-rede>:<porta>
(na rede do Gentoo, sem proxy, nao precisa de nada — o acesso e
direto). O `pkg install` a partir de um repositorio real usa o
mesmo transporte (http_get.h) ja provado no pkgtest passo 6; um
repositorio .orra publico ainda nao existe — p/ testar o `pkg`
contra um repo de verdade, subir um HTTP simples com o INDEX +
o .orra gerado por tools/mkpkg.py (ver PROGRESS.md, item 22).

Este harness (com GUESTFWD_PROXY = True) so serve p/ documentar
a tentativa no sandbox; no Gentoo ele roda com GUESTFWD_PROXY =
False (o padrao) e sem http_proxy (ou com o proxy da rede).

  -D-env:         `echo $http_proxy` apos o export
  -D-proxydirect: `curl http://10.0.2.100:3128/` (GET no proxy via
                  guestfwd — qualquer codigo HTTP prova o TCP ate o
                  proxy; 400/403 esperado, nao e erro de rede)
  -D-small:       `curl http://landley.net/` via proxy (pagina
                  pequena — o proxy busca na internet de verdade?)
  -D-big:         `curl -o /tmp/toybox http://landley.net/toybox/bin/toybox-x86_64`
                  via proxy (777.976 bytes, o pacote real)
  -D-run:         `chmod 755 /tmp/toybox; /tmp/toybox --version`
  -D-direct:      com http_proxy vazio, `curl http://landley.net/`
                  (controle: o direto tem que falhar com -111, como o
                  dnstest http-real ja mostrou)

Uso: python3 tests/dbg-pkg-proxy.py
"""
import importlib.util
import os
import sys
import time

SPEC = importlib.util.spec_from_file_location(
    "dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)),
                             "dbg-init.py"))
base = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(base)


def main():
    base.GUESTFWD_PROXY = True
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    print("GUESTFWD_PROXY: 10.0.2.100:3128 -> 198.19.0.1:3128", flush=True)
    base.mkdisk(False)
    p, q, xvfb = base.boot(fb, 240, base.WAV_A)
    if p is None:
        print("BOOT: FAIL (desktop nao subiu)", flush=True)
        return
    log = base.read_log()
    print("RESULTADO (desktop):",
          "PASS" if "desktop iniciado" in log else "FAIL", flush=True)
    base.type_cmd(q, "export http_proxy=http://10.0.2.100:3128\n")
    time.sleep(5)
    base.type_cmd(q, "echo $http_proxy\n")
    time.sleep(8)
    base.dump_fb(q, fb, "-D-env")
    print("RESULTADO (env): ver o PNG -D-env "
          "('http://10.0.2.100:3128' apos o echo)", flush=True)
    base.type_cmd(q, "curl http://10.0.2.100:3128/\n")
    time.sleep(40)
    base.dump_fb(q, fb, "-D-proxydirect")
    print("RESULTADO (proxy-direct): ver o PNG -D-proxydirect "
          "(qualquer '-> 4xx' prova o TCP ate o proxy; 'falhou' = "
          "TCP ate o proxy bloqueado)", flush=True)
    base.type_cmd(q, "curl http://landley.net/\n")
    time.sleep(60)
    base.dump_fb(q, fb, "-D-small")
    print("RESULTADO (small): ver o PNG -D-small "
          "('-> 200' + bytes da home do landley.net)", flush=True)
    base.type_cmd(q, "curl -o /tmp/toybox http://landley.net/toybox/bin/toybox-x86_64\n")
    time.sleep(240)
    base.dump_fb(q, fb, "-D-big")
    print("RESULTADO (big): ver o PNG -D-big "
          "('-> 200 777976 bytes')", flush=True)
    base.type_cmd(q, "chmod 755 /tmp/toybox\n")
    time.sleep(5)
    base.type_cmd(q, "/tmp/toybox --version\n")
    time.sleep(10)
    base.dump_fb(q, fb, "-D-run")
    print("RESULTADO (run): ver o PNG -D-run ('toybox 0.8.15')",
          flush=True)
    base.type_cmd(q, "export http_proxy=\n")
    time.sleep(5)
    base.type_cmd(q, "curl http://landley.net/\n")
    time.sleep(60)
    base.dump_fb(q, fb, "-D-direct")
    print("RESULTADO (direct): ver o PNG -D-direct "
          "('falhou' esperado — controle, direto bloqueado)", flush=True)
    base.shutdown(p, q, xvfb, expect_exc=0)
    print("RESULTADO: ver os PNGs -D-*", flush=True)


if __name__ == "__main__":
    main()
