#!/usr/bin/env python3
# SUITE: core
"""dbg-dbus.py — validacao do item 31 (D-Bus + servicos do desktop, Fase 8).

Boot A: daemon + 3 servicos no ar + regressao (usb, mouse, snd,
  net, tmpfs, ext2, addr, echo) + mount /home + dbustest (headless,
  resultado em /home/dbustest-result.txt, lido no host via debugfs)
  + Notify via dbus-send (popup visivel no fb) + Settings via
  dbus-send + Lock/Unlock (tela de bloqueio, senha orra).
Boot B: persistencia (ext2 verify + /home/etc/orra-settings com
  wallpaper=/wallpaper.png, lido no host via debugfs) + egl-test.

Reusa o boot/QMP/servidores do dbg-init.py (mesmo QEMU: qemu-xhci +
usb-kbd + usb-mouse + pendrive usb-storage 16M, virtio-blk disco ext2
64M, AC97, virtio-net user).

Uso: python3 tests/dbg-dbus.py [--only-a|--only-b] [--skip-egl]
     [--seconds N]
"""

import os
import re
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "dbus")
os.makedirs(OUT, exist_ok=True)
WAV_A = os.path.join(OUT, "dbus-a.wav")
WAV_B = os.path.join(OUT, "dbus-b.wav")

# type_cmd com o mapa do dbg-init.py + chaves (o `a{sv}:` do
# dbus-send precisa de `{`/`}`: Shift+bracket_left/right).
_KEYMAP = {
    "-": "minus", "/": "slash", " ": "spc", ".": "dot",
    "_": "shift-minus", "=": "equal", "|": ["shift", "backslash"],
    ">": ["shift", "dot"], "<": ["shift", "comma"],
    "$": ["shift", "4"], "&": ["shift", "7"], ";": "semicolon",
    ":": ["shift", "semicolon"], "'": "apostrophe",
    '"': ["shift", "apostrophe"], "(": ["shift", "9"],
    ")": ["shift", "0"], "+": ["shift", "equal"],
    "!": ["shift", "1"], "@": ["shift", "2"], "#": ["shift", "3"],
    "%": ["shift", "5"], "^": ["shift", "6"], "*": ["shift", "8"],
    "?": ["shift", "slash"], "~": ["shift", "grave_accent"],
    "`": "grave_accent", "\\": "backslash",
    "{": ["shift", "bracket_left"], "}": ["shift", "bracket_right"],
}


def type_cmd(q, text):
    for ch in text:
        if ch == "\n":
            keys = [{"type": "qcode", "data": "ret"}]
        else:
            # Maiuscula: Shift + minuscula (o qcode so aceita
            # minusculas — um "O" cru e qcode invalido e o QMP
            # devolve erro, matando o harness).
            if "A" <= ch <= "Z":
                keys = [{"type": "qcode", "data": "shift"},
                        {"type": "qcode", "data": ch.lower()}]
            else:
                k = _KEYMAP.get(ch, ch)
                if isinstance(k, str):
                    k = [k]
                keys = [{"type": "qcode", "data": x} for x in k]
        q.cmd({"execute": "send-key", "arguments": {"keys": keys}})
        time.sleep(0.08)


def count_color(im, rgb, box=None):
    """Pixels com a cor rgb exata (im = PIL RGB; box = (x0,y0,x1,y1))."""
    px = im.load()
    x0, y0, x1, y1 = box or (0, 0, im.width, im.height)
    n = 0
    for y in range(y0, y1):
        for x in range(x0, x1):
            if px[x, y] == rgb:
                n += 1
    return n


def dump_fb_full(q, fb, suffix):
    """Dump do fb (o scanout real e 640x400 — ver dbg-init.py:
    um dump 1280x800 'dobra' a tela). Delega p/ o dump_fb da
    base, que ja decodifica 640x400 limpo."""
    return base.dump_fb(q, fb, suffix)


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", f"cat {path}", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0:
        return None
    return r.stdout


def dbus_result():
    out = debugfs_cat("/dbustest-result.txt")
    if out is None or not out.strip():
        return None, "debugfs sem /dbustest-result.txt"
    lines = out.splitlines()
    summary = [l for l in lines if l.startswith("DBUSTEST ")]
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
        print("=== BOOT A: D-Bus + servicos + regressao ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        log = base.read_log()
        for svc in ("DBUS: ouvindo em /tmp/dbus-session",
                    "SETTINGSD: nome org.orra.Settings",
                    "NOTIFYD: nome org.freedesktop.Notifications",
                    "LOCKD: nome org.freedesktop.ScreenSaver",
                    "desktop iniciado"):
            print(f"RESULTADO boot A (servico {svc}):",
                  "PASS" if svc in log else "FAIL", flush=True)
        # --- regressao (mesmo subconjunto do dbg-login.py) ---
        # 2x: a 1a tecla apos o desktop pode se perder sob TCG
        # (o "usbtest" virou "sbtest" e o pendrive ficou zerado).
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
        # --- /home montado (dbustest + settingsd escrevem la) ---
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-A-mounthome")
        # --- dbustest (headless) ---
        base.type_cmd(q, "dbustest\n")
        time.sleep(30)
        base.dump_fb(q, fb, "-A-dbustest")
        print("RESULTADO boot A (dbustest): ver o PNG -A-dbustest "
              "(tem que ter 'DBUSTEST PASS 23/23')", flush=True)
        # --- Notify via dbus-send (popup visivel, 60 s) ---
        type_cmd(q, "dbus-send org.freedesktop.Notifications /org/freedesktop/Notifications org.freedesktop.Notifications.Notify s:dbus-send u:0 s: s:Ola-ORRA s:teste-via-dbus-send as: a{sv}: i:60000\n")
        time.sleep(10)
        im = dump_fb_full(q, fb, "-A-notify")
        # Popup: 400x96 no canto inferior direito da tela X (640x480):
        # x=640-400-10=230, y=480-30-10-96=344. O dump do fb so cobre
        # as 400 primeiras linhas, entao so a parte y=344..399 aparece
        # (medido: azul=785, fundo=20842 nessa regiao).
        blue = count_color(im, (0x44, 0x88, 0xCC), (230, 344, 630, 400))
        dark = count_color(im, (0x1E, 0x1E, 0x24), (230, 344, 630, 400))
        print(f"RESULTADO boot A (notify popup): azul={blue} fundo={dark} ->",
              "PASS" if blue > 500 and dark > 10000 else "FAIL", flush=True)
        # --- Settings via dbus-send: Set + Get de uma chave nova ---
        type_cmd(q, "dbus-send org.orra.Settings /org/orra/Settings org.freedesktop.DBus.Properties.Set s:org.orra.Settings s:tema vs:escuro\n")
        time.sleep(8)
        type_cmd(q, "dbus-send org.orra.Settings /org/orra/Settings org.freedesktop.DBus.Properties.Get s:org.orra.Settings s:tema\n")
        time.sleep(8)
        base.dump_fb(q, fb, "-A-settings-get")
        print("RESULTADO boot A (settings Get): ver o PNG -A-settings-get "
              "(tem que ter 'reply[0]: escuro')", flush=True)
        # --- Lock via dbus-send + senha ---
        type_cmd(q, "dbus-send org.freedesktop.ScreenSaver /org/freedesktop/ScreenSaver org.freedesktop.ScreenSaver.Lock\n")
        time.sleep(10)
        im = dump_fb_full(q, fb, "-A-locked")
        # Tela X 640x480; o dump cobre 640x400 = 256000 px. A caixa
        # 440x200 fica em (100,140)..(540,340) e o resto e preto.
        black = count_color(im, (0, 0, 0))
        blue_box = count_color(im, (0x44, 0x88, 0xCC), (100, 100, 540, 300))
        locked_log = "LOCKD: tela bloqueada" in base.read_log()
        print(f"RESULTADO boot A (lock): pretos={black} azul-caixa={blue_box} "
              f"log={locked_log} ->",
              "PASS" if black > 150000 and blue_box > 100 and locked_log else "FAIL",
              flush=True)
        # Desbloqueia digitando a senha (o grab do lockd manda as
        # teclas p/ a janela de bloqueio, nao p/ o st). O crypt
        # $6$ (sha512, 5000 rounds) e LENTO em TCG: esperar ate
        # 60 s pelo log em vez de um sleep fixo.
        type_cmd(q, "orra\n")
        unlocked_log = False
        for _ in range(30):
            time.sleep(2)
            if "LOCKD: tela desbloqueada" in base.read_log():
                unlocked_log = True
                break
        time.sleep(2)
        im = dump_fb_full(q, fb, "-A-unlocked")
        black2 = count_color(im, (0, 0, 0))
        # Apos o unlock o X nao repinta todo o papel de parede:
        # o criterio e a caixa ter sumido (azul=0) e a tela ter
        # clareado em relacao ao bloqueio, nao um preto absoluto.
        blue_after = count_color(im, (0x44, 0x88, 0xCC), (100, 100, 540, 300))
        print(f"RESULTADO boot A (unlock): pretos={black2} (bloqueado={black}) "
              f"azul-depois={blue_after} log={unlocked_log} ->",
              "PASS" if black2 < black and blue_after == 0 and unlocked_log else "FAIL",
              flush=True)
        # GetActive tem que ser false de novo (foco de volta no st:
        # clique no centro da janela antes de digitar).
        time.sleep(2)
        q.cmd({"execute": "input-send-event", "arguments": {"events": [
            {"type": "abs", "data": {"axis": "x", "value": 15000}},
            {"type": "abs", "data": {"axis": "y", "value": 8000}},
            {"type": "btn", "data": {"button": "left", "down": True}},
            {"type": "btn", "data": {"button": "left", "down": False}},
        ]}})
        time.sleep(2)
        type_cmd(q, "dbus-send org.freedesktop.ScreenSaver /org/freedesktop/ScreenSaver org.freedesktop.ScreenSaver.GetActive\n")
        time.sleep(8)
        base.dump_fb(q, fb, "-A-getactive")
        print("RESULTADO boot A (GetActive): ver o PNG -A-getactive "
              "(tem que ter 'reply[0]: false')", flush=True)
        base.shutdown(p, q, xvfb, expect_exc=1)
        host_ok = base.host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        stick_ok = base.stick_check()
        print("RESULTADO boot A (stick):", "PASS" if stick_ok else "FAIL", flush=True)
        wav_ok, wav_msg = base.analyze_wav(WAV_A)
        print("RESULTADO boot A (audio):", "PASS" if wav_ok else "FAIL", "-", wav_msg, flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3 + STOR PASS)", flush=True)
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)", flush=True)
        # --- resultado do dbustest (arquivo no disco ext2) ---
        lines, summary = dbus_result()
        if lines is None:
            print("RESULTADO boot A (dbustest): FAIL -", summary, flush=True)
        else:
            fails = [l for l in lines if " FAIL" in l]
            done = any(l.startswith("DBUSTEST PASS") or l.startswith("DBUSTEST FAIL")
                       for l in lines)
            print(f"RESULTADO boot A (dbustest): {'PASS' if not fails and done else 'FAIL'} "
                  f"({len(lines)} linhas)", flush=True)
            for l in lines:
                print("  DBUS:", l, flush=True)

    if only in (None, "b"):
        print("=== BOOT B: persistencia + egl-test ===", flush=True)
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
        # Persistencia das settings: /home/etc/orra-settings no disco.
        content = debugfs_cat("/etc/orra-settings")
        ok_set = content is not None and "wallpaper=/wallpaper.png" in content \
            and "tema=escuro" in content
        print("RESULTADO boot B (settings persistidas):",
              "PASS" if ok_set else "FAIL", "-", repr(content), flush=True)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
