#!/usr/bin/env python3
# SUITE: core
"""Fase 3 item 11 do roadmap: driver virtio-blk + camada de bloco.

Cria um disco de teste de 16 MiB, boota com virtio-gpu-gl-pci +
`-drive file=build/test-disk.img,if=virtio,format=raw`, espera o
desktop e roda no st (ash):
  1) blktest — padrao por setor em 4 regioes, pread/pwrite, erros
     (EOF, EINVAL, ENOSPC). Saida no fb (conferida pelo agente).
  2) addrtest — regressao do isolamento (TESTE1/TESTE2 PASS).
  3) echo hi — regressao da digitacao no st.

Depois do QEMU sair, confere a imagem do disco NO HOST: os setores
escritos pelo blktest tem que conter o padrao LCG (seed = setor).
O serial tem que ter "[BLK] init OK!" e 0 EXC.
Uso: python3 tests/dbg-blk.py [--seconds N]
"""
import json, os, re, socket, subprocess, sys, time

os.chdir(os.environ.get("OVSB_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
QMP_SOCK = "/tmp/qmp-blk.sock"
LOG = "build/serial-blk.log"
DISK = "build/test-disk.img"
OUT = "build/blk"
W, H = 1280, 800
MASK64 = (1 << 64) - 1

def sector_pattern(s):
    """Mesmo LCG do userland/blktest.c: seed = (s+1)*2654435761."""
    x = ((s + 1) * 2654435761) & MASK64
    out = bytearray()
    for _ in range(512):
        x = (x * 1103515245 + 12345) & MASK64
        out.append((x >> 16) & 0xFF)
    return bytes(out)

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

    def quit(self):
        """Manda o QEMU sair; se o QMP ja morreu (o QEMU saiu sozinho),
        nao e erro — o chamador ja esta no caminho de falha."""
        try:
            self.cmd({"execute": "quit"})
        except (BrokenPipeError, OSError):
            pass

def read_log():
    try:
        return open(LOG, "rb").read().decode("utf-8", "replace")
    except FileNotFoundError:
        return ""

def wait_for(marker, timeout, poll=1.0):
    t0 = time.time()
    while time.time() - t0 < timeout:
        if marker in read_log():
            return True
        time.sleep(poll)
    return False

def type_cmd(q, text):
    keymap = {c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789"}
    keymap["-"] = "minus"
    keymap["/"] = "slash"
    keymap[" "] = "spc"
    for ch in text:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        elif ch in keymap:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": keymap[ch]}]}})
        time.sleep(0.08)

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

def verify_disk_host():
    """Confere no host os setores que o blktest escreveu."""
    data = open(DISK, "rb").read()
    nsec = len(data) // 512
    regions = [(0, 8), (100, 1), (1000, 8), (nsec - 8, 8), (500, 1)]
    ok = True
    for first, n in regions:
        for i in range(n):
            s = first + i
            got = data[s * 512:(s + 1) * 512]
            want = sector_pattern(s)
            if got != want:
                print("HOST: setor %d DIVERGE" % s, flush=True)
                ok = False
    # Setores nunca escritos tem que continuar zerados.
    for s in (50, 2000, nsec // 2):
        if data[s * 512:(s + 1) * 512] != bytes(512):
            print("HOST: setor %d nao-escrito foi alterado!" % s, flush=True)
            ok = False
    print("HOST disk verify:", "PASS" if ok else "FAIL", flush=True)
    return ok

def login_greeter(q, user="root", password="orra", seconds=60):
    """Item 23: espera o greeter (tela de login) e faz o login.
    O widget Login comeca no campo de nome: digita o
    usuario + Enter (vai p/ o campo de senha) e a senha + Enter. `count` = quantas vezes o
    marcador do greeter tem que aparecer no log. Devolve True se
    'XDM: login ok usuario=<user>'
    apareceu. Se falhar, o chamador segue e o wait do 'desktop
    iniciado' expira sozinho."""
    ok = wait_for("XDM: greeter no ar", seconds)
    print("greeter no ar:", ok, flush=True)
    if not ok:
        return False
    for attempt in range(2):
        time.sleep(1)
        type_cmd(q, user + "\n")
        time.sleep(0.5)
        type_cmd(q, password + "\n")
        if wait_for("XDM: login ok usuario=" + user, 90):
            print("login greeter " + user + ": OK", flush=True)
            return True
        print("login greeter %s tentativa %d falhou" % (user, attempt + 1), flush=True)
    return False


def main():
    seconds = 180
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    # Disco de teste zerado (16 MiB).
    subprocess.run(["qemu-img", "create", "-f", "raw", DISK, "16M"],
                   check=True, capture_output=True)
    print("disco criado:", DISK, os.path.getsize(DISK), "bytes", flush=True)
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    subprocess.run(["pkill", "-f", "Xvfb :98"], stderr=subprocess.DEVNULL)
    time.sleep(1)
    xvfb = subprocess.Popen(["Xvfb", ":98", "-screen", "0", "1280x800x24"],
                            stdout=open("/tmp/xvfb.log", "w"), stderr=subprocess.STDOUT)
    time.sleep(2)
    env = dict(os.environ, DISPLAY=":98")
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-display", "gtk,gl=on", "-device", "virtio-gpu-gl-pci",
        "-drive", "file=" + DISK + ",if=virtio,format=raw",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Item 23: greeter antes do desktop — auto-login como root.
    # Se o login falhar, o wait do "desktop iniciado" expira.
    login_greeter(q)
    ok = wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.quit()
        p.wait()
        xvfb.terminate()
        print("BLK: FAIL (desktop nao subiu)", flush=True)
        return
    time.sleep(20)  # deixa o desktop assentar
    log = read_log()
    print("[BLK] init OK no serial:", "[BLK] init OK!" in log, flush=True)
    print("[BLK] capacidade no serial:",
          re.findall(r"\[BLK\] capacity=(\d+) setores", log), flush=True)

    # 1) blktest (saida no fb — conferida pelo agente no PNG).
    type_cmd(q, "blktest\n")
    time.sleep(30)
    dump_fb(q, fb, "-blktest")

    # 2) addrtest (regressao do isolamento).
    type_cmd(q, "addrtest\n")
    time.sleep(25)
    dump_fb(q, fb, "-addr")

    # 3) echo hi (regressao da digitacao).
    type_cmd(q, "echo hi\n")
    time.sleep(10)
    dump_fb(q, fb, "-echo")

    q.quit()
    p.wait()
    xvfb.terminate()
    log = read_log()
    print("EXC count:", log.count("EXC vec"), "(0 esperado)", flush=True)
    print("SEGFAULT count:", log.count("SEGFAULT"), "(1 esperado: TESTE2 do addrtest)", flush=True)
    print("[BLK] erros no serial:",
          [l for l in log.splitlines() if "[BLK]" in l and ("FAIL" in l or "timeout" in l or "IOERR" in l or "UNSUPP" in l)],
          flush=True)
    host_ok = verify_disk_host()
    print("RESULTADO(host):", "PASS" if host_ok else "FAIL", flush=True)

if __name__ == "__main__":
    main()
