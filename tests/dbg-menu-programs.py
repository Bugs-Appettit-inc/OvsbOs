#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
# SUITE-NOTE: veredito visual (menu + gbx no fb)
"""Menu Programs do fvwm (correcao do teste manual):
  1. sobe o desktop (autostart pelo init; NAO digita xstart — o desktop
     ja sobe sozinho e um segundo xstart so criaria fvwm/st duplicados)
  2. abre o menu raiz com clique no desktop e navega ate Programs ->
     submenu (8 apps do ORRA); lanca fm pelo menu
  3. reabre o menu com Alt+F1 (o xapp desvia o ponteiro p/ o centro da
     janela nova, entao o clique no mesmo lugar cairia dentro do fm) e
     lanca o Game Boy (gbx) pelo menu
  4. confere no fb que as janelas abriram (fm: janela; gbx: pixels DMG)
     e no serial que nao houve EXC nem "Bad action".
  5. diagnostico: tecla Menu abre o menu raiz?

  Detalhe de navegacao: o menu aberto por teclado (Alt+F1) ja vem com o
  submenu aberto (o ponteiro esta sobre "Programs" e o submenu abre por
  hover), mas o foco de teclado fica no menu RAIZ. Detecta pelo numero
  de pixels da cor de fundo do menu (203,220,202): so o raiz ~4900, com
  o submenu ~11000+. Para entrar no submenu, sempre Right com o
  "Programs" selecionado no raiz (Down antes so se o raiz abriu sem
  selecao, caso do clique); sem o Right, os Downs andam no raiz ate
  Restart/Quit — na run 3 o Enter caiu em Quit (matou o fvwm) e na
  run 5 em Restart (reiniciou o fvwm).
Uso: python3 tests/dbg-menu-programs.py [--seconds N] [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-menu-programs.sock"
LOG = "build/serial-menu-programs.log"
W, H = 1280, 800
DMG = {(0x9B, 0xBC, 0x0F), (0x8B, 0xAC, 0x0F), (0x30, 0x62, 0x30), (0x0F, 0x38, 0x0F)}
MENU_BG = (203, 220, 202)

def nm_addrs():
    out = subprocess.run(["nm", "build/kernel.elf"], capture_output=True, text=True).stdout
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
    def key(self, code, hold=0.6):
        r = self.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": code}]}})
        if "error" in r:
            print("send-key", code, "ERRO:", r["error"])
        time.sleep(hold)
    def keys(self, codes, hold=0.6):
        r = self.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": c} for c in codes]}})
        if "error" in r:
            print("send-key", codes, "ERRO:", r["error"])
        time.sleep(hold)
    def click(self, button=1):
        self.cmd({"execute": "human-monitor-command", "arguments": {"command-line": f"mouse_button {button}"}})
        time.sleep(0.3)
        self.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
        time.sleep(0.5)
    def move(self, dx, dy):
        self.cmd({"execute": "human-monitor-command", "arguments": {"command-line": f"mouse_move {dx} {dy}"}})
        time.sleep(1)

def dump_fb(q, fb_addr, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb_addr, "size": W * H * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
    im = Image.new("RGB", (W, H))
    px = im.load()
    from collections import Counter
    c = Counter()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
            c[(r, g, b)] += 1
    im.save(path + ".png")
    return im, c

def count_dmg(im):
    px = im.load()
    n = 0
    for y in range(H):
        for x in range(W):
            if px[x, y] in DMG:
                n += 1
    return n

def menu_bg_pixels(im):
    px = im.load()
    n = 0
    for y in range(H):
        for x in range(W):
            if px[x, y] == MENU_BG:
                n += 1
    return n

def submenu_open(im):
    return menu_bg_pixels(im) > 7000

def wait_log(sub, timeout):
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            if sub in open(LOG, "rb").read():
                return True
        except FileNotFoundError:
            pass
        time.sleep(1.0)
    return False

def main():
    seconds = 180
    out = "build/menu-programs"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb))
    try:
        os.unlink(QMP_SOCK)
    except FileNotFoundError:
        pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
        "-display", "none", "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Item 23: o desktop para no greeter — loga como root (o widget
    # comeca no campo de nome) antes de esperar o desktop.
    wait_log(b"XDM: greeter no ar", seconds)
    time.sleep(1)
    for ch in "root\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    time.sleep(0.5)
    for ch in "orra\n":
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.05)
    ok = wait_log(b"desktop iniciado", seconds)
    print("desktop iniciado:", ok)
    time.sleep(5)
    im0, c0 = dump_fb(q, fb, out + "-0-base")
    print("fb0 pretos:", c0.get((0, 0, 0), 0))
    # xfocus deixa o ponteiro em (247,169), dentro do st. Leva p/ uma
    # area livre do desktop e clica p/ abrir o menu raiz (Mouse 1 R).
    q.move(225, 265)
    q.click(1)
    time.sleep(2)
    im1, c1 = dump_fb(q, fb, out + "-1-rootmenu")
    print("menu raiz aberto (px bg):", menu_bg_pixels(im1))
    # Navega ate o submenu. O foco de teclado fica no menu RAIZ mesmo
    # quando o submenu ja esta aberto por hover: Down anda no raiz
    # (Programs->XTerm...), entao e preciso Right COM o Programs
    # selecionado p/ entrar no submenu (ai o foco vai p/ ele e o Down
    # anda nos apps). Ordem:
    #   - submenu ja aberto (Alt+F1): Right direto (Programs ja esta
    #     selecionado no raiz) e depois Down x N;
    #   - so o raiz (clique): Down (Programs) + Right e depois Down x N.
    # (Na run 5, sem o Right, os 5 Downs andaram no raiz ate Restart e
    # o Enter reiniciou o fvwm.)
    if submenu_open(im1):
        print("submenu ja aberto por hover: Right p/ entrar nele")
        q.key("right")
    else:
        q.key("down")
        q.key("right")
    time.sleep(2)
    im2, c2 = dump_fb(q, fb, out + "-2-submenu")
    print("submenu (px bg):", menu_bg_pixels(im2),
          "-> submenu:", submenu_open(im2))
    # 1o item do submenu = fm. Enter lanca o gerenciador de arquivos.
    q.key("ret")
    time.sleep(3)
    im3, c3 = dump_fb(q, fb, out + "-3-fm")
    log = open(LOG, "rb").read()
    print("fm no serial:", b"fm: gerenciador de arquivos" in log)
    # Reabre o menu com Alt+F1 (teclado; o ponteiro esta no centro do fm
    # e o clique cairia dentro dele). Detecta o submenu do mesmo jeito.
    q.keys(["alt", "f1"])
    time.sleep(2)
    im4a, _ = dump_fb(q, fb, out + "-4a-reopen")
    print("menu reaberto (px bg):", menu_bg_pixels(im4a),
          "-> submenu:", submenu_open(im4a))
    # Mesmo esquema do primeiro menu: entrar no submenu com Right
    # (o foco de teclado esta no raiz; sem o Right os Downs andariam
    # no raiz ate Restart/Quit).
    if submenu_open(im4a):
        q.key("right")
    else:
        q.key("down")
        q.key("right")
    time.sleep(2)
    im4b, _ = dump_fb(q, fb, out + "-4b-submenu")
    print("submenu reaberto (px bg):", menu_bg_pixels(im4b),
          "-> submenu:", submenu_open(im4b))
    # 6o item do submenu = Game Boy (fm,imgview,web,vidplay,wavplay,gbx).
    for _ in range(5):
        q.key("down")
    time.sleep(1)
    im4, c4 = dump_fb(q, fb, out + "-4-submenu-gb")
    q.key("ret")
    # TCG e lento: o PPU do gbx renderiza o quadro aos poucos (no dump
    # de 4 s so havia "HELLO WORLD!" e a metade de cima verde); espera
    # o rosto do dmg-acid2 aparecer antes de despejar o fb.
    time.sleep(25)
    im5, c5 = dump_fb(q, fb, out + "-5-gbx")
    dmg = count_dmg(im5)
    print("pixels DMG (gbx):", dmg)
    log = open(LOG, "rb").read()
    print("gbx no serial:", b"gbx" in log.lower())
    # Diagnostico: a tecla Menu abre o menu raiz?
    q.key("menu")
    time.sleep(2)
    im6, c6 = dump_fb(q, fb, out + "-6-menukey")
    print("menu apos tecla Menu (px bg):", menu_bg_pixels(im6))
    q.cmd({"execute": "quit"})
    p.wait()
    log = open(LOG, "rb").read().decode(errors="replace")
    print("EXC no log:", log.count("EXC"))
    print("Bad action no log:", "Bad action" in log)
    print("Unknown function no log:", "Unknown function" in log)
    print("--- serial (ultimas 8) ---")
    print("\n".join(log.splitlines()[-8:]))

if __name__ == "__main__":
    main()
