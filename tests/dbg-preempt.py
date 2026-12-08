#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: desktop iniciado: True
# SUITE-NOTE: a prova do hog esta nos PNGs do fb, nao no serial
"""Escalonador preemptivo (Fase 1 item 3 do roadmap): boota o desktop
(autostart), roda o hog em background no st e prova que o desktop
continua responsivo com um processo girando em loop apertado.

Fases do teste (modo padrao, virtio 2D):
  1. `/bin/hog < /hello.txt &` (loop puro em Ring 3, zero syscalls)
     — espera 15 s e despeja o fb: as linhas "HOG <n>" tem de
     aparecer (o hog esta recebendo CPU) e o desktop tem de
     continuar vivo. O redirect `< /hello.txt` e obrigatorio: o ash
     sem job control abre /dev/null p/ o stdin do job em background
     e o open falha com EROFS (o /dev/null existe no VFS — ver
     syscalls.rs open_node — mas o ash recebe EROFS; causa raiz
     ainda nao isolada, pendencia p/ o item 9/13, nao p/ o item 3).
  2. 4 sondas de mouse (mouse_move relativo + dump): o cursor tem de
     estar em posicoes diferentes em cada dump — sem preempcao o X
     nunca roda e o cursor fica congelado.
  3. `echo resp-ok` no st: o eco tem de aparecer no fb.
  4. `/bin/hog sys < /hello.txt &` (loop de getpid — testa o
     reescalonamento no retorno da syscall) + sonda de mouse +
     `echo resp-sys`.
  5. (modo --gl) `/bin/egl-test` no st: revalida a digitacao de
     "/bin/egl-test" via QMP (pendencia do item 2: o "/" saia
     manglado) e o triangulo virgl sob carga.

Sem preempcao (linha de base), o esperado e o desktop CONGELADO:
nenhuma linha HOG nova aparece (o st morre de fome), o cursor nao
move e o eco nao chega.

NOTA: o type_str so aceita minusculas (qcodes do QMP sao em
minusculo; maiuscula precisa de Shift+letra e o QMP rejeita o
qcode "R" — por isso os marcadores sao "resp-ok"/"resp-sys",
minusculos).

Uso: python3 tests/dbg-preempt.py [--seconds N] [--gl]
"""
import json, os, re, socket, subprocess, sys, time
from collections import Counter
from PIL import Image

os.chdir(os.environ.get("OVSB_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
QMP_SOCK = "/tmp/qmp-preempt.sock"
LOG = "build/serial-preempt.log"
OUT = "build/preempt"
W, H = 1280, 800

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

def dump_fb(q, fb, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb, "size": W * H * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
    im = Image.new("RGB", (W, H))
    px = im.load()
    c = Counter()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            b, g, r = raw[o], raw[o + 1], raw[o + 2]
            px[x, y] = (r, g, b)
            c[(r, g, b)] += 1
    im.save(path + ".png")
    q.cmd({"execute": "screendump", "arguments": {"filename": path + "-screen.png"}})
    return c

def type_str(q, s):
    for ch in s:
        if ch == "\n":
            keys = [{"type": "qcode", "data": "ret"}]
        elif ch == " ":
            keys = [{"type": "qcode", "data": "spc"}]
        elif ch == "/":
            keys = [{"type": "qcode", "data": "slash"}]
        elif ch == "-":
            keys = [{"type": "qcode", "data": "minus"}]
        elif ch == "&":
            # "&" = Shift+7 (US e ABNT).
            keys = [{"type": "qcode", "data": "shift"}, {"type": "qcode", "data": "7"}]
        elif ch == "<":
            # "<" = a tecla "less" (qcode "less") SEM Shift: no layout
            # US, a tecla <LSGT> (entre o Shift esquerdo e o Z)
            # produz "<" sem Shift e ">" com Shift. (Com Shift+less
            # o ash recebia ">" e tentava criar /hello.txt — EROFS.)
            # Usado no redirect de stdin do hog: o ash sem job
            # control abre /dev/null p/ o stdin do job em background,
            # e o open falhava antes do fix dos fds (ver fd_alloc).
            keys = [{"type": "qcode", "data": "less"}]
        elif ch == ";":
            keys = [{"type": "qcode", "data": "semicolon"}]
        elif ch == ">":
            # ">" = Shift+. (qcode "dot").
            keys = [{"type": "qcode", "data": "shift"}, {"type": "qcode", "data": "dot"}]
        elif ch == ".":
            keys = [{"type": "qcode", "data": "dot"}]
        elif ch == "_":
            keys = [{"type": "qcode", "data": "shift"}, {"type": "qcode", "data": "minus"}]
        else:
            keys = [{"type": "qcode", "data": ch}]
        q.cmd({"execute": "send-key", "arguments": {"keys": keys}})
        time.sleep(0.08)

def mouse_move(q, dx, dy):
    q.cmd({"execute": "human-monitor-command",
           "arguments": {"command-line": "mouse_move %d %d" % (dx, dy)}})

def wait_log(needle, timeout):
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            if needle in open(LOG, "rb").read():
                return True
        except FileNotFoundError:
            pass
        time.sleep(1.0)
    return False

def main():
    seconds = 240
    gl = False
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--gl":
            gl = True
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb))
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    xvfb = None
    env = dict(os.environ)
    if gl:
        subprocess.run(["pkill", "-f", "Xvfb :98"], stderr=subprocess.DEVNULL)
        time.sleep(1)
        xvfb = subprocess.Popen(["Xvfb", ":98", "-screen", "0", "1280x800x24"],
                                stdout=open("/tmp/xvfb.log", "w"), stderr=subprocess.STDOUT)
        time.sleep(2)
        env["DISPLAY"] = ":98"
        cmd = ["qemu-system-x86_64", "-m", "1024",
               "-display", "gtk,gl=on", "-device", "virtio-gpu-gl-pci",
               "-serial", "file:" + LOG,
               "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
               "-qmp", "unix:" + QMP_SOCK + ",server,nowait"]
    else:
        cmd = ["qemu-system-x86_64", "-m", "1024", "-vga", "virtio",
               "-display", "none", "-serial", "file:" + LOG,
               "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
               "-qmp", "unix:" + QMP_SOCK + ",server,nowait"]
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    ok = wait_log(b"desktop iniciado", seconds)
    print("desktop iniciado:", ok)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        return
    time.sleep(5)
    # Clica na janela do st (o xfocus ja pos o ponteiro dentro dela).
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.2)
    q.cmd({"execute": "human-monitor-command", "arguments": {"command-line": "mouse_button 0"}})
    time.sleep(1)
    # Fase 0: sonda do /dev/null (o ash falha ao abrir /dev/null p/
    # jobs em background — ver a nota no docstring). `cat /dev/null`
    # deve sair silencioso (exit 0) se o open funcionar.
    print("== fase 0: cat /dev/null")
    type_str(q, "cat /dev/null; echo cat-done\n")
    time.sleep(3)
    c = dump_fb(q, fb, OUT + "-0-null")
    print("fb0 cores:", c.most_common(3))
    # Sonda de escrita no /dev/null (O_WRONLY|O_CREAT|O_TRUNC): o
    # `cat` (leitura) funciona; falta saber se a escrita falha.
    print("== fase 0b: echo hi > /dev/null")
    type_str(q, "echo hi > /dev/null; echo wr-done\n")
    time.sleep(3)
    # Fase 1: hog puro em background.
    print("== fase 1: /bin/hog < /hello.txt &")
    type_str(q, "/bin/hog < /hello.txt &\n")
    time.sleep(15)
    c = dump_fb(q, fb, OUT + "-1-hog")
    print("fb1 cores:", c.most_common(3))
    # Fase 2: 4 sondas de mouse (relativo; o cursor tem de mudar).
    for i, (dx, dy) in enumerate([(400, 200), (-500, 100), (200, -300), (300, 250)]):
        mouse_move(q, dx, dy)
        time.sleep(3)
        c = dump_fb(q, fb, OUT + "-2-mouse%d" % (i + 1))
        print("fb mouse%d cores:" % (i + 1), c.most_common(3))
    # Fase 3: digita no st com o hog rodando.
    print("== fase 3: echo resp-ok")
    type_str(q, "echo resp-ok\n")
    time.sleep(3)
    c = dump_fb(q, fb, OUT + "-3-resp")
    print("fb3 cores:", c.most_common(3))
    # Fase 4: hog em modo sys (loop de getpid).
    print("== fase 4: /bin/hog sys < /hello.txt &")
    type_str(q, "/bin/hog sys < /hello.txt &\n")
    time.sleep(15)
    c = dump_fb(q, fb, OUT + "-4-hogsys")
    print("fb4 cores:", c.most_common(3))
    mouse_move(q, -200, -100)
    time.sleep(3)
    type_str(q, "echo resp-sys\n")
    time.sleep(3)
    c = dump_fb(q, fb, OUT + "-5-respsys")
    print("fb5 cores:", c.most_common(3))
    # Fase 5 (so --gl): egl-test no st (revalida a digitacao de "/").
    if gl:
        print("== fase 5 (--gl): /bin/egl-test")
        type_str(q, "/bin/egl-test\n")
        time.sleep(45)
        c = dump_fb(q, fb, OUT + "-6-egl")
        print("fb6 cores:", c.most_common(3))
    q.cmd({"execute": "quit"})
    p.wait()
    if xvfb is not None:
        xvfb.terminate()
    log = open(LOG, "rb").read().decode("utf-8", "replace")
    print("EXC count:", log.count("EXC vec"))
    print("SEGFAULT count:", log.count("SEGFAULT"))
    # (As linhas HOG vao p/ o pty do st, nao p/ o serial — a prova de
    # que o hog roda esta nos PNGs do fb, nao aqui.)
    print("--- serial (ultimas 10) ---")
    print("\n".join(log.splitlines()[-10:]))

if __name__ == "__main__":
    main()
