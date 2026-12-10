#!/usr/bin/env python3
# dbg-vintr.py — validacao do VINTR->SIGINT no pty (item 32).
#
# Boot A com o desktop em st, digita `sleep 60` (filho em primeiro
# plano no pty do st), manda Ctrl-C via QMP (qcode ctrl+c) e depois
# `echo VINTR-OK`. Se o VINTR funciona, o sleep morre com SIGINT e
# o prompt volta: o fb final mostra "VINTR-OK" e o prompt. Se nao
# funciona, o sleep segue rodando e o echo fica enfileirado (o fb
# mostra o "sleep 60" sem prompt). Julga pelo PNG, nao pelo RC.
#
# Uso: ORRA_*=... python3 tests/dbg-vintr.py
# (mesmas variaveis de porta/Xvfb do dbg-tools.py)

import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "tools")
os.makedirs(OUT, exist_ok=True)
WAV = os.path.join(OUT, "vintr.wav")
LOG = os.path.expanduser("~/workspace/reval-i32/i32-vintr.log")


def main():
    # O boot() espera o endereco fisico do framebuffer (int), nao
    # um diretorio: a versao anterior passava OUT e o pmemsave do
    # dump_fb falhava (FileNotFoundError no .bin).
    fb = base.nm_addrs()["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    p, q, xvfb = base.boot(fb, 240, WAV)
    if p is None:
        print("BOOT: FAIL (desktop nao subiu)", flush=True)
        return 1
    # O prompt "ovsb#" do st nao vai p/ o serial log (so p/ o fb),
    # entao wait_for() nele sempre da False — espera fixa apos o
    # desktop subir (o st ja esta com o prompt).
    time.sleep(10)
    base.type_cmd(q, "sleep 60\n")
    time.sleep(5)
    # dump_fb(q, fb, suffix): o 2o arg e o ENDERECO do framebuffer
    # (o OUT do dbg-init.py e prints/init) — a versao anterior
    # passava OUT (um diretorio) como endereco e o pmemsave
    # falhava.
    base.dump_fb(q, fb, "-vintr-sleeping")
    # Ctrl-C via QMP (mesmo mecanismo do harness: send-key qcode).
    q.cmd({"execute": "send-key", "arguments": {"keys": [
        {"type": "qcode", "data": "ctrl"},
        {"type": "qcode", "data": "c"}]}})
    print("Ctrl-C enviado via QMP", flush=True)
    time.sleep(5)
    base.type_cmd(q, "echo VINTR-OK\n")
    time.sleep(5)
    base.dump_fb(q, fb, "-vintr-after")
    print("fb salvo em prints/init/-vintr-after-fb.png — ver se o prompt voltou e VINTR-OK apareceu", flush=True)
    # shutdown limpo pelo QMP (o base.boot ja deixa o QEMU p/ o caller fechar;
    # aqui apenas encerra o processo para nao deixar VM pendurada).
    try:
        q.cmd({"execute": "quit"})
    except Exception:
        pass
    time.sleep(3)
    return 0


if __name__ == "__main__":
    sys.exit(main())
