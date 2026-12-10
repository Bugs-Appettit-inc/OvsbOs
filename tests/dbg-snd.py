#!/usr/bin/env python3
# SUITE: core
"""dbg-snd.py — validacao do som AC97 (Fase 4 item 16).

Boot A: sndtest (440 Hz 2 s + 880 Hz 1 s, 48 kHz S16 stereo, via
  /dev/dsp, com SYNC entre os tons) + tmpfstest + ext2test completo
  + addrtest + echo hi (desktop).
Boot B: ext2test verify (persistencia entre reboots) + egl-test.

A prova de audio de verdade esta no host: o QEMU grava o PCM do
guest com o audiodev wav (`-audiodev wav`) e o harness analisa o
WAV (prints/snd/snd-a.wav): energia por bloco de 0,5 s + Goertzel
em 440 Hz e 880 Hz. PASS do audio = >= 1,0 s classificado como
440 Hz ANTES de >= 0,5 s classificado como 880 Hz (o SYNC entre os
tons separa os dois no tempo). O "SNDTEST PASS" no fb e so a prova
de que o guest escreveu tudo sem erro.

Uso: python3 tests/dbg-snd.py [--only-a|--only-b] [--skip-egl]
     [--seconds N] [--mkfs]
"""

import json
import math
import os
import socket
import subprocess
import sys
import time
import wave
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)), "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "prints", "snd")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/snd-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-snd.log")
DISK = os.path.join(HERE, "..", "build", "snd-disk.raw")
WAV_A = os.path.join(OUT, "snd-a.wav")
WAV_B = os.path.join(OUT, "snd-b.wav")
# O scanout real e 640x400 (stride 640): o dump 1280x800 "dobra" a
# tela (duas metades com linhas intercaladas). Confirmado nos fb.bin
# do tmpfs e do net — o 640x400 decodifica limpo.
W, H = 640, 400


def read_log():
    try:
        with open(LOG, "rb") as f:
            return f.read().decode(errors="replace")
    except FileNotFoundError:
        return ""


def nm_addrs():
    r = subprocess.run(
        ["nm", "build/kernel.elf"], capture_output=True, text=True, cwd=os.path.join(HERE, "..")
    )
    out = {}
    for line in r.stdout.splitlines():
        p = line.split()
        if len(p) == 3 and p[2].endswith("SCANOUT_PIXELS"):
            out["SCANOUT_PIXELS"] = int(p[0], 16)
    return out


class QMP:
    def __init__(self):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(QMP_SOCK)
                break
            except OSError:
                time.sleep(0.2)
        self.f = self.s.makefile("rw")
        self.f.readline()

    def cmd(self, obj):
        self.f.write(json.dumps(obj) + "\n")
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                raise RuntimeError("QMP fechado")
            d = json.loads(line)
            if "return" in d or "error" in d:
                return d


def wait_for(marker, seconds, count=1):
    t0 = time.time()
    while time.time() - t0 < seconds:
        if read_log().count(marker) >= count:
            return True
        time.sleep(2)
    return False


def type_cmd(q, text):
    # Delega p/ a implementacao unica em tests/dbg-init.py (item 38):
    # a copia local nao tinha os acordes com shift (>, |, $, ...) e
    # digitava a 0,08 s/tecla sem retry — o redirect sumia e o QMP
    # rejeitava o qcode invalido em silencio. Ritmo adaptativo +
    # retry agora vivem num so lugar.
    return base.type_cmd(q, text)


def dump_fb(q, fb, suffix):
    fbdump = os.path.join(OUT, suffix + "-fb.bin")
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": fbdump}})
    q.cmd({"execute": "screendump", "arguments": {"filename": os.path.join(OUT, suffix + "-screen.png")}})
    from PIL import Image
    raw = open(fbdump, "rb").read()
    im = Image.new("RGB", (W, H))
    px = im.load()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(os.path.join(OUT, suffix + "-fb.png"))
    print("fb salvo:", os.path.join(OUT, suffix + "-fb.png"), flush=True)


def mkdisk(use_mkfs=False):
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "64M", DISK], check=True)
    if use_mkfs:
        print("disco zerado (sem mke2fs):", DISK, os.path.getsize(DISK), "bytes", flush=True)
        return
    r = subprocess.run(["mke2fs", "-t", "ext2", "-F", "-q", DISK],
                       capture_output=True, text=True)
    print("mke2fs rc:", r.returncode, (r.stderr or "").strip().splitlines()[-1:], flush=True)
    assert r.returncode == 0
    print("disco criado:", DISK, os.path.getsize(DISK), "bytes", flush=True)


# ---- Analise do WAV (prova de audio no host) ----

def goertzel_power(samples, freq, fs):
    """Potencia (Goertzel) de `freq` nos samples (mono, int16)."""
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


def analyze_wav(path):
    """Classifica blocos de 0,5 s do WAV como 440 Hz / 880 Hz /
    silencio e confere a ordem (440 antes de 880).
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
    import struct
    total = nframes * nch
    vals = struct.unpack("<%dh" % total, raw)
    # Mono: media dos canais.
    mono = [(vals[i] + (vals[i + 1] if nch > 1 else vals[i])) // 2
            for i in range(0, total, nch)]
    block = fs // 2  # 0,5 s
    timeline = []
    for start in range(0, len(mono) - block + 1, block):
        seg = mono[start:start + block]
        rms = math.sqrt(sum(x * x for x in seg) / len(seg))
        if rms < 500:
            timeline.append(("silencio", rms, 0.0, 0.0))
            continue
        p440 = goertzel_power(seg, 440, fs)
        p880 = goertzel_power(seg, 880, fs)
        label = "440Hz" if p440 >= p880 else "880Hz"
        timeline.append((label, rms, p440, p880))
    t440 = sum(1 for t in timeline if t[0] == "440Hz") * 0.5
    t880 = sum(1 for t in timeline if t[0] == "880Hz") * 0.5
    idx440 = [i for i, t in enumerate(timeline) if t[0] == "440Hz"]
    idx880 = [i for i, t in enumerate(timeline) if t[0] == "880Hz"]
    order_ok = bool(idx440 and idx880 and max(idx440) < min(idx880))
    print(f"WAV: {nframes} frames, {fs} Hz, {nch} ch, duracao {nframes / fs:.2f} s", flush=True)
    for i, (label, rms, p440, p880) in enumerate(timeline):
        print(f"  bloco {i} ({i * 0.5:.1f}-{(i + 1) * 0.5:.1f} s): {label} rms={rms:.0f}",
              flush=True)
    print(f"WAV resumo: 440Hz={t440:.1f} s, 880Hz={t880:.1f} s, ordem 440->880: {order_ok}",
          flush=True)
    ok = t440 >= 1.0 and t880 >= 0.5 and order_ok
    if not ok:
        return False, f"440Hz={t440:.1f} s (quer >= 1,0), 880Hz={t880:.1f} s (quer >= 0,5), ordem={order_ok}"
    return True, f"440Hz {t440:.1f} s -> 880Hz {t880:.1f} s, ordem OK"


def login_greeter(q, user="root", password="orra", seconds=60, count=1):
    """Item 23: login pelo login_greeter compartilhado do
    tests/dbg-init.py (espera o greeter pintar + 3 tentativas +
    verify de 180 s). A versao antiga deste arquivo esperava o
    greeter so 60 s e digitava 1 s apos o marcador, sem esperar
    pintar — sob TCG o boot ate o greeter passa de 60 s e as
    teclas se perdiam (o WAV ficava vazio: o sndtest nunca rodou)."""
    base.set_serial_log(os.path.abspath(LOG))
    return base.login_greeter(q, user=user, password=password, count=count)


def boot(fb, seconds, wav):
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    if os.path.exists(wav):
        os.remove(wav)
    # Display proprio por run (item 38): o :98 fixo + pkill
    # matava o Xvfb de outros agentes (e o deles matava o
    # nosso QEMU gtk no meio do boot). O runner passa :96.
    xvfb_display = os.environ.get("ORRA_XVFB_DISPLAY", ":98")
    subprocess.run(["pkill", "-f", "Xvfb " + xvfb_display],
                   stderr=subprocess.DEVNULL)
    time.sleep(1)
    xvfb = subprocess.Popen(["Xvfb", xvfb_display, "-screen", "0", "1280x800x24"],
                            stdout=open("/tmp/xvfb.log", "w"), stderr=subprocess.STDOUT)
    time.sleep(2)
    env = dict(os.environ, DISPLAY=xvfb_display)
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-display", "gtk,gl=on", "-device", "virtio-gpu-gl-pci",
        "-drive", "file=" + DISK + ",if=virtio,format=raw",
        "-device", "AC97,audiodev=snd0",
        "-audiodev", f"wav,id=snd0,path={wav}",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-snd.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), "stderr:", open("/tmp/qemu-snd.err").read(), flush=True)
        xvfb.terminate()
        return None, None, None
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Item 23: greeter antes do desktop — auto-login como root.
    # Se o login falhar, o wait do "desktop iniciado" expira.
    login_greeter(q)
    ok = wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        return None, None, None
    time.sleep(20)  # deixa o desktop assentar
    # Item 23: espera a sessao ficar pronta p/ receber teclas (o
    # marcador XSESSION sai depois do xfocus) + " \n" sacrificavel
    # — sem isso o 1o comando se perdia.
    base.set_serial_log(os.path.abspath(LOG))
    base.wait_desktop_ready(q)
    return p, q, xvfb


def shutdown(p, q, xvfb, expect_exc=0):
    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    log = read_log()
    # EXC esperado: 1 no boot A (segfault DELIBERADO do addrtest TESTE2).
    # No boot B o addrtest nao roda: 0 esperado.
    print(f"EXC count: {log.count('EXC vec')} ({expect_exc} esperado)", flush=True)
    print("SEGFAULT count:", log.count("SEGFAULT"), flush=True)
    print("[EXT2] mount OK count:", log.count("[EXT2] mount OK"), flush=True)
    print("[EXT2] umount OK count:", log.count("[EXT2] umount OK"), flush=True)
    print("[EXT2] erros no serial:",
          [l for l in log.splitlines() if "[EXT2]" in l and ("FAIL" in l or "ERR" in l or "timeout" in l)],
          flush=True)
    return log


def host_check():
    """Confere no host o que o ext2test escreveu (boot A)."""
    ok = True
    r = subprocess.run(["e2fsck", "-n", DISK], capture_output=True, text=True)
    print("e2fsck -n rc:", r.returncode, flush=True)
    print((r.stdout or "").strip().splitlines()[-3:], flush=True)
    if r.returncode != 0:
        ok = False

    def debugfs(cmd):
        r = subprocess.run(["debugfs", "-R", cmd, DISK], capture_output=True, text=True)
        return r.stdout

    ls = debugfs("ls -l /testdir")
    print("debugfs ls /testdir:\n" + ls, flush=True)
    for name in ("mundo.txt", "big.bin", "rel.txt", "rel2.txt"):
        if name not in ls:
            print("HOST: falta", name, "em /testdir", flush=True)
            ok = False
    if "sub2" not in ls:
        print("HOST: falta sub2 em /testdir", flush=True)
        ok = False
    mundo = debugfs("cat /testdir/mundo.txt")
    print("debugfs cat mundo.txt:", repr(mundo), flush=True)
    if mundo != "hello":
        print("HOST: mundo.txt diverge (esperado 'hello')", flush=True)
        ok = False
    if os.path.exists("/tmp/ext2-big.bin"):
        os.remove("/tmp/ext2-big.bin")
    r = subprocess.run(["debugfs", "-R", "dump /testdir/big.bin /tmp/ext2-big.bin", DISK],
                       capture_output=True, text=True)
    if not os.path.exists("/tmp/ext2-big.bin"):
        print("HOST: debugfs nao conseguiu extrair big.bin", flush=True)
        ok = False
        print("HOST disk verify:", "PASS" if ok else "FAIL", flush=True)
        return ok
    data = open("/tmp/ext2-big.bin", "rb").read()
    print("debugfs big.bin:", len(data), "bytes", flush=True)
    if len(data) != 65536:
        print("HOST: big.bin com tamanho errado", flush=True)
        ok = False
    elif data[8192:8197] != b"PATCH":
        print("HOST: PATCH nao esta em 8192", flush=True)
        ok = False
    print("HOST disk verify:", "PASS" if ok else "FAIL", flush=True)
    return ok


def main():
    seconds = 240
    only = None
    skip_egl = False
    use_mkfs = False
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        elif a == "--only-a":
            only = "a"
        elif a == "--only-b":
            only = "b"
        elif a == "--skip-egl":
            skip_egl = True
        elif a == "--mkfs":
            use_mkfs = True
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    if only != "b":
        mkdisk(use_mkfs)

    if only != "b":
        print("=== BOOT A: sndtest + tmpfstest + ext2test + addrtest + desktop ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_A)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        if use_mkfs:
            type_cmd(q, "mkfs.ext2\n")
            time.sleep(20)
            dump_fb(q, fb, "-A-mkfs")
        # Echo curto absorve a 1a tecla, que pode se perder sob
        # TCG (o "sndtest" virou "ndtest" e o WAV ficou vazio).
        # Digitar 2x nao serve: o 2o sndtest tocaria os tons de
        # novo e corromperia a analise do WAV.
        type_cmd(q, "echo ok\n")
        time.sleep(3)
        # sndtest: 2 s a 440 Hz + SYNC + 1 s a 880 Hz + SYNC — o
        # SYNC drena em tempo real (~1,4 s de buffer), entao o teste
        # leva ~5 s de relogio; 30 s de folga.
        # O WAV no host e a prova de que o sndtest rodou: 3 s de
        # audio 48 kHz stereo sao ~576 KB; so o cabecalho (44 bytes)
        # significa que o comando nunca chegou no st. Retenta em 2
        # estagios sem duplicar a execucao (digitar 2x corromperia
        # a analise de ordem 440->880): 1o um Enter sozinho (executa
        # um "sndtest" pendente cujo Enter se perdeu), depois o
        # comando inteiro (o comando se perdeu por completo).
        type_cmd(q, "sndtest\n")
        time.sleep(30)
        wav_bytes = os.path.getsize(WAV_A) if os.path.exists(WAV_A) else 0
        print("sndtest: WAV_A bytes apos 1a tentativa:", wav_bytes, flush=True)
        if wav_bytes < 100000:
            type_cmd(q, "\n")
            time.sleep(30)
            wav_bytes = os.path.getsize(WAV_A) if os.path.exists(WAV_A) else 0
            print("sndtest: WAV_A bytes apos Enter solto:", wav_bytes, flush=True)
        if wav_bytes < 100000:
            type_cmd(q, "sndtest\n")
            time.sleep(30)
            wav_bytes = os.path.getsize(WAV_A) if os.path.exists(WAV_A) else 0
            print("sndtest: WAV_A bytes apos 2a tentativa:", wav_bytes, flush=True)
        dump_fb(q, fb, "-A-snd")
        type_cmd(q, "tmpfstest\n")
        time.sleep(60)
        dump_fb(q, fb, "-A-tmpfs")
        type_cmd(q, "ext2test\n")
        ok = wait_for("[EXT2] mount OK", 120, count=2)
        print("boot A: 2x mount OK:", ok, flush=True)
        if not ok and read_log().count("[EXT2] mount OK") < 2:
            # O comando nunca chegou a montar (teclas perdidas sob
            # TCG — o teste nem comecou, nada foi criado, entao
            # redigitar e seguro).
            print("boot A: ext2test sem 2o mount — retentando (o teste nao comecou)", flush=True)
            type_cmd(q, "ext2test\n")
            ok = wait_for("[EXT2] mount OK", 120, count=2)
            print("boot A: 2x mount OK apos retry:", ok, flush=True)
        ok2 = wait_for("[EXT2] umount OK", 60)
        print("boot A: umount OK:", ok2, flush=True)
        time.sleep(15)
        dump_fb(q, fb, "-A-ext2test")
        type_cmd(q, "addrtest\n")
        time.sleep(25)
        dump_fb(q, fb, "-A-addr")
        type_cmd(q, "echo hi\n")
        time.sleep(10)
        dump_fb(q, fb, "-A-echo")
        shutdown(p, q, xvfb, expect_exc=1)
        host_ok = host_check()
        print("RESULTADO boot A (host):", "PASS" if host_ok else "FAIL", flush=True)
        wav_ok, wav_msg = analyze_wav(WAV_A)
        print("RESULTADO boot A (audio):", "PASS" if wav_ok else "FAIL", "-", wav_msg, flush=True)
        print("RESULTADO boot A (snd): ver o PNG -A-snd (SNDTEST PASS)", flush=True)

    if only != "a":
        print("=== BOOT B: persistencia entre reboots + egl-test ===", flush=True)
        p, q, xvfb = boot(fb, seconds, WAV_B)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            return
        type_cmd(q, "ext2test verify\n")
        ok = wait_for("[EXT2] mount OK", 120)
        print("boot B: mount OK:", ok, flush=True)
        time.sleep(20)
        dump_fb(q, fb, "-B-verify")
        if not skip_egl:
            # O Enter some sistematicamente no Boot B (item 23,
            # achado 28): Enters repetidos com gap de 3 s entram.
            type_cmd(q, "egl-test")
            time.sleep(2)
            for _ in range(3):
                type_cmd(q, "\n")
                time.sleep(3)
            time.sleep(120)
            dump_fb(q, fb, "-B-egl")
        shutdown(p, q, xvfb)
        print("RESULTADO boot B: ver os PNGs (EXT2TEST VERIFY PASS / triangulo)", flush=True)

    time.sleep(1.5)


if __name__ == "__main__":
    main()
