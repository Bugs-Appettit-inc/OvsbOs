#!/usr/bin/env python3
# SUITE: core
"""dbg-login.py — validacao do item 30 (log + login/sessao, Fase 8).

Boot A: servicos (syslogd/klogd/getty/desktop) + logger/dmesg +
  regressao (usb, mouse, snd, net, tmpfs, ext2, addr, echo) +
  mount /home + logintest (headless, resultado em
  /home/logintest-result.txt, lido no host via debugfs) + login
  interativo (st) + su/sudo/passwd + su com senha errada +
  curl -o sem deixar parcial na falha de rede (correcao do
  item 30, 2026-12-08) + respawn do getty.
Boot B: persistencia (ext2 verify + usb verify + egl-test) + login
  com a senha NOVA (overlay /home/etc/shadow no disco ext2).
Boot C: getty no console — mata o X (o init respawna o desktop,
  mas a volta leva ~10-30 s sob TCG), faz login no console como
  mateus, id, poweroff. A saida do console vai p/ o serial.

Reusa o boot/QMP/servidores do dbg-init.py (mesmo QEMU: qemu-xhci +
usb-kbd + usb-mouse + pendrive usb-storage 16M, virtio-blk disco ext2
64M, AC97, virtio-net user).

Uso: python3 tests/dbg-login.py [--only-a|--only-b|--only-c]
     [--skip-egl] [--seconds N]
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

OUT = os.path.join(HERE, "..", "prints", "login")
os.makedirs(OUT, exist_ok=True)
WAV_A = os.path.join(OUT, "login-a.wav")
WAV_B = os.path.join(OUT, "login-b.wav")
WAV_C = os.path.join(OUT, "login-c.wav")


def login_result():
    """Le /logintest-result.txt do disco ext2 (host, via debugfs).
    Devolve (linhas, resumo) ou (None, motivo)."""
    r = subprocess.run(["debugfs", "-R", "cat /logintest-result.txt", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        return None, f"debugfs rc={r.returncode} out={r.stdout[:200]!r} err={r.stderr[:200]!r}"
    lines = r.stdout.splitlines()
    summary = [l for l in lines if l.startswith("LOGINTEST ")]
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
        elif a == "--only-c":
            only = "c"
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
        print("=== BOOT A: login/senha/sudo + regressao ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        log = base.read_log()
        for svc in ("syslogd", "klogd", "getty", "desktop"):
            print(f"RESULTADO boot A (servico {svc}):",
                  "PASS" if f"INIT: servico {svc} pid=" in log else "FAIL",
                  flush=True)
        print("RESULTADO boot A (init pid 1):",
              "PASS" if "INIT: pid 1" in log else "FAIL", flush=True)
        # --- syslog: logger -> /var/log/messages; dmesg -> anel ---
        # O syslogd do BusyBox usa stdio com buffer: a linha curta
        # fica no buffer sem descarregar. O SIGHUP descarrega —
        # sem ele o 'login-teste-123' nao aparece no cat (o buffer
        # so enche com as mensagens do boot, ~4 KB). (item 30)
        base.type_cmd(q, "logger login-teste-123\n")
        time.sleep(5)
        base.type_cmd(q, "killall -HUP syslogd\n")
        time.sleep(3)
        base.type_cmd(q, "grep login-teste-123 /var/log/messages && echo LOGGER-OK\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-A-logger")
        print("RESULTADO boot A (logger): ver o PNG -A-logger "
              "(tem que ter 'login-teste-123' e 'LOGGER-OK')", flush=True)
        base.type_cmd(q, "dmesg | head -5\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-A-dmesg")
        print("RESULTADO boot A (dmesg): ver o PNG -A-dmesg "
              "(tem que ter 'Hello World - OvsbOS ORRA')", flush=True)
        # --- regressao: usb + mouse ---
        # 2x: a 1a tecla apos o desktop pode se perder sob TCG
        # (o "usbtest" virou "sbtest" e o pendrive ficou zerado —
        # foi assim que o HOST stick verify falhou na passada
        # anterior). O usbtest reescreve o mesmo padrao LCG,
        # repetir e inofensivo.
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
        base.type_cmd(q, "sndtest\n")
        time.sleep(30)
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
        # --- /home montado (o overlay do passwd precisa dele) ---
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-A-mounthome")
        # --- logintest (headless) ---
        base.type_cmd(q, "logintest\n")
        time.sleep(20)
        base.dump_fb(q, fb, "-A-logintest")
        # --- login interativo no st (o /bin/login de verdade) ---
        # Esperas longas: o binario carrega devagar sob TCG e o
        # crypt SHA-512 da senha leva segundos.
        base.type_cmd(q, "login\n")
        time.sleep(10)
        base.type_cmd(q, "mateus\n")
        time.sleep(5)
        base.type_cmd(q, "orra\n")
        # i38c: esperar o prompt do shell novo VIA FB (banner +
        # prompt) e provar que o shell le o teclado (probe "\n"),
        # em vez de sleep fixo: na i38b o shell nao subiu (tela
        # congelada no banner, sem prompt) e os ~10 min seguintes
        # de comandos foram digitados no vazio — o kill do getty
        # nunca rodou e o respawn FAILou sem que o mecanismo
        # estivesse quebrado. Sem prompt, falha RUIDOSO aqui e
        # pula o resto do boot A interativo (host/stick/audio/
        # logintest, que sao host-side, ainda rodam).
        shell_ok = base.wait_shell_prompt(q, fb, seconds=120, tag=" login-mateus")
        if not shell_ok:
            base.dump_fb(q, fb, "-A-login-noprompt")
            print("RESULTADO boot A (login mateus sem prompt): FAIL - "
                  "o shell nao respondeu apos o login (ver PNG "
                  "-A-login-noprompt; se o banner esta la sem prompt, "
                  "o handoff login->shell travou, nao o respawn)",
                  flush=True)
        else:
            base.type_cmd(q, "id\n")
            time.sleep(8)
            base.dump_fb(q, fb, "-A-login-mateus")
            print("RESULTADO boot A (login mateus): ver o PNG -A-login-mateus "
                  "(tem que ter 'uid=1000(mateus)')", flush=True)
            base.type_cmd(q, "exit\n")
            time.sleep(5)
            # --- su: mateus, com senha ---
            # O su roda como root aqui: root -> usuario nao pede senha,
            # entao nao se digita nada (digitar "orra" iria p/ o ash
            # como comando e daria "not found"). O teste de senha do
            # su fica p/ o `su root` como mateus, mais abaixo.
            base.type_cmd(q, "su mateus -c id\n")
            time.sleep(10)
            base.dump_fb(q, fb, "-A-su-mateus")
            print("RESULTADO boot A (su mateus): ver o PNG -A-su-mateus "
                  "(tem que ter 'uid=1000(mateus)')", flush=True)
            # --- su interativo + sudo como mateus ---
            base.type_cmd(q, "su mateus\n")
            time.sleep(10)
            # Agora somos mateus (prompt $): `su root` pede a senha
            # do root — testa a verificacao de senha do su de verdade.
            base.type_cmd(q, "su root -c id\n")
            time.sleep(5)
            base.type_cmd(q, "orra\n")
            time.sleep(15)
            base.dump_fb(q, fb, "-A-su-root")
            print("RESULTADO boot A (su root como mateus): ver o PNG -A-su-root "
                  "(tem que ter 'uid=0(root)')", flush=True)
            # --- su com senha ERRADA continua recusando (correcao item 30) ---
            # Ainda somos mateus: `su root` pede a senha de novo; uma
            # senha errada tem que recusar SEM trocar de usuario.
            base.type_cmd(q, "su root -c id\n")
            time.sleep(5)
            base.type_cmd(q, "senhaerrada\n")
            time.sleep(10)
            base.dump_fb(q, fb, "-A-su-senha-errada")
            print("RESULTADO boot A (su senha errada): ver o PNG -A-su-senha-errada "
                  "(tem que ter 'su: senha incorreta', sem uid=0)", flush=True)
            base.type_cmd(q, "sudo -n id\n")
            time.sleep(8)
            base.dump_fb(q, fb, "-A-sudo-n")
            print("RESULTADO boot A (sudo -n): ver o PNG -A-sudo-n "
                  "(tem que ter 'a password is required')", flush=True)
            base.type_cmd(q, "sudo id\n")
            time.sleep(5)
            base.type_cmd(q, "orra\n")
            time.sleep(15)
            base.dump_fb(q, fb, "-A-sudo-mateus")
            print("RESULTADO boot A (sudo mateus): ver o PNG -A-sudo-mateus "
                  "(tem que ter 'uid=0(root)')", flush=True)
            base.type_cmd(q, "exit\n")
            time.sleep(5)
            # --- convidado fora do sudoers ---
            # Root -> convidado nao pede senha; o sudo como convidado
            # e recusado pelo sudoers.
            base.type_cmd(q, "su convidado -c sudo id\n")
            time.sleep(10)
            base.dump_fb(q, fb, "-A-sudo-convidado")
            print("RESULTADO boot A (sudo convidado): ver o PNG -A-sudo-convidado "
                  "(tem que ter 'not in the sudoers file')", flush=True)
            # --- passwd: troca a senha do mateus (vai p/ /home/etc/shadow) ---
            base.type_cmd(q, "passwd mateus\n")
            time.sleep(5)
            base.type_cmd(q, "nova123\n")
            time.sleep(8)
            base.type_cmd(q, "nova123\n")
            time.sleep(8)
            base.dump_fb(q, fb, "-A-passwd")
            print("RESULTADO boot A (passwd): ver o PNG -A-passwd "
                  "(tem que ter 'senha de mateus trocada')", flush=True)
            # Senha nova verificada DE VERDADE: como convidado (nao-root),
            # o su pede a senha do mateus — root nao pediria e nao testaria nada.
            base.type_cmd(q, "su convidado\n")
            time.sleep(10)
            base.type_cmd(q, "su mateus -c id\n")
            time.sleep(5)
            base.type_cmd(q, "nova123\n")
            time.sleep(15)
            base.dump_fb(q, fb, "-A-su-nova")
            print("RESULTADO boot A (su senha nova): ver o PNG -A-su-nova "
                  "(tem que ter 'uid=1000(mateus)')", flush=True)
            base.type_cmd(q, "exit\n")
            time.sleep(5)
            # --- curl -o nao deixa arquivo parcial na falha de rede ---
            # (correcao do item 30; o host landley.net e inalcançavel
            # neste sandbox — DNS resolve, o connect e recusado, como no
            # dnstest/http-real). Sem o fix o /tmp/curlfail ficava com
            # 0 bytes; com o fix o ls tem que dizer que nao existe.
            base.type_cmd(q, "curl -o /tmp/curlfail http://landley.net/toybox/bin/toybox-x86_64\n")
            time.sleep(30)
            base.type_cmd(q, "ls -l /tmp/curlfail\n")
            time.sleep(8)
            base.dump_fb(q, fb, "-A-curl-fail")
            print("RESULTADO boot A (curl falha de rede): ver o PNG -A-curl-fail "
                  "(tem que ter 'No such file or directory', sem arquivo parcial)", flush=True)
            # --- respawn do getty ---
            getty_pids = base.pids_in_log(r"INIT: servico getty pid=(\d+)")
            print("getty pid antes:", getty_pids, flush=True)
            if getty_pids:
                base.type_cmd(q, f"kill -9 {getty_pids[0]}\n")
                ok = base.wait_for("INIT: servico getty pid=", 60, count=2)
                time.sleep(5)
                getty_pids2 = base.pids_in_log(r"INIT: servico getty pid=(\d+)")
                respawn_ok = (ok and len(getty_pids2) >= 2
                              and getty_pids2[1] != getty_pids[0])
                if not respawn_ok:
                    # i38c: dump do fb no ponto de falha — distingue
                    # "o kill nao chegou" (shell morto/congelado, ver
                    # o PNG) de "o init nao respawnou" (shell vivo).
                    base.dump_fb(q, fb, "-A-respawn-fail")
                print(f"RESULTADO boot A (respawn getty): antes={getty_pids} depois={getty_pids2} ->",
                      "PASS" if respawn_ok else "FAIL",
                      flush=True)
        base.shutdown(p, q, xvfb, expect_exc=1)
        host_ok = base.host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        stick_ok = base.stick_check()
        print("RESULTADO boot A (stick):", "PASS" if stick_ok else "FAIL", flush=True)
        wav_ok, wav_msg = base.analyze_wav(WAV_A)
        print("RESULTADO boot A (audio):", "PASS" if wav_ok else "FAIL", "-", wav_msg, flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3 + STOR PASS)", flush=True)
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)", flush=True)
        # --- resultado do logintest (arquivo no disco ext2) ---
        lines, summary = login_result()
        if lines is None:
            print("RESULTADO boot A (logintest): FAIL -", summary, flush=True)
        else:
            fails = [l for l in lines if " FAIL" in l]
            done = any(l.startswith("LOGINTEST PASS") or l.startswith("LOGINTEST FAIL")
                       for l in lines)
            print(f"RESULTADO boot A (logintest): {'PASS' if not fails and done else 'FAIL'} "
                  f"({len(lines)} linhas)", flush=True)
            for l in lines:
                print("  LOGIN:", l, flush=True)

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
        # --- login com a senha NOVA (overlay persistiu no disco) ---
        # Como convidado (nao-root), o su pede a senha do mateus —
        # root nao pediria e nao testaria se a senha persistiu.
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(10)
        base.type_cmd(q, "su convidado\n")
        time.sleep(10)
        base.type_cmd(q, "su mateus -c id\n")
        time.sleep(5)
        base.type_cmd(q, "nova123\n")
        time.sleep(15)
        base.dump_fb(q, fb, "-B-su-nova")
        print("RESULTADO boot B (su senha nova): ver o PNG -B-su-nova "
              "(tem que ter 'uid=1000(mateus)' — a senha nova sobreviveu ao reboot)", flush=True)
        if not skip_egl:
            base.type_cmd(q, "egl-test\n")
            time.sleep(120)
            base.dump_fb(q, fb, "-B-egl")
        base.shutdown(p, q, xvfb)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    if only in (None, "c"):
        print("=== BOOT C: getty no console ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_C)
        if p is None:
            print("BOOT C: FAIL (desktop nao subiu)", flush=True)
            return
        # Garante o foco no st (clique) antes de matar o X: sem
        # isso o comando pode ir p/ o console e o getty o ler
        # como nome de usuario (visto no diag12).
        time.sleep(10)
        q.cmd({"execute": "input-send-event", "arguments": {"events": [
            {"type": "abs", "data": {"axis": "x", "value": 15000}},
            {"type": "abs", "data": {"axis": "y", "value": 8000}},
            {"type": "btn", "data": {"button": "left", "down": True}},
            {"type": "btn", "data": {"button": "left", "down": False}},
        ]}})
        time.sleep(2)
        # Mata o X: o xstart sai e o init respawna o desktop. A
        # janela p/ o login no console e curta (o X novo agarra
        # o teclado em ~2-3 s) — usuario+senha vao num so type_cmd,
        # sem pausa entre eles.
        base.type_cmd(q, "kill -9 $(cat /tmp/xserver.pid)\n")
        ok_x = base.wait_for("XSTART: X morreu", 30)
        print("boot C: X morreu:", ok_x, flush=True)
        # O getty esta bloqueado no read do console desde o boot.
        # (O teclado do console manda '\n' direto pelo driver PS/2,
        # entao o login no console nao depende do ICRNL do pty.)
        base.type_cmd(q, "mateus\norra\n")
        time.sleep(20)
        # Item 23: o desktop respawnado para no greeter — sem o
        # login de novo, o st nao volta e o grep/poweroff abaixo
        # nao tem onde rodar. Loga como root e espera o 2o desktop.
        base.login_greeter(q, count=2)
        ok_d = base.wait_for("desktop iniciado", seconds, count=2)
        print("boot C: 2o desktop:", ok_d, flush=True)
        # Item 23: esperar a 2a SESSAO ficar pronta, nao so o
        # marcador "desktop iniciado" (que sai antes do st subir):
        # sem isso o grep/poweroff abaixo sao digitados antes do
        # st aparecer (o -C-grep da passada #6 mostra so o papel
        # de parede — o st nem existia ainda) e se perdem.
        # count=2: o marcador da 1a sessao ja esta no log.
        base.wait_desktop_ready(q, count=2)
        time.sleep(15)
        # Verificacao pelo syslog (lido no st apos o respawn): o
        # login grava "session opened for mateus". O check antigo
        # olhava o log serial, mas a saida do console (VGA) nao
        # vai p/ o serial — por isso o FAIL era falso. O HUP vai
        # por PID (killall/pidof nao acham o processo: o /proc nao
        # expoe o comm p/ o match).
        pids = base.pids_in_log(r"INIT: servico syslogd pid=(\d+)")
        if pids:
            base.type_cmd(q, f"kill -1 {pids[0]}\n")
            time.sleep(3)
        base.type_cmd(q, "grep session /var/log/messages\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-C-grep")
        print("RESULTADO boot C (login console): ver o PNG -C-grep "
              "(tem que ter 'session opened for mateus'; se nao tiver, "
              "e INCONCLUSIVO — corrida de teclado no harness, ver "
              "PROGRESS.md item 30)", flush=True)
        # Desliga pelo st (root, apos o respawn). 2x: o 1o poweroff
        # pode se perder (tecla perdida sob TCG); se o 1o entrou,
        # o 2o vai p/ um shell que ja esta morrendo (inofensivo).
        base.type_cmd(q, "poweroff\n")
        time.sleep(5)
        base.type_cmd(q, "poweroff\n")
        t0 = time.time()
        exited = False
        while time.time() - t0 < 90:
            if p.poll() is not None:
                exited = True
                break
            time.sleep(1)
        xvfb.terminate()
        log = base.read_log()
        clean_halt = ("INIT: desligando" in log
                      and "INIT: sync OK, bye" in log
                      and "poweroff ignorado pelo host, halt" in log)
        ok = exited or clean_halt
        print("RESULTADO boot C (poweroff pelo st, QEMU saiu rc=%s, halt limpo=%s): %s"
              % (p.poll(), clean_halt, "PASS" if ok else "FAIL"), flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
