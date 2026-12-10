#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: click foca senha: True; echo da senha: True; login ok: True
"""Valida os 2 fixes do greeter XDM (item 23, 2026-12-10, report do
Mateus no PC Gentoo):
  1. echo da senha: `xlogin*echoPasswd: true` no Xresources — cada
     tecla da senha desenha um '*' (antes: nada, nem o cursor andava).
  2. clique foca o campo: acao `select-prompt` no Login.c + binding
     <Btn1Down> — clicar na caixa de senha move o foco p/ ela (antes:
     so Tab/Return mudavam de campo).

Fluxo (QEMU headless, TCG, ISO limpa build/ovsbos-orra.iso):
  1. espera o greeter pintar (acento #4488cc no fb);
  2. localiza o ponteiro no fb (diff apos um mouse_move relativo) e
     o leva em malha fechada ate o centro da caixa de senha
     (geometria medida do fb: campo Password x 467..571, y 294..313,
     centro (519, 303));
  3. digita "mateus" (SEM Enter — fica no campo de nome) e tira o fb
     base;
  4. clica na caixa de senha; confere que o cursor de texto apareceu
     na caixa de senha (barra XOR) — prova intermediaria do foco;
  5. digita "or" (2 primeiros chars da senha) e tira o fb: a caixa de
     senha tem que ganhar os 2 asteriscos (echo PASS) e a caixa de
     nome NAO pode ganhar caracteres (foco moveu — se nao tivesse
     movido, "or" cairia no nome);
  6. digita "ra\\n" e espera "XDM: login ok usuario=mateus" + "desktop
     iniciado" (login via clique PASS).
Uso: python3 tests/dbg-greeter-click.py [--seconds N] [--out prefix]
"""
import json, os, re, socket, subprocess, sys, time
from PIL import Image

QMP_SOCK = "/tmp/qmp-greeter-click.sock"
LOG = "build/serial-greeter-click.log"
W, H = 1280, 800
# Geometria REAL da tela (medida do fb, prints/xdm/greeter-click-0-base.png):
# janela do greeter x 392..888 y 221..358; campo Login x 407..585 y 260..280
# (centro (496,270)); campo Password x 467..571 y 294..313 (centro (519,303)).
# A geometria anterior (y 47..93) era coordenada relativa ao widget, nao
# a tela — o clique caia no papel de parede acima da janela e o foco nao
# movia (o "or" ia parar no campo Login, "mateusor").
PW_BOX = (467, 294, 571, 313)
PW_TARGET = (519, 303)
NAME_BOX = (407, 260, 585, 280)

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

def read_log():
    try:
        return open(LOG, "rb").read().decode(errors="replace")
    except FileNotFoundError:
        return ""

def wait_for(marker, seconds, count=1):
    t0 = time.time()
    while time.time() - t0 < seconds:
        if read_log().count(marker) >= count:
            return True
        time.sleep(1.0)
    return False

def dump_fb(q, fb_addr, path):
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb_addr, "size": W * H * 4, "filename": path + ".bin"}})
    raw = open(path + ".bin", "rb").read()
    im = Image.new("RGB", (W, H))
    px = im.load()
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            px[x, y] = (raw[o + 2], raw[o + 1], raw[o])
    im.save(path + ".png")
    return raw

def white_in(raw, box):
    x0, y0, x1, y1 = box
    n = 0
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            o = (y * W + x) * 4
            if raw[o] > 200 and raw[o + 1] > 200 and raw[o + 2] > 200:
                n += 1
    return n

def accent_in(raw):
    return sum(1 for o in range(0, len(raw) - 3, 4)
               if raw[o] == 0xcc and raw[o + 1] == 0x88 and raw[o + 2] == 0x44)

def mouse_move(q, dx, dy):
    q.cmd({"execute": "human-monitor-command",
           "arguments": {"command-line": f"mouse_move {dx} {dy}"}})

def mouse_click(q):
    q.cmd({"execute": "human-monitor-command",
           "arguments": {"command-line": "mouse_button 1"}})
    time.sleep(0.3)
    q.cmd({"execute": "human-monitor-command",
           "arguments": {"command-line": "mouse_button 0"}})

def type_str(q, s):
    for ch in s:
        if ch == "\n":
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": "ret"}]}})
        else:
            q.cmd({"execute": "send-key", "arguments": {"keys": [{"type": "qcode", "data": ch}]}})
        time.sleep(0.08)

def cursor_clusters(raw_a, raw_b):
    """Clusters de pixels que mudaram entre dois dumps (o cursor)."""
    pts = []
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            if raw_a[o:o + 4] != raw_b[o:o + 4]:
                pts.append((x, y))
    if not pts:
        return []
    # agrupa por proximidade (grade 32x32)
    cells = {}
    for (x, y) in pts:
        cells.setdefault((x // 32, y // 32), []).append((x, y))
    clusters = []
    for cell_pts in cells.values():
        xs = [p[0] for p in cell_pts]
        ys = [p[1] for p in cell_pts]
        clusters.append((sum(xs) / len(xs), sum(ys) / len(ys), len(cell_pts)))
    return clusters

def locate_pointer(q, fb, tmp):
    """Move o mouse +40,0 e usa o diff p/ achar a posicao nova do cursor.
    Devolve (x, y) do hotspot = canto superior-esquerdo dos pixels que
    APARECERAM brancos (so o cursor novo; o cursor velho some e nao
    contamina a medida — o diff cru misturava os dois)."""
    raw_a = dump_fb(q, fb, tmp + "-a")
    mouse_move(q, 40, 0)
    time.sleep(1)
    raw_b = dump_fb(q, fb, tmp + "-b")
    pts = []
    for y in range(H):
        for x in range(W):
            o = (y * W + x) * 4
            if (raw_b[o] > 200 and raw_b[o + 1] > 200 and raw_b[o + 2] > 200
                    and not (raw_a[o] > 200 and raw_a[o + 1] > 200 and raw_a[o + 2] > 200)):
                pts.append((x, y))
    if not pts:
        return None
    # o cursor novo e o grupo de pixels brancos mais a direita (o
    # movimento foi p/ a direita); agrupa por proximidade em x
    pts.sort()
    # acha o maior gap em x e fica com o grupo da direita
    groups = [[pts[0]]]
    for p in pts[1:]:
        if p[0] - groups[-1][-1][0] > 20:
            groups.append([p])
        else:
            groups[-1].append(p)
    g = max(groups, key=lambda grp: max(p[0] for p in grp))
    return (min(p[0] for p in g), min(p[1] for p in g))

def move_pointer_to(q, fb, tmp, target, tries=16):
    """Malha fechada: localiza o ponteiro e move ate o alvo (+-15 px).
    Ganhos medidos na run 2 (a "parede invisivel" do mouse amortece o
    eixo X e amplifica o Y): X anda ~0.3x do comando, Y anda ~2x.
    Compensa por eixo; sem piso minimo (o piso de 50 px da run 2 fez
    o Y oscilar +-90 px)."""
    pos = None
    for i in range(tries):
        loc = locate_pointer(q, fb, tmp)
        if loc is None:
            print(f"  move {i}: ponteiro nao localizado no diff", flush=True)
            return None
        pos = loc
        dx = target[0] - pos[0]
        dy = target[1] - pos[1]
        print(f"  move {i}: ponteiro em ({pos[0]:.0f},{pos[1]:.0f}) alvo {target} delta ({dx:.0f},{dy:.0f})", flush=True)
        if abs(dx) <= 15 and abs(dy) <= 15:
            return pos
        mx = int(dx / 0.3)
        my = int(dy / 2.0)
        mx = max(-250, min(250, mx)) or (1 if dx > 0 else -1)
        my = max(-250, min(250, my)) or (1 if dy > 0 else -1)
        mouse_move(q, mx, my)
        time.sleep(1)
    return pos

def main():
    seconds = 300
    out = "prints/xdm/greeter-click"
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--out":
            out = sys.argv[i + 1]
    os.makedirs(os.path.dirname(out), exist_ok=True)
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
    ok = wait_for("XDM: greeter no ar", 600)
    print("greeter no ar:", ok, flush=True)
    if not ok:
        q.cmd({"execute": "quit"})
        p.wait()
        print("RESULTADO greeter: FAIL (nao subiu)")
        return
    # espera pintar (acento #4488cc)
    painted = False
    for _ in range(120):
        raw = dump_fb(q, fb, "/tmp/greeter-click-paint")
        if accent_in(raw) >= 20:
            painted = True
            break
        time.sleep(2)
    print("greeter pintado:", painted, flush=True)
    time.sleep(3)
    # 1. leva o ponteiro ate a caixa de senha
    pos = move_pointer_to(q, fb, "/tmp/greeter-click-ptr", PW_TARGET)
    print("ponteiro final:", pos, flush=True)
    if pos is None:
        print("RESULTADO click: INCONCLUSIVO (ponteiro nao localizado)")
        q.cmd({"execute": "quit"})
        p.wait()
        return
    # aceita qualquer posicao DENTRO da caixa de senha (o centro exato
    # nao importa; a parede do mouse impede convergencia fina)
    inside = (PW_BOX[0] <= pos[0] <= PW_BOX[2] and PW_BOX[1] <= pos[1] <= PW_BOX[3])
    print("ponteiro dentro da caixa de senha:", inside, flush=True)
    if not inside:
        print("RESULTADO click: INCONCLUSIVO (ponteiro fora da caixa)")
        q.cmd({"execute": "quit"})
        p.wait()
        return
    # 2. digita o nome (sem Enter) e tira o fb base
    type_str(q, "mateus")
    time.sleep(2)
    raw_base = dump_fb(q, fb, out + "-0-base")
    name_base = white_in(raw_base, NAME_BOX)
    pw_base = white_in(raw_base, PW_BOX)
    print(f"base: nome brancos={name_base} senha brancos={pw_base}", flush=True)
    # 3. clica na caixa de senha
    mouse_click(q)
    time.sleep(2)
    raw_click = dump_fb(q, fb, out + "-1-clicked")
    pw_click = white_in(raw_click, PW_BOX)
    name_click = white_in(raw_click, NAME_BOX)
    print(f"apos clique: nome brancos={name_click} senha brancos={pw_click}", flush=True)
    # prova intermediaria: o cursor de texto (barra XOR) tem que ter
    # saido do nome e aparecido na senha
    cursor_ok = (pw_click > pw_base) and (name_click < name_base)
    print(f"cursor moveu p/ a senha: {'PASS' if cursor_ok else 'FAIL'} "
          f"(senha {pw_base}->{pw_click}, nome {name_base}->{name_click})", flush=True)
    # 4. digita 2 chars da senha e tira o fb
    type_str(q, "or")
    time.sleep(2)
    raw_echo = dump_fb(q, fb, out + "-2-echo")
    name_echo = white_in(raw_echo, NAME_BOX)
    pw_echo = white_in(raw_echo, PW_BOX)
    print(f"apos 'or': nome brancos={name_echo} senha brancos={pw_echo}", flush=True)
    echo_ok = (pw_echo - pw_click) >= 8
    focus_ok = (name_echo <= name_base + 5)
    print(f"RESULTADO echo da senha (asteriscos): {'PASS' if echo_ok else 'FAIL'} "
          f"(senha +{pw_echo - pw_click} px brancos)", flush=True)
    print(f"RESULTADO click foca senha: {'PASS' if focus_ok else 'FAIL'} "
          f"(nome {name_base}->{name_echo} px brancos; se o foco nao tivesse "
          f"movido, 'or' cairia no nome e subiria)", flush=True)
    # 5. completa a senha e espera o login
    type_str(q, "ra\n")
    login_ok = wait_for("XDM: login ok usuario=mateus", 180)
    print("login ok usuario=mateus:", login_ok, flush=True)
    desk_ok = wait_for("desktop iniciado", 240) if login_ok else False
    print("desktop iniciado:", desk_ok, flush=True)
    dump_fb(q, fb, out + "-3-desktop")
    print(f"RESULTADO login via clique: {'PASS' if login_ok else 'FAIL'}", flush=True)
    q.cmd({"execute": "quit"})
    p.wait()
    log = read_log()
    print("EXC no log:", log.count("EXC"))
    print("--- serial (ultimas 5) ---")
    print("\n".join(log.splitlines()[-5:]))

if __name__ == "__main__":
    main()
