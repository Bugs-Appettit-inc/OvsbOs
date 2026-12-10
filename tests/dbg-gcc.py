#!/usr/bin/env python3
# SUITE: core
# SUITE-OK: RESULTADO gcc: PASS
"""Item 21 (Xande): GCC 13.3.0 dentro do ORRA.

Prova: compilar um "hello world" em C DENTRO do guest com o GCC que
vive no disco e rodar o binario — tudo observavel no guest, com o
veredito lido no host via debugfs.

Disco: build/gcc-disk.img, ext2 de 2 GiB, gerado aqui (truncate +
mke2fs -t ext2 -d <stage>/home): o stage e a saida de
tools/i21-gcc/build-gcc.sh (prefix /home/gcc). O disco versionado de
64 MiB (disk/ovsbos-disk.img) NAO muda; o disco do GCC vive em
build/ (fora do git) e e recriado a cada run.
Pre-requisito: o stage tem que existir (build-i21/stage/home/gcc).
Se faltar, o harness falha explicando como gerar.

Fluxo no guest (st, como root, padrao dos demais harnesses):
  1) mount /dev/vda /home (fallback: desde o item 23 o init ja monta
     o /home no boot; se ja estiver montado o mount so devolve erro)
  2) /home/gcc/bin/gcc --version  (caminho absoluto: o shell do ORRA
     passa envp fixo aos filhos e nao tem export; PATH nao e confiavel)
  3) /home/gcc/bin/gcc -static -o /home/hello /home/hello.c
  4) /home/hello > /home/hello-out.txt  (prova que o binario gerado roda)
  6) sync
Veredito no host: debugfs cat /hello-out.txt == "Hello, ORRA!\\n"
e debugfs ls mostrando /home/hello (ELF). O `gcc --version` e a
compilacao sao o teste do cc1/as/ld (o cc1 e o binario grande: ver
VFS_EXEC_MAX no rascunho do item 21).

Uso: python3 tests/dbg-gcc.py [--seconds N] [--headless]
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

OUT = os.path.join(HERE, "..", "prints", "gcc")
os.makedirs(OUT, exist_ok=True)
WAV = os.path.join(OUT, "gcc-a.wav")

ROOT = os.path.dirname(HERE)
STAGE_HOME = os.path.join(ROOT, "build-i21", "stage", "home")
GCC_DISK = os.path.join(ROOT, "build", "gcc-disk.img")
DISK_SIZE = "2G"

DIAG_SH = """#!/bin/sh
# Diagnostico item 21 (run 2: collect2 morre com EFAULT no execv).
# cc1 manual = 19 args, collect2 manual = 21 args, collect2-few = 2 args.
/home/gcc/libexec/gcc/x86_64-linux-musl/13.3.0/cc1 -quiet -iprefix /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/ -isysroot /home/gcc /home/hello.c -quiet -dumpdir /home/hello- -dumpbase hello.c -dumpbase-ext .c -mtune=generic -march=x86-64 -o /tmp/hello.s > /home/diag-cc1.txt 2>&1
echo "cc1 rc=$?" > /home/diag-cc1-rc.txt
ls -l /tmp/hello.s >> /home/diag-cc1.txt 2>&1
cp /tmp/hello.s /home/hello.s 2>/dev/null
/home/gcc/bin/as -o /tmp/hello.o /tmp/hello.s > /home/diag-as.txt 2>&1
echo "as rc=$?" > /home/diag-as-rc.txt
ls -l /tmp/hello.o >> /home/diag-as.txt 2>&1
cp /tmp/hello.o /home/hello.o 2>/dev/null
/home/gcc/bin/readelf -h /tmp/hello.o > /home/diag-readelf.txt 2>&1
echo "readelf rc=$?" > /home/diag-readelf-rc.txt
/home/gcc/libexec/gcc/x86_64-linux-musl/13.3.0/collect2 --sysroot=/home/gcc -m elf_x86_64 -static -o /home/hello2 /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/../../../crt1.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/../../../crti.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtbeginT.o -L/home/gcc/lib/gcc/x86_64-linux-musl/13.3.0 -L/home/gcc/lib/gcc -L/home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/../../.. -L/home/gcc/lib /tmp/hello.o --start-group -lgcc -lc --end-group /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtend.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/../../../crtn.o > /home/diag-collect2.txt 2>&1
echo "collect2 rc=$?" > /home/diag-collect2-rc.txt
ls -l /home/hello2 >> /home/diag-collect2.txt 2>&1
/home/gcc/bin/ld --sysroot=/home/gcc -m elf_x86_64 -static -o /home/hello-ld /home/gcc/lib/crt1.o /home/gcc/lib/crti.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtbeginT.o -L/home/gcc/lib/gcc/x86_64-linux-musl/13.3.0 -L/home/gcc/lib/gcc -L/home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/../../.. -L/home/gcc/lib /tmp/hello.o --start-group -lgcc -lc --end-group /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtend.o /home/gcc/lib/crtn.o > /home/diag-ld.txt 2>&1
echo "ld rc=$?" > /home/diag-ld-rc.txt
ls -l /home/hello-ld >> /home/diag-ld.txt 2>&1
# Bisecao do "file truncated": qual entrada o ld nao consegue ler?
/home/gcc/bin/ar t /home/gcc/lib/libc.a > /home/diag-ar-libc.txt 2>&1
echo "ar-libc rc=$?" > /home/diag-ar-libc-rc.txt
/home/gcc/bin/ar t /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/libgcc.a > /home/diag-ar-libgcc.txt 2>&1
echo "ar-libgcc rc=$?" > /home/diag-ar-libgcc-rc.txt
ls -l /home/gcc/lib/libc.a /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/libgcc.a > /home/diag-libs-ls.txt 2>&1
/home/gcc/bin/ld --sysroot=/home/gcc -m elf_x86_64 -static -o /home/t1 /home/gcc/lib/crt1.o /home/gcc/lib/crti.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtbeginT.o /tmp/hello.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtend.o /home/gcc/lib/crtn.o > /home/diag-ld-t1.txt 2>&1
echo "ld-t1 rc=$?" > /home/diag-ld-t1-rc.txt
/home/gcc/bin/ld --sysroot=/home/gcc -m elf_x86_64 -static -o /home/t2 /home/gcc/lib/crt1.o /home/gcc/lib/crti.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtbeginT.o /tmp/hello.o --start-group -lgcc --end-group /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtend.o /home/gcc/lib/crtn.o > /home/diag-ld-t2.txt 2>&1
echo "ld-t2 rc=$?" > /home/diag-ld-t2-rc.txt
# Bisecao v6: cada crt com readelf + link so com hello.o + saida no /tmp
echo "crt:" > /home/diag-crt-all-rc.txt
/home/gcc/bin/readelf -h /home/gcc/lib/crt1.o > /home/diag-crt1.txt 2>&1; echo "crt1 rc=$?" >> /home/diag-crt-all-rc.txt
/home/gcc/bin/readelf -h /home/gcc/lib/crti.o > /home/diag-crti.txt 2>&1; echo "crti rc=$?" >> /home/diag-crt-all-rc.txt
/home/gcc/bin/readelf -h /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtbeginT.o > /home/diag-crtbeginT.txt 2>&1; echo "crtbeginT rc=$?" >> /home/diag-crt-all-rc.txt
/home/gcc/bin/readelf -h /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtend.o > /home/diag-crtend.txt 2>&1; echo "crtend rc=$?" >> /home/diag-crt-all-rc.txt
/home/gcc/bin/readelf -h /home/gcc/lib/crtn.o > /home/diag-crtn.txt 2>&1; echo "crtn rc=$?" >> /home/diag-crt-all-rc.txt
/home/gcc/bin/ld --sysroot=/home/gcc -m elf_x86_64 -static -o /home/t0 /tmp/hello.o > /home/diag-ld-t0.txt 2>&1
echo "ld-t0 rc=$?" > /home/diag-ld-t0-rc.txt
/home/gcc/bin/ld --sysroot=/home/gcc -m elf_x86_64 -static -o /tmp/t1tmp /home/gcc/lib/crt1.o /home/gcc/lib/crti.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtbeginT.o /tmp/hello.o /home/gcc/lib/gcc/x86_64-linux-musl/13.3.0/crtend.o /home/gcc/lib/crtn.o > /home/diag-ld-tmp.txt 2>&1
echo "ld-tmp rc=$?" > /home/diag-ld-tmp-rc.txt
ls -l /tmp/t1tmp > /home/diag-ld-tmp-ls.txt 2>&1
cp /tmp/t1tmp /home/t1tmp-copy 2>/dev/null
ls -l /home/t1tmp-copy >> /home/diag-ld-tmp-ls.txt 2>&1
echo "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" > /home/diag-longline.txt
wc -c /home/diag-longline.txt > /home/diag-longline-wc.txt 2>&1
/home/gcc/libexec/gcc/x86_64-linux-musl/13.3.0/collect2 -o /tmp/xctl > /home/diag-collect2-few.txt 2>&1
echo "collect2-few rc=$?" > /home/diag-collect2-few-rc.txt
/home/hello2 > /home/diag-hello2-out.txt 2>&1
echo "hello2 rc=$?" > /home/diag-hello2-rc.txt
/home/gcc/bin/gcc -nostdlib -static -o /home/hello-ns /home/hello.c > /home/diag-gcc-nostdlib.txt 2>&1
echo "gcc-nostdlib rc=$?" > /home/diag-gcc-nostdlib-rc.txt
env -i PATH=/bin:/usr/bin:/home/bin HOME=/ /home/gcc/bin/gcc -static -o /home/hello-env /home/hello.c > /home/diag-gcc-envi.txt 2>&1
echo "gcc-envi rc=$?" > /home/diag-gcc-envi-rc.txt
/home/gcc/bin/gcc -static -o /home/hello /home/hello.c > /home/gcc-build.txt 2>&1
echo "gcc rc=$?" > /home/gcc-build-rc.txt
/home/hello > /home/hello-out.txt 2>&1
sync
"""

HELLO_C = '#include <stdio.h>\nint main(void){printf("Hello, ORRA!\\n");return 0;}\n'


def debugfs_cat(path):
    r = subprocess.run(["debugfs", "-R", "cat %s" % path, GCC_DISK],
                       capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""


def mkdisk_gcc():
    """Disco de 2 GiB com o stage do GCC em /home (mke2fs -d)."""
    if not os.path.isdir(os.path.join(STAGE_HOME, "gcc", "bin")):
        print("STAGE AUSENTE:", STAGE_HOME, flush=True)
        print("rode antes: bash tools/i21-gcc/build-gcc.sh", flush=True)
        return False
    # hello.c vai junto no disco (evita digitar C pelo teclado QMP).
    hello = os.path.join(STAGE_HOME, "hello.c")
    with open(hello, "w") as f:
        f.write(HELLO_C)
    with open(os.path.join(STAGE_HOME, "diag.sh"), "w") as f:
        f.write(DIAG_SH)
    if os.path.exists(GCC_DISK):
        os.remove(GCC_DISK)
    subprocess.run(["truncate", "-s", DISK_SIZE, GCC_DISK], check=True)
    r = subprocess.run(["mke2fs", "-t", "ext2", "-d", STAGE_HOME,
                        "-F", "-q", GCC_DISK], capture_output=True, text=True)
    print("mke2fs rc:", r.returncode, (r.stderr or "").strip().splitlines()[-1:],
          flush=True)
    assert r.returncode == 0
    print("disco criado:", GCC_DISK, os.path.getsize(GCC_DISK), "bytes", flush=True)
    # O pendrive que o base.boot anexa tem que existir.
    if not os.path.exists(base.STICK):
        subprocess.run(["truncate", "-s", "16M", base.STICK], check=True)
    return True


def main():
    seconds = 600
    headless = False
    for i, a in enumerate(sys.argv):
        if a == "--seconds":
            seconds = int(sys.argv[i + 1])
        if a == "--headless":
            headless = True
    addrs = base.nm_addrs()
    fb = addrs["SCANOUT_PIXELS"]
    print("SCANOUT_PIXELS =", hex(fb), flush=True)
    if not mkdisk_gcc():
        # Precondicao ausente (item 38): gerar o stage inteiro e
        # rebuild do GCC (horas) — SKIP com motivo, nao FAIL.
        print("RUN-SUITE-SKIP: stage do GCC ausente (build-i21/stage/home/gcc) — rode bash tools/i21-gcc/build-gcc.sh", flush=True)
        print("RESULTADO gcc: SKIP (sem stage)", flush=True)
        return
    base.DISK = GCC_DISK
    p, q, xvfb = base.boot(fb, seconds, WAV, headless=headless)
    if p is None:
        print("RESULTADO gcc: FAIL (desktop nao subiu)", flush=True)
        return
    if "--diag" in sys.argv:
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(3)
        base.type_cmd(q, "sh /home/diag.sh\n")
        time.sleep(300)
        base.type_cmd(q, "sync\n")
        time.sleep(3)
        base.dump_fb(q, fb, "-A-gcc-diag")
        base.shutdown(p, q, xvfb, expect_exc=0)
        print("shim-log.txt:", repr(debugfs_cat("/shim-log.txt")[:1500]),
              flush=True)
        for name in ["diag-cc1", "diag-as", "diag-readelf",
                     "diag-collect2", "diag-ld", "diag-ar-libc",
                     "diag-ar-libgcc", "diag-libs-ls",
                     "diag-ld-t0", "diag-ld-t1", "diag-ld-t2",
                     "diag-ld-tmp", "diag-ld-tmp-ls", "diag-crt-all-rc",
                     "diag-longline-wc",
                     "diag-collect2-few", "diag-hello2-out",
                     "diag-gcc-nostdlib", "diag-gcc-envi",
                     "gcc-build", "hello-out"]:
            print(name + ".txt:", repr(debugfs_cat("/" + name + ".txt")[:400]),
                  flush=True)
            print(name + "-rc.txt:", repr(debugfs_cat("/" + name + "-rc.txt")),
                  flush=True)
        ok = "Hello, ORRA!" in debugfs_cat("/diag-hello2-out.txt")
        print("DIAG hello2 (collect2 manual, 21 args):",
              "PASS" if ok else "FAIL", flush=True)
        print("RESULTADO gcc:",
              "PASS" if ok and "Hello, ORRA!" in debugfs_cat("/hello-out.txt")
              else "FAIL", flush=True)
        return
    # Monta o /home e roda o GCC. 2x: a 1a tecla pode se perder sob TCG.
    for _attempt in range(2):
        base.type_cmd(q, "mount /dev/vda /home\n")
        time.sleep(3)
        base.type_cmd(q, "/home/gcc/bin/gcc --version > /home/gcc-version.txt 2>&1\n")
        time.sleep(10)
        base.type_cmd(q, "/home/gcc/bin/gcc -static -o /home/hello /home/hello.c > /home/gcc-build.txt 2>&1\n")
        time.sleep(60)
        base.type_cmd(q, "/home/hello > /home/hello-out.txt 2>&1\n")
        time.sleep(5)
        base.type_cmd(q, "sync\n")
        time.sleep(3)
        out = debugfs_cat("/hello-out.txt")
        if "Hello, ORRA!" in out:
            break
    base.dump_fb(q, fb, "-A-gcc")
    base.shutdown(p, q, xvfb, expect_exc=0)
    ver = debugfs_cat("/gcc-version.txt")
    buildlog = debugfs_cat("/gcc-build.txt")
    out = debugfs_cat("/hello-out.txt")
    print("gcc-version.txt:", repr(ver[:200]), flush=True)
    print("gcc-build.txt:", repr(buildlog[:500]), flush=True)
    print("hello-out.txt:", repr(out), flush=True)
    ok = "Hello, ORRA!" in out and "13.3.0" in ver
    print("RESULTADO gcc:", "PASS" if ok else "FAIL", flush=True)


if __name__ == "__main__":
    main()
