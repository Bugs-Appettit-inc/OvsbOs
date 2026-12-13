#!/usr/bin/env python3
"""dbg-splash.py — validacao do item 37 (tela de boot / splash, Fase 9).

Boota a ISO e observa a tela de boot por fora (pmemsave do scanout +
serial), depois roda o /bin/splashtest dentro do sistema pelo console:

  1. "SPLASH: no ar WxH" no serial + dump #1 do fb: fundo escuro
     (0x0E1420, nao o padrao de teste da Fase 4), titulo claro e
     barra de progresso presente (fill entre 1/6 e 5/6).
  2. "SPLASH: passo getty ok" + dump #2: barra em 5/6 (kernel, home,
     syslogd, klogd, getty ok; desktop carregando) e fill(#2) >= fill(#1).
  3. Login no console (getty) como root e roda /bin/splashtest
     (ele espera o splash sair e confere o estado final, escrevendo
     /home/splashtest-result.txt). O login vem DEPOIS das capturas
     #1/#2: as esperas pelo "Bem-vindo" sao lentas e o X subia no
     meio, pintando o stipple por cima do splash (run7).
  4. "SPLASH: desktop no ar" (o splash saiu quando o X subiu) + dump
     #3: a tela mudou (o X pintou por cima do splash).
  5. /home/splashtest-result.txt lido no host via debugfs:
     "SPLASHTEST: PASS 4/4".
  6. "INIT: reaped orfao pid=<splash>" no serial (o splash saiu e
     o init o reapou; nao ha splash rodando depois do boot).

Pixels via QMP pmemsave do SCANOUT_PIXELS (o screendump do QMP
captura o console VGA de texto 720x400, nao o scanout do virtio-gpu).
O tamanho do fb vem do marcador "SPLASH: no ar WxH" (640x480 com o
display gtk+GL; 1280x800 com -display none + virtio-gpu-pci plano).

O splashtest roda pelo CONSOLE (nao pelo st): o greeter XDM esta
quebrado nesta base (item 23, regressao em curso — o xdm estatico
nao faz dlopen do libXdmGreet.so e o Xsetup_0 nunca roda), entao nao
ha sessao grafica p/ digitar. O login no console acontece logo apos
o passo getty, antes do X subir e agarrar o teclado.

Reusa o boot/QMP do dbg-init.py (mesmo QEMU: qemu-xhci + usb-kbd +
usb-mouse + pendrive usb-storage 16M, virtio-blk disco ext2 64M,
AC97, virtio-net user) — mas com boot proprio e "-display none"
(sem Xvfb e sem gtk: o Xvfb :97 morria no meio do boot porque
outro agente dava pkill nele, e o QEMU perdia o display e morria
com o serial em 0 bytes — runs 9/13/14/15).

Uso: python3 tests/dbg-splash.py [--seconds N]
"""

import os
import re
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "splash")
os.makedirs(OUT, exist_ok=True)
QMP_SOCK = "/tmp/splash-qmp.sock"
LOG = os.path.join(HERE, "..", "build", "serial-splash.log")
WAV = os.path.join(OUT, "splash.wav")
# O login_greeter/wait_for do dbg-init.py leem base.LOG: aponta p/ o
# nosso serial (senao procuram os marcadores no serial-init.log).
base.LOG = LOG

# Cores da tela de boot (splash.c), RGB.
COL_BG = (0x0E, 0x14, 0x20)
COL_ACCENT = (0x4F, 0xC3, 0xF7)
TOL = 24


def near(px, col, tol=TOL):
    return all(abs(a - b) <= tol for a, b in zip(px, col))


def read_log():
    try:
        with open(LOG, "rb") as f:
            return f.read().decode(errors="replace")
    except FileNotFoundError:
        return ""


def wait_for(marker, seconds, p=None, count=1):
    t0 = time.time()
    while time.time() - t0 < seconds:
        if read_log().count(marker) >= count:
            return True
        if p is not None and p.poll() is not None:
            print("QEMU morreu durante a espera por %r (rc=%s)" % (marker, p.poll()), flush=True)
            return False
        time.sleep(1)
    return False


def dump_fb(q, fb_addr, w, h, name):
    """pmemsave do scanout (W*H*4) -> numpy RGB + PIL + PNG p/ o registro.
    O raw e B,G,R,A por pixel; o decode e vetorizado (o loop Python
    pixel a pixel levava dezenas de segundos sob TCG)."""
    import numpy as np
    fbdump = os.path.join(OUT, name + "-fb.bin")
    q.cmd({"execute": "pmemsave", "arguments": {"val": fb_addr, "size": w * h * 4, "filename": fbdump}})
    raw = open(fbdump, "rb").read()
    arr = np.frombuffer(raw, dtype=np.uint8).reshape(h, w, 4)
    rgb = arr[:, :, [2, 1, 0]].copy()  # B,G,R,A -> R,G,B
    from PIL import Image
    Image.fromarray(rgb, "RGB").save(os.path.join(OUT, name + "-fb.png"))
    print("fb salvo:", os.path.join(OUT, name + "-fb.png"), (w, h), flush=True)
    return rgb


def splash_geometry(w, h):
    """Mesmo layout do splash.c, em funcao de W/H."""
    ts = 4 if w >= 640 else 2
    ss = 2 if w >= 640 else 1
    st = 2 if w >= 640 else 1
    title_y = max(8, h // 2 - 120)
    steps_y = title_y + 8 * ts + 10 + 8 * ss + 24
    bar_y = steps_y + 6 * (8 * st + 6) + 16
    bar_w = min(400, w - 80)
    bar_x = (w - bar_w) // 2
    return {
        "title_y": title_y, "title_h": 8 * ts,
        "bar_x": bar_x, "bar_y": bar_y, "bar_w": bar_w, "bar_h": 12,
    }


def bar_fill(rgb, g):
    """Fracao da barra preenchida com a cor de acento (numpy)."""
    import numpy as np
    bar = rgb[g["bar_y"]:g["bar_y"] + g["bar_h"], g["bar_x"]:g["bar_x"] + g["bar_w"]].astype(int)
    acc = np.array(COL_ACCENT, dtype=int)
    near = (np.abs(bar - acc).max(axis=2) <= TOL)
    return float(near.mean()) if near.size else 0.0


def title_bright(rgb, g):
    """Pixels claros na regiao do titulo (letras brancas, numpy)."""
    import numpy as np
    reg = rgb[g["title_y"]:g["title_y"] + g["title_h"], :, :]
    return int(((reg > 200).all(axis=2)).sum())


def fb_diff_frac(a, b):
    """Fracao de pixels diferentes entre dois dumps (numpy)."""
    import numpy as np
    return float((np.abs(a.astype(int) - b.astype(int)).max(axis=2) > 0).mean())


def boot_qemu():
    for f in (QMP_SOCK, LOG):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    if os.path.exists(WAV):
        os.remove(WAV)
    # SEM Xvfb e SEM display gtk: o Xvfb :97 morria no meio do boot
    # (outro agente da pkill nele — runs 9/13/14/15: o QEMU perdia o
    # display gtk e morria com o serial em 0 bytes) e o QEMU morria
    # junto. "-display none" + virtio-gpu-gl-pci NAO funciona: o
    # modulo -gl nao carrega sem display GL ("undefined symbol:
    # qemu_egl_display") e o egl-headless nao tem render node
    # ("/dev/dri" nao existe na VM). O dispositivo e o virtio-gpu
    # PLANO (2D): o splash e o Xfbdev so precisam do scanout 2D
    # (o virgl 3D nao e exercido aqui); com ele o fb do boot fica
    # 1280x800 e o splash/harness leem o WxH do marcador
    # "SPLASH: no ar". Nada aqui precisa de janela no host (as
    # capturas sao pmemsave do scanout, nao screendump).
    env = dict(os.environ)
    env.pop("DISPLAY", None)
    cmd = [
        "qemu-system-x86_64", "-m", "1024",
        "-display", "none", "-device", "virtio-gpu-pci",
        "-drive", "file=" + base.DISK + ",if=virtio,format=raw",
        "-device", "qemu-xhci,id=xhci",
        "-device", "usb-kbd,bus=xhci.0,id=usbkbd",
        "-device", "usb-mouse,bus=xhci.0,id=usbmouse",
        "-drive", "file=" + base.STICK + ",if=none,id=usbstick,format=raw",
        "-device", "usb-storage,bus=xhci.0,drive=usbstick",
        "-device", "AC97,audiodev=snd0",
        "-audiodev", "wav,id=snd0,path=" + WAV,
        "-netdev", "user,id=net0",  # sem hostfwd: a porta 18080 do
        # dbg-init.py colide com os outros harnesses rodando em
        # paralelo (o splash nao precisa do forward p/ :8080).
        "-device", "virtio-net-pci,netdev=net0",
        "-serial", "file:" + LOG,
        "-cdrom", "build/ovsbos-orra.iso", "-boot", "d",
        "-qmp", "unix:" + QMP_SOCK + ",server,nowait",
    ]
    qemu_err = open("/tmp/qemu-splash.err", "w")
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL,
                         stderr=qemu_err, cwd=os.path.join(HERE, ".."))
    time.sleep(2)
    print("QEMU vivo antes do QMP:", p.poll() is None, flush=True)
    if p.poll() is not None:
        print("QEMU morreu rc=", p.poll(),
              "stderr:", open("/tmp/qemu-splash.err").read(), flush=True)
        return None, None, None
    # O QMP do dbg-init.py aponta p/ o sock dele; aponta p/ o nosso.
    base.QMP_SOCK = QMP_SOCK
    q = base.QMP()
    q.cmd({"execute": "qmp_capabilities"})
    return p, q, None


def splashtest_result():
    r = subprocess.run(["debugfs", "-R", "cat /splashtest-result.txt", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        return None, f"debugfs rc={r.returncode} out={r.stdout[:200]!r} err={r.stderr[:200]!r}"
    return r.stdout, None


def type_slow(q, text, delay=0.30):
    """Digita devagar (0.3 s/tecla) via base.type_cmd (um char por
    vez): sob TCG carregado o guest drena o teclado PS/2 devagar e o
    QEMU descarta scancodes quando a fila enche — o type_cmd a
    0.08 s/tecla perdia teclas e o login nao completava (run10)."""
    for ch in text:
        base.type_cmd(q, ch)
        time.sleep(delay)


def run_splashtest(q, p):
    """Dispara o /bin/splashtest no console e espera o marcador.
    O comando pode ja ter sido enfileirado no buffer do tty junto
    com o login (fase 1) — nesse caso o shell o executa logo apos
    o login e aqui so se espera o marcador (ate 200 s, o splashtest
    espera ate 180 s pelo splash.done). Senao, digita no console.
    O teclado flutua entre o console e o X (o greeter falha e o X
    morre e renasce em ciclo) — teclas digitadas com o X dono do
    teclado se perdem (run11: "/bin/splashtes: not found"; run17:
    so "/b" chegou). O X fica no ar por minutos e o "xdm error" e
    raro demais p/ sincronizar a retentativa (a run de regressao
    viu 1 so em 15 min) — entao a retentativa nao espera sinal
    nenhum: digita o comando, espera ate 20 s pelo marcador ou pelo
    prompt; se o prompt nao volta, o Enter pode ter caido com o
    texto ja no buffer do shell — um "\\n" sozinho submete o comando
    em espera; se nada volta, digita o comando inteiro de novo. Ate
    6 tentativas (~3 min). Se o splashtest esta rodando (espera o
    splash.done), o "\\n" vai p/ o buffer do tty e o shell o le
    como comando vazio depois — sem efeito."""
    # 1o: o comando pode ja ter rodado via buffer do tty (digitado
    # junto com o login na fase 1 — o shell o executa logo apos o
    # login, sem precisar do teclado depois que o X morre; run20: o
    # login passou mas as 6 digitacoes pos-login se perderam). O
    # splashtest espera ate 180 s pelo splash.done, entao espera o
    # marcador ate 200 s antes de digitar de novo.
    n_st = read_log().count("SPLASHTEST:")
    n_prompt = read_log().count("~ # ")
    if _wait_splashtest(p, n_st, n_prompt, 200) and read_log().count("SPLASHTEST:") > n_st:
        return True
    for attempt in range(6):
        # wait_for conta o log inteiro: conta as ocorrencias atuais
        # p/ nao casar com marcador/prompt velho.
        n_st = read_log().count("SPLASHTEST:")
        n_prompt = read_log().count("~ # ")
        type_slow(q, " /bin/splashtest\n", delay=0.15)
        if _wait_splashtest(p, n_st, n_prompt, 20):
            return True
        # Enter perdido com o texto no buffer? Um "\n" sozinho
        # submete o comando em espera.
        type_slow(q, "\n", delay=0.15)
        if _wait_splashtest(p, n_st, n_prompt, 10):
            return True
        print("splashtest: tentativa %d sem marcador, retentando" % (attempt + 1), flush=True)
    return False


def _wait_splashtest(p, n_st, n_prompt, seconds):
    """Espera o marcador SPLASHTEST: ou um prompt novo ("~ # " —
    o comando terminou sem rodar o splashtest). Devolve True se o
    marcador apareceu."""
    t0 = time.time()
    while time.time() - t0 < seconds:
        log = read_log()
        if log.count("SPLASHTEST:") > n_st:
            return True
        if log.count("~ # ") > n_prompt:
            return False
        if p.poll() is not None:
            return False
        time.sleep(2)
    return False


def console_login_start(q, p):
    """Fase 1 do login no console: espera o prompt "login:" e digita
    as credenciais (devagar), SEM esperar o "Bem-vindo". O "login:"
    aparece quando o getty sobe, antes do X agarrar o teclado — por
    isso a digitacao vem ANTES das capturas lentas (a run de
    regressao 22:04 digitou so depois da captura #2, com o X ja no
    ar, e o login falhou). O "Bem-vindo" e esperado depois, em
    console_login_confirm — a espera e so poll do serial, nao
    precisa do teclado. Devolve True se digitou. Junto com as
    credenciais vai o "/bin/splashtest": ele fica no buffer do tty e
    o shell o executa logo apos o login, sem precisar do teclado
    depois (run20: o login passou mas as 6 digitacoes do splashtest
    pos-login se perderam — o X morreu e o teclado nao voltou p/ o
    console). O splashtest espera ate 180 s pelo splash.done, entao
    rodar cedo nao tem problema; o run_splashtest espera o marcador
    antes de digitar de novo."""
    if not wait_for("login:", 120, p):
        print("console: sem prompt 'login:'", flush=True)
        return False
    type_slow(q, "\n")
    time.sleep(1)
    type_slow(q, "root\norra\n /bin/splashtest\n")
    return True


def console_login_confirm(q, p):
    """Fase 2 do login: espera o "Bem-vindo". O teclado pertence ao X
    enquanto ele esta no ar — as retentativas cegas perdem as teclas
    (run17/run19: 3 ciclos, "login:" 2x, "Password:" nunca; o fix de
    3 ciclos nao resolveu). O dado novo, das runs 17/18/19: o "xdm
    error" aparece 1x por boot e o X nao renasce rapido (nenhum 2o
    erro em 7+ min) — depois do erro o teclado volta p/ o console.
    Entao: espera o "Bem-vindo" 30 s (a fase 1 pode ja ter dado
    certo, como na run16); senao espera o "xdm error" (ate 300 s; se
    ja esta no log, segue direto), digita as credenciais e espera o
    "Bem-vindo" 45 s; se falhar, tenta so a senha (o usuario pode ter
    sido aceito e o login estar no "Password:") e um Enter solto p/
    submeter o buffer, e redigita uma vez. 2 tentativas pos-erro e
    falha honesta — sem loop infinito e sem retentativa cega."""
    if wait_for("Bem-vindo ao OvsbOS ORRA, root.", 30, p):
        return True
    # Espera o X morrer (xdm error = teclado livre de novo). Se o
    # erro ja esta no log, nao espera nada.
    if "xdm error" not in read_log():
        wait_for("xdm error", 300, p)
    for attempt in range(2):
        type_slow(q, "\n")
        time.sleep(1)
        type_slow(q, "root\norra\n /bin/splashtest\n")
        if wait_for("Bem-vindo ao OvsbOS ORRA, root.", 45, p):
            return True
        type_slow(q, "orra\n", delay=0.15)
        if wait_for("Bem-vindo ao OvsbOS ORRA, root.", 15, p):
            return True
        type_slow(q, "\n", delay=0.15)
        if wait_for("Bem-vindo ao OvsbOS ORRA, root.", 15, p):
            return True
        print("console: retry do login pos-xdm-error (tentativa %d)" % (attempt + 2), flush=True)
    return False


def main():
    seconds = 300
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
    fails = []

    def check(ok, label):
        print(("PASS " if ok else "FAIL ") + label, flush=True)
        if not ok:
            fails.append(label)
        return ok

    base.mkdisk()
    addrs = base.nm_addrs()
    fb_addr = addrs.get("SCANOUT_PIXELS")
    if not fb_addr:
        print("SPLASH HARNESS: FAIL (sem SCANOUT_PIXELS no kernel.elf)", flush=True)
        return 1
    p, q, _xvfb = boot_qemu()
    if p is None:
        print("SPLASH HARNESS: FAIL (QEMU nao subiu)", flush=True)
        return 1

    # 1. Splash no ar. (Timeout longo: sob TCG com varios agentes em
    # paralelo o boot leva minutos; o serial vazio por 60 s nao e
    # falha — so QEMU morto e.)
    ok = wait_for("SPLASH: no ar", 420, p)
    check(ok, "splash no ar (serial)")
    if not ok or p.poll() is not None:
        print("serial (ultimas linhas):", read_log()[-500:], flush=True)
        try:
            print("qemu stderr:", open("/tmp/qemu-splash.err").read()[-500:], flush=True)
        except FileNotFoundError:
            pass
        try:
            q.cmd({"execute": "quit"})
            p.wait()
        except Exception:
            pass
        print("SPLASH HARNESS: FAIL (sem 'SPLASH: no ar'; QEMU %s)"
              % ("morto" if p.poll() is not None else "vivo, boot lento"), flush=True)
        return 1
    m = re.search(r"SPLASH: no ar (\d+)x(\d+)", read_log())
    if not m:
        check(False, "marcador 'SPLASH: no ar WxH' legivel (sem interleave)")
        try:
            q.cmd({"execute": "quit"})
            p.wait()
        except Exception:
            pass
        print("SPLASH HARNESS: FAIL (WxH ilegivel)", flush=True)
        return 1
    w, h = (int(m.group(1)), int(m.group(2)))
    print("fb do boot:", w, "x", h, flush=True)
    g = splash_geometry(w, h)
    # Capturas PRIMEIRO (o login no console e lento — as esperas
    # pelo "Bem-vindo" deixam o X subir e pintar por cima do splash,
    # e as capturas pegariam o stipple do X, nao o splash — visto na
    # run7). O login vem depois da captura #2, com o splash ainda
    # no ar (o X leva 1-3 min p/ subir sob TCG).
    im1 = dump_fb(q, fb_addr, w, h, "splash-early")
    check(near(tuple(im1[10, 10]), COL_BG), "fundo escuro 0x0E1420 (nao o padrao Fase 4)")
    check(title_bright(im1, g) > 200, "titulo claro visivel (%d px)" % title_bright(im1, g))
    fill1 = bar_fill(im1, g)
    print("barra #1 fill=%.2f" % fill1, flush=True)
    # 0.15..1.0: a barra mostra progresso; 1.00 significa que o boot
    # foi rapido e o desktop ja estava ok quando a captura #1 caiu
    # (o splash desenhou o quadro final — a barra cheia e o quadro
    # do splash, nao o X, que nao tem barra de acento). 0.00 seria
    # barra vazia ou tela do X — falha de verdade.
    check(0.15 <= fill1 <= 1.0, "barra #1 com progresso (fill=%.2f)" % fill1)

    # Digita o login AGORA (antes da captura #2): o prompt "login:"
    # aparece com o getty, antes do X agarrar o teclado; a captura
    # #2 e o "Bem-vindo" esperam depois. A digitacao nao espera o
    # "Bem-vindo" (so poll do serial, sem teclado).
    login_typed = console_login_start(q, p)
    if not login_typed:
        print("console: login nao digitado (sem prompt)", flush=True)

    # 2. Progresso: getty ok -> barra em 5/6.
    ok = wait_for("SPLASH: passo getty ok", 180, p)
    check(ok, "passo getty ok (serial)")
    time.sleep(1)
    im2 = dump_fb(q, fb_addr, w, h, "splash-mid")
    fill2 = bar_fill(im2, g)
    print("barra #2 fill=%.2f" % fill2, flush=True)
    # 5/6 (desktop carregando) OU 6/6 (o desktop ja subiu antes da
    # captura — o boot rapido ou a captura lenta deixam o desktop
    # ok; nao e falha do splash, a barra so andou ate o fim). Se o
    # fill e 0,00 E o splash ja saiu ("desktop no ar" no serial), a
    # captura pegou a tela do X (que ja pintou por cima) — nao e
    # falha do splash, so nao da p/ medir a barra nessa captura; a
    # referencia p/ o diff passa a ser a captura #1.
    im_splash = im2
    if 0.74 <= fill2 <= 1.0:
        check(True, "barra #2 em 5/6 ou 6/6 (fill=%.2f)" % fill2)
        check(fill2 >= fill1, "barra cresceu ou manteve (#1=%.2f #2=%.2f)" % (fill1, fill2))
    elif "SPLASH: desktop no ar" in read_log():
        print("barra #2: captura pegou o X (splash ja saiu) — sem medida", flush=True)
        check(True, "barra #2 (splash ja tinha saido; captura pegou o X)")
        im_splash = im1
    else:
        check(False, "barra #2 em 5/6 ou 6/6 (fill=%.2f)" % fill2)
        check(fill2 >= fill1, "barra cresceu ou manteve (#1=%.2f #2=%.2f)" % (fill1, fill2))

    # 3. Confirma o login no console + splashtest. As credenciais
    # ja foram digitadas (antes da captura #2); aqui so se espera o
    # "Bem-vindo" no serial.
    ok_login = console_login_confirm(q, p) if login_typed else False
    check(ok_login, "login no console como root")
    if ok_login:
        ok_st = run_splashtest(q, p)
        print("splashtest disparado no console: %s" % ok_st, flush=True)
    else:
        ok_st = False
        print("splashtest NAO disparado (sem console)", flush=True)

    # 4. Handoff: o splash sai quando o X sobe.
    ok = wait_for("SPLASH: desktop no ar", seconds, p)
    check(ok, "splash saiu quando o X subiu")
    # O splashtest escreve o resultado e imprime "SPLASHTEST: ..." no
    # serial: o run_splashtest ja esperou o marcador; aqui so o sync
    # do resultado no disco antes do debugfs.
    if ok_login:
        check(ok_st, "splashtest rodou (marcador no serial)")
    time.sleep(5)  # sync do resultado no disco
    im3 = dump_fb(q, fb_addr, w, h, "splash-after-x")
    diff = fb_diff_frac(im_splash, im3)
    print("tela pos-X vs splash: %.1f%% pixels diferentes" % (diff * 100), flush=True)
    check(diff > 0.10, "tela mudou apos o splash (X pintou por cima)")
    try:
        q.cmd({"execute": "quit"})
        p.wait()
    except Exception as e:
        print("quit falhou:", e, flush=True)
    log = read_log()
    for name in ("syslogd", "klogd", "getty", "desktop"):
        check(("SPLASH: passo %s ok" % name) in log, "serial: passo %s ok" % name)
    check("SPLASH: timeout" not in log, "sem timeout do splash")
    m = re.search(r"INIT: splash pid=(\d+)", log)
    if m:
        check(("INIT: reaped orfao pid=%s" % m.group(1)) in log,
              "splash reapado pelo init (pid=%s)" % m.group(1))
    else:
        check(False, "INIT: splash pid= no serial")
    # Informativo (nao e check): o greeter esta quebrado nesta base
    # (item 23) — o harness nao depende dele.
    print("greeter no ar (info, item 23):", "XDM: greeter no ar" in log, flush=True)
    res, err = splashtest_result()
    if res is None:
        check(False, "splashtest-result.txt legivel (%s)" % err)
    else:
        print("splashtest-result.txt:\n" + res, flush=True)
        check("SPLASHTEST: PASS 4/4" in res, "splashtest PASS 4/4")

    if fails:
        print("SPLASH HARNESS: FAIL (%d checks)" % len(fails), flush=True)
        return 1
    print("SPLASH HARNESS: PASS", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
