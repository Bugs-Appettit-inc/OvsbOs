#!/usr/bin/env python3
# SUITE: core
"""dbg-tools.py — validacao das ferramentas de terminal (Fase 7 item 32).

Boot A: toolstest (coreutils, bash, nano, git, tmux, man, symlink,
  utimensat, statfs) + regressao completa: init (pid 1, respawn do
  shell), mouse USB, sndtest, nettest, tmpfstest, ext2test, addrtest,
  echo hi. O resultado do toolstest sai no st (nao vai p/ o serial):
  o proprio toolstest espelha a saida em /home/toolstest-result.txt
  (ext2) e o harness le o arquivo no host via debugfs depois do
  shutdown.
Boot B: ext2test verify (persistencia entre reboots) + usbtest
  verify (persistencia do pendrive) + egl-test.

Reusa o boot/QMP/servidores do dbg-init.py (mesmo QEMU: qemu-xhci +
usb-kbd + usb-mouse + pendrive usb-storage 16M, virtio-blk disco ext2
64M, AC97, virtio-net user).

Uso: python3 tests/dbg-tools.py [--only-a|--only-b] [--skip-egl]
     [--seconds N]
"""

import os
import re
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
# dbg-init.py tem hifen no nome: importa pelo caminho do arquivo.
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "tools")
os.makedirs(OUT, exist_ok=True)
WAV_A = os.path.join(OUT, "tools-a.wav")
WAV_B = os.path.join(OUT, "tools-b.wav")


def tools_result():
    """Le /toolstest-result.txt do disco ext2 (host, via debugfs).
    Devolve (linhas, resumo) ou (None, motivo)."""
    r = subprocess.run(["debugfs", "-R", "cat /toolstest-result.txt", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        return None, f"debugfs rc={r.returncode} out={r.stdout[:200]!r} err={r.stderr[:200]!r}"
    lines = r.stdout.splitlines()
    summary = [l for l in lines if l.startswith("toolstest: PASS")
               or l.startswith("toolstest: FAIL")]
    return lines, summary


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

    stop = threading.Event()
    if only in (None, "a"):
        if os.path.exists(base.HOST_LOG):
            os.remove(base.HOST_LOG)
        for target in (base.http_server, base.udp_echo_server,
                       base.dns_server, base.dns_server_tcp):
            threading.Thread(target=target, args=(stop,), daemon=True).start()
        time.sleep(1)

    if only in (None, "a"):
        print("=== BOOT A: toolstest + regressao ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        log = base.read_log()
        print("RESULTADO boot A (init pid 1):",
              "PASS" if "INIT: pid 1" in log else "FAIL", flush=True)
        # --- toolstest ---
        # O toolstest e o 1o comando do st e a 1a tecla pode se
        # perder sob TCG ("oolstest: not found") — um echo curto
        # absorve a tecla perdida (o toolstest demora ~240 s, nao
        # da p/ digitar 2x como o usbtest).
        base.type_cmd(q, "echo ok\n")
        time.sleep(3)
        base.type_cmd(q, "toolstest\n")
        # git + tmux + 30 testes sob TCG: o tempo varia muito com
        # a carga do host (na passada #6 levou >240 s). Esperar
        # fixo 240 s e seguir digitando empilha os comandos
        # seguintes no pty ATRAS do toolstest ainda rodando — o
        # kill/usbtest/sndtest/nettest/tmpfstest/ext2test nunca
        # executam antes do shutdown (host/stick/audio FAIL +
        # toolstest sem 'fim'). Poll no arquivo de resultado via
        # debugfs (o toolstest espelha a saida em
        # /home/toolstest-result.txt) ate o 'toolstest: fim'.
        # Sem destrave por Ctrl-C: o run_timeout ja poe teto em
        # todo `tmux` da suite, entao o toolstest sempre termina
        # sozinho; e quando o VINTR do kernel funcionar (item 32),
        # um Ctrl-C no st mataria o proprio toolstest (SIGINT p/
        # o grupo em primeiro plano; ele nao tem handler p/ SIGINT)
        # em vez de so o filho travado. O teto total e 1500 s: o
        # toolstest sempre termina sozinho (run_timeout em todo
        # tmux), mas o relogio do guest dilata sob contencao do host
        # (TCG com outro QEMU em paralelo — corrida 5d: o 1o
        # new-session sozinho comeu > 15 min de parede sem o teto
        # de 120 s do guest expirar) e o teto antigo de 900 s
        # expirava no meio da suite.
        t0 = time.time()
        done = False
        last_lines = -1
        last_grow = time.time()
        while time.time() - t0 < 1500:
            lines, _ = tools_result()
            n = len(lines) if lines else 0
            # Fim EXATO ("toolstest: fim" sozinho na linha): o
            # substring "toolstest: fim" casa tambem com o
            # "toolstest: fim da saida" que o run() imprime quando
            # um filho falha — o poll saia ~10 min antes da hora
            # (o spdiag4 falhou e o harness achou que a suite tinha
            # terminado, digitando a regressao por cima do toolstest
            # ainda rodando — corrida de 2026-12-09).
            if lines and any(l.strip() == "toolstest: fim" for l in lines):
                done = True
                break
            if n > last_lines:
                last_lines = n
                last_grow = time.time()
            time.sleep(10)
        print(f"toolstest: fim={done} apos {time.time() - t0:.0f} s", flush=True)
        base.dump_fb(q, fb, "-A-toolstest")
        # --- regressao: respawn do getty ---
        # (Fase 8 item 30: o servico "shell" do console virou o
        # getty; o shell ovsb nao e mais servico do init.)
        shell_pids = base.pids_in_log(r"INIT: servico getty pid=(\d+)")
        print("getty pid antes:", shell_pids, flush=True)
        if shell_pids:
            # 2x: a 1a tecla apos um comando longo pode se perder
            # sob TCG (o 2o kill -9 no pid ja morto e inofensivo).
            base.type_cmd(q, f"kill -9 {shell_pids[0]}\n")
            time.sleep(3)
            base.type_cmd(q, f"kill -9 {shell_pids[0]}\n")
            ok = base.wait_for("INIT: servico getty pid=", 60, count=2)
            time.sleep(5)
            shell_pids2 = base.pids_in_log(r"INIT: servico getty pid=(\d+)")
            print(f"RESULTADO boot A (respawn getty): antes={shell_pids} depois={shell_pids2} ->",
                  "PASS" if ok and len(shell_pids2) >= 2 and shell_pids2[1] != shell_pids[0] else "FAIL",
                  flush=True)
        # --- regressao: usb + mouse ---
        # 2x: o usbtest reescreve o mesmo padrao LCG, repetir e
        # inofensivo; cobre a 1a tecla perdida apos o toolstest.
        base.type_cmd(q, "usbtest\n")
        time.sleep(3)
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
        # O WAV no host e a prova de que o sndtest rodou: 3 s de
        # audio 48 kHz stereo sao ~576 KB; so o cabecalho (44 bytes)
        # significa que o comando nunca chegou no st. Retry em 2
        # estagios sem duplicar a execucao (mesmo padrao do
        # dbg-snd.py).
        base.type_cmd(q, "sndtest\n")
        time.sleep(30)
        wav_bytes = os.path.getsize(WAV_A) if os.path.exists(WAV_A) else 0
        print("sndtest: WAV_A bytes apos 1a tentativa:", wav_bytes, flush=True)
        if wav_bytes < 100000:
            base.type_cmd(q, "\n")
            time.sleep(30)
            wav_bytes = os.path.getsize(WAV_A) if os.path.exists(WAV_A) else 0
            print("sndtest: WAV_A bytes apos Enter solto:", wav_bytes, flush=True)
        if wav_bytes < 100000:
            base.type_cmd(q, "sndtest\n")
            time.sleep(30)
            wav_bytes = os.path.getsize(WAV_A) if os.path.exists(WAV_A) else 0
            print("sndtest: WAV_A bytes apos 2a tentativa:", wav_bytes, flush=True)
        base.dump_fb(q, fb, "-A-snd")
        base.type_cmd(q, "nettest\n")
        time.sleep(20)
        base.dump_fb(q, fb, "-A-net")
        base.type_cmd(q, "tmpfstest\n")
        time.sleep(60)
        base.dump_fb(q, fb, "-A-tmpfs")
        base.type_cmd(q, "ext2test\n")
        ok = base.wait_for("[EXT2] mount OK", 120, count=2)
        print("boot A: 2x mount OK:", ok, flush=True)
        if not ok and base.read_log().count("[EXT2] mount OK") < 2:
            # O comando nunca chegou a montar (teclas perdidas sob
            # TCG — o teste nem comecou, nada foi criado, entao
            # redigitar e seguro).
            print("boot A: ext2test sem 2o mount — retentando (o teste nao comecou)", flush=True)
            base.type_cmd(q, "ext2test\n")
            ok = base.wait_for("[EXT2] mount OK", 120, count=2)
            print("boot A: 2x mount OK apos retry:", ok, flush=True)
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
        base.shutdown(p, q, xvfb, expect_exc=1)
        host_ok = base.host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        stick_ok = base.stick_check()
        print("RESULTADO boot A (stick):", "PASS" if stick_ok else "FAIL", flush=True)
        wav_ok, wav_msg = base.analyze_wav(WAV_A)
        print("RESULTADO boot A (audio):", "PASS" if wav_ok else "FAIL", "-", wav_msg, flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3 + STOR PASS)", flush=True)
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)", flush=True)
        # --- resultado do toolstest (arquivo no disco ext2) ---
        lines, summary = tools_result()
        if lines is None:
            print("RESULTADO boot A (toolstest): FAIL -", summary, flush=True)
        else:
            fails = [l for l in lines if " FAIL" in l]
            # Fim EXATO (mesmo motivo do poll acima: o substring
            # casa com o "fim da saida" do run()).
            done = any(l.strip() == "toolstest: fim" for l in lines)
            print(f"RESULTADO boot A (toolstest): {'PASS' if not fails and done else 'FAIL'} "
                  f"({len(lines)} linhas, fim={done})", flush=True)
            for l in lines:
                print("  TOOLS:", l, flush=True)

    if only in (None, "b"):
        print("=== BOOT B: persistencia entre reboots + egl-test ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_B)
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
