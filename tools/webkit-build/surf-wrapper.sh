#!/bin/sh
# surf — wrapper no disco (= /home/bin/surf no guest).
#
# (Kit 2026-12-10, fix Gentoo item 5): o menu Programs do fvwm so
# mostra "Surf (navegador web)" se `Test (x surf)` achar um `surf`
# executavel no PATH da sessao (/bin:/usr/bin:/home/bin — xsession).
# O binario grande vive em /home/surf (fora do PATH) e o /bin/surf
# nao vai p/ o initramfs (161 MB, GitHub rejeita >100 MB). Este
# wrapper no disco (/home/bin/surf) fecha o PATH: o fvwm acha o
# `surf`, o menu mostra a entrada, e `surf` no terminal funciona
# sem sudo (o wrapper e 755, o binario tambem).
# Delega p/ o /home/surf-run (fonte unica dos exports).
exec /bin/sh /home/surf-run "$@"
