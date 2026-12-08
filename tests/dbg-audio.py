#!/usr/bin/env python3
# SUITE: core
"""dbg-audio.py — validacao do item 33 (audio em userspace, Fase 8).

Boot A: audiod no ar (mixer em /tmp/orra-audio) + regressao
  (usb, mouse, sndtest direto no /dev/dsp, net, tmpfs, ext2, addr,
  echo) + mount /home + mixer CLI + audiotest mix/vol/clientvol/mute
  + wavplay via daemon + /home/audiotest-result.txt.
Boot B: ext2test verify + usbtest verify + egl-test + resultado do
  audiotest lido no host via debugfs.

A prova de audio de verdade esta no host: o QEMU grava o PCM do
guest com o audiodev wav e o harness analisa o WAV (prints/audio):
energia por bloco de 0,5 s + Goertzel em 440/550/660/880 Hz. O WAV
e uma concatenacao (o daemon so escreve com cliente ativo, e o
backend wav grava silencio em tempo real entre as fases):
  [sndtest 3 s: 440 2 s + 880 1 s] [mix 3 s: 440+660 juntos]
  [vol 2 s: 440 a meio volume] [clientvol 2 s: so 660]
  [mute 2 s: silencio] [wavplay ~4 s: melodia 440/660/880/550]

Reusa o boot/QMP/servidores do dbg-init.py (mesmo QEMU: qemu-xhci +
usb-kbd + usb-mouse + pendrive usb-storage 16M, virtio-blk disco ext2
64M, AC97, virtio-net user).

Uso: python3 tests/dbg-audio.py [--only-a|--only-b] [--skip-egl]
     [--seconds N]
"""

import math
import os
import struct
import subprocess
import sys
import threading
import time
import wave

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "audio")
os.makedirs(OUT, exist_ok=True)
WAV_A = os.path.join(OUT, "audio-a.wav")
WAV_B = os.path.join(OUT, "audio-b.wav")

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


# ---- Analise do WAV (prova de audio no host) ----

def goertzel_power(samples, freq, fs):
    """Potencia (Goertzel) de `freq` nos samples (mono, int16).

    Normalizada por n^2: um seno de amplitude A da ~A^2/4
    (12000 -> 3,6e7; 6000, meio volume -> 9e6)."""
    n = len(samples)
    if n == 0:
        return 0.0
    coeff = 2.0 * math.cos(2.0 * math.pi * freq / fs)
    s1 = 0.0
    s2 = 0.0
    for x in samples:
        s0 = x + coeff * s1 - s2
        s2 = s1
        s1 = s0
    power = s1 * s1 + s2 * s2 - coeff * s1 * s2
    return power / (n * n)


# Potencia de um tom cheio (amp 12000) e de meio volume (amp 6000).
P_FULL = 3.6e7
P_TONE = 1.2e7   # tom cheio presente (>= 1/3 do cheio, margem p/ underrun)
P_HALF_LO = 4e6  # meio volume: entre 4e6 e P_TONE
P_ABSENT = 2e6   # tom ausente


def classify_block(mono, fs):
    """Classifica um bloco de 0,5 s. Devolve (rotulo, rms, dict p)."""
    block = fs // 2
    seg = mono[:block]
    if len(seg) < block:
        return ("curto", 0.0, {})
    rms = math.sqrt(sum(x * x for x in seg) / len(seg))
    if rms < 500:
        return ("silencio", rms, {})
    p = {}
    for f in (440, 550, 660, 880):
        p[f] = goertzel_power(seg, f, fs)
    present = {f: v >= P_TONE for f, v in p.items()}
    absent = {f: v < P_ABSENT for f, v in p.items()}
    if present[440] and present[660]:
        return ("mix-440-660", rms, p)
    if present[660] and absent[440] and absent[880]:
        return ("so-660", rms, p)
    if present[880] and absent[440] and absent[660]:
        return ("so-880", rms, p)
    if present[550] and absent[440] and absent[660] and absent[880]:
        return ("so-550", rms, p)
    if present[440] and absent[660] and absent[880]:
        return ("so-440", rms, p)
    # Meio volume: 440 presente mas abaixo do cheio, resto ausente.
    if P_HALF_LO <= p[440] < P_TONE and absent[660] and absent[880] \
            and 3000 <= rms <= 5500:
        return ("meio-440", rms, p)
    return ("outro", rms, p)


def analyze_audio_wav(path):
    """Confere as fases do item 33 em ordem no WAV. A ordem no Boot A
    (regressao primeiro, depois mount + audiotest) e:
      [sndtest 3 s: 440 2 s + 880 1 s] [mix 3 s: 440+660 juntos]
      [vol 2 s: 440 a meio volume] [clientvol 2 s: so 660]
      [mute 2 s: silencio] [wavplay ~4 s: melodia 440/660/880/550]
    O WAV tem longos trechos de silencio entre as fases (o backend
    wav do QEMU grava silencio em tempo real enquanto o guest nao
    alimenta o audio) — por isso o mute NAO e checado por "ha
    silencio depois do clientvol" (isso passaria mesmo com o mute
    quebrado): ele e checado pela AUSENCIA de tom 440 cheio na
    janela entre o fim do clientvol e o inicio da melodia.
    Devolve (ok, relatorio)."""
    if not os.path.exists(path):
        return False, "WAV nao existe (o guest nao abriu o audio)"
    try:
        w = wave.open(path, "rb")
    except Exception as e:
        return False, f"WAV ilegivel: {e}"
    nch = w.getnchannels()
    sw = w.getsampwidth()
    fs = w.getframerate()
    nframes = w.getnframes()
    raw = w.readframes(nframes)
    w.close()
    if nframes == 0 or sw != 2:
        return False, f"WAV vazio ou formato inesperado ({nframes} frames, {sw} bytes/amostra)"
    total = nframes * nch
    vals = struct.unpack("<%dh" % total, raw)
    mono = [(vals[i] + (vals[i + 1] if nch > 1 else vals[i])) // 2
            for i in range(0, total, nch)]
    block = fs // 2
    timeline = []
    for start in range(0, len(mono) - block + 1, block):
        label, rms, p = classify_block(mono[start:start + block], fs)
        timeline.append((label, rms, p))
    print(f"WAV: {nframes} frames, {fs} Hz, {nch} ch, duracao {nframes / fs:.2f} s", flush=True)
    for i, (label, rms, p) in enumerate(timeline):
        extra = ""
        if p:
            extra = " " + " ".join(f"{f}={v / 1e6:.1f}M" for f, v in sorted(p.items()))
        print(f"  bloco {i} ({i * 0.5:.1f}-{(i + 1) * 0.5:.1f} s): {label} rms={rms:.0f}{extra}",
              flush=True)
    labels = [t[0] for t in timeline]

    def count_from(label, start, window):
        return sum(1 for l in labels[start:start + window] if l == label)

    def find_from(label, start):
        for i in range(start, len(labels)):
            if labels[i] == label:
                return i
        return -1

    problems = []
    # 1. sndtest (direto no /dev/dsp): 440 >= 1,0 s e depois 880.
    a0 = find_from("so-440", 0)
    if a0 < 0 or count_from("so-440", a0, 6) < 2:
        problems.append(f"sndtest: blocos so-440 insuficientes (inicio={a0})")
        pos = 0
    else:
        b0 = find_from("so-880", a0)
        if b0 < 0:
            problems.append("sndtest: sem bloco so-880 depois do 440")
        pos = a0
    # 2. mix: >= 1,5 s (3 blocos) com 440+660 juntos, depois do sndtest.
    m0 = find_from("mix-440-660", pos)
    if m0 < 0 or count_from("mix-440-660", m0, 8) < 3:
        problems.append(f"mix: blocos 440+660 insuficientes (inicio={m0})")
    else:
        pos = m0
    # 3. vol: >= 1,0 s (2 blocos) de 440 a meio volume, depois do mix.
    h0 = find_from("meio-440", pos)
    if h0 < 0 or count_from("meio-440", h0, 6) < 2:
        problems.append(f"vol: blocos meio-440 insuficientes (inicio={h0})")
    else:
        pos = h0
    # 4. clientvol: >= 1,0 s (2 blocos) so com 660, depois do vol.
    s0 = find_from("so-660", pos)
    if s0 < 0 or count_from("so-660", s0, 6) < 2:
        problems.append(f"clientvol: blocos so-660 insuficientes (inicio={s0})")
        pos = s0 if s0 >= 0 else pos
        last660 = -1
    else:
        pos = s0
        # Ultimo bloco so-660 do clientvol (o fim da fase).
        last660 = s0
        while last660 + 1 < len(labels) and labels[last660 + 1] == "so-660":
            last660 += 1
    # 5. mute: na janela entre o fim do clientvol e o inicio da
    #    melodia nao pode haver NENHUM tom 440 cheio (se o mute
    #    falhasse, o tom 440 do teste apareceria aqui) e tem que
    #    haver >= 1,0 s de silencio.
    mel440 = find_from("so-440", last660 + 1 if last660 >= 0 else pos)
    if mel440 < 0:
        problems.append("mute/melodia: sem bloco so-440 (melodia) depois do clientvol")
    else:
        window = labels[last660 + 1:mel440] if last660 >= 0 else []
        loud440 = [i for i, l in enumerate(window)
                   if l in ("so-440", "mix-440-660")]
        if loud440:
            problems.append(f"mute: tom 440 cheio na janela do mute (blocos {loud440})")
        nsil = sum(1 for l in window if l == "silencio")
        if nsil < 2:
            problems.append(f"mute: so {nsil * 0.5:.1f} s de silencio na janela (quer >= 1,0)")
        pos = mel440
    # 6. melodia do wavplay: 440, 660, 880, 550 (cada >= 0,5 s), em
    #    ordem, a partir do primeiro so-440 da melodia.
    for want in ("so-440", "so-660", "so-880", "so-550"):
        i = find_from(want, pos)
        if i < 0:
            problems.append(f"wavplay: sem bloco {want} depois do mute")
            break
        pos = i + 1
    if problems:
        return False, "; ".join(problems)
    return True, "sndtest + mix + vol + clientvol + mute + melodia em ordem"


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", f"cat {path}", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0:
        return None
    return r.stdout


def audio_result():
    """Le os 4 arquivos de resultado do audiotest no disco ext2
    (/home/audiotest-<modo>.txt). Devolve (linhas, msg)."""
    lines = []
    missing = []
    for mode in ("mix", "vol", "clientvol", "mute"):
        out = debugfs_cat(f"/audiotest-{mode}.txt")
        if out is None or not out.strip():
            missing.append(mode)
            continue
        lines.extend(out.splitlines())
    if missing:
        return lines, f"sem /audiotest-{'/'.join(missing)}.txt"
    return lines, ""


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
        print("=== BOOT A: audiod + audiotest + wavplay + regressao ===", flush=True)
        p, q, xvfb = base.boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        log = base.read_log()
        for svc in ("AUDIOD: pronto", "desktop iniciado"):
            print(f"RESULTADO boot A (servico {svc}):",
                  "PASS" if svc in log else "FAIL", flush=True)
        # --- regressao PRIMEIRO (o ext2test falha se /home ja
        # estiver montado — o mount p/ o audiotest so vem depois) ---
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
        # --- /home montado (o audiotest escreve o resultado la) ---
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(10)
        base.dump_fb(q, fb, "-A-mounthome")
        # --- mixer CLI (os CTLs chegam no daemon: log no serial) ---
        base.type_cmd(q, "mixer status\n")
        time.sleep(8)
        base.type_cmd(q, "mixer vol\n")
        time.sleep(8)
        base.type_cmd(q, "mixer list\n")
        time.sleep(8)
        base.dump_fb(q, fb, "-A-mixer")
        print("RESULTADO boot A (mixer CLI): ver o PNG -A-mixer "
              "(tem que ter 'volume=100' / 'mute=0')", flush=True)
        log = base.read_log()
        for cmd in ("ctl 'status'", "ctl 'vol'", "ctl 'list'"):
            print(f"RESULTADO boot A (mixer {cmd}):",
                  "PASS" if cmd in log else "FAIL", flush=True)
        # --- audiotest: 4 modos, um por vez (o WAV concatena) ---
        base.type_cmd(q, "audiotest mix\n")
        time.sleep(60)
        base.dump_fb(q, fb, "-A-mix")
        base.type_cmd(q, "audiotest vol\n")
        time.sleep(45)
        base.dump_fb(q, fb, "-A-vol")
        base.type_cmd(q, "audiotest clientvol\n")
        time.sleep(45)
        base.dump_fb(q, fb, "-A-clientvol")
        base.type_cmd(q, "audiotest mute\n")
        time.sleep(45)
        base.dump_fb(q, fb, "-A-mute")
        print("RESULTADO boot A (audiotest): ver os PNGs -A-mix/-A-vol/"
              "-A-clientvol/-A-mute (tem que ter 'AUDIOTEST PASS <modo>')",
              flush=True)
        # --- wavplay via daemon (melodia 440/660/880/550) ---
        base.type_cmd(q, "wavplay\n")
        time.sleep(60)
        base.dump_fb(q, fb, "-A-wav")
        print("RESULTADO boot A (wavplay): ver o PNG -A-wav ('WAVPLAY PASS' "
              "e 'via audiod')", flush=True)
        base.shutdown(p, q, xvfb, expect_exc=1)
        host_ok = base.host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        stick_ok = base.stick_check()
        print("RESULTADO boot A (stick):", "PASS" if stick_ok else "FAIL", flush=True)
        wav_ok, wav_msg = analyze_audio_wav(WAV_A)
        print("RESULTADO boot A (audio):", "PASS" if wav_ok else "FAIL", "-", wav_msg, flush=True)
        print("RESULTADO boot A (usb): ver o PNG -A-usb (USBTEST PASS devs=3 + STOR PASS)", flush=True)
        print("RESULTADO boot A (net): ver o PNG -A-net (NETTEST PASS)", flush=True)
        lines, msg = audio_result()
        fails = [l for l in lines if " FAIL" in l]
        ok_res = not fails and len(lines) >= 4 and not msg
        print(f"RESULTADO boot A (audiotest): {'PASS' if ok_res else 'FAIL'} "
              f"({len(lines)} linhas{'; ' + msg if msg else ''})", flush=True)
        for l in lines:
            print("  AUDIO:", l, flush=True)
        stop.set()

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
        lines, msg = audio_result()
        fails = [l for l in lines if " FAIL" in l]
        ok_res = not fails and len(lines) >= 4 and not msg
        print(f"RESULTADO boot B (audiotest persistido): "
              f"{'PASS' if ok_res else 'FAIL'} ({len(lines)} linhas"
              f"{'; ' + msg if msg else ''})", flush=True)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
