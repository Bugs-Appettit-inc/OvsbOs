#!/usr/bin/env python3
"""mk-surf-disk.py — constroi o disco ext2 do Surf (Kit, 2026-12-10).

Disco que o Mateus usa no PC Gentoo: ISO (initramfs) + este disco
montado em /home. Conteudo:

  /surf, /surf-run                        binario + wrapper (755)
  /webkit2gtk-4.1/WebKit{Web,Network}Process   processos (755)
  /bin/surf                              wrapper no PATH (755, item 5)
  /etc/fonts/fonts.conf                  config do fontconfig (644, item 2)
  /usr/share/fonts/truetype/DejaVu*.ttf  fontes no disco (644, item 2)

Permissoes (item 1): tudo que executa e 755 root — o mateus (nao-root,
fora do grupo nogroup) nao conseguia executar nada no disco antigo
(/surf e os processos estavam 770, /surf-run 660). O debugfs `write`
preserva o modo do arquivo no host, por isso o builder forca o chmod
no host ANTES de escrever e VERIFICA o modo no disco depois (falha
alto se divergir).

Layout (item 4): os processos ficam em /webkit2gtk-4.1, que e o que
o WEBKIT_EXEC_PATH do surf-run aponta — mas o binario Release ignora
o WEBKIT_EXEC_PATH (DEVELOPER_MODE off) e procura os processos em
/usr/local/libexec/webkit2gtk-4.1 (resolvido por symlinks no
initramfs, ver kernel/src/kernel/initramfs.rs, LINKS). O layout do
disco nao muda por isso.

Uso: python3 tools/webkit-build/mk-surf-disk.py [saida.raw] [tamanho-MiB]
  padrao: build/surf-disk-fixed.raw, 600 MiB. O remote-storage barra
  arquivo acima de ~75-100 MiB (413 com 100, 600, 1000 e 1500 MiB;
  75 MiB passa) — o disco nao sobe inteiro por la: entregar
  `gzip -6` do .raw (~181 MiB) em 3 partes de 75 MiB
  (`split -b 75M`), ver o rascunho de progresso. O conteudo tem
  ~490 MiB, entao sobram ~100 MiB livres no disco de 600 MiB.

Fontes versionadas (xorg-build/ e ignorado pelo git — os binarios de
170 MB nao podem ser versionados): os 3 textos vivem em
tools/webkit-build/ (surf-run.sh, surf-fonts.conf, surf-wrapper.sh)
e o builder os sincroniza p/ o stripped-disk/ antes de montar o
disco (p/ o harness tests/dbg-wk-surf.py continuar achando o
surf-run atualizado). As fontes DejaVu vem de userland/fonts/.
"""
import os
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
STRIPPED = os.path.join(ROOT, "xorg-build", "webkit", "stripped-disk")
DISK = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
    ROOT, "build", "surf-disk-fixed.raw")
# MiB do disco. Padrao 600 = abaixo do limite real do remote-storage
# (o 413 veio com 1000 e 1500 MiB); o conteudo tem ~490 MiB.
# 2o argumento opcional: tamanho em MiB.
DISK_SIZE_MB = int(sys.argv[2]) if len(sys.argv) > 2 else 600

# (fonte versionada, copia no stripped-disk). Sincronizado antes do build.
SYNC = [
    ("tools/webkit-build/surf-run.sh",
     "xorg-build/webkit/stripped-disk/surf-run"),
    ("tools/webkit-build/surf-wrapper.sh",
     "xorg-build/webkit/stripped-disk/bin/surf"),
    ("tools/webkit-build/surf-fonts.conf",
     "xorg-build/webkit/stripped-disk/etc/fonts/fonts.conf"),
]

# (origem no host, destino no disco, modo). Origem relativa a ROOT.
FILES = [
    ("xorg-build/webkit/stripped-disk/surf",
     "/surf", 0o755),
    ("tools/webkit-build/surf-run.sh",
     "/surf-run", 0o755),
    ("xorg-build/webkit/stripped-disk/WebKitWebProcess",
     "/webkit2gtk-4.1/WebKitWebProcess", 0o755),
    ("xorg-build/webkit/stripped-disk/WebKitNetworkProcess",
     "/webkit2gtk-4.1/WebKitNetworkProcess", 0o755),
    ("tools/webkit-build/surf-wrapper.sh",
     "/bin/surf", 0o755),
    ("tools/webkit-build/surf-fonts.conf",
     "/etc/fonts/fonts.conf", 0o644),
    ("userland/fonts/truetype/DejaVuSans.ttf",
     "/usr/share/fonts/truetype/DejaVuSans.ttf", 0o644),
    ("userland/fonts/truetype/DejaVuSans-Bold.ttf",
     "/usr/share/fonts/truetype/DejaVuSans-Bold.ttf", 0o644),
]

DIRS = [
    "/webkit2gtk-4.1",
    "/bin",
    "/etc",
    "/etc/fonts",
    "/usr",
    "/usr/share",
    "/usr/share/fonts",
    "/usr/share/fonts/truetype",
]


def debugfs(cmd, check=True):
    r = subprocess.run(["debugfs", "-w", "-R", cmd, DISK],
                       capture_output=True, text=True)
    if check and r.returncode != 0:
        print("debugfs falhou:", cmd, r.stdout, r.stderr, flush=True)
        raise SystemExit(1)
    return r


def main():
    for host_rel, _guest, _mode in FILES:
        src = os.path.join(ROOT, host_rel)
        if not os.path.exists(src):
            print("FALTA no host:", src, flush=True)
            raise SystemExit(1)
    for src_rel, dst_rel in SYNC:
        src = os.path.join(ROOT, src_rel)
        dst = os.path.join(ROOT, dst_rel)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copyfile(src, dst)
        print("sync %s -> %s" % (src_rel, dst_rel), flush=True)
    if os.path.exists(DISK):
        os.remove(DISK)
    subprocess.run(["truncate", "-s", "%dM" % DISK_SIZE_MB, DISK],
                   check=True)
    subprocess.run(["mke2fs", "-t", "ext2", "-F", "-q", DISK], check=True)
    print("disco criado:", DISK, "%dM" % DISK_SIZE_MB, flush=True)
    for d in DIRS:
        debugfs("mkdir %s" % d, check=False)
    for host_rel, guest, mode in FILES:
        src = os.path.join(ROOT, host_rel)
        os.chmod(src, mode)
        print("debugfs write %s -> %s (%d MB, %s)"
              % (host_rel, guest, os.path.getsize(src) // 1048576,
                 oct(mode)), flush=True)
        debugfs("write %s %s" % (src, guest))
    # Verificacao: modo de cada arquivo no disco tem que ser o pedido.
    out = subprocess.run(["debugfs", "-R", "ls -l -p /", DISK],
                         capture_output=True, text=True).stdout
    out2 = subprocess.run(["debugfs", "-R", "ls -l -p /webkit2gtk-4.1",
                           DISK], capture_output=True, text=True).stdout
    out3 = subprocess.run(["debugfs", "-R", "ls -l -p /bin", DISK],
                          capture_output=True, text=True).stdout
    out4 = subprocess.run(["debugfs", "-R", "ls -l -p /etc/fonts", DISK],
                          capture_output=True, text=True).stdout
    out5 = subprocess.run(["debugfs", "-R",
                           "ls -l -p /usr/share/fonts/truetype", DISK],
                          capture_output=True, text=True).stdout
    listing = "\n".join([out, out2, out3, out4, out5])
    print("debugfs ls:\n" + listing, flush=True)
    # Formato `ls -l -p`: /inode/modo/links/uid/gid/nome/tamanho/
    # (modo octal, ex. 100755). Compara os 3 ultimos digitos.
    modes = {}
    for ln in listing.splitlines():
        parts = ln.split("/")
        if len(parts) >= 7 and parts[2].isdigit():
            modes[parts[5]] = parts[2]
    bad = []
    for _host_rel, guest, mode in FILES:
        name = guest.rsplit("/", 1)[-1]
        want = "%o" % mode
        got = modes.get(name)
        if got is None or not got.endswith(want):
            bad.append((guest, want, got))
    if bad:
        print("MODO ERRADO no disco:", bad, flush=True)
        raise SystemExit(1)
    print("disco OK: %s (%d bytes)"
          % (DISK, os.path.getsize(DISK)), flush=True)


if __name__ == "__main__":
    main()
