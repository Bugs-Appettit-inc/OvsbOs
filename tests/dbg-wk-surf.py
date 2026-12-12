#!/usr/bin/env python3
"""dbg-wk-surf.py — prova do Surf no ORRA (principal, item 20).

Boota a ISO com o desktop via XDM (login pelo greeter com
login_greeter do tests/dbg-init.py), digita o comando do Surf no st
e tira o screenshot do framebuffer (pmemsave do SCANOUT_PIXELS) com
a pagina carregada.

O Surf e os 2 processos WebKit NAO vao no initramfs (o binario tem
~161 MB e o GitHub rejeita arquivo acima de 100 MB no push): eles
vao no DISCO ext2 (/home), montado pelo init no boot. O disco e
criado aqui (1 GB) e populado via debugfs antes do boot, a partir
de xorg-build/webkit/stripped-disk/ (binarios stripped). O Surf
acha os processos via WEBKIT_EXEC_PATH=/home/webkit2gtk-4.1
(suportado em Source/WebKit/Shared/glib/ProcessExecutablePathGLib.cpp:48).

Uso: python3 tests/dbg-wk-surf.py [url] [click-x click-y]
  url: aceito p/ compatibilidade, mas a pagina carregada e a
  homepage do /etc/surf.conf (http://info.cern.ch) — o harness
  digita so `surf` no terminal (o wrapper /home/bin/surf poe o
  WEBKIT_EXEC_PATH); a URL longa digitada 2x se embaralhava sob
  TCG carregado (ver main()).
  click: ponto (display 1280x800) p/ clicar e trazer a janela do
  Surf p/ frente antes do shot final (padrao: 1100 700 — fora do
  terminal st, dentro da janela 1024x768 do Surf).
Saida: prints/surf/surf-info-cern-ch.png (+ -1280.png)
Requer: ISO atualizada (make iso) + surf linkado (make -C userland/surf)
  + binarios stripped em xorg-build/webkit/stripped-disk/.
"""
import importlib.util
import os
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..")
_spec = importlib.util.spec_from_file_location(
    "dbg_init", os.path.join(HERE, "dbg-init.py"))
B = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(B)

QMP_SOCK = "/tmp/qmp-wk-surf.sock"
LOG = os.path.join(ROOT, "build", "serial-wk-surf.log")
DISK = os.path.join(ROOT, "build", "surf-disk.raw")
OUTDIR = os.path.join(ROOT, "prints", "surf")
URL = sys.argv[1] if len(sys.argv) > 1 else "http://info.cern.ch"
CLICK = (int(sys.argv[2]), int(sys.argv[3])) if len(sys.argv) > 3 else (1100, 700)
STRIPPED = os.path.join(ROOT, "xorg-build", "webkit", "stripped-disk")

FILES = [
    ("surf", "/surf"),
    ("surf-run", "/surf-run"),
    ("bin-surf", "/bin/surf"),
    ("WebKitWebProcess", "/webkit2gtk-4.1/WebKitWebProcess"),
    ("WebKitNetworkProcess", "/webkit2gtk-4.1/WebKitNetworkProcess"),
    # Fontes (Frente 1, 2026-12-11): sem elas o Surf nao renderiza
    # texto — o initramfs so tem as PCF bitmap do X e o
    # FONTCONFIG_FILE do surf-run aponta p/ /home/etc/fonts/fonts.conf.
    ("etc/fonts/fonts.conf", "/etc/fonts/fonts.conf"),
    ("usr/share/fonts/truetype/DejaVuSans.ttf",
     "/usr/share/fonts/truetype/DejaVuSans.ttf"),
    ("usr/share/fonts/truetype/DejaVuSans-Bold.ttf",
     "/usr/share/fonts/truetype/DejaVuSans-Bold.ttf"),
]


def read_log():
    try:
        return open(LOG, errors="replace").read()
    except FileNotFoundError:
        return ""


def mkdisk_surf():
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "1G", DISK], check=True)
    subprocess.run(["mke2fs", "-t", "ext2", "-F", "-q", DISK], check=True)
    print("disco criado:", DISK, "1G", flush=True)

    def debugfs(cmd):
        r = subprocess.run(["debugfs", "-w", "-R", cmd, DISK],
                           capture_output=True, text=True)
        if r.returncode != 0:
            print("debugfs falhou:", cmd, r.stdout, r.stderr, flush=True)
            raise SystemExit(1)

    debugfs("mkdir /webkit2gtk-4.1")
    debugfs("mkdir /bin")
    debugfs("mkdir /etc")
    debugfs("mkdir /etc/fonts")
    debugfs("mkdir /usr")
    debugfs("mkdir /usr/share")
    debugfs("mkdir /usr/share/fonts")
    debugfs("mkdir /usr/share/fonts/truetype")
    for host, guest in FILES:
        src = os.path.join(STRIPPED, host)
        print("debugfs write %s -> %s (%d MB)" % (host, guest, os.path.getsize(src) // 1048576), flush=True)
        debugfs("write %s %s" % (src, guest))
    out = subprocess.run(["debugfs", "-R", "ls -l /", DISK],
                         capture_output=True, text=True).stdout
    print("debugfs ls /:\n" + out, flush=True)
    print("disco populado OK", flush=True)


def boot_surf():
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    subprocess.run(["pkill", "-f", "Xvfb :99"], stderr=subprocess.DEVNULL)
    time.sleep(1)
    xvfb = subprocess.Popen(["Xvfb", ":99", "-screen", "0", "1280x800x24"],
                            stdout=open("/tmp/xvfb-surf.log", "w"),
                            stderr=subprocess.STDOUT)
    time.sleep(2)
    env = dict(os.environ, DISPLAY=":99")
    # RAM: Surf (161 MB) + WebKitWebProcess (224 MB) +
    # WebKitNetworkProcess (231 MB) = 616 MB de imagens — jamais
    # cabem em -m 512/1024. Default 2048.
    mem_mb = os.environ.get("ORRA_MEM_MB", "2048")
    cmd = [
        "qemu-system-x86_64", "-m", mem_mb,
        "-display", "gtk,gl=on", "-device", "virtio-gpu-gl-pci",
        "-drive", "file=" + DISK + ",if=virtio,format=raw",
        "-device", "qemu-xhci,id=xhci",
        "-device", "usb-kbd,bus=xhci.0,id=usbkbd",
        "-device", "usb-mouse,bus=xhci.0,id=usbmouse",
        "-netdev", "user,id=net0",
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-wk-surf.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL,
                         stderr=qemu_err, cwd=ROOT)
    time.sleep(2)
    print("QEMU vivo:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(),
              open("/tmp/qemu-wk-surf.err").read(), flush=True)
        xvfb.terminate()
        return None, None, None
    q = B.QMP()
    q.cmd({"execute": "qmp_capabilities"})
    if not B.login_greeter(q, user="root", password="orra"):
        print("SURF: FAIL (login no greeter falhou)", flush=True)
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        return None, None, None
    B.wait_desktop_ready(q, seconds=300)
    return p, q, xvfb


def fb_shot(q, name):
    """Screenshot de verdade: pmemsave do SCANOUT_PIXELS (o QMP
    screendump captura o console VGA, nao o desktop — o X desenha
    no scanout do virtio-gpu). Decodifica BGRX 640x400 e salva
    640x400 + 2x (1280x800, NEAREST) em OUTDIR."""
    from PIL import Image
    fb = B.nm_addrs()["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    raw_path = os.path.join(OUTDIR, name + ".bin")
    q.cmd({"execute": "pmemsave",
           "arguments": {"val": fb, "size": 640 * 400 * 4,
                         "filename": raw_path}})
    raw = open(raw_path, "rb").read()
    im = Image.new("RGB", (640, 400))
    px = im.load()
    for y in range(400):
        for x in range(640):
            o = (y * 640 + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    small = os.path.join(OUTDIR, name + ".png")
    im.save(small)
    big = os.path.join(OUTDIR, name + "-1280.png")
    im.resize((1280, 800), Image.NEAREST).save(big)
    print("fb salvo:", big, os.path.getsize(big), flush=True)
    return big


def pointer_pos():
    """Ultima posicao do ponteiro logada pelo xfocus (coords 1280x800)."""
    import re
    m = re.findall(r"ponteiro em \((\d+),(\d+)\)", read_log())
    if m:
        return int(m[-1][0]), int(m[-1][1])
    return 640, 400


def click(q, x, y):
    """Move o ponteiro (relativo, a partir da posicao logada) e clica.
    O fvwm tem MouseFocusClickRaises: clicar numa parte visivel da
    janela do Surf a traz p/ frente."""
    cx, cy = pointer_pos()
    print("ponteiro em (%d,%d) -> clique em (%d,%d)" % (cx, cy, x, y), flush=True)
    dx, dy = x - cx, y - cy
    step = 100
    while dx != 0 or dy != 0:
        sx = max(-step, min(step, dx))
        sy = max(-step, min(step, dy))
        q.cmd({"execute": "input-send-event",
               "arguments": {"events": [{"type": "rel", "data": {"axis": "x", "value": sx}},
                                        {"type": "rel", "data": {"axis": "y", "value": sy}}]}})
        dx -= sx
        dy -= sy
        time.sleep(0.2)
    time.sleep(1)
    for btn in (True, False):
        q.cmd({"execute": "input-send-event",
               "arguments": {"events": [{"type": "btn", "data": {"button": "left", "down": btn}}]}})
        time.sleep(0.5)


def main():
    os.makedirs(OUTDIR, exist_ok=True)
    B.QMP_SOCK = QMP_SOCK
    B.set_serial_log(LOG)
    mkdisk_surf()
    p, q, xvfb = boot_surf()
    if p is None:
        print("SURF: FAIL (desktop nao subiu)", flush=True)
        return 1
    # O comando digitado e curto de proposito (`surf`, 5 teclas) e
    # vai pelo type_cmd do dbg-init.py (mapa completo de qcodes,
    # ritmo adaptativo ao RTT do QMP e retry — o type manual da 1a
    # leva se embaralhava sob TCG carregado e a tecla 'h' ficava
    # grudada em auto-repeat). O comando vem de ORRA_SURF_CMD
    # (padrao `surf`; `surf -v` testa o loader+binario sem GUI).
    # O wrapper /home/bin/surf ja poe o WEBKIT_EXEC_PATH e a
    # homepage vem do /etc/surf.conf (http://info.cern.ch, o alvo).
    cmd = os.environ.get("ORRA_SURF_CMD", "surf")
    print("digitando:", cmd, flush=True)
    B.type_cmd(q, cmd + "\n")
    time.sleep(5)
    fb_shot(q, "surf-typed")
    wait1 = int(os.environ.get("ORRA_SURF_WAIT1", "60"))
    wait2 = int(os.environ.get("ORRA_SURF_WAIT2", "180"))
    print("aguardando o Surf subir (%d s) + shot inicial..." % wait1, flush=True)
    time.sleep(wait1)
    fb_shot(q, "surf-early")
    print("trazendo a janela do Surf p/ frente (clique)...", flush=True)
    click(q, CLICK[0], CLICK[1])
    time.sleep(5)
    print("aguardando a pagina carregar (%d s)..." % wait2, flush=True)
    time.sleep(wait2)
    shot = fb_shot(q, "surf-info-cern-ch")
    q.cmd({"execute": "screendump",
           "arguments": {"filename": os.path.join(OUTDIR, "surf-screen.png")}})
    time.sleep(2)
    print("--- serial (ultimas 20 linhas) ---", flush=True)
    print("\n".join(read_log().splitlines()[-20:]), flush=True)
    try:
        q.cmd({"execute": "quit"})
    except Exception as e:
        print("QMP quit falhou:", e, flush=True)
    p.wait()
    xvfb.terminate()
    home_copy = os.path.expanduser("~/surf-info-cern-ch.png")
    if os.path.exists(shot):
        shutil.copy2(shot, home_copy)
        print("copia em:", home_copy, flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
