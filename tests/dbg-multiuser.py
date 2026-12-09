#!/usr/bin/env python3
# SUITE: core
"""dbg-multiuser.py — validacao do item 23 (multiusuario + tela de
login, Fase 8).

Boot A (sessao root via greeter, auto-login do boot()):
  fase 1: multitest headless (kill EPERM, perms VFS, O_APPEND,
    exec, utmp/wtmp, /var/log/messages, shadow 0600 — resultado em
    /home/multitest-result.txt, lido no host via debugfs) + logger
    -> /var/log/messages + `who` (root :0).
  senha errada: mata o X, no greeter digita mateus + senha errada
    -> "XDM: senha incorreta", sem
    "desktop iniciado" novo; depois a senha certa -> login mateus.
  fase 2 (sessao mateus): id (uid=1000), HOME=/home/mateus,
    `cat /home/etc/shadow-probe` negado, `touch /home/etc/x`
    negado, `touch ~/ok` OK, `who` (mateus :0), Settings via
    dbus-send -> /home/mateus/.orra-settings.
Boot B: persistencia (settings do mateus no disco, multitest-result
  ainda la) + egl-test. O ola do pkg NAO e retestado aqui (e o
  Boot B do dbg-pkg.py que cobre a persistencia do pacote).

Reusa o boot/QMP do dbg-init.py (auto-login root no greeter).

Uso: python3 tests/dbg-multiuser.py [--only-a|--only-b]
     [--skip-egl] [--seconds N]
"""

import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "multiuser")
os.makedirs(OUT, exist_ok=True)
WAV_A = os.path.join(OUT, "multiuser-a.wav")
WAV_B = os.path.join(OUT, "multiuser-b.wav")


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", f"cat {path}", base.DISK],
                       capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""


def hup_syslogd(q):
    """Descarrega o buffer do syslogd com SIGHUP por PID (o `killall`
    do BusyBox nao aceita `-HUP` aqui: 'bad signal name'; sem o HUP
    o probe do logger fica no buffer e o grep nao acha)."""
    pids = base.pids_in_log(r"INIT: servico syslogd pid=(\d+)")
    if pids:
        sh(q, f"kill -1 {pids[0]}\n")
        time.sleep(3)
        return True
    print("hup_syslogd: sem pid do syslogd no log", flush=True)
    return False


def sh(q, text):
    """Digita um comando no shell com um espaco inicial sacrificavel.
    A 1a tecla apos o boot/dump pode se perder sob TCG (RERUN5: 'who'
    virou 'ho', 'dbus-send' virou 'dus-send' 2x, o printf do shebang
    perdeu o 'u' de 'result' e o redirect falhou com EROFS, e um '>'
    espurio criou o arquivo /home/mateus/etings). O espaco absorve a
    perda; no shell ele e inofensivo. NAO usar no greeter (usuario/
    senha nao toleram espaco inicial)."""
    base.type_cmd(q, " " + text)


def multi_result():
    txt = debugfs_cat("/multitest-result.txt")
    if not txt.strip():
        return None, "sem /home/multitest-result.txt no disco"
    return txt.strip().splitlines(), txt.strip()


def kill_x_and_wait_greeter(q, seconds):
    """Mata o X pelo st e espera o greeter reaparecer. Devolve True
    se o greeter voltou. Retenta o kill 3x: o comando tem `$(...)`
    (shift) e a 1a tecla pode se perder sob TCG — a RERUN6 falhou
    aqui (X morreu: False) mesmo com o espaco sacrificavel."""
    n_login_before = base.read_log().count("XDM: greeter no ar")
    ok_x = False
    for _attempt in range(3):
        sh(q, "kill -9 $(cat /tmp/xserver.pid)\n")
        ok_x = base.wait_for("XSTART: X morreu", 30)
        print("multiuser: X morreu:", ok_x, flush=True)
        if ok_x:
            break
        print("multiuser: kill-X tentativa %d sem efeito, retentando"
              % (_attempt + 1), flush=True)
    if not ok_x:
        return False
    ok_g = base.wait_for("XDM: greeter no ar", seconds, count=n_login_before + 1)
    print("multiuser: greeter de volta:", ok_g, flush=True)
    return ok_g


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

    if only in (None, "a"):
        print("=== BOOT A fase 1: multitest + logger + who (root) ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        log = base.read_log()
        print("RESULTADO boot A (greeter):",
              "PASS" if "XDM: greeter no ar" in log else "FAIL", flush=True)
        print("RESULTADO boot A (login root):",
              "PASS" if "XDM: login ok usuario=root" in log else "FAIL", flush=True)
        print("RESULTADO boot A (desktop usuario=root):",
              "PASS" if "desktop iniciado (X + fvwm + st, usuario=root)" in log else "FAIL",
              flush=True)
        # --- /home: o init monta no boot (item 23) — se o mount
        # do boot falhou (sem disco?), tenta na mao. O primeiro
        # comando apos o boot pode perder teclas sob TCG: retenta.
        if "[EXT2] mount OK" in base.read_log():
            print("RESULTADO boot A (mount /home): PASS (boot)", flush=True)
        else:
            ok_mnt = False
            for attempt in range(3):
                sh(q, "mount /dev/vda /home\n")
                ok_mnt = base.wait_for("[EXT2] mount OK", 20)
                if ok_mnt:
                    break
                print(f"mount /home tentativa {attempt + 1} falhou, retentando",
                      flush=True)
            print("RESULTADO boot A (mount /home):",
                  "PASS" if ok_mnt else "FAIL", flush=True)
        time.sleep(5)
        # --- multitest headless ---
        # O syslogd segura o buffer ate SIGHUP ou ~4 KB: descarrega
        # antes, senao o check "messages" do multitest ve o arquivo
        # vazio (o probe em si nao precisa ter descarregado).
        hup_syslogd(q)
        sh(q, "multitest\n")
        time.sleep(90)
        sh(q, "sync\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-A-multitest")
        lines, summary = multi_result()
        print("RESULTADO boot A (multitest):", summary, flush=True)
        print("RESULTADO boot A (multitest):",
              "PASS" if summary and "MULTITEST PASS" in summary else "FAIL", flush=True)
        # --- shebang (item 23, fix do item 36) ---
        # Prova o `#!` do kernel fora do XDM (sem o fallback de
        # script do StartClient): cria um script em /tmp, da +x e
        # roda — o shell faz o execve direto. O script escreve o
        # marcador em /home (disco), lido via debugfs como o
        # multitest. Os hooks do XDM (initramfs) sao provados pelo
        # proprio login: Xsetup_0/Xstartup/Xsession/Xreset rodam.
        _sheb = ""
        for _attempt in range(2):
            sh(q, "printf '#!/bin/sh\\necho shebang-ok > /home/shebang-result.txt\\n' > /tmp/shebang-test.sh\n")
            time.sleep(3)
            sh(q, "chmod +x /tmp/shebang-test.sh && /tmp/shebang-test.sh\n")
            time.sleep(5)
            sh(q, "sync\n")
            time.sleep(5)
            # Prova no guest (alem do debugfs): se o `cat` mostrar
            # shebang-ok, o script rodou e o arquivo existe na VFS — e
            # a falha seria visibilidade no host (flush); se o `cat`
            # falhar, o exec/escrita falhou no guest.
            sh(q, "cat /home/shebang-result.txt\n")
            time.sleep(3)
            base.dump_fb(q, fb, "-A-shebang")
            _sheb = debugfs_cat("/shebang-result.txt")
            if _sheb and "shebang-ok" in _sheb:
                break
            print(f"shebang tentativa {_attempt + 1} sem marcador, retentando",
                  flush=True)
        print("RESULTADO boot A (shebang):",
              "PASS" if _sheb and "shebang-ok" in _sheb else "FAIL",
              flush=True)
        # --- logger -> /var/log/messages ---
        sh(q, "logger multiuser-teste-123\n")
        time.sleep(5)
        hup_syslogd(q)
        # O grep e retentado: o flake pode comer caracteres no meio
        # do caminho (RERUN7: /var/log/messages virou /v/lomessages).
        sh(q, "grep multiuser-teste-123 /var/log/messages && echo logger-ok\n")
        time.sleep(5)
        sh(q, "grep multiuser-teste-123 /var/log/messages && echo logger-ok\n")
        time.sleep(5)
        base.dump_fb(q, fb, "-A-logger")
        print("RESULTADO boot A (logger): ver o PNG -A-logger "
              "(tem que ter 'multiuser-teste-123' e 'logger-ok')", flush=True)
        # --- who (root :0) + utmp/wtmp existem ---
        sh(q, "who\n")
        time.sleep(3)
        base.dump_fb(q, fb, "-A-who")
        print("RESULTADO boot A (who): ver o PNG -A-who "
              "(tem que ter 'root' e ':0')", flush=True)
        sh(q, "ls -l /home/var/log/wtmp /var/run/utmp\n")
        time.sleep(3)
        base.dump_fb(q, fb, "-A-wtmp")

        # --- senha errada no greeter ---
        print("=== BOOT A: senha errada no greeter ===", flush=True)
        n_desktop_before = base.read_log().count("desktop iniciado")
        if not kill_x_and_wait_greeter(q, seconds):
            print("BOOT A: FAIL (greeter nao voltou)", flush=True)
            base.shutdown(p, q, xvfb)
            return
        # Usuario mateus; senha errada. O crypt $6$ e lento
        # sob TCG (e pior com o desktop no ar): espera longa, senao
        # o greeter ainda esta verificando a senha errada quando a
        # certa chega. O grab do teclado so acontece no loop
        # principal do greeter (depois do "greeter no ar") — teclar
        # 1 s depois do respawn perdia TODAS as teclas (RERUN3: nem
        # "senha incorreta" apareceu, nem p/ usuario inexistente);
        # espera pintar como o login_greeter faz. Retenta a
        # tentativa se o marcador nao aparecer (a 1a pode ter caido
        # num greeter ainda sem foco; depois de 180 s sem marcador
        # a verificacao ja terminou — ou nunca comecou).
        base.wait_greeter_painted(q)
        time.sleep(3)
        ok_wrong = False
        for attempt in range(2):
            base.type_cmd(q, "mateus\n")
            time.sleep(2)
            base.type_cmd(q, "errada\n")
            ok_wrong = base.wait_for("XDM: senha incorreta", 180)
            if ok_wrong:
                break
            print("multiuser: senha errada tentativa %d sem marcador, retentando"
                  % (attempt + 1), flush=True)
        print("RESULTADO boot A (senha errada):",
              "PASS" if ok_wrong else "FAIL", flush=True)
        time.sleep(5)
        n_desktop_after = base.read_log().count("desktop iniciado")
        print("RESULTADO boot A (sem desktop apos senha errada):",
              "PASS" if n_desktop_after == n_desktop_before else "FAIL",
              flush=True)
        # Senha certa (mateus) -> desktop como mateus.
        ok_m = base.login_greeter(q, user="mateus", count=2)
        print("RESULTADO boot A (login mateus):",
              "PASS" if ok_m else "FAIL", flush=True)
        ok_d = base.wait_for("desktop iniciado", seconds, count=n_desktop_before + 1)
        print("RESULTADO boot A (desktop mateus):",
              "PASS" if ok_d else "FAIL", flush=True)
        time.sleep(20)

        # --- fase 2: sessao mateus ---
        print("=== BOOT A fase 2: sessao mateus ===", flush=True)
        sh(q, "id\n")
        time.sleep(4)
        # Sem argumento o cd vai p/ $HOME: o pwd prova o HOME sem
        # precisar digitar maiusculas (o shift some sob TCG).
        sh(q, "cd\n")
        time.sleep(3)
        sh(q, "pwd\n")
        time.sleep(4)
        # A 1a tecla apos o desktop subir pode se perder sob TCG
        # (o "id" acima virou "d"): repete o id p/ o print provar
        # o uid=1000(mateus).
        sh(q, "id\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-A-mateus-id")
        # O dump pode pegar o scanout antes do X redesenhar (RERUN5:
        # PNG do id saiu so com o papel de parede): redesenha.
        time.sleep(3)
        base.dump_fb(q, fb, "-A-mateus-id")
        print("RESULTADO boot A (id mateus): ver o PNG -A-mateus-id "
              "(tem que ter 'uid=1000(mateus)' e '/home/mateus' no pwd)", flush=True)
        sh(q, "cat /home/etc/shadow-probe\n")
        time.sleep(3)
        sh(q, "touch /home/etc/x; echo touch-etc-rc=$?\n")
        time.sleep(3)
        sh(q, "touch ~/ok && echo touch-ok\n")
        time.sleep(3)
        base.dump_fb(q, fb, "-A-mateus-perms")
        print("RESULTADO boot A (perms mateus): ver o PNG -A-mateus-perms "
              "('Permission denied' no cat e no touch em /home/etc; "
              "touch-ok no ~/ok)", flush=True)
        sh(q, "who\n")
        time.sleep(3)
        base.dump_fb(q, fb, "-A-mateus-who")
        print("RESULTADO boot A (who mateus): ver o PNG -A-mateus-who "
              "(tem que ter 'mateus' e ':0')", flush=True)
        # Settings por usuario: Set + Get via dbus-send (Set 2x: o
        # Set e idempotente e a 1a tentativa pode perder teclas).
        sh(q, "dbus-send org.orra.Settings /org/orra/Settings org.freedesktop.DBus.Properties.Set s:org.orra.Settings s:tema vs:escuro-mateus\n")
        time.sleep(3)
        sh(q, "dbus-send org.orra.Settings /org/orra/Settings org.freedesktop.DBus.Properties.Set s:org.orra.Settings s:tema vs:escuro-mateus\n")
        time.sleep(3)
        sh(q, "dbus-send org.orra.Settings /org/orra/Settings org.freedesktop.DBus.Properties.Get s:org.orra.Settings s:tema\n")
        time.sleep(4)
        base.dump_fb(q, fb, "-A-mateus-settings")
        print("RESULTADO boot A (settings mateus): ver o PNG -A-mateus-settings "
              "(o Get tem que devolver 'escuro-mateus')", flush=True)
        base.shutdown(p, q, xvfb)
        content = debugfs_cat("/mateus/.orra-settings")
        print("RESULTADO boot A (settings no disco):",
              "PASS" if "tema=escuro-mateus" in content else "FAIL",
              f"conteudo={content!r}", flush=True)

    if only in (None, "b"):
        print("=== BOOT B: persistencia + egl-test ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_B)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            return
        content = debugfs_cat("/mateus/.orra-settings")
        print("RESULTADO boot B (settings persistiram):",
              "PASS" if "tema=escuro-mateus" in content else "FAIL",
              f"conteudo={content!r}", flush=True)
        lines, summary = multi_result()
        print("RESULTADO boot B (multitest-result persistiu):",
              "PASS" if summary and "MULTITEST PASS" in summary else "FAIL",
              summary, flush=True)
        if not skip_egl:
            # 2x: a 1a tecla apos o desktop pode se perder sob TCG
            # (o "egl-test" virou "gl-test"); o egl-test sai sozinho
            # apos renderizar, entao repetir e inofensivo. O Enter
            # e enviado separado e repetido: na RERUN7/8 o texto
            # chegou mas o Enter se perdeu (o egl-test nunca rodou
            # — sem saida e sem triangulo no PNG). O dump de 15 s
            # pega o triangulo renderizando.
            sh(q, "egl-test")
            time.sleep(2)
            base.type_cmd(q, "\n")
            time.sleep(2)
            base.type_cmd(q, "\n")
            time.sleep(15)
            base.dump_fb(q, fb, "-B-egl")
            time.sleep(105)
            base.dump_fb(q, fb, "-B-egl-late")
            print("RESULTADO boot B (egl-test): ver o PNG -B-egl "
                  "(triangulo, sessao root)", flush=True)
        base.shutdown(p, q, xvfb)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
