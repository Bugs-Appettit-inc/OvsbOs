# init.c - PID 1 (Fase 6, Item 30, Item 23)

**Caminho do Código:** `userland/init.c`, binário `/bin/init` (embutido no kernel via `include_bytes!`)
**Linguagem:** C (musl estático)
**Depende de:** nada (syscalls Linux diretas)
**É dependência de:** tudo (sobe os serviços do sistema)

## 📌 Responsabilidade
- O PID 1: subir os 4 serviços (syslogd, klogd, getty, desktop = `/bin/xstart`), ser subreaper dos órfãos e desligar o sistema (`kill(-1)` SIGTERM/SIGKILL como root + sync + reboot(2)).

## ⚙️ Detalhes de Implementação
- **Serviços:** syslogd (BusyBox `syslogd -n -O /var/log/messages` — item 23, antes `/tmp/messages`), klogd (`-n`), getty (console), xstart (desktop). Env dos serviços: `PATH=/bin:/usr/bin:/home/bin`, `HOME=/tmp`, `TERM=linux`, `DISPLAY=:0`.
- **Item 23:** cria `/tmp/var`, `/tmp/var/run` e `/tmp/var/log` no boot, ANTES do syslogd subir (o `/var` vive no tmpfs). **Monta o `/home` (ext2) no boot, antes dos serviços** (best-effort, com retentativas — o virtio-blk pode não estar pronto no primeiro instante): o greeter/getty precisam do overlay `/home/etc/shadow` para verificar a senha (sem o mount, só vale a senha padrão do initramfs) e o wtmp (`/home/var/log/wtmp`) só existe se o `/home` já estiver montado no login. Sem disco o mount falha e o sistema segue (o mount manual no st continua funcionando). **Depois do mount, garante as homes no disco** (`/home/mateus` 1000:1000, `/home/convidado` 1001:1001, `/home/etc`, `/home/var`, `/home/var/log` — mkdir + chown, mesmo padrão do `login.c`): o disco nasce vazio e sem isso o chdir da sessão XDM caía em `/`, o settingsd não persistia em `$HOME/.orra-settings` e o multitest não tinha onde escrever `/home/mateus/probe.txt`.
- **Desligamento:** `poweroff` mata tudo com SIGTERM, depois SIGKILL, sync e reboot(2) — no QEMU vira halt (depende do item 18 ACPI).

## 🔗 Interligações
- **Conexão com Userland:** o xstart respawnado pelo init quando o X morre (é assim que o greeter reaparece).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** sem runlevels (init só com os 4 serviços fixos).
