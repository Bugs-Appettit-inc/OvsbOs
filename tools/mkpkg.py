#!/usr/bin/env python3
"""mkpkg.py — monta um pacote .orra do OvsbOS a partir de um diretorio.

Formato .orra (Fase 8 item 22): tar ustar SEM compressao. A primeira
entrada e o PKGINFO (texto: name=, version=, desc=); as demais sao
caminhos relativos a /home (ex.: bin/hello, share/hello.txt). Os
modos dos arquivos sao preservados (um binario precisa estar +x no
diretorio de origem — o `pkg` forca 0755 p/ bin/ e sbin/ de qualquer
jeito).

Uso:
    mkpkg.py <dir> <nome> <versao> [descricao] -o <saida.orra>

Exemplo (o pacote de exemplo do item 22):
    mkdir -p pkg-hello/bin pkg-hello/share
    cp userland/build/hello-pkg pkg-hello/bin/hello
    echo "Ola do pacote hello 1.0" > pkg-hello/share/hello.txt
    python3 tools/mkpkg.py pkg-hello hello 1.0 "Programa de exemplo" \
        -o build/repo/hello-1.0.orra

Imprime a linha do INDEX do repositorio:
    hello 1.0 hello-1.0.orra 43210
"""

import io
import os
import sys
import tarfile


def main():
    args = sys.argv[1:]
    out = None
    if "-o" in args:
        i = args.index("-o")
        out = args[i + 1]
        args = args[:i] + args[i + 2:]
    if len(args) < 3 or not out:
        print(__doc__.strip().splitlines()[-8])
        print("uso: mkpkg.py <dir> <nome> <versao> [descricao] -o <saida.orra>")
        return 1
    srcdir, name, version = args[0], args[1], args[2]
    desc = args[3] if len(args) > 3 else ""
    if not os.path.isdir(srcdir):
        print(f"mkpkg: {srcdir} nao e um diretorio")
        return 1
    if "/" in name or name in (".", ".."):
        print("mkpkg: nome invalido")
        return 1
    pkginfo = f"name={name}\nversion={version}\ndesc={desc}\n".encode()
    files = []
    for root, dirs, names in os.walk(srcdir):
        dirs.sort()
        for fn in sorted(names):
            full = os.path.join(root, fn)
            rel = os.path.relpath(full, srcdir)
            files.append((full, rel))
    with tarfile.open(out, "w", format=tarfile.USTAR_FORMAT) as tf:
        info = tarfile.TarInfo("PKGINFO")
        info.size = len(pkginfo)
        info.mtime = 0
        tf.addfile(info, io.BytesIO(pkginfo))
        for full, rel in files:
            if rel == "PKGINFO":
                print("mkpkg: o diretorio nao pode ter um PKGINFO proprio")
                return 1
            ti = tf.gettarinfo(full, arcname=rel)
            ti.mtime = 0
            ti.uid = ti.gid = 0
            ti.uname = ti.gname = ""
            with open(full, "rb") as f:
                tf.addfile(ti, f)
    size = os.path.getsize(out)
    print(f"{name} {version} {os.path.basename(out)} {size}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
