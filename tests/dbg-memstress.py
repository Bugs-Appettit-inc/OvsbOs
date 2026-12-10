#!/usr/bin/env python3
# SUITE: core
"""Fase 1 item 4 do roadmap: estresse de memoria + dup2 + isolamento.

Boota com virtio-gpu-gl-pci, espera o desktop, e roda no st (ash):
  1) memstress 100 — 100 filhos que crescem o brk, fazem mmap, desfazem
     e saem. Valida o reaper do espaco de endereco: os frames livres do
     kernel (linhas [REAPER] no serial) devem voltar a linha de base
     depois da corrida.
  2) dup2test — dup2(1,9), dup2(1,2), dup2(1,0) e EBADF p/ fd invalido.
  3) addrtest — regressao do isolamento (TESTE1/TESTE2 PASS).

NOTA: a saida dos programas rodados no st vai p/ o pty (so aparece no
framebuffer), NAO p/ o serial — so FD_STD vai p/ o serial. Por isso a
conclusao do memstress e detectada pelo serial (contagem de "exit pid="
e resumos [REAPER]) e a saida dos programas e conferida nos dumps do fb
(OUT-mem-fb.png, OUT-dup2-fb.png, OUT-addr-fb.png), lidos pelo agente.
Uso: python3 tests/dbg-memstress.py [--seconds N] [--n N]
"""
import json, os, re, socket, subprocess, sys, time
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(os.path.dirname(os.path.abspath(__file__)), "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

os.chdir(os.environ.get("OVSB_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
QMP_SOCK = "/tmp/qmp-memstress.sock"
LOG = "build/serial-memstress.log"
OUT = "build/memstress"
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

def wait_for_exits(target_delta, timeout, poll=2.0):
    """Espera ate que (exits no serial) cresca target_delta desde a
    chamada. Cada filho que sai loga 'exit pid=N code=M found'."""
    base = read_log().count("exit pid=")
    t0 = time.time()
    while time.time() - t0 < timeout:
        cur = read_log().count("exit pid=")
        if cur - base >= target_delta:
            return True, cur - base
        time.sleep(poll)
    return False, read_log().count("exit pid=") - base

def type_cmd(q, text):
    # Delega p/ a implementacao unica em tests/dbg-init.py (item 38):
    # a copia local nao tinha os acordes com shift (>, |, $, ...) e
    # digitava a 0,08 s/tecla sem retry — o redirect sumia e o QMP
    # rejeitava o qcode invalido em silencio. Ritmo adaptativo +
    # retry agora vivem num so lugar.
    return base.type_cmd(q, text)


def reaper_summaries(log):
    return [(int(a), int(b)) for a, b in
            re.findall(r"\[REAPER\] destruidos=(\d+) livres=(\d+)", log)]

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
    print("fb salvo:", OUT + suffix + "-fb.png")

def login_greeter(q, user="root", password="orra", seconds=300, fb=None):
    """Item 23: espera o greeter (tela de login) e faz o login.
    O widget Login comeca no campo de nome: digita o
    usuario + Enter (vai p/ o campo de senha) e a senha + Enter. `count` = quantas vezes o
    marcador do greeter tem que aparecer no log. Devolve True se
    'XDM: login ok usuario=<user>' apareceu. Se falhar, o chamador segue e o wait do 'desktop
    iniciado' expira sozinho. Antes de digitar, espera o greeter
    PINTAR (o marcador "greeter no ar" sai quando o Greet() retorna,
    mas sob TCG o X demora a processar o MapWindow — teclar antes
    da janela existir perde as teclas; RERUN2b de 2026-12-08). O
    sinal e o acento #4488cc da borda da caixa, lido via pmemsave
    (ate 240 s)."""
    ok = wait_for("XDM: greeter no ar", seconds)
    print("greeter no ar:", ok, flush=True)
    if not ok:
        return False
    if fb is None:
        fb = nm_addrs().get("SCANOUT_PIXELS")
    if fb:
        painted = False
        t0 = time.time()
        tmp = "/tmp/greeter-fb-memstress.bin"
        while time.time() - t0 < 240:
            try:
                # O scanout real e 640x400 (stride 640) — W/H aqui sao
                # 1280x800 (o dump "dobra"); o pmemsave do check usa
                # 640x400x4 p/ nao ler memoria alem do fb.
                q.cmd({"execute": "pmemsave",
                       "arguments": {"val": fb, "size": 640 * 400 * 4, "filename": tmp}})
                raw = open(tmp, "rb").read()
                n = sum(1 for o in range(0, len(raw) - 3, 4)
                        if raw[o] == 0xcc and raw[o + 1] == 0x88 and raw[o + 2] == 0x44)
                if n >= 20:
                    print(f"greeter pintado: {n} px de acento", flush=True)
                    painted = True
                    break
            except Exception as e:
                print("wait_painted:", e, flush=True)
            time.sleep(5)
        if not painted:
            print("greeter NAO pintou em 240 s (teclando mesmo assim)", flush=True)
    for attempt in range(3):
        time.sleep(3)
        type_cmd(q, user + "\n")
        time.sleep(1)
        type_cmd(q, password + "\n")
        if wait_for("XDM: login ok usuario=" + user, 180):
            print("login greeter " + user + ": OK", flush=True)
            return True
        if "XDM: senha incorreta" in read_log():
            print("login greeter %s: senha incorreta (nao retenta)" % user, flush=True)
            return False
        print("login greeter %s tentativa %d falhou" % (user, attempt + 1), flush=True)
    return False


def main():
    seconds = 180
    n = 100
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--n":
            n = int(sys.argv[i + 1])
    addrs = nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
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
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    q = QMP()
    q.cmd({"execute": "qmp_capabilities"})
    # Item 23: greeter antes do desktop — auto-login como root.
    # Se o login falhar, o wait do "desktop iniciado" expira.
    login_greeter(q, fb=fb)
    ok = wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        print("MEMSTRESS: FAIL (desktop nao subiu)", flush=True)
        return
    time.sleep(20)  # deixa o desktop assentar (X, fvwm, st, modulos)
    # Item 23: o "desktop iniciado" sai antes da sessao estar pronta
    # p/ receber teclas (o st ainda nao tem foco) — sem esperar o
    # marcador XSESSION o "memstress 16" se perdia e o warm-up nao
    # rodava (baseline invalida). O " \n" sacrificavel absorve o
    # flake da 1a tecla.
    base.set_serial_log(os.path.abspath(LOG))
    base.wait_desktop_ready(q)
    # Warm-up: 16 filhos p/ forcar resumos do reaper APOS o desktop
    # assentar. A linha de base NAO pode ser o primeiro resumo (ele sai
    # no meio do boot, antes do desktop terminar de alocar seu estado
    # estavel de ~100 MB — comparar com ele diria que houve vazamento
    # mesmo sem haver) nem a contagem do boot (mesmo motivo).
    # Retenta 1x: se nenhum filho saiu, o comando nunca chegou no st
    # (tecla perdida sob TCG) — e sem warm-up a baseline nao significa
    # nada (FAIL alto, nao PASS vacuo).
    warm = False
    for _attempt in range(2):
        type_cmd(q, "memstress 16\n")
        warm, _ = wait_for_exits(17, 300)
        print("warm-up memstress 16:", warm, "tentativa", _attempt + 1, flush=True)
        if warm:
            break
    if not warm:
        print("MEMSTRESS: FAIL (warm-up nao rodou — o comando nao chegou no st)", flush=True)
        q.cmd({"execute": "quit"})
        p.wait()
        xvfb.terminate()
        return
    time.sleep(5)
    log = read_log()
    sums = reaper_summaries(log)
    if sums:
        base_destroyed, base_free = sums[-1]
    else:
        base_destroyed, base_free = -1, -1
    print("baseline: destruidos=%d livres=%d" % (base_destroyed, base_free), flush=True)

    # 1) memstress: conclusao = n saidas de filhos no serial.
    # Retenta 1x se NENHUM filho saiu (o comando nunca chegou no
    # st — tecla perdida sob TCG); se alguns sairam, a corrida esta
    # lenta e so espera mais (redigitar criaria uma 2a corrida e
    # poluía a contagem do reaper).
    done, exits = False, 0
    for _attempt in range(2):
        type_cmd(q, "memstress %d\n" % n)
        done, exits = wait_for_exits(n, 600)
        print("memstress: exits_delta=%d (esperado >= %d) done=%s tentativa=%d" % (exits, n, done, _attempt + 1), flush=True)
        if done or exits > 0:
            break
    if not done and exits > 0:
        done, exits = wait_for_exits(n - exits, 300)
        print("memstress: espera extra: exits_delta=%d done=%s" % (exits, done), flush=True)
    time.sleep(10)  # deixa o reaper drenar a fila e o desktop assentar
    # Le o resumo MAIS RECENTE, esperando um novo resumo aparecer
    # depois da corrida (o ultimo resumo pode estar ate 15 destruicoes
    # atrasado — os resumos saem a cada 16).
    end_destroyed, end_free = base_destroyed, base_free
    t0 = time.time()
    while time.time() - t0 < 30:
        log = read_log()
        sums = reaper_summaries(log)
        if sums:
            end_destroyed, end_free = sums[-1]
            if end_destroyed > base_destroyed:
                break
        time.sleep(2.0)
    print("depois: destruidos=%d livres=%d (delta_destruidos=%d delta_livres=%d)"
          % (end_destroyed, end_free, end_destroyed - base_destroyed, end_free - base_free), flush=True)
    # O reaper deve ter destruido pelo menos n espacos (os filhos) e os
    # frames livres devem voltar a linha de base (folga de 4096 frames
    # = 16 MB p/ o churn do desktop — X, shell, scrollback do st; a
    # variacao entre boots do valor estavel e de ~2,3 mil frames).
    # Linha de base invalida (-1) = FAIL alto, nao PASS vacuo: sem
    # base pre-teste a comparacao nao significa nada.
    mem_ok = done and base_free >= 0 and (end_destroyed - base_destroyed) >= n - 16 \
        and (end_free - base_free) >= -4096
    print("MEMSTRESS(serial):", "PASS" if mem_ok else "FAIL", flush=True)
    dump_fb(q, fb, "-mem")

    # 2) dup2test (saida so no fb — conferida pelo agente).
    type_cmd(q, "dup2test\n")
    time.sleep(15)
    dump_fb(q, fb, "-dup2")

    # 3) addrtest (regressao do isolamento; saida so no fb).
    type_cmd(q, "addrtest\n")
    time.sleep(25)
    dump_fb(q, fb, "-addr")

    q.cmd({"execute": "quit"})
    p.wait()
    xvfb.terminate()
    log = read_log()
    # 1 EXC esperado: o NULL-deref do TESTE2 do addrtest.
    print("EXC count:", log.count("EXC vec"), "(1 esperado: TESTE2)", flush=True)
    print("SEGFAULT count:", log.count("SEGFAULT"), "(1 esperado: TESTE2)", flush=True)
    print("REAPER count:", log.count("[REAPER]"), flush=True)
    print("RESULTADO(serial):", "PASS" if mem_ok else "FAIL", flush=True)

if __name__ == "__main__":
    main()
