#!/bin/sh
# surf-run — TEMPORARIO (Kit 2026-12-10, so p/ o teste do Surf no QEMU).
#
# Lanca o Surf com WEBKIT_EXEC_PATH apontando p/ os processos no
# disco (/home/webkit2gtk-4.1). Existe porque o QMP send-key do
# QEMU nao entrega shift+tecla de forma confiavel neste guest
# (o shift "gruda" e o comando digitado sai com $ ? @ no lugar
# das letras) — e o nome da variavel (WEBKIT_EXEC_PATH) e o URL
# (http://...) precisam de maiusculas, underscore e dois-pontos.
# Escrevendo o export aqui (via debugfs, nao digitado), o comando
# digitado no st usa so letras minusculas, /, espaco e ponto:
#   sh /home/surf-run info.cern.ch
# (o normalize_uri do Surf poe o http:// sozinho).
#
# NOTA (Kit 2026-12-10, fix Gentoo item 4): o binario Release do
# WebKitGTK foi construido com DEVELOPER_MODE off — o
# WEBKIT_EXEC_PATH e IGNORADO por ele (a string nem existe no
# binario; provado no host: com WEBKIT_EXEC_PATH apontando p/ o
# diretorio com os processos, ele tentou
# /usr/local/libexec/webkit2gtk-4.1/WebKitNetworkProcess). O export
# fica aqui p/ um futuro build com DEVELOPER_MODE on — nao faz mal.
# O caminho que vale hoje e o compilado (/usr/local/libexec/...),
# resolvido por symlinks no initramfs p/ /home/webkit2gtk-4.1
# (ver kernel/src/kernel/initramfs.rs, LINKS).
#
# FONTCONFIG_FILE (Kit 2026-12-10, fix Gentoo item 2): o fontconfig
# do Surf nao acha /etc/fonts/fonts.conf (nao existe no initramfs)
# e cai no erro "Cannot load default config file". A config vive no
# disco (/home/etc/fonts/fonts.conf) e aponta p/ as fontes DejaVu do
# initramfs (/usr/share/fonts) + a copia no disco
# (/home/usr/share/fonts). Vale p/ o Surf e p/ os processos WebKit
# (herdam o env).
FONTCONFIG_FILE=/home/etc/fonts/fonts.conf
export FONTCONFIG_FILE
WEBKIT_EXEC_PATH=/home/webkit2gtk-4.1
export WEBKIT_EXEC_PATH
# Proxy (Frente 1, 2026-12-11): a run9 so funcionou com o proxy no env
# do shell no lancamento — o surf-run nao tinha nenhuma linha de
# proxy. O NetworkProcess usa http_proxy p/ sair (libsoup); sem ele
# o HTTP externo nao sai do QEMU (o proxy da VM e 198.19.0.1:3128).
# no_proxy: o X e os sockets locais nao passam pelo proxy.
http_proxy=http://198.19.0.1:3128
https_proxy=http://198.19.0.1:3128
no_proxy=localhost,127.0.0.1
export http_proxy https_proxy no_proxy
# stderr do Surf + processos WebKit vai p/ /home/surf-stderr.log (no
# disco, legivel no host via debugfs depois da rodada): sem isso a
# mensagem do assert/CRASH do WebProcess e invisivel (nada no serial).
exec /home/surf "$@" 2>/home/surf-stderr.log
