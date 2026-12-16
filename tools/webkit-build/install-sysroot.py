#!/usr/bin/env python3
"""install-sysroot.py — instala o WebKitGTK compilado no sysroot do Kit.

`ninja install` nao serve aqui: ele constroi o alvo `all` antes, e o
alvo `libwebkit2gtkinjectedbundle.so` (bundle de testes) nao linka no
estatico musl (faltam -lintl/-lpcre2-8/-l:libgallium no link dele).
Este script copia SO o que o Surf precisa, lendo as regras
file(INSTALL ...) dos cmake_install.cmake gerados:

  - headers p/ <sysroot>/usr/local/include/webkitgtk-4.1/{webkit,webkit2,webkitdom,JavaScriptCore,jsc}
  - libwebkit2gtk-4.1.a, libjavascriptcoregtk-4.1.a, libPAL.a
    p/ <sysroot>/usr/local/lib/
  - os processos p/ <sysroot>/usr/local/libexec/webkit2gtk-4.1/
    (o WebKitGTK procura os processos no prefixo de instalacao)

Nao copia: libwebkit2gtkinjectedbundle.so (nao existe — link falhou;
so serve aos testes) nem os .pc (ver abaixo).

Os .pc vao p/ <sysroot>/usr/lib/pkgconfig/ (PKG_CONFIG_LIBDIR do
Surf) com o prefix reescrito p/ o sysroot, e com os -l extras que o
link estatico precisa (ver webkit2gtk-4.1.pc gerado):
  -lWebCore -lWTF (WTF/WebCore sao OBJECT libs do CMake — nao geram
  .a; as .a sao criadas aqui a partir dos .o do build)
  -lxshmfence -llzma -licudata (nao entram por nenhum Requires/.pc)

Uso: python3 tools/webkit-build/install-sysroot.py [--pc-only]
"""
import os
import re
import shutil
import subprocess
import sys

KIT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BUILD = os.path.join(KIT, "xorg-build", "webkit", "build")
SYSROOT = os.path.join(KIT, "xorg-build", "sysroot")
PREFIX = os.path.join(SYSROOT, "usr", "local")


def thicken_src_to(src, dest):
    """Copia um .a p/ dest; se for thin archive do CMake (!<thin>,
    membros por caminho relativo ao diretorio do .a), re-arquiva
    como .a normal lendo os membros do SRC (os caminhos relativos
    so resolvem la — copiar o thin quebra: 'malformed archive').
    Extrai cada membro via `ar p` p/ nomes unicos (ha basenames
    repetidos em diretorios diferentes)."""
    with open(src, "rb") as f:
        thin = f.read(8) == b"!<thin>\n"
    if not thin:
        shutil.copy2(src, dest)
        return
    import tempfile
    members = subprocess.run(["ar", "t", src], capture_output=True,
                             text=True, check=True,
                             cwd=os.path.dirname(src)).stdout.splitlines()
    # /tmp e tmpfs de 512 MB — os .o do WebKit nao cabem la. Usar um
    # diretorio temporario dentro da copia (disco, 121 GB livres).
    tmpbase = os.path.join(KIT, "xorg-build", "webkit-libs", "build", "thicken-tmp")
    os.makedirs(tmpbase, exist_ok=True)
    tmp = tempfile.mkdtemp(prefix="thicken-", dir=tmpbase)
    objs = []
    srcdir = os.path.dirname(src)
    for i, m in enumerate(members):
        out = os.path.join(tmp, "%04d.o" % i)
        # Thin archive: o nome do membro E o caminho do .o (relativo
        # ao diretorio do .a). Copiar o arquivo direto — `ar p` por
        # nome devolve o membro ERRADO quando dois membros tem o mesmo
        # basename (ex.: src/common/PoolAlloc.cpp.o vs
        # src/compiler/translator/PoolAlloc.cpp.o — o `ar p` devolveu
        # o common p/ os dois e o GetGlobalPoolAllocator sumiu).
        path = m if os.path.isabs(m) else os.path.join(srcdir, m)
        if not os.path.exists(path):
            raise FileNotFoundError("membro thin nao existe: %s (de %s)" % (path, src))
        shutil.copy2(path, out)
        objs.append(out)
    # O ar escreve o temporario no TMPDIR (/tmp = tmpfs 512 MB, nao
    # cabe o .a do WebKit) — apontar TMPDIR p/ o diretorio no disco.
    # E apagar o destino antes: se la ja existe o thin copiado, o ar
    # tenta ler/fundir os membros dele (caminhos relativos quebrados
    # no sysroot) e falha.
    if os.path.exists(dest):
        os.unlink(dest)
    env = dict(os.environ, TMPDIR=tmpbase)
    subprocess.run(["ar", "rcs", dest] + objs, check=True, env=env)
    subprocess.run(["ranlib", dest], check=True, env=env)
    shutil.rmtree(tmp)
    print("thicken: %s (%d membros) -> %s"
          % (os.path.basename(src), len(members), dest))


def copy_install_rules():
    n = 0
    for rel in ("Source/WebKit/cmake_install.cmake",
                "Source/JavaScriptCore/cmake_install.cmake"):
        txt = open(os.path.join(BUILD, rel)).read()
        for m in re.finditer(
                r'file\(INSTALL DESTINATION "([^"]+)" TYPE (\w+) FILES\s*((?:[^)]*?))\)',
                txt, re.DOTALL):
            dest, typ, files = m.group(1), m.group(2), m.group(3)
            if ".pc" in dest or "pkgconfig" in dest:
                continue  # .pc: tratados a parte (prefix reescrito)
            if typ == "MODULE":
                continue  # injected bundle (.so de testes, nao existe)
            fl = re.findall(r'"([^"]+)"', files)
            dest = dest.replace("${CMAKE_INSTALL_PREFIX}", "/usr/local")
            outdir = SYSROOT + dest
            os.makedirs(outdir, exist_ok=True)
            for src in fl:
                if not os.path.exists(src):
                    print("AVISO: nao existe, pulando:", src)
                    continue
                dest = os.path.join(outdir, os.path.basename(src))
                if src.endswith(".a"):
                    thicken_src_to(src, dest)
                else:
                    shutil.copy2(src, dest)
                n += 1
    print("install-rules: %d arquivos copiados" % n)
    # libjavascriptcoregtk-4.1.a e libPAL.a NAO tem regra de install
    # no CMake (só o .pc do JSC é instalado) — copia explicita.
    # libANGLE.a / libGLESv2.a (ANGLE) / libxdgmime.a: libs do proprio
    # build WebKit que o link do Surf precisa e nenhum .pc puxa.
    # (A libGLESv2.a do ANGLE vai p/ usr/local/lib e sombreia a da
    # Mesa em usr/lib — igual ao link do MiniBrowser, que linka a do
    # ANGLE antes da Mesa.)
    libdir = os.path.join(PREFIX, "lib")
    os.makedirs(libdir, exist_ok=True)
    for lib in ("libjavascriptcoregtk-4.1.a", "libPAL.a", "libANGLE.a",
                "libGLESv2.a", "libxdgmime.a"):
        thicken_src_to(os.path.join(BUILD, "lib", lib),
                       os.path.join(libdir, lib))
        print("lib explicita:", lib)


def make_object_libs():
    """Cria libWTF.a e libWebCore.a a partir dos .o do build."""
    for name, objdir in (
            ("WTF", "Source/WTF/wtf/CMakeFiles/WTF.dir"),
            ("WebCore", "Source/WebCore/CMakeFiles/WebCore.dir")):
        objs = []
        for root, _dirs, files in os.walk(os.path.join(BUILD, objdir)):
            for f in files:
                if f.endswith(".o"):
                    objs.append(os.path.join(root, f))
        out = os.path.join(PREFIX, "lib", "lib%s.a" % name)
        os.makedirs(os.path.dirname(out), exist_ok=True)
        if os.path.exists(out):
            os.unlink(out)
        subprocess.run(["ar", "rcs", out] + sorted(objs), check=True)
        print("lib%s.a: %d objetos -> %s" % (name, len(objs), out))


def build_media_session_stub():
    """Anexa o stub PlatformMediaSession a libWebCore.a (so se VIDEO e
    WEB_AUDIO estiverem OFF — quando o .cpp real compila, os simbolos
    ja estao na .a e o stub e pulado).

    O .cpp real esta dentro de `#if ENABLE(VIDEO) || ENABLE(WEB_AUDIO)`
    e compila para vazio neste build; o manager (compilado sempre)
    referencia 10 metodos da classe base e o link estatico do Surf os
    mantem. O stub (tools/webkit-build/webkit-platform-media-session-stub.cpp)
    prove as 10 definicoes como forwarders p/ o client / no-ops.
    Compilado com a propria linha de compile de um UnifiedSource do
    WebCore (ninja -t commands), trocando so o fonte e a saida.
    """
    lib = os.path.join(PREFIX, "lib", "libWebCore.a")
    have = subprocess.run(["nm", lib], capture_output=True, text=True)
    if "PlatformMediaSession9mediaTypeEv" in have.stdout:
        print("media-session stub: simbolos ja presentes, pulando")
        return
    usdir = os.path.join(BUILD, "Source", "WebCore", "CMakeFiles",
                         "WebCore.dir", "__", "__", "WebCore",
                         "DerivedSources", "unified-sources")
    us = sorted(f for f in os.listdir(usdir)
                if f.startswith("UnifiedSource") and f.endswith(".cpp.o"))
    if not us:
        raise FileNotFoundError("nenhum UnifiedSource .o em %s" % usdir)
    target = ("Source/WebCore/CMakeFiles/WebCore.dir/__/__/WebCore/"
              "DerivedSources/unified-sources/" + us[0])
    out = subprocess.run(["ninja", "-t", "commands", target],
                         capture_output=True, text=True, cwd=BUILD,
                         check=True).stdout
    cmd = None
    for line in out.splitlines():
        if line.rstrip().endswith(".cpp") and ("-o " + target) in line:
            cmd = line
            break
    if cmd is None:
        raise RuntimeError("linha de compile do UnifiedSource nao achada")
    stub_src = os.path.join(KIT, "tools", "webkit-build",
                            "webkit-platform-media-session-stub.cpp")
    stub_obj = os.path.join(usdir, "PlatformMediaSession-stub.cpp.o")
    src_old = cmd.rsplit(" -c ", 1)[1]
    new = cmd.replace(src_old, stub_src)
    new = new.replace(us[0], "PlatformMediaSession-stub.cpp.o")
    subprocess.run(new, shell=True, cwd=BUILD, check=True)
    subprocess.run(["ar", "rcs", lib, stub_obj], check=True)
    subprocess.run(["ranlib", lib], check=True)
    print("media-session stub: %s anexado a libWebCore.a" % stub_obj)


def install_pc():
    """Copia os .pc p/ sysroot/usr/lib/pkgconfig com prefix reescrito."""
    pc_dir = os.path.join(SYSROOT, "usr", "lib", "pkgconfig")
    os.makedirs(pc_dir, exist_ok=True)
    for name in ("webkit2gtk-4.1.pc", "javascriptcoregtk-4.1.pc"):
        src = os.path.join(BUILD, "Source",
                           "WebKit" if name.startswith("webkit") else "JavaScriptCore",
                           name)
        txt = open(src).read()
        # Nao reescrever o prefix p/ o sysroot: o Surf Makefile exporta
        # PKG_CONFIG_SYSROOT_DIR=$(SYSROOT) e o pkg-config re-enraiza
        # TODOS os -I/-L absolutos dos .pc (prefix=/usr ou /usr/local).
        # Se o prefix ja fosse absoluto no sysroot, o re-enraizamento
        # duplicaria o caminho. So normalizar o libdir literal.
        txt = txt.replace("libdir=/usr/local/lib", "libdir=${prefix}/lib")
        if name.startswith("webkit"):
            # Link estatico: WTF/WebCore/PAL sao OBJECT libs do CMake
            # (nao geram .a; as .a sao criadas aqui) + ANGLE/GLES/EGL/
            # glapi + ICU + gcrypt/xml2/webp/tasn1/xdgmime/sqlite3 +
            # xshmfence/lzma (nenhum Requires/.pc puxa essas). E o
            # mesmo fecho do link do MiniBrowser (build.ninja,
            # linkfix4). O Surf envolve tudo em --start-group, entao
            # a ordem dentro do grupo nao importa.
            txt = txt.replace(
                "Libs: -L${libdir} -lwebkit2gtk-4.1",
                "Libs: -L${libdir} -lwebkit2gtk-4.1 -lWebCore -lWTF -lPAL "
                "-lANGLE -lGLESv2 -lEGL -lglapi "
                "-licuuc -licui18n -licudata "
                "-lgcrypt -lgpg-error -lxml2 -lwebp -lwebpdemux -ltasn1 "
                "-lxdgmime -lsqlite3 -lxshmfence -llzma -lharfbuzz-icu")
        open(os.path.join(pc_dir, name), "w").write(txt)
        print("pc:", name, "->", pc_dir)


if __name__ == "__main__":
    pc_only = "--pc-only" in sys.argv
    if not pc_only:
        copy_install_rules()
        make_object_libs()
        build_media_session_stub()
    install_pc()
