#!/usr/bin/env python3
# SUITE-ISO: custom
"""dbg-cleaniso.py — validacao do item 36 (ISO limpa, Fase 9).

A ISO final nao embute os programas de teste no initramfs (so o
build de dev, `make dev`, com a feature `dev-tests` do kernel).
Prova em dois boots no MESMO disco ext2 (o /home persiste):

Boot A (ISO dev): `cleanisotest dev` (exige todos os testes
  presentes + programas do sistema presentes) + `cleanisotest
  install` (copia o proprio binario p/ /home/cleanisotest).
Boot B (ISO limpa, mesmo disco): `/home/cleanisotest clean`
  (exige NENHUM teste presente + programas do sistema presentes).

O veredito de cada boot vai p/ /home/cleaniso-result.txt (o
cleanisotest faz sync) e o harness le no host via debugfs, igual
ao toolstest-result.txt do dbg-tools.py.

Modo --mode clean sozinho (sem o boot A): o disco nao tem o
cleanisotest, entao o harness digita um one-liner do busybox ash
no st que testa 6 nomes de teste (ausentes) + 6 do sistema
(presentes) e escreve o mesmo arquivo de resultado.

Uso: python3 tests/dbg-cleaniso.py [--mode dev|clean|both]
     [--dev-iso PATH] [--clean-iso PATH] [--seconds N]

  --dev-iso   ISO de dev (padrao: build/ovsbos-orra-dev.iso)
  --clean-iso ISO limpa (padrao: build/ovsbos-orra.iso)
  Para gerar as duas:
    make dev && cp build/ovsbos-orra.iso build/ovsbos-orra-dev.iso && make

Reusa o boot/QMP/disco do dbg-init.py (mesmo QEMU: qemu-xhci +
usb-kbd + usb-mouse + pendrive usb-storage 16M, virtio-blk disco ext2
64M, AC97, virtio-net user).
"""

import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
# dbg-init.py tem hifen no nome: importa pelo caminho do arquivo.
import importlib.util
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "cleaniso")
os.makedirs(OUT, exist_ok=True)
WAV_A = os.path.join(OUT, "cleaniso-a.wav")
WAV_B = os.path.join(OUT, "cleaniso-b.wav")

# Nomes de teste sondados pelo one-liner do modo clean sozinho
# (mesmos da lista DEV_ONLY do cleanisotest.c, amostra).
PROBE_DEV = ("addrtest", "toolstest", "egl-test", "logintest",
             "pkgtest", "cleanisotest")
PROBE_KEEP = ("shell", "init", "st", "fvwm", "xfocus", "login",
              "mkfs.ext2")


def read_result():
    """Le /home/cleaniso-result.txt do disco ext2 (host, via debugfs).
    Devolve (linhas, resumo) ou (None, motivo)."""
    r = subprocess.run(["debugfs", "-R", "cat /cleaniso-result.txt", base.DISK],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        return None, f"debugfs rc={r.returncode} out={r.stdout[:200]!r} err={r.stderr[:200]!r}"
    lines = r.stdout.splitlines()
    verdict = [l for l in lines if l.startswith("CLEANISO-OK")
               or l.startswith("CLEANISO-FAIL")]
    return lines, verdict


def check_result(want, label):
    """Confere o arquivo de resultado: tem que ter o veredito `want`."""
    lines, verdict = read_result()
    print(f"RESULTADO {label} (arquivo):", verdict, flush=True)
    if lines is None:
        print(f"RESULTADO {label}: FAIL ({verdict})", flush=True)
        return False
    for l in lines:
        print(f"  {label}: {l}", flush=True)
    ok = any(v == want for v in verdict)
    print(f"RESULTADO {label}: {'PASS' if ok else 'FAIL'} (quer {want!r})",
          flush=True)
    return ok


def boot_dev(seconds, dev_iso):
    """Boot A: ISO dev + cleanisotest dev + install p/ /home."""
    print("=== BOOT A: ISO dev + cleanisotest dev ===", flush=True)
    p, q, xvfb = base.boot(base.nm_addrs()["SCANOUT_PIXELS"], seconds,
                           WAV_A, iso=dev_iso, greeter_seconds=1200,
                           headless=True)
    if p is None:
        print("BOOT A: FAIL (desktop nao subiu)", flush=True)
        return False
    # A 1a tecla pode se perder sob TCG: um echo curto absorve.
    base.type_cmd(q, "echo ok\n")
    time.sleep(3)
    base.type_cmd(q, "cleanisotest dev\n")
    time.sleep(15)
    base.type_cmd(q, "cleanisotest install\n")
    time.sleep(10)
    base.shutdown(p, q, xvfb, expect_exc=0)
    return check_result("CLEANISO-OK dev", "boot A")


def boot_clean(seconds, clean_iso, use_installed=True):
    """Boot B: ISO limpa. Com use_installed=True roda o cleanisotest
    copiado p/ /home no boot A; senao, sonda via busybox ash."""
    print("=== BOOT B: ISO limpa ===", flush=True)
    p, q, xvfb = base.boot(base.nm_addrs()["SCANOUT_PIXELS"], seconds,
                           WAV_B, iso=clean_iso, greeter_seconds=1200,
                           headless=True)
    if p is None:
        print("BOOT B: FAIL (desktop nao subiu)", flush=True)
        return False
    base.type_cmd(q, "echo ok\n")
    time.sleep(3)
    if use_installed:
        base.type_cmd(q, "/home/cleanisotest clean\n")
        time.sleep(15)
    else:
        probe = ("for f in " + " ".join(PROBE_DEV) +
                 "; do test -e /bin/$f && echo PRESENT-$f || echo ABSENT-$f; "
                 "done > /home/cleaniso-result.txt\n")
        base.type_cmd(q, probe)
        time.sleep(10)
        keep = ("for f in " + " ".join(PROBE_KEEP) +
                "; do test -e /bin/$f && echo KEEP-$f || echo MISSING-$f; "
                "done >> /home/cleaniso-result.txt\n")
        base.type_cmd(q, keep)
        time.sleep(10)
        base.type_cmd(q, "echo CLEANISO-OK clean-probe >> "
                         "/home/cleaniso-result.txt\n")
        time.sleep(5)
        base.type_cmd(q, "sync\n")
        time.sleep(5)
    base.shutdown(p, q, xvfb, expect_exc=0)
    if use_installed:
        return check_result("CLEANISO-OK clean", "boot B")
    lines, verdict = read_result()
    if lines is None:
        print("RESULTADO boot B: FAIL (sem arquivo)", flush=True)
        return False
    for l in lines:
        print(f"  boot B: {l}", flush=True)
    bad = [l for l in lines if l.startswith("PRESENT-")
           or l.startswith("MISSING-")]
    ok = not bad and any(l == "CLEANISO-OK clean-probe" for l in lines)
    print("RESULTADO boot B (probe):", "PASS" if ok else f"FAIL {bad}",
          flush=True)
    return ok


def main():
    seconds = 300
    mode = "both"
    dev_iso = os.path.join(HERE, "..", "build", "ovsbos-orra-dev.iso")
    clean_iso = os.path.join(HERE, "..", "build", "ovsbos-orra.iso")
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        elif a == "--mode":
            mode = sys.argv[i + 1]
        elif a == "--dev-iso":
            dev_iso = sys.argv[i + 1]
        elif a == "--clean-iso":
            clean_iso = sys.argv[i + 1]
    need = {"both": ("dev", "limpa"), "dev": ("dev",), "clean": ("limpa",)}
    for label, path in (("dev", dev_iso), ("limpa", clean_iso)):
        if label in need.get(mode, ()) and not os.path.exists(path):
            print(f"ISO {label} nao existe: {path}", flush=True)
            print("Gere as duas: make dev && cp build/ovsbos-orra.iso "
                  "build/ovsbos-orra-dev.iso && make", flush=True)
            return 1
    addrs = base.nm_addrs()
    print("SCANOUT_PIXELS =", hex(addrs["SCANOUT_PIXELS"]), flush=True)
    ok = True
    if mode in ("both", "dev"):
        base.mkdisk(False)
        ok = boot_dev(seconds, dev_iso) and ok
    if mode in ("both", "clean"):
        if mode == "clean":
            base.mkdisk(False)
        ok = boot_clean(seconds, clean_iso,
                        use_installed=(mode == "both")) and ok
    print("CLEANISO FINAL:", "PASS" if ok else "FAIL", flush=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
