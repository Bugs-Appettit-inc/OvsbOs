# initramfs.rs - Initramfs embutido no kernel (Fase 5)

**Caminho do Código:** `src/kernel/initramfs.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [elf.rs](../compat/linux/elf.rs.md) (`load` lê daqui), [syscalls.rs](../compat/linux/syscalls.rs.md) (VFS lê `FILES`/`LINKS`)
**É dependência de:** [syscall.rs](syscall.rs.md) (`do_open`/`do_read` de arquivos), [main.rs](main.rs.md) (`kmain` lança o shell via `spawn_elf("/bin/shell")`)

## 📌 Responsabilidade
- Embutir os ELFs de userland e arquivos no binário do kernel via `include_bytes!` e expô-los como um FS só de leitura (a "árvore" que o VFS Linux (`syscalls.rs`) e o `do_open` nativo leem).

## ⚙️ Detalhes de Implementação
- **`FILES`**: `include_bytes!` de `userland/build/*.elf`: `/bin/shell`, `/bin/hello`, `/bin/linux-hello`, `/bin/linux-tls-test`, `/bin/busybox`, `/hello.txt` (texto "Ola do initramfs ORRA..."). Item 31 (D-Bus) acrescentou: `/bin/dbus-daemon`, `/bin/dbustest`, `/bin/dbus-send`, `/bin/settingsd`, `/bin/notifyd`, `/bin/lockd` (ver `docs/userland/dbus/dbus-lite.c.md` e `docs/userland/apps/dbus-daemon.c.md`). Item 33 (áudio) acrescentou: `/bin/audiod`, `/bin/mixer`, `/bin/audiotest` (ver `docs/userland/audio/audio-lite.c.md` e `docs/userland/apps/audiod.c.md`). Item 22 (pacotes) acrescentou: `/bin/curl`, `/bin/pkg`, `/bin/pkgtest` (ver `docs/userland/apps/curl.c.md` e `docs/userland/apps/pkg.c.md`).
- **`LINKS`**: tabela com 53 symlinks de applets BusyBox (sh, ash, ls, cat, echo, cp, mv, rm, mkdir, rmdir, pwd, uname, env, true, false, sleep, ps, test, touch, clear, hostname, date, whoami, id, head, tail, wc, grep, find, vi, less, more, dmesg, mount, umount, free, uptime, kill, su, login, chmod, ln, which, xargs, sed, awk, tar, gzip, printf, seq, yes, basename, dirname) — todos apontando para `/bin/busybox`.
- **`find(path)`**: busca exata em `FILES` (não segue symlinks — o `elf::load` resolve os links antes via `readlink`). **`readlink(path)`**: alvo do symlink, ou None. **`list_dir`**, **`list_links`**: enumeração para o `getdents64`.
- O `userland/Makefile` copia o BusyBox para `userland/build/busybox` (regra `build/busybox`); o kernel depende do userland (`Makefile` raiz, alvo `userland` phony com receita).

## 🔗 Interligações
- **Conexão com Kernel:** o VFS (`syscalls.rs`) e o `do_open`/`do_read` nativos leem daqui; o `elf::load` carrega os ELFs daqui.
- **Conexão com Userland:** é o "disco" do userland — todos os binários que o shell executa vêm daqui.

## 💡 Notas e Débitos Técnicos
- FS só de leitura (escrita/criação → `-EROFS`); um disco real (FAT32/ext2, Reboot.md §8) é trabalho futuro — o initramfs é o passo intermediário.
- Validado no QEMU 2026-12-03 23:12: `busybox ls /bin` lista as 58 entradas (53 symlinks + 5 arquivos); `cat /hello.txt` lê o arquivo.

## Item 23 — binários do multiusuário
- Entradas `/bin/xlogin`, `/bin/xsession`, `/bin/multitest`, `/bin/who`.
- **`/bin/who` removido de `LINKS`** (antes apontava para o coreutils) — o `who` do coreutils lia o utmp do Linux e não via ninguém; o VFS devolve o PRIMEIRO match em `LINKS`.
- **`/etc/shadow` 0600:** `initramfs_file_mode` devolve 0600 para `/etc/shadow` (antes 0644 — qualquer usuário lia os hashes; o open de arquivos do initramfs agora checa a permissão).

## Item 36 — ISO limpa (testes só no build de dev)
- **Feature `dev-tests`** (ver `Cargo.toml`): as entradas de teste em `FILES` têm `#[cfg(feature = "dev-tests")]` — 54 entradas (addrtest, printargv, forktest, exectest, stattest, segvtest, hog, memstress, dup2test, jobctl, musljob, blktest, ext2test, tmpfstest, nettest, dnstest, sndtest, usbtest, proctest, inittest, killtest, egl-test, phdr-test, xinfo, socktest, ptytest, hello, linux-hello, linux-tls-test, epoll-test, drm-test, logintest, multitest, dbustest, pkgtest, audiotest, appstest, toolstest, cleanisotest, hello-pie, poptest, pipetest, dynhello, dyntest, linuxtest, xevtest, xkeypty, ximtest, ptyio, sptest, spdiag3, spdiag2, evtest, tmuxdiag) + `/usr/share/man/man1/toolstest.1`. Sem a feature (padrão: `make`, CI "Build ISO"), o kernel não os embute.
- **Ficam na ISO final** (decisão documentada no cabeçalho do `initramfs.rs`): `/bin/xfocus` (o xsession o lança e espera — componente da sessão), `/bin/mkfs.ext2` (utilitário de sistema), `/bin/wm` e `/bin/term` (apps legados da Fase 6, não testes), `/music/test.wav`, `/video/test.ovv`, `/video/test.wav` e `/roms/dmg-acid2.gb` (mídia/ROM padrão do wavplay, vidplay e do menu "Game Boy" do fvwm), `/hello.txt` (demonstração).
- **`build.rs`:** o extrator de caminhos embutidos lê os literais `"/userland/..."` do fonte (incluindo os com `#[cfg]`), então o modo stub continua criando os arquivos vazios e o `rerun-if-changed` continua valendo — nenhuma mudança no `build.rs` foi necessária.
- **Verificação:** `userland/cleanisotest.c` (ver `docs/userland/cleanisotest.c.md`) + `tests/dbg-cleaniso.py` (boot A dev + boot B limpa no mesmo disco ext2).

## Frente 1 — symlinks dos processos WebKit (run10/run11, 2026-12-11)
- O binario Release do WebKitGTK foi construido com `DEVELOPER_MODE` off e ignora o `WEBKIT_EXEC_PATH`: procura os processos no caminho compilado `/usr/local/libexec/webkit2gtk-4.1`, que nao existe no initramfs. Sem os links em `LINKS` o Surf morria com "Unable to spawn a new child process: Failed to spawn ... WebKitNetworkProcess (No such file or directory)" (ver `/home/surf-stderr.log` da run10) e segfaultava (pid 36, rip `0x37a26c17`, 139). Os processos vivem no disco (`/home/webkit2gtk-4.1`); os links fecham o caminho compilado p/ la. A run11 passou a falhar no `WebKitWebProcess` (falta de frames, nao de caminho — ver `addrspace.rs.md`).

## Item 20 — config do Surf
- Entrada `/etc/surf.conf` (fonte: `userland/surf.conf`): homepage, search_url e zoom do navegador grafico. Entrou no initramfs antes do binario do surf — o arquivo e texto versionado e nao depende das libs WebKitGTK; quando o surf chegar, a config ja estara no lugar.
- **`/bin/surf` NAO vai no initramfs (decisao):** o binario estatico tem ~161 MB e o GitHub rejeita arquivo acima de 100 MB no push — ele nao pode ser versionado em `userland/build/` como os outros binarios. O surf e os dois processos WebKit (`WebKitWebProcess`, `WebKitNetworkProcess`, ~170 MB cada) vao no disco ext2 (`/home`); o surf e lancado pelo wrapper `/home/bin/surf` (exporta `WEBKIT_EXEC_PATH=/home/webkit2gtk-4.1`). Ver `tests/dbg-wk-surf.py`.
