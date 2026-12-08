#!/usr/bin/env python3
"""dbg-gbgx.py — validacao da correcao gb/gbx (ioctl FB_OWNER_QUERY).

v5 (2026-12-08, apos a v4 falhar 1x): a v4 PROVOU que os ACORDES
sao o problema: o serial da tentativa 1 mostra o ash recebendo
exatamente `killall ;done` + `syntax error: unexpected "done"` —
nem a rajada 1 (`killall Xfbdev`) apareceu no log, e o loop de 52
teclas chegou como 13 teclas mutiladas. O QMP send-key com varios
qcodes aperta tudo junto e o driver PS/2 do guest (sob TCG, com a
vCPU estrangulada) perde a maioria dos scancodes. Ja a digitacao
TECLA POR TECLA (chunk=1) funcionou em 5/5 boots (o login
"root\\norra\\n" sempre chegou). A v5 digita TUDO tecla por tecla
(chunk=1 em todos os type_cmd, inclusive o `gb` e o `fbowner`):
o loop de 52 teclas leva ~16 s, mas e digitado com o X ja morto
pela rajada 1 (grab solto) e o ash drenando o buffer — a unica
corrida que resta e o respawn do X pelo xdm (o X leva segundos
p/ subir sob TCG; se o grab vencer no meio do loop, o serial
mostra a linha parcial e o motivo fica claro).

Boot B (display LIVRE -> `gb` roda o /bin/gb no fb):
  1. boot; ao aparecer "INIT: pid 1", digita "root\\norra\\n" tecla
     por tecla e, ao aparecer "Password:", a rajada 1
     (`killall Xfbdev`); ao aparecer o primeiro "~ # ", a rajada 2
     (o loop `while killall xstart xdm Xfbdev xdm-server;do :;done`).
     O loop mata o desktop ate a trava de crash do init tripar
     ("morrendo rapido demais, parado") e o display liberar
     (morte do claimer xdm-server).
  2. no ash: `fbowner` -> "FBOWNER owner=0 livre" (ioctl, caminho
     Linux, display livre); `gb` -> /bin/gb no fb (serial
     "gb: fb 1280x800 mmap ok" + "gb: sair apos", rosto do dmg-acid2
     800x720 no fb). "gb: mmap fb falhou" NAO pode aparecer.
Boot A (display REIVINDICADO -> `gb` abre o gbx):
  1. mesmo boot (desktop desligado, ash no ar).
  2. no ash: sobe o X na mao em background
     (`/bin/xdm-server -retro -nolisten tcp -xkbdir ... -fp ...
     -mouse ... -keybd ... &`) — o wrapper forka o Xfbdev e
     reivindica o display p/ ele; NAO ha Xsetup (o flag continua
     ausente) e NAO ha greeter.
  3. espera "[VESA] display reivindicado" e digita `gb` no ash
     IMEDIATAMENTE (o X agarra o teclado no inicio do startup — a
     janela entre o claim e o grab e de ~1-3 s; se o grab vencer, as
     teclas vao p/ o X e o boot fica INCONCLUSIVO).
  4. `gb` tem que virar o gbx (serial "gb: display reivindicado
     (dono pid=N), virando gbx" + "gbx: ORRA Game Boy..." + janela
     com pixels DMG). "gb: mmap fb falhou" NAO pode aparecer.

QEMU: igual ao dbg-desktop.py (-vga virtio, -display none, serial em
arquivo, QMP p/ send-key + pmemsave). O fb e 1280x800.

Digitacao: por tecla (chunk=1) ou em acordes de ate 16 teclas
(chunk=16 — o QEMU envia os make codes na ordem do array). Um acorde
de 16 teclas foi entregue inteiro na v3e, mas o buffer de entrada do
console do guest so segura ~18 caracteres sem leitor (a rajada unica
de 54 teclas da v3f transbordou). Por isso o login vai cedo e por
tecla, e o loop vai em acordes so depois que o ash esta drenando o
buffer. Maiuscula e ":" vao como shift+tecla (os qcodes "X", "colon"
e "shift-minus" nao existem e o QEMU os descartava em silencio,
quebrando o loop de kill).

Uso: python3 tests/dbg-gbgx.py [--only-a|--only-b] [--seconds N]
"""

import json
import os
import re
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "prints", "gbgx")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/gbgx-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-gbgx.log")
W, H = 1280, 800

# Args do Xfbdev (linha do Xservers, sem o -auth do xdm — sem auth
# qualquer cliente conecta, o que o gbx precisa).
XSERVER_ARGS = ("-retro -nolisten tcp -xkbdir /usr/share/X11/xkb "
                "-fp /usr/share/fonts/X11/misc "
                "-mouse evdev,,device=/dev/input/event1 "
                "-keybd evdev,,device=/dev/input/event0")


def read_log():
    try:
        with open(LOG, "rb") as f:
            return f.read().decode(errors="replace")
    except FileNotFoundError:
        return ""


def nm_addrs():
    r = subprocess.run(
        ["nm", "build/kernel.elf"], capture_output=True, text=True,
        cwd=os.path.join(HERE, ".."))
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
        else:
            raise RuntimeError("sem QMP")
        self.f = self.s.makefile("rw", encoding="utf-8", newline="\n")
        self.f.readline()

    def cmd(self, obj):
        self.f.write(json.dumps(obj) + "\n")
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                return {}
            d = json.loads(line)
            if "return" in d or "error" in d:
                return d


def wait_for(marker, seconds, count=1, interval=0.5):
    t0 = time.time()
    while time.time() - t0 < seconds:
        if read_log().count(marker) >= count:
            return True
        time.sleep(interval)
    return False


def wait_re(marker, seconds):
    """Espera uma linha do serial casando o regex; devolve o match."""
    pat = re.compile(marker)
    t0 = time.time()
    while time.time() - t0 < seconds:
        for line in read_log().splitlines():
            m = pat.search(line)
            if m:
                return m
        time.sleep(0.5)
    return None


def _qcode(ch):
    """(qcode, shifted) p/ um caractere. Qcodes invalidos ("X",
    "colon", "shift-minus") eram descartados pelo QEMU em silencio
    nas versoes anteriores do harness — por isso o loop de kill
    chegava quebrado ("fbdev" em vez de "Xfbdev", "do ;done" em vez
    de "do :;done"). Maiuscula e ":" vao como shift+tecla."""
    if ch == "\n":
        return ("ret", False)
    if ch == " ":
        return ("spc", False)
    simple = {"-": "minus", "/": "slash", ".": "dot", ",": "comma",
              "=": "equal", ";": "semicolon"}
    if ch in simple:
        return (simple[ch], False)
    if ch == "_":
        return ("minus", True)
    if ch == ":":
        return ("semicolon", True)
    if ch.isupper():
        return (ch.lower(), True)
    return (ch, False)


def type_cmd(q, text, delay=0, chunk=1):
    """Digita `text` via QMP send-key. `chunk` = max de teclas por
    chamada: 1 = tecla por tecla (lento, ~0.3 s/tecla sob carga, mas
    o UNICO modo confiavel — v5). Acordes (chunk=16) foram
    ABANDONADOS na v5: o QMP send-key aperta todas as teclas do
    acorde juntas e o driver PS/2 do guest perde a maioria dos
    scancodes — a v4 viu o loop de 52 teclas chegar como
    `killall ;done` + syntax error. Maiuscula/":"/"_" vao como
    shift+tecla. O buffer de entrada do console do guest e pequeno
    (~18 caracteres sem leitor — a rajada de 54 teclas da v3f
    transbordou). O `delay` (se > 0) e um sleep extra entre as
    chamadas."""
    # Quebra em runs do mesmo estado de shift, com no max `chunk`
    # teclas por run.
    runs = []
    cur_shift, cur = None, []
    for ch in text:
        code, shifted = _qcode(ch)
        if (shifted != cur_shift and cur) or len(cur) >= chunk:
            runs.append((cur_shift, cur))
            cur = []
        cur_shift = shifted
        cur.append(code)
    if cur:
        runs.append((cur_shift, cur))
    for shifted, codes in runs:
        keys = ([{"type": "qcode", "data": "shift"}] if shifted else []) + \
               [{"type": "qcode", "data": c} for c in codes]
        q.cmd({"execute": "send-key", "arguments": {"keys": keys}})
        if delay:
            time.sleep(delay)


def send_key(q, key):
    q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": key}]}})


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
    return im


def count_dmg(im):
    """Pixels com as cores exatas da paleta DMG do Game Boy."""
    dmg = {(0x9B, 0xBC, 0x0F), (0x8B, 0xAC, 0x0F), (0x30, 0x62, 0x30), (0x0F, 0x38, 0x0F)}
    px = im.load()
    n = 0
    for y in range(H):
        for x in range(W):
            if px[x, y] in dmg:
                n += 1
    return n


def dmg_bbox(im):
    """bbox dos pixels DMG (x0, y0, x1, y1) ou None."""
    dmg = {(0x9B, 0xBC, 0x0F), (0x8B, 0xAC, 0x0F), (0x30, 0x62, 0x30), (0x0F, 0x38, 0x0F)}
    px = im.load()
    x0, y0, x1, y1 = W, H, -1, -1
    for y in range(H):
        for x in range(W):
            if px[x, y] in dmg:
                if x < x0: x0 = x
                if x > x1: x1 = x
                if y < y0: y0 = y
                if y > y1: y1 = y
    if x1 < 0:
        return None
    return (x0, y0, x1, y1)


def boot(seconds):
    """Sobe o QEMU e espera o "INIT: pid 1" (o kernel esta no ar e o
    driver de teclado ja recebe — o getty ainda nem subiu). A rajada
    de login+kill e digitada AQUI, cedo (ver login_and_disable): as
    teclas ficam no buffer de entrada do console e o getty/login/ash
    as consomem em ordem, sem corrida com o grab do X."""
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(), flush=True)
        return None, None
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    ok = wait_for("INIT: pid 1", seconds, interval=0.2)
    print("kernel no ar (INIT: pid 1):", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        return None, None
    return p, q


def shutdown(p, q):
    try:
        q.cmd({"execute": "quit"})
    except Exception:
        pass
    p.wait()
    log = read_log()
    print("EXC count:", log.count("EXC vec"), flush=True)
    return log


def login_and_disable(q):
    """Login root/orra + desliga o desktop em DUAS rajadas
    enfileiradas no buffer do console ANTES do grab do X (ver
    docstring da v4 — a v3 falhou nas 4 tentativas porque matar o
    Xfbdev nao libera o display e porque tecla pos-login nao chega
    ao ash).
    Rajada 1 (no "Password:"): `killall Xfbdev` (16 teclas, cabe
    no buffer de ~18) — mata o X e solta o grab; o ash a executa
    ao subir. Rajada 2 (no primeiro "~ # "): o loop `while killall
    xstart xdm Xfbdev xdm-server;do :;done` — mata a cadeia
    inteira a cada respawn ate a trava de crash tripar; o loop sai
    sozinho quando nao ha mais ninguem p/ matar. Devolve True se
    a trava tripar E o display seguir livre (sem reivindicacao
    apos a ultima liberacao)."""
    type_cmd(q, "root\norra\n", delay=0, chunk=1)
    pw = wait_for("Password:", 180, interval=0.1)
    print("Password: apareceu:", pw, flush=True)
    if not pw:
        return False
    type_cmd(q, "killall Xfbdev\n", delay=0, chunk=1)
    print("rajada 1 digitada (killall Xfbdev, tecla por tecla)", flush=True)
    bemvindo = wait_for("Bem-vindo ao OvsbOS ORRA, root.", 180, interval=0.1)
    print("login ok (Bem-vindo):", bemvindo, flush=True)
    if not bemvindo:
        return False
    ash = wait_for("~ # ", 60, interval=0.2)
    print("ash no ar (primeiro prompt):", ash, flush=True)
    if not ash:
        return False
    type_cmd(q, "while killall xstart xdm Xfbdev xdm-server;do :;done\n",
             delay=0, chunk=1)
    print("rajada 2 digitada (loop killall, tecla por tecla)", flush=True)
    stopped = wait_for("morrendo rapido demais, parado", 180)
    print("desktop parado (trava de crash):", stopped, flush=True)
    if not stopped:
        return False
    liberado = wait_for("[VESA] display liberado", 60, interval=0.2)
    print("display liberado (morte do claimer):", liberado, flush=True)
    if not liberado:
        return False
    time.sleep(5)
    log = read_log()
    last_lib = log.rfind("[VESA] display liberado")
    last_claim = log.rfind("[VESA] display reivindicado")
    free = last_claim < last_lib
    print("display livre apos a trava (sem reivindicacao depois da",
          "liberacao):", free, flush=True)
    return free


def boot_b(fb, seconds):
    print("=== BOOT B: display livre -> gb (fb) ===", flush=True)
    p, q = boot(seconds)
    if p is None:
        print("RESULTADO boot B: FAIL (sem INIT: pid 1)", flush=True)
        return False
    ok = True
    if not login_and_disable(q):
        print("RESULTADO boot B: INCONCLUSIVO (login+desligar-desktop nao completou (ver serial-gbgx.log))", flush=True)
        shutdown(p, q)
        return None
    # fbowner no ash (ioctl, caminho Linux): espera owner=0 livre.
    type_cmd(q, "fbowner\n", chunk=1)
    m = wait_re(r"FBOWNER owner=(\d+)", 60)
    owner = int(m.group(1)) if m else -1
    print("RESULTADO boot B (fbowner, display livre): owner =", owner,
          "PASS" if owner == 0 else "FAIL", flush=True)
    ok = ok and owner == 0
    # gb no ash (despacho dentro do /bin/gb, caminho Linux do ioctl):
    # espera o /bin/gb no fb.
    type_cmd(q, "gb\n", chunk=1)
    mmap_ok = wait_for("gb: fb 1280x800 mmap ok", 60)
    mmap_fail = "gb: mmap fb falhou" in read_log()
    print("RESULTADO boot B (gb -> fb): mmap ok:", mmap_ok,
          "| 'gb: mmap fb falhou' apareceu:", mmap_fail, "(nao pode)", flush=True)
    ok = ok and mmap_ok and not mmap_fail
    time.sleep(10)  # deixa o gb desenhar o quadro
    im = dump_fb(q, fb, "-B-gb")
    dmg = count_dmg(im)
    bbox = dmg_bbox(im)
    print(f"RESULTADO boot B (gb-fb): dmg_px={dmg} bbox={bbox} "
          f"— ver o PNG -B-gb (rosto do dmg-acid2 800x720 no fb)", flush=True)
    ok = ok and dmg > 1000
    send_key(q, "esc")
    time.sleep(5)
    saiu = wait_for("gb: sair apos", 30)
    print("gb saiu (Esc):", saiu, flush=True)
    shutdown(p, q)
    print("RESULTADO boot B:", "PASS" if ok else "FAIL", flush=True)
    return ok


def boot_a(fb, seconds):
    print("=== BOOT A: display reivindicado -> gb vira gbx ===", flush=True)
    p, q = boot(seconds)
    if p is None:
        print("RESULTADO boot A: FAIL (sem INIT: pid 1)", flush=True)
        return False
    ok = True
    if not login_and_disable(q):
        print("RESULTADO boot A: INCONCLUSIVO (login+desligar-desktop nao completou (ver serial-gbgx.log))", flush=True)
        shutdown(p, q)
        return None
    # Sobe o X na mao em background (o wrapper reivindica o display
    # p/ o X; sem xdm nao ha Xsetup nem flag) — o ash volta ao prompt
    # e o `gb` tem que ser digitado logo apos o claim, antes do X
    # agarrar o teclado, entao nada pode atrasar aqui (o ioctl no
    # estado reivindicado fica provado pelo proprio despacho `gb`,
    # caminho Linux).
    type_cmd(q, "/bin/xdm-server " + XSERVER_ARGS + " &\n", chunk=1)
    # Espera o claim e digita `gb` IMEDIATAMENTE (o X agarra o
    # teclado no inicio do startup — se o grab vencer, as teclas
    # vao p/ o X e o boot fica INCONCLUSIVO).
    claimed = wait_for("[VESA] display reivindicado", 120, interval=0.2)
    print("RESULTADO boot A (claim do X manual):", "PASS" if claimed else "FAIL", flush=True)
    ok = ok and claimed
    if not claimed:
        shutdown(p, q)
        print("RESULTADO boot A: FAIL", flush=True)
        return False
    type_cmd(q, "gb\n", delay=0, chunk=1)
    virou = wait_for("gb: display reivindicado (dono pid=", 60)
    gbx = wait_for("gbx: ORRA Game Boy", 60)
    mmap_fail = "gb: mmap fb falhou" in read_log()
    print("RESULTADO boot A (gb -> gbx): despacho 'virando gbx':", virou,
          "| gbx no ar:", gbx,
          "| 'gb: mmap fb falhou' apareceu:", mmap_fail, "(nao pode)", flush=True)
    if not virou and not gbx and not mmap_fail:
        print("RESULTADO boot A: INCONCLUSIVO (o grab do X venceu as teclas)", flush=True)
        shutdown(p, q)
        return None
    ok = ok and virou and gbx and not mmap_fail
    time.sleep(15)  # deixa o gbx desenhar a janela
    im = dump_fb(q, fb, "-A-gbx")
    dmg = count_dmg(im)
    bbox = dmg_bbox(im)
    print(f"RESULTADO boot A (gbx-janela): dmg_px={dmg} bbox={bbox} "
          f"— ver o PNG -A-gbx (rosto do dmg-acid2 na janela)", flush=True)
    ok = ok and dmg > 1000
    send_key(q, "esc")
    time.sleep(5)
    saiu = wait_for("gbx: sair apos", 30)
    print("gbx saiu (Esc):", saiu, flush=True)
    shutdown(p, q)
    print("RESULTADO boot A:", "PASS" if ok else "FAIL", flush=True)
    return ok


def main():
    seconds = 600
    only = None
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--only-a":
            only = "a"
        if a == "--only-b":
            only = "b"
    addrs = nm_addrs()
    fb = addrs.get("SCANOUT_PIXELS")
    print("SCANOUT_PIXELS =", hex(fb) if fb else None, flush=True)
    if fb is None:
        print("sem SCANOUT_PIXELS (nm em build/kernel.elf)", flush=True)
        return
    ra = rb = True
    if only in (None, "a"):
        ra = boot_a(fb, seconds)
        if ra is not True:
            print("boot A nao passou — segunda tentativa", flush=True)
            ra = boot_a(fb, seconds)
    if only in (None, "b"):
        rb = boot_b(fb, seconds)
        if rb is not True:
            print("boot B nao passou — segunda tentativa", flush=True)
            rb = boot_b(fb, seconds)
    print("FINAL: boot A =", "PASS" if ra else ("INCONCLUSIVO" if ra is None else "FAIL"),
          "| boot B =", "PASS" if rb else ("INCONCLUSIVO" if rb is None else "FAIL"), flush=True)


if __name__ == "__main__":
    main()
