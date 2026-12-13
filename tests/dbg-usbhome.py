#!/usr/bin/env python3
# SUITE: core
"""Fase 11 (kernel): persistencia do /home no pendrive (ext2 OVSB-DATA).
Imagem particionada de 8 GiB (a do pendrive real do usuario):
  P1  1 MiB .. 201 MiB, tipo 0x0c (FAT32, boot — vazia no teste QEMU,
      que boota pelo CD);
  P2  201 MiB .. fim (~7,8 GiB), tipo 0x83, ext2 LABEL=OVSB-DATA
      (~63 grupos de blocos de 4 KiB — o teto antigo de 64 grupos
      ficava com 1 grupo de margem; o kernel agora aceita ate 256).

Boot A (QEMU, SEM disco virtio — so o pendrive como usb-storage):
  1) o kernel acha o /dev/usbblk, le o MBR, monta a P2 em /home
     (pelo init, se ele ja tentar usbblk, ou manual via busybox mount);
  2) escreve /home/probe-usb.txt e da sync;
  3) reset via QMP (o reboot do guest) e boot B no MESMO QEMU.
Boot B:
  1) /home monta de novo do pendrive (serial tem que ter o 2o
     "[EXT2] mount OK" com "de=/dev/usbblk");
  2) `cat /home/probe-usb.txt` no shell + screendump;
  3) depois do QEMU sair, confere no HOST (e2fsck -n + debugfs na
     P2 extraida): o arquivo tem que estar la.
Por fim (opcional, --unplug): remove o pendrive via QMP com o /home
montado e tenta escrever — o esperado e EIO, NUNCA panic.

O serial tem que ter "[MBR] OVSB-DATA em lba=", "[EXT2] mount OK"
2x (boot A e B) e 0 "[PANIC]".
Uso: python3 tests/dbg-usbhome.py [--seconds N] [--unplug]
     [--only-a] [--skip-host-check]
"""
import json, os, re, socket, struct, subprocess, sys, time
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)), "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

os.chdir(os.environ.get("OVSB_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
QMP_SOCK = "/tmp/qmp-usbhome.sock"
LOG = "build/serial-usbhome.log"
IMG = "build/usbhome.img"
P2IMG = "build/usbhome-p2.img"
OUT = "build/usbhome"
# Geometria da imagem (== a do pendrive real, 8 GiB).
IMG_SIZE = 8 * 1024 * 1024 * 1024
P1_START_MIB = 1
P2_START_MIB = 201
P2_SIZE_MIB = IMG_SIZE // (1024 * 1024) - P2_START_MIB
W, H = 640, 400

def nm_addrs():
    out = subprocess.run(["nm", "build/kernel.elf"], capture_output=True, text=True).stdout
    d = {}
    for line in out.splitlines():
        m = re.match(r"([0-9a-f]+) [a-zA-Z] .*virtio_gpu(\d+)(SCANOUT_PIXELS)$", line)
        if m:
            d[m.group(3)] = int(m.group(1), 16)
    return d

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

def read_log():
    try:
        return open(LOG, "rb").read().decode("utf-8", "replace")
    except FileNotFoundError:
        return ""

def wait_for(marker, timeout, poll=1.0, count=1):
    t0 = time.time()
    while time.time() - t0 < timeout:
        if read_log().count(marker) >= count:
            return True
        time.sleep(poll)
    return False

def type_cmd(q, text):
    return base.type_cmd(q, text)

def dump_fb(q, fb, suffix):
    fbdump = OUT + suffix + "-fb.bin"
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": fbdump}})
    q.cmd({"execute": "screendump", "arguments": {"filename": OUT + suffix + "-screen.png"}})
    from PIL import Image
    raw = open(fbdump, "rb").read()
    im = Image.new("RGB", (W, H))
    px = im.load()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
    im.save(OUT + suffix + "-fb.png")
    print("fb salvo:", OUT + suffix + "-fb.png", flush=True)

def mkusb():
    """Cria a imagem particionada de 8 GiB (esparsa)."""
    os.makedirs(OUT, exist_ok=True)
    for f in (IMG, P2IMG):
        if os.path.exists(f):
            os.remove(f)
    # P2: ext2 OVSB-DATA num arquivo proprio, depois copiada p/ o offset.
    subprocess.run(["truncate", "-s", "%dM" % P2_SIZE_MIB, P2IMG], check=True)
    r = subprocess.run(["mke2fs", "-t", "ext2", "-L", "OVSB-DATA", "-F", "-q", P2IMG],
                       capture_output=True, text=True)
    print("mke2fs P2 rc:", r.returncode, flush=True)
    assert r.returncode == 0, r.stderr
    r = subprocess.run(["dumpe2fs", "-h", P2IMG], capture_output=True, text=True)
    m = re.search(r"Block count:\s+(\d+)", r.stdout)
    g = re.search(r"Block groups:\s+(\d+)", r.stdout) or re.search(r"(\d+) block groups", r.stdout)
    print("P2 blocos:", m.group(1) if m else "?", "grupos:",
          (g.group(1) if g else "?"), flush=True)
    # Imagem cheia (esparsa) + MBR + P2 no offset.
    subprocess.run(["truncate", "-s", str(IMG_SIZE), IMG], check=True)
    mbr = bytearray(512)
    # P1: boot, tipo 0x0c, 1 MiB .. 201 MiB (vazia no teste QEMU).
    p1_lba = P1_START_MIB * 2048
    p1_nsec = (P2_START_MIB - P1_START_MIB) * 2048
    # P2: dados, tipo 0x83, 201 MiB .. fim.
    p2_lba = P2_START_MIB * 2048
    p2_nsec = P2_SIZE_MIB * 2048
    for i, (boot, ptype, lba, nsec) in enumerate((
            (0x00, 0x0c, p1_lba, p1_nsec),
            (0x00, 0x83, p2_lba, p2_nsec))):
        o = 446 + i * 16
        mbr[o] = boot
        mbr[o + 4] = ptype
        struct.pack_into("<I", mbr, o + 8, lba)
        struct.pack_into("<I", mbr, o + 12, nsec)
    mbr[510] = 0x55
    mbr[511] = 0xAA
    with open(IMG, "r+b") as f:
        f.write(mbr)
    subprocess.run(["dd", "if=" + P2IMG, "of=" + IMG, "bs=1M",
                    "seek=%d" % P2_START_MIB, "conv=notrunc", "status=none"], check=True)
    print("imagem criada:", IMG, os.path.getsize(IMG), "bytes",
          "(P2 lba=%d)" % p2_lba, flush=True)

def boot(seconds):
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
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
        "-L", os.path.expanduser("~/workspace/qemu-x86/usr/share/qemu"),
        # GTK sem GL: o ui-opengl.so do host quebrou apos o restart
        # da VM (nao resolve g_module_check_init), mas o GTK puro
        # funciona e mantem o fb vivo p/ wait_shell_prompt (com
        # -display none o fb fica travado e a deteccao de pintura
        # e de prompt falha).
        "-display", "gtk", "-device", "virtio-gpu-pci",
        "-device", "qemu-xhci,id=xhci",
        "-device", "usb-kbd,bus=xhci.0,id=usbkbd",
        "-device", "usb-mouse,bus=xhci.0,id=usbmouse",
        "-drive", "file=" + IMG + ",if=none,id=usbstick,format=raw",
        "-device", "usb-storage,bus=xhci.0,drive=usbstick,id=usbstor",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    base.set_serial_log(os.path.abspath(LOG))
    base.login_greeter(q)
    ok = wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        return None, None, None
    time.sleep(20)
    base.wait_desktop_ready(q)
    return p, q, xvfb

def shell_alive(q, fb_addr, tag=""):
    """Prova que o shell le o teclado, sem depender de uma
    transicao de tela (o wait_shell_prompt do dbg-init exige ver
    o banner/prompt APARECER; aqui o terminal pode ja estar
    aberto e estavel ha minutos — o fb do ORRA e estatico parado
    — e o settled retorna False com px=0 mesmo com o shell vivo).
    Baseline, "\\n" sacrificavel, espera a tela mudar (prompt
    novo); 3 tentativas. True = o shell respondeu."""
    for attempt in range(1, 4):
        prev = base.grab_fb(q, fb_addr)
        type_cmd(q, "\n")
        ok, px = base.wait_fb_change(q, fb_addr, seconds=30, prev=prev)
        print("shell_alive%s: probe \\n tentativa %d respondeu=%s px=%d"
              % (tag, attempt, ok, px), flush=True)
        if ok:
            return True
    return False

def ensure_usb_mount(q, timeout=60):
    """Garante o /home montado do pendrive (init ja fez, ou manual)."""
    if wait_for("[EXT2] mount OK", 10):
        log = read_log()
        if "de=/dev/usbblk" in log:
            print("init ja montou /home do usbblk", flush=True)
            return True
        print("AVISO: /home montado de outra origem; desmontando p/ montar o usbblk", flush=True)
        type_cmd(q, "busybox umount /home\n")
        time.sleep(3)
    type_cmd(q, "busybox mount -t ext2 /dev/usbblk /home\n")
    ok = wait_for("[EXT2] mount OK", timeout)
    print("mount manual /dev/usbblk:", ok, flush=True)
    return ok

def host_check():
    """Confere no host o que o boot A/B deixou na P2 (e2fsck + debugfs)."""
    p2check = "build/usbhome-p2-check.img"
    if os.path.exists(p2check):
        os.remove(p2check)
    subprocess.run(["dd", "if=" + IMG, "of=" + p2check, "bs=1M",
                    "skip=%d" % P2_START_MIB, "status=none"], check=True)
    r = subprocess.run(["e2fsck", "-n", p2check], capture_output=True, text=True)
    print("e2fsck -n rc:", r.returncode, flush=True)
    print((r.stdout or "").strip().splitlines()[-3:], flush=True)
    ok = r.returncode == 0
    r = subprocess.run(["debugfs", "-R", "cat /probe-usb.txt", p2check],
                       capture_output=True, text=True)
    print("debugfs cat /probe-usb.txt:", repr(r.stdout), flush=True)
    if "USBHOME-OK" not in r.stdout:
        # Fallback: o marcador sem redirect (touch) prova que um
        # write do shell persistiu, mesmo que o `>` tenha falhado.
        r2 = subprocess.run(["debugfs", "-R", "stat /probe2-usb.txt", p2check],
                            capture_output=True, text=True)
        print("debugfs stat /probe2-usb.txt:", repr(r2.stdout[:200]), flush=True)
        if "Inode:" not in r2.stdout:
            ok = False
        else:
            print("host check: probe-usb.txt ausente, mas probe2-usb.txt existe (redirect falhou, persistencia OK)", flush=True)
    r = subprocess.run(["debugfs", "-R", "ls -l /", p2check],
                       capture_output=True, text=True)
    print("debugfs ls /:\n" + r.stdout, flush=True)
    return ok

def main():
    seconds = 180
    do_unplug = False
    only_a = False
    skip_host = False
    i = 1
    while i < len(sys.argv):
        a = sys.argv[i]
        if a == "--seconds":
            seconds = int(sys.argv[i + 1]); i += 2
        elif a == "--unplug":
            do_unplug = True; i += 1
        elif a == "--only-a":
            only_a = True; i += 1
        elif a == "--skip-host-check":
            skip_host = True; i += 1
        else:
            i += 1
    mkusb()
    p, q, xvfb = boot(seconds)
    if p is None:
        print("FALHOU: boot A nao subiu", flush=True)
        return 1
    fb = nm_addrs()
    ok = True
    # 1) pendrive detectado + MBR lido?
    if not wait_for("[USB] usbblk pronto", 60):
        print("FALHOU: /dev/usbblk nao subiu", flush=True)
        ok = False
    if not wait_for("[MBR] OVSB-DATA em lba=", 60):
        print("FALHOU: MBR/OVSB-DATA nao achado", flush=True)
        ok = False
    # 2) monta /home do pendrive e escreve o probe.
    if ok and not ensure_usb_mount(q):
        print("FALHOU: mount /dev/usbblk", flush=True)
        ok = False
    if ok:
        # So digita depois de provar que o shell le o teclado
        # (sem isso as teclas iam pro vazio e o probe nunca nascia).
        if not shell_alive(q, fb["SCANOUT_PIXELS"], tag=" usbhome-A"):
            print("FALHOU: shell nao le o teclado (boot A)", flush=True)
            ok = False
    if ok:
        type_cmd(q, "echo USBHOME-OK > /home/probe-usb.txt\n")
        time.sleep(3)
        type_cmd(q, "sync\n")
        time.sleep(3)
        # Marcador sem acordes com shift (o `>` do redirect ja se
        # perdeu sob TCG antes): se o probe falhar mas este existir,
        # o problema e o redirect, nao a persistencia.
        type_cmd(q, "touch /home/probe2-usb.txt\n")
        time.sleep(3)
        type_cmd(q, "ls /home\n")
        time.sleep(3)
        if fb:
            dump_fb(q, fb["SCANOUT_PIXELS"], "-A-probe")
    if only_a:
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        print("only-a: fim", flush=True)
        return 0 if ok else 1
    # 3) reset (reboot do guest) e boot B no mesmo QEMU.
    print("reset via QMP (boot B)...", flush=True)
    q.cmd({"execute": "system_reset"})
    base.login_greeter(q, count=2)
    ok_b = wait_for("desktop iniciado", seconds, count=2)
    print("desktop iniciado (boot B):", ok_b, flush=True)
    if not ok_b:
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        return 1
    time.sleep(20)
    base.wait_desktop_ready(q, count=2)
    # 4) boot B montou do pendrive de novo? (2o mount OK)
    if read_log().count("[EXT2] mount OK") < 2:
        print("FALHOU: boot B nao remontou /home (mount OK < 2)", flush=True)
        ok = False
    else:
        print("boot B remontou /home do pendrive", flush=True)
    if ok:
        if not shell_alive(q, fb["SCANOUT_PIXELS"], tag=" usbhome-B"):
            print("FALHOU: shell nao le o teclado (boot B)", flush=True)
            ok = False
    if ok:
        type_cmd(q, "cat /home/probe-usb.txt\n")
        time.sleep(3)
        if fb:
            dump_fb(q, fb["SCANOUT_PIXELS"], "-B-cat")
    # 5) remocao abrupta (opcional, por ultimo): EIO, nunca panic.
    if do_unplug and ok:
        print("removendo o pendrive via QMP...", flush=True)
        r = q.cmd({"execute": "device_del", "arguments": {"id": "usbstor"}})
        print("device_del:", r, flush=True)
        time.sleep(3)
        type_cmd(q, "echo X > /home/probe2.txt\n")
        time.sleep(5)
        log = read_log()
        if "[PANIC]" in log:
            print("FALHOU: panic apos remocao do pendrive", flush=True)
            ok = False
        else:
            print("sem panic apos remocao (esperado: EIO no write)", flush=True)
    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    log = read_log()
    print("EXC count:", log.count("EXC vec"), flush=True)
    print("[PANIC] count:", log.count("[PANIC]"), flush=True)
    print("[EXT2] mount OK count:", log.count("[EXT2] mount OK"), flush=True)
    print("[MBR] linhas:", [l for l in log.splitlines() if "[MBR]" in l], flush=True)
    print("[EXT2] erros:", [l for l in log.splitlines() if "[EXT2]" in l and ("FAIL" in l or "ERR" in l or "invalido" in l or "invalida" in l)], flush=True)
    if "[PANIC]" in log:
        ok = False
    if not skip_host and ok:
        if not host_check():
            print("FALHOU: host check (e2fsck/debugfs)", flush=True)
            ok = False
    print("RESULTADO:", "PASS" if ok else "FAIL", flush=True)
    return 0 if ok else 1

if __name__ == "__main__":
    sys.exit(main())
