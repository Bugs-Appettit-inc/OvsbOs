#!/bin/sh
# Gera userland/build/java-jey.elf: HotSpot 27 do OvsbOS-Jey como
# programa ring 3 separado (GPLv2+CE) p/ rodar no OVSB pela camada
# de compatibilidade Linux. Fonte: ~/workspace/ovsb-jey (repo
# Bugs-Appettit-inc/Ovsb-Jey), backend JEY_BACKEND_OVSB.
# Uso: sh userland/java-jey/build.sh && make JAVA_JEY=1
set -eu
JEY="${OVSB_JEY_DIR:-$HOME/workspace/ovsb-jey}"
cd "$JEY/hotspot/os_jey27"
JEY_BACKEND_OVSB=1 python3 scripts/link_blob.py > /tmp/java-jey-link.log 2>&1 || {
  tail -n 20 /tmp/java-jey-link.log; exit 1; }
mkdir -p "$OLDPWD/userland/build" 2>/dev/null || true
strip --strip-all -o "$HOME/workspace/ovsbk-orra/userland/build/java-jey.elf" \
  build/libjvm-jey-ovsb.elf
ls -lh "$HOME/workspace/ovsbk-orra/userland/build/java-jey.elf"
