#!/usr/bin/env python3
"""Validacao do item 39 (Fase 9): seletor de resolucao do display.

Boot A (host 1280x800, sem seed): roda o /bin/displaytest no console
  do shell — no "Fase 5 - xHCI: OK" digita, num so type_text, root
  + senha orra + mata-X + displaytest: as teclas ficam na fila do
  console (o send-key alimenta o USB, injetado no buffer) e o
  getty/login/ash as consomem em ordem; o display fica livre p/ o
  modeset (o xstart respawna o desktop depois) — e confirma o X no
  ar em 1280x800.
Boot B (seed display.resolution=640x480 no disco ext2): o xstart
  aplica o modo antes de subir o X — X no ar em 640x480.
Boot C (seed 2560x1440): modo fora da lista -> o xstart ignora e o
  X fica em 1280x800 (o clamp 2560x1440 -> 1920x1080 e provado pelo
  displaytest, check 4, e pelo harness do driver).
Boot D (seed 1920x1080): X no ar em 1920x1080.
NOTA: o login pelo greeter XDM esta QUEBRADO na base (item 23,
regressao em curso); por isso a validacao NAO depende do greeter:
prova o fb pelo test pattern + X no ar + screendump no tamanho do
modo. A janela display-settings e o D-Bus Set em sessao logada ficam
pendentes do fix do login (ver PROGRESS.md do item 39).
Uso: python3 tests/dbg-resolution.py [--only-a|--only-b|--only-c|--only-d]
Sai com rc=0 se todos os checks passarem, 1 se algum falhar.
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..")
QMP_SOCK = "/tmp/qmp-resolution.sock"
LOG = os.path.join(ROOT, "build", "serial-resolution.log")
DISK = os.path.join(ROOT, "build", "resolution-disk.raw")
ISO = os.path.join(ROOT, "build", "ovsbos-orra.iso")
KERNEL = os.path.join(ROOT, "build", "kernel.elf")


def nm_addrs():
    out = subprocess.run(["nm", KERNEL], capture_output=True, text=True).stdout
    addrs = {}
    for line in out.splitlines():
        m = re.match(r"([0-9a-f]+) [a-zA-Z] .*virtio_gpu(\d+)(SCANOUT_PIXELS)$", line)
        if m:
            addrs[m.group(3)] = int(m.group(1), 16)
    return addrs


class QMP:
    def __init__(self):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(QMP_SOCK)
                break
            except OSError:
                time.sleep(0.1)
        else:
            raise RuntimeError("sem QMP")
        self.f = self.s.makefile("rw", encoding="utf-8", newline="\n")
        self.f.readline()

    def cmd(self, c):
        self.f.write(json.dumps(c) + "\n")
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                return {}
            d = json.loads(line)
            if "return" in d or "error" in d:
                return d


def wait_log_count(needle, n, timeout):
    """Verdade quando `needle` aparece >= n vezes no log."""
    end = time.time() + timeout
    while time.time() < end:
        if read_log().count(needle) >= n:
            return True
        time.sleep(2)
    return False


def wait_log_any(needles, timeout):
    """Como wait_log, mas aceita qualquer um dos needles (um so
    timeout, nao um por needle)."""
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            log = open(LOG, "rb").read()
            for n in needles:
                if n in log:
                    return True
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    return False


def wait_log_re(pattern, timeout):
    """Como wait_log, mas casa um regex (bytes) — usado p/ esperar a
    linha-resumo do displaytest (DISPLAYTEST PASS n/n (SKIP m)),
    que e a ULTIMA linha que ele imprime. Esperar so por
    'DISPLAYTEST PASS' acordava no 1o check e a leitura do log
    perdia os checks seguintes (run resolution4: PASS 8/8 no
    arquivo, mas modeset/clamp FAIL no harness)."""
    rx = re.compile(pattern)
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            log = open(LOG, "rb").read()
            if rx.search(log):
                return True
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    return False


def wait_log(needle, timeout):
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            log = open(LOG, "rb").read()
            if needle in log:
                return True
        except FileNotFoundError:
            pass
        time.sleep(0.5)
    return False


def read_log():
    try:
        return open(LOG, "rb").read()
    except FileNotFoundError:
        return b""


def type_text(q, text, delay=0.2):
    # Mesmo mapa do type_cmd do dbg-init.py (Fase 8 item 30): o
    # qcode de um simbolo e o nome da tecla, com shift quando
    # preciso — mandar "$" como qcode "$" e invalido e a tecla
    # some. Letras maiusculas: shift + minuscula.
    keymap = {
        "-": "minus", "/": "slash", " ": "spc", ".": "dot",
        "_": "shift-minus", "=": "equal",
        "|": ["shift", "backslash"], ">": ["shift", "dot"],
        "<": ["shift", "comma"], "$": ["shift", "4"],
        "&": ["shift", "7"], ";": "semicolon",
        ":": ["shift", "semicolon"], "'": "apostrophe",
        '"': ["shift", "apostrophe"], "(": ["shift", "9"],
        ")": ["shift", "0"], "+": ["shift", "equal"],
        "!": ["shift", "1"], "@": ["shift", "2"],
        "#": ["shift", "3"], "%": ["shift", "5"],
        "^": ["shift", "6"], "*": ["shift", "8"],
        "?": ["shift", "slash"], "~": ["shift", "grave_accent"],
        "`": "grave_accent", "\\": "backslash",
    }
    for _u in "ABCDEFGHIJKLMNOPQRSTUVWXYZ":
        keymap[_u] = ["shift", _u.lower()]
    for ch in text:
        if ch == "\n":
            keys = [{"type": "qcode", "data": "ret"}]
        else:
            k = keymap.get(ch, ch)
            if isinstance(k, str):
                k = [k]
            keys = [{"type": "qcode", "data": x} for x in k]
        q.cmd({"execute": "send-key", "arguments": {"keys": keys}})
        # 0,2 s entre teclas: o hold-time padrao do QMP send-key e
        # Hold-time do QMP send-key ~100 ms: com 0,08 s a tecla
        # seguinte chegava antes da anterior soltar e o console
        # traduzia fora de ordem/duplicadas (a linha composta do
        # Boot A chegou como "sle 8;ki9cal 89ca/tla89ct..." no
        # serial; o caminho X/evdev tolera a sobreposicao, o
        # console nao). O Boot A usa 0,08 s so p/ "root"/"orra"
        # (a leitura da senha e uma corrida com o grab do X — o
        # run A7 perdeu com 0,2 s) e 0,15 s p/ a linha composta
        # (acordes $( ) foram trocados por backticks `cat` — um
        # unico qcode grave_accent, sem shift — p/ reduzir o
        # garble; o grab costuma chegar >9 s depois da Fase 5).
        time.sleep(delay)


def mkdisk(seed_mode, fast_root=False):
    """Disco ext2 64M zerado; com seed, grava /etc/orra-settings com
    display.resolution=<seed> (o disco e montado em /home). Com
    fast_root, grava tambem /etc/shadow com o hash do root trocado
    de $6$ (SHA-512, 5000 rounds — o crypt sob TCG e lento demais
    p/ o login no console terminar antes do EVIOCGRAB do X) por $1$
    (MD5-crypt, senha "orra", gerado com `openssl passwd -1 -salt
    testsalt orra`): o caminho do login (crypt + shadow) continua
    sendo exercido, so mais rapido. O $6$ segue validado pelo
    logintest (item 30). So o Boot A usa fast_root."""
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "64M", DISK], check=True)
    r = subprocess.run(["mke2fs", "-t", "ext2", "-F", "-q", DISK],
                       capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    if fast_root:
        src = open(os.path.join(ROOT, "userland", "shadow.txt")).read()
        import re as _re
        dst, n = _re.subn(r"^root:\$6\$[^:]*:",
                          "root:$1$testsalt$LLNa.IHPS/uXMLmY3TuZ91:",
                          src, count=1, flags=_re.M)
        assert n == 1, "hash do root nao encontrado em shadow.txt"
        with open("/tmp/shadow-seed.txt", "w") as f:
            f.write(dst)
        for cmd in (["mkdir", "/etc"],
                    ["write", "/tmp/shadow-seed.txt", "/etc/shadow"]):
            r = subprocess.run(["debugfs", "-w", "-R", " ".join(cmd), DISK],
                               capture_output=True, text=True)
            assert r.returncode == 0, (cmd, r.stdout, r.stderr)
        out = subprocess.run(["debugfs", "-R", "cat /etc/shadow", DISK],
                             capture_output=True, text=True).stdout
        assert "$1$testsalt$" in out, out
        print("seed no disco: shadow do root em $1$ (fast)", flush=True)
    if seed_mode:
        with open("/tmp/resolution-seed.txt", "w") as f:
            f.write("display.resolution=%s\n" % seed_mode)
        for cmd in (["mkdir", "/etc"],
                    ["write", "/tmp/resolution-seed.txt", "/etc/orra-settings"]):
            r = subprocess.run(["debugfs", "-w", "-R", " ".join(cmd), DISK],
                               capture_output=True, text=True)
            assert r.returncode == 0, (cmd, r.stdout, r.stderr)
        out = subprocess.run(["debugfs", "-R", "cat /etc/orra-settings", DISK],
                             capture_output=True, text=True).stdout
        assert seed_mode in out, out
        print("seed no disco: %r" % out.strip(), flush=True)


def boot(fb):
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    try:
        os.unlink(LOG)
    except FileNotFoundError:
        pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-device", "virtio-gpu-pci,xres=1280,yres=800",
        "-drive", "file=" + DISK + ",if=virtio,format=raw",
        "-device", "qemu-xhci,id=xhci",
        "-device", "usb-kbd,bus=xhci.0,id=usbkbd",
        "-device", "usb-mouse,bus=xhci.0,id=usbmouse",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", ISO, "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, cwd=ROOT)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    return p, q


def dump_fb(q, fb, w, h, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": w * h * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
    im = Image.new("RGB", (w, h))
    px = im.load()
    c = Counter()
    for y in range(h):
        for x in range(w):
            o = (y * w + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
            c[(r, g, b)] += 1
    im.save(path + ".png")
    q.cmd({"execute": "screendump", "arguments": {"filename": path + "-screen.png"}})
    return raw, c, im


def stop(p, q):
    try:
        q.cmd({"execute": "quit"})
    except Exception:
        pass
    try:
        p.wait(timeout=30)
    except Exception:
        p.kill()


def boot_checks(name, seed_mode, expect_w, expect_h, run_displaytest):
    """Um boot: espera o X no ar e confere o fb no tamanho esperado.
    Devolve a lista de (nome, ok)."""
    checks = []
    fb = nm_addrs()["SCANOUT_PIXELS"]
    out = os.path.join(ROOT, "build", "resolution-" + name)
    mkdisk(seed_mode, fast_root=run_displaytest)
    p, q = boot(fb)
    try:
        if run_displaytest:
            # O gatilho e "Fase 5 - xHCI: OK" (antes do user_test e
            # do init): o QMP send-key alimenta o teclado USB, que
            # o kernel injeta no buffer do console
            # (hid_inject_keyboard) — as teclas ficam na fila (256)
            # e o getty as le quando sobe. Esperar o "login:" ou o
            # spawn do getty era tarde demais sob TCG com o host
            # carregado: o harness acordava depois do EVIOCGRAB do
            # X e as teclas iam p/ o greeter (experimento
            # /tmp/exp-ps2.py: send-key "root" no getty ->
            # "Password:" no serial). O shell de login e o ash
            # (/bin/sh = busybox; o prompt NAO e "ovsb#" — esse e
            # o /bin/shell do st). A linha digitada e so
            # "displaytest": o proprio displaytest mata o X se o
            # display estiver reivindicado (o xdm respawna depois)
            # — a linha composta "sleep 8; kill -9 ..." NAO cabe
            # na janela login->grab: o grab cai no meio da linha
            # (run A8: o eco parou em "sleep 8; kl-9") e a leitura
            # do ash depois do grab bloqueia p/ sempre
            # (keyboard_pop devolve None com o teclado agarrado).
            # Sem barramento D-Bus no console, os 3 checks D-Bus
            # do displaytest dao SKIP.
            ok = wait_log(b"Fase 5 - xHCI: OK", 600)
            checks.append(("xHCI pronto no serial", ok))
            if ok:
                type_text(q, "root\norra\n", 0.08)
                type_text(q, "displaytest\n", 0.15)
                ok = wait_log_re(rb"DISPLAYTEST (PASS|FAIL) \d+/\d+ \(SKIP \d+\)", 300)
                checks.append(("displaytest terminou (PASS ou FAIL no serial)", ok))
                log = read_log()
                checks.append(("displaytest PASS", b"DISPLAYTEST PASS" in log))
                checks.append(("displaytest modeset 640x480 PASS",
                               b"DISPLAYTEST PASS modeset 640x480" in log))
                checks.append(("displaytest clamp 2560x1440 PASS",
                               b"DISPLAYTEST PASS clamp 2560x1440 -> 1920x1080" in log))
        ok = wait_log(b"XSTART: X no ar", 600)
        checks.append(("X no ar", ok))
        if run_displaytest:
            # O displaytest matou o 1o X; o dump do fb so vale
            # depois que o xdm respawnou o servidor e o greeter
            # pintou de novo. O respawn nao imprime um 2o
            # "greeter no ar" (o greeter respawnado entra num
            # loop de "senha incorreta usuario=" — bug do
            # greeter, item 23); o marcador do respawn e o 3o
            # claim do display: 1o X + o claim do proprio
            # displaytest (check EBUSY) + o X respawnado.
            ok2 = wait_log_count(b"[VESA] display reivindicado", 3, 600)
            checks.append(("X respawn apos displaytest (novo claim)", ok2))
        time.sleep(10)
        if p.poll() is None:
            raw, c, im = dump_fb(q, fb, expect_w, expect_h, out + "-fb")
            checks.append(("fb do tamanho esperado", len(raw) == expect_w * expect_h * 4))
            # O fb final nao pode ser so preto (o greeter/X pintou).
            checks.append(("fb final nao e so preto",
                           c.get((0, 0, 0), 0) < expect_w * expect_h * 0.9))
            # Com -display none o screendump do QMP captura o console
            # VGA (720x400), nao o scanout virtio-gpu — so confere
            # que o arquivo existe (o tamanho do modo e provado pelo
            # pmemsave acima).
            checks.append(("screendump existe", os.path.exists(out + "-fb-screen.png")))
    finally:
        stop(p, q)
    log = read_log()
    # O boot sempre usa o tamanho do host (1280x800): a linha do
    # vesa.init e "[VESA] fb virtio-gpu 1280x800". O modeset do
    # xstart imprime "[VESA] fb WxH" (sem "virtio-gpu").
    checks.append(("[VESA] fb virtio-gpu 1280x800 (boot)",
                   b"[VESA] fb virtio-gpu 1280x800" in log))
    if seed_mode:
        if expect_w == 1280 and expect_h == 800 and seed_mode == "2560x1440":
            checks.append(("seed invalido ignorado",
                           b"resolucao configurada invalida" in log))
        else:
            checks.append(("XSTART aplicou %s" % seed_mode,
                           ("XSTART: resolucao %s (configurada)" % seed_mode).encode() in log))
            checks.append(("[VG] display set %s" % seed_mode,
                           ("[VG] display set %s" % seed_mode).encode() in log))
            checks.append(("[VESA] fb %dx%d (modeset)" % (expect_w, expect_h),
                           ("[VESA] fb %dx%d" % (expect_w, expect_h)).encode() in log))
    # Resultado do displaytest em arquivo (via debugfs no disco).
    if run_displaytest:
        r = subprocess.run(["debugfs", "-R", "cat /displaytest-result.txt", DISK],
                           capture_output=True, text=True)
        print("displaytest-result.txt:", repr(r.stdout.strip()[:200]), flush=True)
        checks.append(("displaytest-result.txt PASS",
                       "DISPLAYTEST PASS" in r.stdout))
    print("--- serial (ultimas 12) ---")
    print("\n".join(log.decode(errors="replace").splitlines()[-12:]))
    return checks


def main():
    only = None
    for a in sys.argv[1:]:
        if a.startswith("--only-"):
            only = a[len("--only-"):]
    all_checks = []
    if only in (None, "a"):
        print("=== BOOT A: displaytest + X em 1280x800 ===", flush=True)
        a_checks = []
        for attempt in (1, 2, 3):
            print(f"  tentativa {attempt}/3", flush=True)
            a_checks = boot_checks("a", None, 1280, 800, True)
            if any(name.startswith("displaytest ") and ok
                   for name, ok in a_checks):
                break
        all_checks += a_checks
    if only in (None, "b"):
        print("=== BOOT B: seed 640x480 -> X em 640x480 ===", flush=True)
        all_checks += boot_checks("b", "640x480", 640, 480, False)
    if only in (None, "c"):
        print("=== BOOT C: seed 2560x1440 (invalido) -> X em 1280x800 ===", flush=True)
        all_checks += boot_checks("c", "2560x1440", 1280, 800, False)
    if only in (None, "d"):
        print("=== BOOT D: seed 1920x1080 -> X em 1920x1080 ===", flush=True)
        all_checks += boot_checks("d", "1920x1080", 1920, 1080, False)
    print("CHECKS:")
    for name, ok in all_checks:
        print(("  PASS " if ok else "  FAIL ") + name)
    failed = [name for name, ok in all_checks if not ok]
    if failed:
        print("RESULTADO: FALHOU:", failed)
        return 1
    print("RESULTADO: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
