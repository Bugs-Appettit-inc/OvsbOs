#!/usr/bin/env python3
# SUITE: extra
# SUITE-OK: RESULTADO bigexec: PASS
"""Loader com streaming (2026-12-10): execve de binario GRANDE a partir do /home.

Prova: um ELF estatico com ~100 MB em .rodata (maior que o teto antigo
VFS_EXEC_MAX de 48 MiB e maior que o heap do kernel de 96 MiB) tem que
rodar no guest e imprimir o marcador, com EXC 0. Sem o fix, o execve
virava ENOENT (`/home/surf: not found` no caso do Surf, 161 MB).

Disco: build/bigexec-disk.img, ext2 de 2 GiB, gerado aqui (truncate +
mke2fs -t ext2 -d <stage>): o stage e o bigbin compilado no host
(gcc -static, tests/bigbin.c) + o script de corrida. O disco
versionado de 64 MiB (disk/ovsbos-disk.img) NAO muda.

Fluxo no guest (st, como root, padrao dos demais harnesses):
  1) mount /dev/vda /home (fallback: desde o item 23 o init ja monta
     o /home no boot; se ja estiver montado o mount so devolve erro)
  2) sh /home/run-bigexec.sh  (o script roda o bigbin, grava a saida
     e o rc em /home/*.txt e faz sync — os comandos com `>` e `$`
     ficam no arquivo, nao sao digitados via QMP)
  3) poll no host via debugfs ate /bigbin-rc.txt aparecer (o load de
     100 MB sob TCG leva minutos) ou o teto de 900 s.
Veredito no host: debugfs cat /bigbin-out.txt == "BIGBIN OK ..." e
/bigbin-rc.txt == "bigbin rc=0", com EXC 0 no serial.

Uso: python3 tests/dbg-bigexec.py [--seconds N] [--headless]
"""
import importlib.util
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("dbg_init", os.path.join(HERE, "dbg-init.py"))
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OUT = os.path.join(HERE, "..", "prints", "bigexec")
os.makedirs(OUT, exist_ok=True)
WAV = os.path.join(OUT, "bigexec-a.wav")

ROOT = os.path.dirname(HERE)
STAGE = os.path.join(ROOT, "build", "bigexec-stage")
BIGBIN_DISK = os.path.join(ROOT, "build", "bigexec-disk.img")
DISK_SIZE = "2G"

RUN_SH = """#!/bin/sh
# Roda o binario grande e registra saida + rc no /home (lidos no
# host via debugfs). O sync no fim garante os arquivos no disco.
/home/bigbin > /home/bigbin-out.txt 2>&1
echo "bigbin rc=$?" > /home/bigbin-rc.txt
sync
"""


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", "cat %s" % path, BIGBIN_DISK],
                       capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""


def vaddr_ok(va):
    """Espelho do vaddr_ok do kernel (elf.rs): o segmento tem que
    caber no espaco de usuario, fora de arenas/kernel/MMIO."""
    return (va >= 0x00400000 and va < 0x40000000
            and not 0x04000000 <= va < 0x08000000
            and not 0x08000000 <= va < 0x10000000
            and not 0x3F800000 <= va < 0x40000000)


def check_layout(path):
    """Confere no host que todos os PT_LOAD passam no vaddr_ok.
    Com readelf -W cada phdr e uma linha so: LOAD Offset
    VirtAddr PhysAddr FileSiz MemSiz Flg Align."""
    r = subprocess.run(["readelf", "-W", "-l", path],
                       capture_output=True, text=True)
    ok = True
    for line in r.stdout.splitlines():
        parts = line.split()
        if len(parts) < 6 or parts[0] != "LOAD":
            continue
        vaddr = int(parts[2], 16)
        memsz = int(parts[5], 16)
        if memsz == 0:
            continue
        if not vaddr_ok(vaddr) or not vaddr_ok(vaddr + memsz - 1):
            print("LAYOUT REJEITADO: LOAD vaddr=0x%x memsz=0x%x"
                  % (vaddr, memsz), flush=True)
            ok = False
    print("layout vaddr_ok:", "OK" if ok else "FAIL", flush=True)
    return ok


def mkdisk_bigexec():
    """Compila o bigbin no host e cria o disco de 2 GiB com o stage.
    Tamanho em MiB via ORRA_BIGBIN_MB (padrao 100)."""
    mb = int(os.environ.get("ORRA_BIGBIN_MB", "100"))
    os.makedirs(STAGE, exist_ok=True)
    bigbin = os.path.join(STAGE, "bigbin")
    src = os.path.join(HERE, "bigbin.c")
    # O .s e gerado aqui (o .fill depende do tamanho): o arquivo
    # versionado tests/bigbin-data.s e o padrao de 100 MB.
    data = os.path.join(STAGE, "bigbin-data.s")
    nbytes = mb * 1024 * 1024
    with open(data, "w") as f:
        f.write("\t.section .rodata\n\t.globl big\n\t.type big, @object\n"
                "big:\n\t.fill %d, 1, 0x5A\n\t.size big, %d\n\n"
                "\t.section .note.GNU-stack,\"\",@progbits\n"
                % (nbytes, nbytes))
    r = subprocess.run(["gcc", "-static", "-O2", "-DBIGBIN_MB=%d" % mb,
                        # Base alta (0x28000000), como o Surf (0x37000000):
                        # um binario estatico padrao carrega o .rodata em
                        # 0x47f000 e um segmento de 60+ MB cruza a arena
                        # 0x04000000..0x08000000 — o vaddr_ok do loader
                        # rejeita (correto: o segmento pisaria nas
                        # stacks/mmap). Com a base alta o span de ~105 MB
                        # cabe em 0x28000000..0x2E900000, fora de arenas,
                        # kernel e MMIO.
                        "-Wl,-Ttext-segment=0x28000000",
                        "-o", bigbin, src, data],
                       capture_output=True, text=True)
    if r.returncode != 0:
        print("gcc -static falhou:", r.stderr[-500:], flush=True)
        return False
    size = os.path.getsize(bigbin)
    print("bigbin:", bigbin, size, "bytes (%d MiB)" % mb, flush=True)
    if size < (mb - 10) * 1024 * 1024:
        print("bigbin pequeno demais (esperado ~%d MB):" % mb, size, flush=True)
        return False
    # Checagem no host: todos os PT_LOAD tem que passar no vaddr_ok
    # do kernel (senao o loader rejeita e o harness falha sem que o
    # streaming tenha nada a ver com isso).
    if not check_layout(bigbin):
        return False
    with open(os.path.join(STAGE, "run-bigexec.sh"), "w") as f:
        f.write(RUN_SH)
    if os.path.exists(BIGBIN_DISK):
        os.remove(BIGBIN_DISK)
    subprocess.run(["truncate", "-s", DISK_SIZE, BIGBIN_DISK], check=True)
    r = subprocess.run(["mke2fs", "-t", "ext2", "-d", STAGE,
                        "-F", "-q", BIGBIN_DISK], capture_output=True, text=True)
    print("mke2fs rc:", r.returncode, (r.stderr or "").strip().splitlines()[-1:],
          flush=True)
    assert r.returncode == 0
    print("disco criado:", BIGBIN_DISK, os.path.getsize(BIGBIN_DISK),
          "bytes", flush=True)
    # O pendrive que o base.boot anexa tem que existir.
    if not os.path.exists(base.STICK):
        subprocess.run(["truncate", "-s", "16M", base.STICK], check=True)
    return True


def main():
    seconds = 900
    headless = False
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--headless":
            headless = True
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    if not mkdisk_bigexec():
        print("RESULTADO bigexec: FAIL (sem disco)", flush=True)
        return
    base.DISK = BIGBIN_DISK
    p, q, xvfb = base.boot(fb, seconds, WAV, headless=headless)
    if p is None:
        print("RESULTADO bigexec: FAIL (desktop nao subiu)", flush=True)
        return
    # Monta o /home e roda o script. 2x: a 1a tecla pode se perder sob TCG.
    # Deteccao de digitacao perdida: o `>` do script cria o
    # /bigbin-out.txt ANTES do binario rodar (o redirect do shell)
    # — se o arquivo nao existe em 180 s, a digitacao se perdeu
    # e a tentativa re-digita (em vez de esperar os 900 s do poll
    # olhando um rc que nunca vira). O rc so aparece quando o
    # binario termina (o load de 100 MB sob TCG leva minutos).
    def out_exists():
        r = subprocess.run(["debugfs", "-R", "stat /bigbin-out.txt",
                            BIGBIN_DISK],
                           capture_output=True, text=True)
        return r.returncode == 0

    for _attempt in range(2):
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(3)
        base.type_cmd(q, "sh /home/run-bigexec.sh\n")
        # Poll ate o rc aparecer — teto 900 s por tentativa, com
        # saida rapida se a digitacao se perdeu (sem out em 180 s).
        rc = ""
        started = False
        for _ in range(45):
            time.sleep(20)
            rc = debugfs_cat("/bigbin-rc.txt")
            if "bigbin rc=" in rc:
                break
            if not started and out_exists():
                started = True
            if not started and _ >= 8:
                print("sem sinal de execucao em 180 s, re-digitando...",
                      flush=True)
                break
        if "bigbin rc=" in rc:
            break
        if started:
            print("exec iniciou mas o rc nao veio, repetindo...", flush=True)
        else:
            print("tentativa sem exec, repetindo...", flush=True)
    base.type_cmd(q, "sync\n")
    time.sleep(3)
    # O dump do fb usa screendump (precisa de display): sem ele no
    # modo headless — o veredito vem do debugfs + serial, nao do fb.
    if not headless:
        base.dump_fb(q, fb, "-A-bigexec")
    log = base.shutdown(p, q, xvfb, expect_exc=0)
    out = debugfs_cat("/bigbin-out.txt")
    rc = debugfs_cat("/bigbin-rc.txt")
    print("bigbin-out.txt:", repr(out), flush=True)
    print("bigbin-rc.txt:", repr(rc), flush=True)
    exc = log.count("EXC vec")
    print("EXC count:", exc, flush=True)
    ok = "BIGBIN OK" in out and "bigbin rc=0" in rc and exc == 0
    print("RESULTADO bigexec:", "PASS" if ok else "FAIL", flush=True)


if __name__ == "__main__":
    main()
