#!/usr/bin/env python3
# SUITE: core
"""Fase 3 item 12 do roadmap: ext2 gravavel + mount em /home.

Boot A (disco de 64 MiB formatado no host com mke2fs -t ext2):
  1) ext2test — teste completo: mount, mkdir/rename/link/truncate,
     getdents, chdir/dirfd, fsync/sync, umount/remount (saida no fb).
  2) addrtest — regressao do isolamento (TESTE1/TESTE2 PASS).
  3) echo hi — regressao da digitacao no st.
  Depois do QEMU sair, confere a imagem NO HOST: e2fsck -n + debugfs
  (conteudo dos arquivos escritos pelo ext2test).

Boot B (MESMA imagem, sem reformatar — prova de persistencia entre
reboots):
  1) ext2test verify — monta e confere o que o boot A deixou no disco.
  2) egl-test — revalidacao (o item 11 nao revalidou): triangulo virgl
     no fb (conferido pelo agente no PNG).

O serial tem que ter "[EXT2] mount OK" e "[EXT2] umount OK" e 0 EXC.
Uso: python3 tests/dbg-ext2.py [--seconds N] [--only-a|--only-b]
     [--skip-egl]
"""
import json, os, re, socket, subprocess, sys, time
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)), "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

os.chdir(os.environ.get("OVSB_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
QMP_SOCK = "/tmp/qmp-ext2.sock"
LOG = "build/serial-ext2.log"
DISK = "build/ext2-disk.img"
OUT = "build/ext2"
# O scanout real e 640x400 (stride 640): o dump 1280x800 "dobra" a
# tela (duas metades com linhas intercaladas). Confirmado nos fb.bin
# do tmpfs e do net — o 640x400 decodifica limpo.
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
    # Delega p/ a implementacao unica em tests/dbg-init.py (item 38):
    # a copia local nao tinha os acordes com shift (>, |, $, ...) e
    # digitava a 0,08 s/tecla sem retry — o redirect sumia e o QMP
    # rejeitava o qcode invalido em silencio. Ritmo adaptativo +
    # retry agora vivem num so lugar.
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

def mkdisk(use_mkfs=False):
    # truncate num arquivo EXISTENTE nao zera: so estende/corta. O
    # disco do --mkfs tem que ser zerado de verdade, senao o FS velho
    # (GDT do mke2fs no bloco 1) sobrevive e confunde o mount.
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "64M", DISK], check=True)
    if use_mkfs:
        # Disco zerado: o proprio mkfs.ext2 do ORRA vai formatar.
        print("disco zerado (sem mke2fs):", DISK, os.path.getsize(DISK), "bytes", flush=True)
        return
    r = subprocess.run(["mke2fs", "-t", "ext2", "-F", "-q", DISK],
                       capture_output=True, text=True)
    print("mke2fs rc:", r.returncode, (r.stderr or "").strip().splitlines()[-1:] , flush=True)
    assert r.returncode == 0
    print("disco criado:", DISK, os.path.getsize(DISK), "bytes", flush=True)

def login_greeter(q, user="root", password="orra", seconds=60, count=1):
    """Item 23: login pelo login_greeter compartilhado do
    tests/dbg-init.py (espera o greeter pintar + 3 tentativas +
    verify de 180 s). A versao antiga deste arquivo esperava o
    greeter so 60 s e digitava 1 s apos o marcador, sem esperar
    pintar — sob TCG o boot ate o greeter passa de 60 s e as
    teclas se perdiam (o login caia na 2a tentativa ou nem
    tentava)."""
    base.set_serial_log(os.path.abspath(LOG))
    return base.login_greeter(q, user=user, password=password, count=count)


def boot(fb, seconds):
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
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
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        return None, None, None
    time.sleep(20)  # deixa o desktop assentar
    # Item 23: espera a sessao ficar pronta p/ receber teclas (o
    # marcador XSESSION sai depois do xfocus) + " \n" sacrificavel
    # — sem isso o 1o comando se perdia e o ext2test nunca rodava
    # (o host verify nao achava /testdir e o disco so tinha os
    # arquivos do init).
    base.set_serial_log(os.path.abspath(LOG))
    base.wait_desktop_ready(q)
    return p, q, xvfb

def shutdown(p, q, xvfb, expect_exc=0):
    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    log = read_log()
    # EXC esperado: 1 no boot A (segfault DELIBERADO do addrtest TESTE2:
    # o filho dereferencia NULL; o kernel loga EXC vec=14 + SEGFAULT e
    # mata com 139). No boot B o addrtest nao roda: 0 esperado.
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
        r = subprocess.run(["debugfs", "-R", cmd, DISK],
                           capture_output=True, text=True)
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
    # big.bin: 64 KiB; PATCH em 8192.
    # (Apaga o dump velho: se o debugfs falhar, um /tmp/ext2-big.bin
    # de outra run nao pode fingir um PASS.)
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
        print("=== BOOT A: ext2test completo ===", flush=True)
        p, q, xvfb = boot(fb, seconds)
        if p is None:
            print("BOOT A: FAIL (desktop nao subiu)", flush=True)
            return
        if use_mkfs:
            # Formata o disco zerado com o mkfs.ext2 do proprio ORRA.
            # (A saida vai so p/ o st, nao p/ o serial — nao da p/
            # wait_for; espera fixo e confere pelo fb + pelo mount do
            # ext2test logo depois + e2fsck no host no fim.)
            # Um echo curto absorve a 1a tecla, que pode se
            # perder sob TCG (o "mkfs.ext2" virava "kfs.ext2") —
            # digitar 2x nao serve aqui (o 2o mkfs reformataria o
            # disco de novo).
            type_cmd(q, "echo ok\n")
            time.sleep(3)
            type_cmd(q, "mkfs.ext2\n")
            time.sleep(20)
            dump_fb(q, fb, "-A-mkfs")
        # Um echo curto absorve a 1a tecla (o "ext2test" virou
        # "xt2test" e o teste nunca rodou — host FAIL sem nenhum
        # arquivo no disco). Digitar 2x nao serve: a 2a execucao
        # falharia no mkdir (EEXIST — o testdir ja existe).
        type_cmd(q, "echo ok\n")
        time.sleep(3)
        type_cmd(q, "ext2test\n")
        # O teste faz mount, escreve, umount e remount: espera o 2o
        # "[EXT2] mount OK" (o do remount) e o umount.
        ok = wait_for("[EXT2] mount OK", 120, count=2)
        print("boot A: 2x mount OK:", ok, flush=True)
        if not ok and read_log().count("[EXT2] mount OK") < 2:
            # O comando nunca chegou a montar (teclas perdidas sob
            # TCG — o teste nem comecou, nada foi criado, entao
            # redigitar e seguro: o mkdir do testdir ainda nao
            # aconteceu). Se o teste tivesse passado do mount, a
            # contagem ja seria 2 e nao haveria retry.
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

    if only != "a":
        print("=== BOOT B: persistencia entre reboots + egl-test ===", flush=True)
        p, q, xvfb = boot(fb, seconds)
        if p is None:
            print("BOOT B: FAIL (desktop nao subiu)", flush=True)
            return
        # Echo curto absorve a 1a tecla (1o comando do Boot B;
        # o verify e idempotente, mas o echo basta e nao duplica
        # a saida no st).
        type_cmd(q, "echo ok\n")
        time.sleep(3)
        type_cmd(q, "ext2test verify\n")
        ok = wait_for("[EXT2] mount OK", 120)
        print("boot B: mount OK:", ok, flush=True)
        if not ok:
            # O verify e idempotente (so monta e confere): redigita
            # se o comando se perdeu sob TCG.
            print("boot B: verify sem mount — retentando", flush=True)
            type_cmd(q, "ext2test verify\n")
            ok = wait_for("[EXT2] mount OK", 120)
            print("boot B: mount OK apos retry:", ok, flush=True)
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

if __name__ == "__main__":
    main()
