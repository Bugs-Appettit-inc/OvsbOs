#!/usr/bin/env python3
# SUITE: skip
# SUITE-NOTE: repro do bug da "parede invisivel" do mouse (2026-12-10)
"""Repro do bug da parede invisivel do mouse, reportado pelo Mateus
testando a ISO no PC dele (Gentoo/KVM): o cursor as vezes para numa
posicao e so passa dela com movimento rapido naquela direcao.

Metodo: boota (login root no greeter), roda o `xptr` (cliente X que
grava a posicao do ponteiro via XQueryPointer a cada 100 ms em
/home/xptr.log) e manda movimentos relativos via QMP input-send-event
em fases, separadas por pausas de 2 s (segmentos planos no log):

  A: (+2,0) x150 lento p/ direita   (total +300)
  B: (-2,0) x150 lento p/ esquerda  (total -300, volta)
  C: (+150,0) x4 rapido p/ direita (total +600)
  D: (-150,0) x4 rapido p/ esquerda(total -600, volta)
  E: (+2,0) x400 lento p/ direita  (total +800, empurra p/ a borda)
  F: (-2,0) x400 lento p/ esquerda (total -800, empurra p/ a borda)
  G: (+150,0) x6 rapido p/ direita (total +900, borda direita)
  H: (+2,0) x100 lento p/ direita  (total +200, NA BORDA — parede?)
  I: (+150,0) x4 rapido p/ direita (total +600, NA BORDA — parede?)
  J: (-2,0) x100 lento p/ esquerda (total -200, sai da borda?)

Analise: o log do xptr e segmentado pelas pausas; cada fase mostra
pos inicial/final do ponteiro vs. o total enviado. O modelo do kernel
(m.x comeca em 640, soma os deltas, clamp [0,1279]) e simulado em
Python — se o ponteiro parar no meio da tela com o modelo longe da
borda, o delta esta morrendo no X/QEMU; se parar na borda com o
modelo no meio, e divergencia kernel-vs-X (aceleracao 2x do X +
warp do xfocus).

Uso: python3 tests/dbg-mouse-wall.py [--out prefix]
"""
import importlib.util
import json
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "mouse-wall")
os.makedirs(OUT, exist_ok=True)
WAV = os.path.join(OUT, "mouse-wall.wav")

PHASES = [
    ("A lento+2 dir", 2, 0, 150, 0.10),
    ("B lento-2 esq", -2, 0, 150, 0.10),
    ("C rapido+150 dir", 150, 0, 4, 0.50),
    ("D rapido-150 esq", -150, 0, 4, 0.50),
    ("E lento+2 dir longo", 2, 0, 400, 0.10),
    ("F lento-2 esq longo", -2, 0, 400, 0.10),
    ("G rapido+150 dir longo", 150, 0, 6, 0.50),
    ("H lento+2 dir NA BORDA", 2, 0, 100, 0.10),
    ("I rapido+150 dir NA BORDA", 150, 0, 4, 0.50),
    ("J lento-2 esq sai?", -2, 0, 100, 0.10),
]


def rel(q, dx, dy):
    evs = []
    if dx:
        evs.append({"type": "rel", "data": {"axis": "x", "value": dx}})
    if dy:
        evs.append({"type": "rel", "data": {"axis": "y", "value": dy}})
    r = q.cmd({"execute": "input-send-event", "arguments": {"events": evs}})
    if "error" in r:
        print("input-send-event ERRO:", r, flush=True)
    return r


def boot_ps2(fb, seconds, greeter_seconds=1200):
    """Boot minimo, PS/2 puro (igual ao PC do Mateus: sem mouse/teclado
    USB, sem rede, sem audio, sem pendrive) — so disco virtio-blk p/
    o /home, CD-ROM, serial e QMP. Reaproveita login_greeter,
    wait_desktop_ready, type_cmd e dump_fb do dbg-init.py."""
    import subprocess
    for f in (base.QMP_SOCK, base.LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-display", "none", "-vga", "virtio",
        "-drive", "file=" + base.DISK + ",if=virtio,format=raw",
        "-serial", "file:" + base.LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + base.QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-mousewall.err", "w")
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=qemu_err,
                         cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        qemu_err.flush()
        print("QEMU morreu rc=", p.poll(), open("/tmp/qemu-mousewall.err").read(),
              flush=True)
        return None, None
    q = base.QMP()
    q.cmd({"execute": "qmp_capabilities"})
    base.login_greeter(q, seconds=greeter_seconds)
    ok = base.wait_for("desktop iniciado", seconds)
    print("desktop iniciado:", ok, flush=True)
    if not ok:
        q.quit()
        p.wait()
        return None, None
    time.sleep(20)  # deixa o desktop assentar
    base.wait_desktop_ready(q)
    return p, q


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", "cat %s" % path, base.DISK],
                       capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""


def main():
    out = os.path.join(OUT, "mouse-wall")
    for i, a in enumerate(sys.argv):
        if a == "--out":
            out = sys.argv[i + 1]
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    base.mkdisk(False)
    # Timeouts longos: a VM esta com varios QEMUs em paralelo (load
    # ~7 em 1,5 CPU) e o boot sob TCG leva muitos minutos — o GRUB
    # sozinho leva ~3 min p/ carregar o kernel de 86 MB.
    p, q = boot_ps2(fb, 1500, greeter_seconds=1200)
    if p is None:
        print("RESULTADO mouse-wall: FAIL (desktop nao subiu)", flush=True)
        return
    print("desktop pronto; iniciando xptr", flush=True)
    base.type_cmd(q, "xptr &\n")
    time.sleep(5)
    base.dump_fb(q, fb, out + "-1-base")
    # Verifica se o xptr abriu o log (o `ls` aparece no st; o dump
    # seguinte mostra o resultado).
    base.type_cmd(q, "ls -l /home/xptr.log\n")
    time.sleep(3)
    base.dump_fb(q, fb, out + "-1b-xptr-check")
    for name, dx, dy, count, interval in PHASES:
        t0 = time.time()
        for _ in range(count):
            rel(q, dx, dy)
            time.sleep(interval)
        print("fase %s: enviados %d x (%+d,%+d) em %.1fs" %
              (name, count, dx, dy, time.time() - t0), flush=True)
        time.sleep(2.0)  # pausa: segmento plano no log do xptr
    base.dump_fb(q, fb, out + "-2-fim")
    base.type_cmd(q, "sync\n")
    time.sleep(5)
    base.type_cmd(q, "ls -l /home/xptr.log\n")
    time.sleep(3)
    base.dump_fb(q, fb, out + "-2b-xptr-check")
    base.shutdown(p, q, None, expect_exc=0)
    # O disco ext2 e montado EM /home no guest, entao a raiz do disco
    # E o /home do guest: o arquivo esta em /xptr.log no disco (nao
    # /home/xptr.log). A run 1 leu o caminho errado e achou 0 amostras.
    log = debugfs_cat("/xptr.log")
    samples = []
    for line in log.splitlines():
        if line.startswith("#") or not line.strip():
            continue
        parts = line.split()
        if len(parts) == 3:
            try:
                samples.append((int(parts[0]), int(parts[1]), int(parts[2])))
            except ValueError:
                pass
    print("amostras xptr:", len(samples), flush=True)
    if not samples:
        print("xptr.log vazio/ausente; conteudo bruto:", repr(log[:500]), flush=True)
        print("RESULTADO mouse-wall: INCONCLUSIVO (sem log)", flush=True)
        return
    xs = [x for _, x, _ in samples]
    ts = [t for t, _, _ in samples]
    print("x min/max: %d/%d  t: %d->%d ms" % (min(xs), max(xs), ts[0], ts[-1]),
          flush=True)
    # Trajetoria compactada (pos a cada mudanca).
    traj = []
    for s in samples:
        if not traj or (s[1], s[2]) != (traj[-1][1], traj[-1][2]):
            traj.append(s)
    print("trajetoria (t_ms x y) — %d mudancas:" % len(traj), flush=True)
    for t, x, y in traj:
        print("  %6d %4d %4d" % (t, x, y), flush=True)
    # Validacao do fix: agrupa a trajetoria em corridas monotonicas
    # (mesma direcao; platos entre fases nao quebram a corrida e os
    # saltos das fases rapidas ficam dentro de uma so corrida). As
    # corridas sao A+, B-, C+, D-, E+, F-, G+, J-. A fase E (lenta,
    # +800) tem que mover o ponteiro +800; com o bug, movia so +639
    # (o clamp interno do kernel comia o resto e o cursor travava na
    # "parede"). A fase F (-800) tem que voltar os mesmos 800.
    # Tolerancia +-40 p/ o overshoot da aceleracao do X nas rapidas.
    # (Janelas de tempo fixas e extremos locais dao falso FAIL porque
    # o relogio do guest sob TCG muda de run p/ run e cada salto
    # rapido vira um extremo local.)
    traj2 = []
    for s in samples:
        if not traj2 or (s[1], s[2]) != (traj2[-1][1], traj2[-1][2]):
            traj2.append(s)
    runs = []
    cur = [traj2[0]]
    direction = 0
    for s in traj2[1:]:
        d = (s[1] > cur[-1][1]) - (s[1] < cur[-1][1])
        if direction == 0:
            direction = d
            cur.append(s)
        elif d == 0 or d == direction:
            cur.append(s)
        else:
            runs.append((direction, cur[0], cur[-1]))
            cur = [cur[-1], s]
            direction = d
    runs.append((direction, cur[0], cur[-1]))
    for d, a, b in runs:
        print("corrida %s x=%d->%d delta=%+d" %
              ("+" if d > 0 else "-" if d < 0 else "0", a[1], b[1], b[1] - a[1]),
              flush=True)
    ups = [r for r in runs if r[0] > 0]
    downs = [r for r in runs if r[0] < 0]
    ok = False
    if len(ups) >= 3 and len(downs) >= 3:
        e = ups[2][2][1] - ups[2][1][1]
        f = downs[2][2][1] - downs[2][1][1]
        print("E (3a subida): %+d (esperado +800)  F (3a descida): %+d "
              "(esperado -800)" % (e, f), flush=True)
        ok = abs(e - 800) <= 40 and abs(f + 800) <= 40
    print("RESULTADO mouse-wall:", "PASS (parede sumiu)" if ok else
          "FAIL (parede ainda la)", flush=True)


if __name__ == "__main__":
    main()
