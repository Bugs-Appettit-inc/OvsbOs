# MATE 1.28 no OvsbOS-ORRA — mapa do porte

**Data:** 2026-12-13
**Status:** Etapa 0 (pesquisa e mapa) — fechada. Nenhuma implementação feita aqui.
**Alvo:** MATE 1.28.0 (GTK3), o fork mantido do GNOME 2.
**Regra de escopo:** o desktop fvwm3 pronto **continua** como fallback — nada dele é removido nem quebrado.

Fontes: tag `v1.28.0` de cada repo da org `mate-desktop` no GitHub (`meson.build` /
`configure.ac` lidos na íntegra) e levantamento do estado do OVSB em 2026-12-13 ~11:45
(`~/workspace/ovsbk-orra/`, HEAD `7af7b60`). Relatório completo das dependências em
`~/workspace/mate-1.28-dependencias.md` (fora do repo).

## 1. Piso global

| Dependência | Versão mínima | Quem pede |
|---|---|---|
| glib-2.0 / gio-2.0 | **>= 2.64.0** (piso mais alto, do mate-control-center; demais pedem 2.50–2.58) | todos |
| gtk+-3.0 | **>= 3.22.0** (unânime) | todos |
| dconf | **>= 0.13.4** | mate-desktop, mate-panel, mate-terminal, mcc, msd |
| gdk-pixbuf-2.0 | >= 2.26.0 (panel) / >= 2.36.5 (caja, mate-desktop) | vários |
| pango | >= 1.2.0 (marco) / >= 1.15.4 (panel) | vários |
| cairo | >= 1.0.0 | panel |
| x11, xext | sem versão declarada | vários |
| xrandr | >= 1.3 | mate-desktop, mate-panel |
| libstartup-notification-1.0 | >= 0.5 (mate-desktop) / >= 0.7 (marco) | mate-desktop, marco |
| iso-codes | sem versão (só dados) | mate-desktop |
| fontconfig / freetype2 | sem versão declarada | msd, mcc |

**OVSB hoje:** GTK+ 3 **3.24.43** e GLib **2.80.5** já estão no sysroot
(`xorg-build/sysroot/`), acima do piso. O Geany 2.1.0 prova que o caminho
"GTK3 estático musl → binário no initramfs" funciona.

## 2. Dependências por componente (v1.28.0, só o que é obrigatório + o opcional relevante)

### 2.1 mate-desktop 1.28.0 (biblioteca base — buildar primeiro)

Obrigatórias: gtk >= 3.22, glib >= 2.50, gio >= 2.26, gdk-pixbuf >= 2.36.5,
dconf >= 0.13.4, x11, iso-codes.
Opcionais: startup-notification >= 0.5, xrandr >= 1.3 (multi-monitor).
Build: Meson (recomendado) ou autotools. Runtime: `dconf-service` rodando
(sem ele, GSettings volta ao default). Não usa systemd. Musl OK (Alpine).

### 2.2 mate-menus 1.28.0 (libmate-menu)

Só `gio-unix >= 2.50`. Meson. `introspection` default true (dá pra desligar).

### 2.3 libmatekbd 1.28.0

glib >= 2.45, gio >= 2.25, gtk >= 3.22, **libxklavier >= 5.2**, x11.
Runtime: dados do XKB (`xkeyboard-config`) — é dado, não lib.

### 2.4 libmatemixer 1.28.0

glib >= 2.50. Backends todos opcionais: Null (sempre, backend mudo),
PulseAudio >= 5.0, ALSA >= 1.0.5, ALSA+udev (libudev), OSS (default off).
Só autotools. Sem som no OVSB hoje: builda com o backend Null.

### 2.5 libmateweather 1.28.0 (repo `mate-desktop/libmateweather`)

gtk >= 3.22, glib >= 2.56, gio >= 2.25, **libsoup-2.4 >= 2.34**,
libxml >= 2.6. Só autotools. Runtime: HTTP pro serviço de meteorologia —
sem rede, o applet do relógio funciona sem previsão do tempo.

### 2.6 marco 1.28.0 (gerenciador de janelas)

Obrigatórias: glib >= 2.58, gio >= 2.25.10, gtk >= 3.22, pango >= 1.2,
mate-desktop >= 1.27.1, libcanberra-gtk3 (sem versão), xres >= 1.2.0, x11.
Opcionais (todas `required: false`): startup-notification >= 0.7,
xcomposite >= 0.3 (compositor, puxa xfixes/xrender/xdamage), xrender,
xcursor, libgtop-2.0, xrandr, xpresent, xinerama, sm+ice (XSMP), shape,
xsync, XKB.
**Build-time extra: `zenity` é exigido no build e usado em runtime**
(diálogos de erro de tema). É GTK3 puro, builda em musl — ou patcha pra
tirar se não quiser levar o zenity.

### 2.7 mate-panel 1.28.0

**Só autotools na 1.28.0** (não há meson.build).
Obrigatórias: glib/gio/gio-unix >= 2.50, gtk >= 3.22, gdk-pixbuf >= 2.26,
pango >= 1.15.4, cairo >= 1.0, mate-desktop >= 1.27.1,
libmate-menu >= 1.21.0, dconf >= 0.13.4, **libwnck-3.0 >= 3.4.6**,
mateweather >= 1.17.0, ice, sm, gmodule, x11, xrandr >= 1.3,
gobject-introspection >= 0.6.7.
Opcionais: libwnck >= 3.32.0 (pré-visualização de janelas no window-list),
Wayland/gtk-layer-shell (**desligar — só X11**).
Runtime: dconf-service, libwnck, dados do libmateweather. O applet
notification-area NÃO precisa de libdbusmenu (protocolo implementado com
código gerado por `gdbus-codegen`).

### 2.8 mate-session-manager 1.28.0

**Só autotools.**
Obrigatórias: glib >= 2.50, gio >= 2.25, gtk >= 3.22,
**dbus-glib-1 >= 0.76**, x11, sm, ice, xext, xau, xcomposite, gl, epoxy.
Opcionais: libsystemd **ou** libelogind (ver §5), egl+glesv2, xtst,
xrender, xtrans, execinfo/backtrace (não existe no musl puro — o configure
já trata como opcional).
Runtime: D-Bus (sessão + sistema), um provedor de sessão (logind/elogind
**ou** ConsoleKit2), X11. Default WM: marco.

### 2.9 mate-settings-daemon 1.28.0

**Só autotools.**
Obrigatórias: glib >= 2.58, gio >= 2.50, gtk >= 3.22, mate-desktop >= 1.27.1,
dconf >= 0.13.4, libmatekbd+libmatekbdui >= 1.17, libxklavier >= 5.2,
fontconfig, xi (XInput), X11/Xext (XKB.h), gio-unix, dbus-glib >= 0.74.
Opcionais (todos `auto`): libnotify >= 0.7, atspi-2 >= 2.0, libcanberra-gtk3,
libmatemixer >= 1.10, polkit >= 0.97, NSS >= 3.11.2 (smartcard, desligar),
rfkill (header `linux/rfkill.h` — desligar com `--disable-rfkill` se o kernel
não expuser), PulseAudio (default **desligado**).
**Não usa systemd, logind, ConsoleKit, upower nem udev** (0 ocorrências no repo).
Runtime: D-Bus (sessão), dconf-service, X11 com XInput/XKB.

### 2.10 caja 1.28.0

**Só autotools.**
Obrigatórias: glib >= 2.58.1, gio/gio-unix >= 2.50, gtk >= 3.22,
gdk-pixbuf >= 2.36.5, mate-desktop >= 1.17.3, pango >= 1.1.2,
libxml >= 2.4.7, gail >= 3.0, libnotify, gthread, gmodule, x11, ice, sm,
gobject-introspection >= 0.6.4.
Opcionais: libexif >= 0.6.14, exempi >= 1.99.5, SELinux (**desligar**),
Wayland/gtk-layer-shell (**desligar**), PackageKit (só `#define`, desligar).
Runtime: GIO; locais de rede/lixeira usam **gvfs** (não é dep de build —
sem gvfs, abre arquivos locais normalmente, sem `sftp://`/`smb://`).

### 2.11 mate-terminal 1.28.0

glib/gio >= 2.50, gtk >= 3.22, **vte-2.91 >= 0.48**, dconf >= 0.13.4, x11.
Opcionais: sm+ice >= 1.0 (XSMP), skey (default true, sem lib externa).
Meson. Runtime: dconf-service, VTE.

### 2.12 mate-control-center 1.28.0

Obrigatórias (Meson): glib >= 2.64, gtk >= 3.22, mate-desktop >= 1.27.1,
libmarco-private >= 1.17, libmate-menu >= 1.21, libmatekbd >= 1.17,
libxklavier >= 5.2, libxml, pango, xcursor, dconf >= 0.13.4, fontconfig,
**libgtop-2.0**, **udisks2**, **polkit-gobject-1** (>= 0.97 no configure.ac),
x11 >= 1.8, xi >= 1.5, xext, xscrnsaver, librsvg-2.0, libcanberra-gtk3.
Opcionais: accountsservice >= 0.6.39 (capplet about-me),
ayatana-appindicator3 **ou** appindicator3 >= 0.0.13 (ver §5).
**Buildar via Meson** — o `configure.ac` (autotools) exige `systemd >= 248`
incondicionalmente; o `meson.build` não tem systemd. Runtime: D-Bus do
sistema (udisks2/polkit/accountsservice/timedated), dconf-service, `udisksd`,
`polkitd`, `accounts-daemon` (se o about-me for usado).

## 3. Dependências externas à org mate-desktop

| Dep | Quem precisa | Versão mínima | Origem |
|---|---|---|---|
| libwnck-3.0 | mate-panel | >= 3.4.6 (previews >= 3.32.0) | GNOME |
| libxklavier | libmatekbd, msd, mcc | >= 5.2 (+ `xkeyboard-config` em runtime) | freedesktop |
| libgtop-2.0 | marco (opc.), mcc | sem versão declarada | GNOME |
| vte-2.91 | mate-terminal | >= 0.48 | GNOME |
| libsoup-2.4 | libmateweather | >= 2.34.0 | GNOME |
| libcanberra-gtk3 | marco, msd (opc.), mcc | sem versão declarada | freedesktop |
| udisks2 | mcc | sem versão declarada | freedesktop (daemon `udisksd`; precisa de provedor de udev + D-Bus) |
| polkit-gobject-1 | msd (opc.), mcc | >= 0.97 | freedesktop (daemon `polkitd`; precisa de backend JS, duktape no Alpine, ou build sem ele) |
| accountsservice | mcc (opc.) | >= 0.6.39 | freedesktop (daemon `accounts-daemon`; usa `org.freedesktop.login1` — ver §5) |
| at-spi2-core | msd (opc.) | >= 2.0 | freedesktop |
| libnotify | msd (opc.), caja | >= 0.7.0 | — |
| libexif / exempi | caja (opc.) | >= 0.6.14 / >= 1.99.5 | — |
| dbus-glib-1 | mate-session-manager | >= 0.76 | freedesktop (obsoleto, mas obrigatório aqui) |
| libepoxy + Mesa GL | mate-session-manager (GL_TEST) | sem versão declarada | — |
| libpulse / alsa | libmatemixer, msd (opc.) | libpulse >= 5.0 / alsa >= 1.0.5 | — |
| zenity | marco (build + runtime) | sem versão declarada | GNOME (GTK3 puro) |
| gobject-introspection | vários (opc.) | >= 0.6.7 | pesado (Python + libffi) — desligar onde for opcional |

## 4. O que o OVSB já tem e o que falta

Levantamento em 2026-12-13 ~11:45, HEAD `7af7b60` (MLFQ), branch
`roadmap/fase1-addrspace`, working tree suja e compartilhada com outras
frentes. Vale pro estado lido nessa hora.

### 4.1 Já tem (pronto ou acima do piso)

| Necessidade | Estado | Evidência |
|---|---|---|
| GTK3 3.24.43 / GLib 2.80.5 / cairo 1.18.4 / Pango 1.52.2 / freetype 2.13.2 / fontconfig 2.15.0 / gdk-pixbuf 2.42.12 / harfbuzz 8.5.0 / ATK 2.52.0 | ✅ no sysroot | `xorg-build/sysroot/usr/lib/pkgconfig/` |
| libX11, libxcb + extensões, libXtst, libXi, libXrandr, libXrender, libXcomposite, libXdamage, libXcursor, libXfixes, libXinerama, libXext, libXft, libICE/libSM | ✅ no sysroot (`.a` estáticos) | sysroot |
| libdbus-1 1.14.10, libsoup 3.0, sqlite3, libxml2, libxslt, ICU, OpenSSL, libsecret, Mesa 25.2.8, EGL/GLESv2 | ✅ no sysroot | sysroot |
| Xfbdev 1.19.6 com RANDR, RENDER, COMPOSITE, DAMAGE, XFIXES, SHAPE, SYNC, MIT-SHM, DPMS, XKEYBOARD, XINPUT, XTEST, Present, XVideo | ✅ (via `strings` no binário — confirmar com `xdpyinfo`) | `userland/build/Xfbdev` |
| AF_UNIX (STREAM + DGRAM), socketpair, SCM_RIGHTS/SCM_CREDENTIALS, SO_PASSCRED | ✅ | `kernel/src/kernel/socket.rs` |
| epoll, poll/ppoll/pselect6, timerfd, eventfd, signalfd | ✅ reais | `kernel/src/kernel/epoll.rs`, `fdobj.rs` |
| Threads (clone/CLONE_VM, TLS), sinais, fork/execve, mmap/munmap/brk, getrandom, memfd_create, seccomp/caps/prctl, PTY/TTY | ✅ | `kernel/src/compat/linux/syscalls.rs` (225 arms) |
| /proc parcial (meminfo, cpuinfo, version, uptime, loadavg, stat, mounts, cmdline, `/proc/<pid>/stat,status,cmdline,statm,maps,exe,cwd,fd/,comm,environ`, `/proc/self`) | ✅ parcial | `kernel/src/kernel/procfs.rs` |
| /sys mínimo estático (DRM, PCI, block, `/sys/class/net/eth0`) | ✅ mínimo | `kernel/src/kernel/sysfs.rs` |
| Carregamento dinâmico ET_DYN + ld-musl no initramfs (24 slots de 32 MB, `0x10000000..0x40000000`) | ✅ nos casos testados (`dyntest`/`dynhello`, static-PIE) | `kernel/src/compat/linux/elf.rs` |
| MLFQ (3 níveis, quantum 10/20/40 ms) | ✅ aplicado (commit `7af7b60` / OvsbK `c8b34b7`) | `docs/tipos-pr86-no-ovsb.md` |
| Arena anônima por processo (first-fit + reuso + reaper) | ✅ já melhor que o fix do PR #86 (não aplicado por decisão) | `kernel/src/kernel/addrspace.rs` |
| Geany 2.1.0 (GTK3) buildado | ✅ binário existe (39 MB, estático musl) — **mas não commitado e fora do initramfs** (ver §7) | `userland/build/geany`, `docs/geany-port.md` |

### 4.2 Falta

| Necessidade | Estado | Prioridade |
|---|---|---|
| **dconf / GSettings persistente** (daemon `dconf-service` + libdconf) | ❌ ausente — nenhum `dconf` no sysroot | **Alta** |
| **inotify real** (existe como stub: `add_watch` devolve wd, **nunca entrega evento**; só `IN_IGNORED` no `rm_watch`/close) | ❌ stub — `GFileMonitor`, Caja e msd nunca receberiam eventos de mudança de arquivo | **Alta — maior bloqueador funcional** |
| `dlopen` de `.so` de plugin (applets do mate-panel, extensões da Caja) | ⚠️ não validado em runtime — ET_DYN + ld-musl funcionam nos casos testados, mas plugin `.so` nunca foi carregado | **Alta — validar cedo** |
| Futex com fila de espera real (hoje WAIT = yield-loop, WAKE = no-op) | ⚠️ funciona, gasta CPU e tem latência — apps GTK são pesados em threads (workers do GIO, dconf, GVFS) | Média |
| netlink / AF_NETLINK (uevent via socket, `GNetworkMonitor`) | ❌ ausente (zero ocorrências no repo) | Média — dá pra viver sem NetworkManager (polling de `/sys` ou D-Bus) |
| devtmpfs / `mknod` | ❌ ausente (`/dev` é VFS estático com nós fixos) | Média — sem udev/systemd, esperado |
| Logind/ConsoleKit (sessão hoje é só utmp/wtmp via XDM) | ❌ ausente | Média — ver §5 |
| PulseAudio/PipeWire (só `/dev/dsp` + `audiod`) | ❌ ausente | Média — `mate-volume-control`/`mate-media` sem backend; libmatemixer usa backend Null |
| /proc/sys, /proc/net, /proc/bus, /proc/irq | ❌ ausentes | Baixa (a maioria dos apps tolera) |
| /sys/class/power_supply, backlight, /sys/kernel, /sys/fs | ❌ ausentes | Baixa |
| io_uring / pidfd | ❌ `-ENOSYS` explícito (glib/musl toleram com fallback) | Baixa |
| XCURSOR no Xfbdev (só `XFixesCursor*` nas strings), GLX não verificado, XInput2 e versão do RandR não verificadas | ⚠️ a confirmar com `xdpyinfo` | Baixa–média |
| `linux/rfkill.h` no kernel (plugin rfkill do msd) | ❌ — ou desliga com `--disable-rfkill` | Baixa |

## 5. Decisões (confirmadas nas fontes)

- **Sessão: ConsoleKit2 primeiro, elogind como alternativa.** O
  `mate-session-manager` 1.28.0 tem os dois caminhos no código:
  `--with-systemd` (auto) e `--with-elogind`; em runtime decide por
  `LOGIND_RUNNING()` (existe `/run/systemd/seats/`?). Sem logind, cai no
  `gsm-consolekit.c` (D-Bus `org.freedesktop.ConsoleKit`, sem lib de build).
  Com `--with-systemd=no`, o binário é 100% ConsoleKit. **ConsoleKit2 é
  alternativa válida e nativa — o fallback original do GNOME 2, não um hack.**
  O elogind precisa de D-Bus system + cgroups (cgroups no kernel OVSB não
  foram levantados — verificar antes de escolher elogind). Começar por
  ConsoleKit2 (só precisa do daemon + D-Bus system); elogind fica pra depois,
  se o accountsservice exigir login1.
- **NÃO logind/systemd:** não há systemd no OVSB. Nenhum outro componente do
  escopo linka libsystemd.
- **mate-control-center via Meson** (o autotools exige `systemd >= 248`
  incondicionalmente; o Meson não tem systemd). Em runtime, o `time-admin`
  precisa de um provedor `org.freedesktop.timedate1` — sem ele, só o capplet
  de data/hora falha.
- **upower: FORA do escopo.** Nenhum componente do escopo precisa dele
  (0 ocorrências em mcc e msd). upower só aparece no mate-power-manager,
  que está fora. (Correção: a lista inicial incluía upower por engano.)
- **accountsservice com ConsoleKit2 puro: ressalva.** O accountsservice usa
  `org.freedesktop.login1`, que o ConsoleKit2 não fornece — provável que o
  capplet about-me não funcione sem elogind. Não confirmado na fonte.
  Caminho: about-me opcional/desligado na primeira versão; elogind depois,
  se fizer falta.
- **appindicator no mcc:** a opção é `auto` e dá `error()` se nenhuma das
  duas libs (ayatana ou ubuntu) existir. Pro OVSB: fornecer uma das duas
  ou patchar a opção.
- **Musl: viável, e o Alpine é a referência.** O Alpine Linux empacota o
  MATE 1.28 completo em musl (metapacote `mate-desktop-environment` 1.28.0)
  e builda o `mate-session-manager` 1.28.0 com `elogind-dev`. Os APKBUILDs
  do Alpine são o mapa de como resolver cada dependência.
- **Desligar no OVSB:** SELinux e Wayland/gtk-layer-shell (caja, panel),
  smartcard/NSS e rfkill (msd), PulseAudio (msd default já desligado),
  gobject-introspection onde for opcional (pesado: Python + libffi).

## 6. Ordem das etapas (não pula) — com gates

**Etapa 1 — ELF dinâmico.**
O loader já existe e funciona nos casos testados (ver §4.1). O trabalho aqui
é **validar `dlopen` de `.so` de plugin** em runtime no QEMU (applets do
mate-panel e extensões da Caja dependem disso) e fechar os gaps que o teste
mostrar. Gate: um `.so` de teste carrega via `dlopen`, resolve símbolos e
descarrega sem panic. Se travar num bloqueador de kernel que é projeto à
parte, reporta e segue pra etapa que não depende dele.

**Etapa 2 — GTK3.**
O GTK3 já está no sysroot (3.24.43). O trabalho aqui é **recolocar o Geany
no initramfs e commitar** (o wiring foi perdido por edição paralela — ver
§7) e validar no QEMU. Gate: janela do Geany abre no QEMU (não só no Xvfb
do host). O Geany é o molde de build pra todo o resto do MATE.

**Etapa 3 — Kernel (só o que dbus/udev precisarem).**
AF_UNIX, epoll, timerfd/eventfd/signalfd já existem — nada a fazer por
eles. O trabalho é: **inotify real** (hooks no tmpfs/ext2 — maior
bloqueador funcional), **futex com fila de espera** (média) e, se for o
caso, netlink (adiável — dá pra viver sem). `/proc/sys` e `/proc/net`
são baixa prioridade. Gate: `inotifywait` de teste recebe evento real de
criação/alteração de arquivo; futex WAIT acorda no WAKE sem polling.

**Etapa 4 — D-Bus (daemon + libdbus).**
A lib estática libdbus-1 1.14.10 já está no sysroot. Existe um daemon
próprio `dbus-lite` (`userland/dbus/dbus-lite.c`) — decidir: endurecer o
dbus-lite pro protocolo completo ou portar o `dbus-daemon` de referência.
O mate-session-manager precisa ainda de **dbus-glib >= 0.76**. Gate:
`dbus-daemon` (sessão + sistema) sobe, `dbus-send`/`dbus-monitor`
fazem round-trip, e um app GTK conecta no barramento de sessão.

**Etapa 5 — GSettings/dconf.**
Portar o dconf (daemon `dconf-service` + libdconf) ou backend alternativo.
Gate: `gsettings set` persiste e `gsettings get` lê o mesmo valor depois
de reiniciar o daemon (e depois de reboot).

**Etapa 6 — ConsoleKit2.**
Daemon `console-kit-daemon` + D-Bus system. Sem lib de build pro
mate-session-manager (só D-Bus). Gate: o mate-session-manager inicia
uma sessão via ConsoleKit e o `ck-list-sessions` mostra a sessão ativa.

**Etapa 7 — udev (ou equivalente mínimo).**
Necessário pro udisks2 (mcc) e pro backend ALSA+udev do libmatemixer
(opcional). O core do MATE não precisa de udev — pode ficar pra depois
do core. Gate: dispositivo USB aparece e some com evento; `udisksctl`
lista o disco.

**Etapa 8 — polkit (+ udisks2).**
polkit (obrigatório no mcc, opcional no msd): daemon `polkitd` precisa
de backend JS (duktape, como no Alpine) ou build sem ele. udisks2:
precisa de provedor de udev + D-Bus. **upower fora** (ver §5). Gate:
`polkitd` responde a um check; capplets do mcc que pedem auth funcionam.

**Etapa 9 — MATE core.**
Ordem de build:
`mate-common` (só build-time) → `mate-desktop` → `mate-menus`,
`libmatekbd`, `libmatemixer`, `libmateweather`, `libwnck` (externo) →
`marco` → `mate-panel` → `mate-session-manager` (ConsoleKit2;
`--with-systemd=no`) → `mate-settings-daemon`.
Gates com print: primeira janela do marco, primeiro painel, primeira
sessão MATE completa (marco + painel + settings-daemon).

**Etapa 10 — Resto.**
caja, mate-terminal, mate-control-center (via Meson; resolver o
appindicator; accountsservice opcional/desligado na primeira versão).
Gate: caja abre pasta local, mate-terminal abre, mcc abre os capplets
principais.

## 7. Bloqueadores e riscos

1. **inotify stub** — o maior bloqueador funcional depois do `dlopen`.
   Sem eventos reais, `GFileMonitor`, Caja e msd ficam cegos a mudança
   de arquivo. É trabalho de kernel (hooks no tmpfs/ext2).
2. **`dlopen` de plugin não validado** — se o loader dinâmico falhar em
   `.so` de plugin, os applets do painel e as extensões da Caja não
   carregam. Validar na Etapa 1, antes de buildar o resto.
3. **Working tree suja e compartilhada.** O Geany perdeu o wiring do
   initramfs porque outra frente reescreveu o `initramfs.rs` por cima
   (`grep -ci geany kernel/src/kernel/initramfs.rs` = 0 no estado atual,
   apesar de `docs/geany-port.md` afirmar 202 entradas). O porte do
   MATE deve começar de um commit limpo e versionado, com as entradas
   de initramfs **geradas por script** (como
   `~/workspace/geany-port/gen-initramfs-entries.py`), não à mão —
   senão os binários do MATE somem da ISO do mesmo jeito.
4. **Branch atual é `roadmap/fase1-addrspace`, não `main`; `build/` é
   reescrito por outras frentes a qualquer momento.** Medir SHA/tamanho
   da ISO antes de cada run e copiar artefatos pra scratch antes de
   verificar.
5. **Xfbdev 1.19.6 antigo** (última série com Xfbdev; 1.20.14 não tem
   Xfbdev). XCursor ausente nas strings, GLX não verificado, RandR de
   um só modo (1024x768x32, sem troca real de modo). Marco com
   compositor depende do que o X exportar — confirmar com `xdpyinfo`.
   Tudo em software (llvmpipe via Mesa 25.2.8).
6. **X para de aceitar clientes novos depois de ~7** (bloqueador
   conhecido da Fase 10; commit `76d6fe9` trata do tema — não verificado
   em runtime neste levantamento). O MATE abre muitos clientes X
   (painel + applets + settings-daemon + terminal...) — se o limite
   voltar, o desktop MATE morre cedo. Revalidar no boot do MATE.
7. **musl 1.2.2-git + toolchain em caminho fixo** (`/home/hatch`) — o
   build só funciona nessa máquina. `backtrace()` (execinfo) não existe
   no musl — o configure do msm já trata como opcional.
8. **Autotools em 4 componentes** (mate-panel, mate-session-manager,
   mate-settings-daemon, caja, libmatemixer, libmateweather): não há
   meson.build na 1.28.0 — o cross-build musl vai por autotools, com
   mais chance de atrito que o Meson.
9. **elogind precisa de cgroups** (não levantado no kernel OVSB) — por
   isso ConsoleKit2 primeiro.

## 8. O que NÃO entra

- fvwm3 continua como fallback (não remove, não quebra).
- upower (ninguém do escopo precisa).
- NetworkManager (impossível sem netlink; fora do escopo — rede
  continua via RNDIS/virtio-net do OVSB).
- PulseAudio/PipeWire (fora do escopo inicial; libmatemixer com
  backend Null).
- systemd/logind (não há systemd no OVSB).
- Wayland, SELinux, smartcard, rfkill.
- gvfs (só runtime opcional da caja; sem ele, arquivos locais funcionam).
- Luna, iDroid e canal: não se mexe.
