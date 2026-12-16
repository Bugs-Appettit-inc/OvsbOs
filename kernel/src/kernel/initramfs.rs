// OvsbOS ORRA - Initramfs embutido (Fase 5).
//
// Os ELFs do userland sao compilados fora do kernel (userland/Makefile)
// e embutidos no binario do kernel via `include_bytes!`. O carregador
// ELF (compat/linux/elf.rs) e o VFS minimo (openat/read/fstat da
// camada Linux) leem daqui. Sem disco real ainda (FAT32/ext2 e debito
// futuro — ver Reboot.md §8.2); o initramfs e o disco do ORRA por ora.
//
// **Caminho do Codigo:** `src/kernel/initramfs.rs`
// **Depende de:** `userland/build/*.elf` (gerados antes do kernel —
//   ver o Makefile da raiz, alvo `userland`), `userland/hello.txt`,
//   `userland/build/busybox` (baixado — ver docs/userland/busybox.md)
// **E dependencia de:** [../compat/linux/elf.rs](../compat/linux/elf.rs.md),
//   [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md) (VFS),
//   [syscall.rs](syscall.rs.md) (open de arquivos)
//
// **ISO limpa (Fase 9 item 36):** as entradas marcadas com
// `#[cfg(feature = "dev-tests")]` sao programas de teste e diagnostico
// (addrtest, toolstest, egl-test, logintest, ...) e SO entram no
// initramfs no build de dev (`make dev`, feature `dev-tests` — ver
// Cargo.toml). A ISO final (`make`, CI "Build ISO") nao os embute:
// o /bin dela so tem os programas do sistema. Ficam DE FORA da
// divisao (isto e, na ISO final) por decisao documentada:
//   - `/bin/xfocus`: o xsession o lanca e espera por ele (foco
//     inicial do desktop) — componente da sessao, nao teste.
//   - `/bin/mkfs.ext2`: utilitario de sistema (formata discos),
//     nao programa de teste.
//   - `/bin/ovsb-install`: instalador do sistema no pendrive
//     (docs/instalador-ovsb.md §3), nao programa de teste.
//   - `/bin/partprobe`: relê a tabela de particoes sem reboot
//     (§2.8), utilitario do instalador/sistema.
//   - `/boot/grub-core.img`, `/boot/grub-boot.img`: blobs do GRUB
//     que o instalador grava no pendrive (gerados no host).
//   - `/bin/wm`, `/bin/term`: apps legados da Fase 6 (nao testes).
//   - `/music/test.wav`, `/video/test.ovv`, `/video/test.wav`,
//     `/roms/dmg-acid2.gb`: midia/ROM padrao do wavplay, vidplay e
//     do menu "Game Boy" do fvwm (que os lanca sem argumento).
//   - `/hello.txt`: arquivo de demonstracao (nao e programa).
// A lista exata de testes vive em `userland/cleanisotest.c`
// (DEV_ONLY) e e verificada pelo harness `tests/dbg-cleaniso.py`.

/// Um arquivo do initramfs: caminho + conteudo.
pub struct InitFile {
    pub path: &'static str,
    pub data: &'static [u8],
}

pub static FILES: &[InitFile] = &[
    InitFile {
        path: "/bin/shell",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/shell.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/hello",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/hello.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/linux-hello",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/linux-hello.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/linux-tls-test",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/linux-tls-test.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/epoll-test",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/epoll-test.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/drm-test",
        // Fase 7: teste do DRM minimo (/dev/dri/card0, virgl).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/drm-test.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/addrtest",
        // Fase 1 do roadmap: isolamento de espacos de endereco (fork
        // com escrita no mesmo VA + NULL-deref do filho).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/addrtest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/printargv",
        // Fase 1 do roadmap: diagnostico do argv do execve.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/printargv.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/forktest",
        // Fase 1 do roadmap: diagnostico do fork+execve (popen do X).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/forktest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/exectest",
        // Fase 1 do roadmap: diagnostico do execve do egl-test.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/exectest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/stattest",
        // Fase 1 do roadmap: diagnostico do "not found" do ash
        // (stat/access/openat/getdents64 em /bin/egl-test).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/stattest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/segvtest",
        // Fase 1 do roadmap, item 2: entrega de SIGSEGV (handler
        // que imprime e sai com 42, depois NULL-deref).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/segvtest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/hog",
        // Fase 1 do roadmap, item 3: CPU hog p/ validar o
        // escalonador preemptivo (loop puro em Ring 3, ou loop de
        // getpid() com o arg "sys").
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/hog.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/memstress",
        // Fase 1 do roadmap, item 4: estresse de memoria — N filhos
        // que crescem o brk, fazem mmap, desfazem e saem; valida o
        // reaper do espaco de endereco (frames voltam a linha de
        // base) e o fix do do_brk (sem vazamento por crescimento).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/memstress.elf")),
    },
    #[cfg(feature = "java-jey")]
    InitFile {
        path: "/bin/java",
        // Java nosso (OvsbOS-Jey): HotSpot 27 ring 3 como programa
        // separado (GPLv2+CE), backend traduzido p/ as syscalls
        // Linux do OVSB. Receita: userland/java-jey/build.sh;
        // blob fora do git (userland/build/java-jey.elf).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/java-jey.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/javatest",
        // Fase 12 (Minecraft 1.7.10): teste dos bloqueadores 4 e 5 do
        // HotSpot — FPU/SSE por processo e munmap parcial (+ sonda da
        // arena de 48 MB). Roda como PID 1 no teste (substituindo o
        // init.elf) e imprime no serial; ver
        // docs/minecraft-1.7.10-investigacao.md, secao 10.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/javatest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/i915test",
        // Fase 12 (driver i915, passos 1-4): teste do GEM minimo da
        // HD 2500 — VERSION "i915", GETPARAM CHIPSET_ID, GET_APERTURE,
        // GEM_CREATE, GEM_MMAP_OFFSET + mmap, padrao e GEM_CLOSE.
        // Saida 3 = sem i915 (esperado no QEMU); no PC real valida
        // o GEM do driver. Ver docs/i915-passos-1-4.md.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/i915test.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/dup2test",
        // Fase 1 do roadmap, item 6: valida o dup2 (fd alto e alvos
        // 0/1/2) e o EBADF p/ fd invalido.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dup2test.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/jobctl",
        // Fase 2 do roadmap, item 10: diagnostico do controle de
        // job do terminal (a sequencia do ash: tcgetpgrp/tcsetpgrp).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/jobctl.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/musljob",
        // Fase 2 do roadmap, item 10: mesmo diagnostico do jobctl,
        // mas com a libc musl (getpgrp/tcgetpgrp/tcsetpgrp da libc).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/musljob")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/blktest",
        // Fase 3 do roadmap, item 11: teste do disco virtio-blk
        // (/dev/vda) — padrao por setor, pread/pwrite, casos de erro.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/blktest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/ext2test",
        // Fase 3 do roadmap, item 12: teste do ext2 gravavel + mount
        // em /home — mkdir/rename/link/truncate/getdents, chdir e
        // dirfd relativo, fsync/sync, umount/remount e persistencia
        // entre reboots (modo "verify").
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/ext2test.elf")),
    },
    InitFile {
        path: "/bin/mkfs.ext2",
        // Fase 3 do roadmap, item 12: formata /dev/vda como ext2 rev 0
        // (blocos de 4 KiB, 1 grupo, ate 128 MiB).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/mkfs.ext2.elf")),
    },
    InitFile {
        path: "/bin/ovsb-install",
        // Instalador do OVSB no pendrive (docs/instalador-ovsb.md §3):
        // MBR + core.img do GRUB + partprobe + mkfs.ext2 nos nos de
        // particao + copia do kernel + grub.cfg + verificacao. Vai
        // na ISO limpa (fora de dev-tests, como o mkfs.ext2).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/ovsb-install.elf")),
    },
    InitFile {
        path: "/bin/partprobe",
        // Relê a tabela de particoes sem reboot (ioctl BLKRRPART,
        // docs/instalador-ovsb.md §2.8) e lista as particoes
        // enxergadas. Vai na ISO limpa (fora de dev-tests).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/partprobe.elf")),
    },
    InitFile {
        path: "/boot/grub-core.img",
        // core.img do GRUB i386-pc p/ o instalador gravar no setor 1
        // do pendrive (gerado no host pelo Makefile, mesmos 15
        // modulos e prefix do scripts/build-usb-image.sh). Vai na
        // ISO limpa (fora de dev-tests).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/grub-core.img")),
    },
    InitFile {
        path: "/boot/grub-boot.img",
        // boot.img do GRUB i386-pc (os 440 primeiros bytes vao p/ o
        // MBR do pendrive). Copia do grub i386-pc do host, via
        // Makefile. Vai na ISO limpa (fora de dev-tests).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/grub-boot.img")),
    },
    #[cfg(feature = "stage3-iso")]
    InitFile {
        path: "/boot/stage3.tar.xz",
        // Tarball stage3 (docs/instalador-ovsb.md §2.9) embutido SO
        // na ISO do instalador (`make installer-iso`, feature
        // stage3-iso): o ovsb-install extrai boot/ na P1 e o
        // esqueleto do /home na P2. Fora da ISO limpa/dev (o
        // tarball contem um kernel; embutir sempre criaria
        // dependencia circular no build).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/build/ovsbos-orra-stage3.tar.xz")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/tmpfstest",
        // Fase 3 do roadmap, item 13: teste do tmpfs completo —
        // mkdir aninhado, arquivos (incl. 200 KiB), truncate/seek,
        // getdents, rename/link/unlink/rmdir, stat/access/chdir,
        // dirfd relativo e /tmp/.fvwm/ com escrita.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/tmpfstest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/nettest",
        // Fase 4 do roadmap, item 15: teste da rede virtio-net +
        // pilha TCP/IP — DHCP (IP via getsockname), ping no gateway
        // (ICMP raw), DNS (UDP p/ 10.0.2.3), UDP echo p/ o host,
        // HTTP GET via TCP p/ o host e listen/accept (o host conecta
        // de volta pelo hostfwd).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/nettest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/dnstest",
        // Correcao do teste manual, pre-requisito do item 22: sonda
        // dos caminhos de DNS real — UDP/TCP p/ o DNS do DHCP
        // (opcao 6, via getsockopt SO_ORRA_DNS) e p/ 8.8.8.8, +
        // HTTP GET real. Imprime "DNSTEST <passo> OK/FAIL".
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dnstest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/sndtest",
        // Fase 4 do roadmap, item 16: teste do som AC97 — tom de
        // 440 Hz (2 s) + 880 Hz (1 s), 48 kHz S16 stereo, via
        // /dev/dsp, com SYNC entre os tons.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/sndtest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/usbtest",
        // Fase 5 do roadmap, item 17: teste do USB xHCI — lista
        // os dispositivos por ioctl e espera uma tecla no teclado
        // HID (interrupt IN via /dev/usbhid).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/usbtest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/temp",
        // Fase 11: segurança térmica no PC real — lê /proc/thermal
        // (DTS via MSR) e imprime a temperatura da CPU com aviso
        // (85 °C) / crítico (95 °C). Ferramenta de diagnóstico,
        // só na ISO de dev (como usbtest/proctest).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/temp.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/proctest",
        // Fase 6 do roadmap, item 29: teste do /proc, /sys e
        // /dev dinamico — roda todas as checagens e imprime
        // "PROCTEST PASS n/n" (ou FAIL com o passo).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/proctest.elf")),
    },
    InitFile {
        path: "/bin/init",
        // Fase 6 do roadmap, item 28: PID 1 em userspace — sobe os
        // servicos (shell + xstart), reinicia o que morre, reapa os
        // orfaos (subreaper) e desliga/reinicia limpo. O kmain o
        // lanca como primeiro processo (pid 1).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/init.elf")),
    },
    InitFile {
        path: "/bin/xstart",
        // Fase 6 do roadmap, item 28: supervisor do desktop — sobe
        // X + fvwm + st e fica vivo enquanto o X viver; quando o X
        // morre, sai e o init reinicia o servico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xstart.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/inittest",
        // Fase 6 do roadmap, item 28: teste do init — PID 1 existe
        // + danca do orfao (re-parent p/ o init).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/inittest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/splash",
        // Fase 9 do roadmap, item 37: tela de boot — logo OvsbOS,
        // modulos carregando, barra de progresso; sai sozinho quando
        // o desktop sobe. Subido pelo /bin/init (one-shot).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/splash.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/splashtest",
        // Fase 9 do roadmap, item 37: teste da tela de boot —
        // confere o progresso final, o splash.done e o handoff p/
        // o desktop; resultado em /home/splashtest-result.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/splashtest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/killtest",
        // Fase 6 do roadmap, item 28: diagnostico da entrega de
        // sinal ao PID 1 — kill(1, 15) direto, imprime o retorno.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/killtest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/egl-test",
        // Fase 7: cliente EGL/GLES2 minimo (Mesa virgl estatico, 20 MB).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/egl-test")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/phdr-test",
        // Fase 7: diagnostico do dladdr/dl_iterate_phdr (o Mesa usa
        // build_id_find_nhdr_for_addr no virgl_disk_cache_create).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/phdr-test")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/xinfo",
        // Diagnostico X11: lista a arvore de janelas e verifica o WM
        // (openbox) — p/ investigar a falta de janela decorada.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xinfo")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/socktest",
        // Sonda crua do socket do X (sem libX11).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/socktest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/ptytest",
        // Diagnostico do openpty() do st (o st morre com ENOTTY).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/ptytest")),
    },
    InitFile {
        path: "/etc/passwd",
        // Minimo p/ getpwuid(0): o st (execsh) e o ash chamam
        // getpwuid(getuid()) e morrem sem ele ("getpwuid: No such
        // file or directory"). Fonte: userland/passwd.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/passwd.txt")),
    },
    InitFile {
        path: "/etc/shadow",
        // Senhas (hash SHA-512) — Fase 8 item 30. O login, o su, o
        // sudo e o passwd leem daqui (ou do overlay gravavel, ver
        // logincommon.h). Senhas padrao em userland/shadow.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/shadow.txt")),
    },
    InitFile {
        path: "/etc/group",
        // Grupos (wheel p/ o sudo) — Fase 8 item 30.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/group.txt")),
    },
    InitFile {
        path: "/etc/sudoers",
        // Regras do sudo — Fase 8 item 30.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/sudoers.txt")),
    },
    InitFile {
        path: "/etc/issue",
        // Banner do getty no console — Fase 8 item 30.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/issue.txt")),
    },
    InitFile {
        path: "/etc/surf.conf",
        // Config do Surf (navegador grafico, item 20/WebKitGTK):
        // homepage, search_url e zoom. Fonte: userland/surf.conf.
        // O surf le em /etc/surf.conf na inicializacao; sem o
        // arquivo valem os padroes do surf.c.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/surf.conf")),
    },
    // NOTA (item 20): a entrada /bin/surf NAO vai aqui. O binario
    // estatico tem ~161 MB e o GitHub rejeita arquivo acima de
    // 100 MB no push — ele nao pode ser versionado em
    // userland/build/ como os outros binarios. O surf e os dois
    // processos WebKit (WebKitWebProcess, WebKitNetworkProcess,
    // ~170 MB cada) vao no disco ext2 (/home), e o surf e lancado
    // pelo wrapper /home/bin/surf (que exporta WEBKIT_EXEC_PATH
    // p/ /home/webkit2gtk-4.1). Ver tests/dbg-wk-surf.py.
    InitFile {
        path: "/bin/login",
        // Login de verdade (Fase 8 item 30): prompt, senha com
        // crypt(), sessao (setsid + setuid/setgid + shell). Substitui
        // o applet do BusyBox (que lia so o /etc/shadow de build e
        // nao conhecia o overlay gravavel do passwd).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/login")),
    },
    InitFile {
        path: "/bin/getty",
        // Getty do console (Fase 8 item 30): imprime o /etc/issue,
        // le o usuario e executa o login. Servico do init.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/getty")),
    },
    InitFile {
        path: "/bin/su",
        // Troca de usuario (Fase 8 item 30): o applet `su` NAO esta
        // compilado no BusyBox (o symlink antigo era morto) — este e
        // o su de verdade, com senha do usuario-alvo p/ nao-root.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/su")),
    },
    InitFile {
        path: "/bin/sudo",
        // Sudo (Fase 8 item 30): setuid root (04755, ver
        // initramfs_file_mode), senha do chamador, auditoria no
        // syslog. Sem ele o sudo nao sai do uid do chamador.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/sudo")),
    },
    InitFile {
        path: "/bin/passwd",
        // Troca de senha (Fase 8 item 30): escreve no overlay
        // gravavel (/home/etc/shadow ou /tmp/shadow).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/passwd")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/logintest",
        // Teste headless do item 30 (syslog, uid/setuid, crypt,
        // sudoers, /dev/log) — escreve /home/logintest-result.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/logintest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/sectest",
        // Teste headless do item 34 (capabilities, namespaces
        // UTS/mount, seccomp) — escreve /home/sectest-result.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/sectest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/sectest-suid",
        // Mesmo binario do sectest, com modo 04755 (ver
        // initramfs_file_mode em syscalls.rs) — p/ o teste
        // no_new_privs x setuid (o exec tem que subir o euid p/ 0
        // sem NNP e ficar em 1000 com NNP).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/sectest")),
    },
    InitFile {
        path: "/bin/xdm",
        // Display manager do Xorg 1.1.15 (Fase 8 item 23, porte do
        // XDM — substitui o greeter /bin/xlogin): gerencia o X, o
        // greeter (widget Login, tematizado via Xresources) e a
        // sessao; autentica pelo shadow overlay (patch ORRA) e
        // escreve o utmp/wtmp. Estatico, vendored em build/.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xdm")),
    },
    InitFile {
        path: "/bin/xrdb",
        // Carrega o Xresources do greeter (Fase 8 item 23, porte do
        // XDM) — o xdm o executa como `/bin/xrdb -nocpp` (sem cpp
        // no ORRA). Estatico, vendored em build/.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xrdb")),
    },
    InitFile {
        path: "/bin/xdm-server",
        // Wrapper do servidor X (Fase 8 item 23, porte do XDM):
        // forka o Xfbdev com os args do Xservers + -auth do xdm,
        // escreve /tmp/xserver.pid e reivindica o display.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xdm-server.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/fonttest",
        // Diagnostico das fontes core do X (Fase 8 item 23, porte
        // do XDM): imprime o font path, lista as fontes e testa
        // XLoadQueryFont p/ fixed/aliases/XLFDs. O greeter nao
        // carregava nenhuma fonte core e a caixa ficava invisivel.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/fonttest")),
    },
    InitFile {
        path: "/etc/X11/xdm/xdm-config",
        // Config do XDM (Fase 8 item 23): errorLogFile vazio (o
        // stderr fica no serial, p/ o harness ler os marcadores),
        // xrdb -nocpp, session/startup/reset/setup, sem XDMCP.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/xdm-config")),
    },
    InitFile {
        path: "/etc/X11/xdm/Xservers",
        // Display local :0 — /bin/xdm-server + args do Xfbdev.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/Xservers")),
    },
    InitFile {
        path: "/etc/X11/xdm/Xsession",
        // Sessao do usuario (roda como o usuario): escreve
        // /tmp/.xlogin e executa /bin/xsession.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/Xsession")),
    },
    InitFile {
        path: "/etc/X11/xdm/Xsetup_0",
        // Roda como root depois que o X sobe (antes do greeter):
        // cria /tmp/.desktop-up e pinta o fundo da raiz.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/Xsetup_0")),
    },
    InitFile {
        path: "/etc/X11/xdm/Xstartup",
        // Roda como root depois do login OK: sobe o lockd e
        // registra o pid p/ o Xreset.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/Xstartup")),
    },
    InitFile {
        path: "/etc/X11/xdm/Xreset",
        // Roda como root depois que a sessao termina: mata os apps
        // da sessao e o lockd e limpa as flags da sessao.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/Xreset")),
    },
    InitFile {
        path: "/etc/X11/xdm/Xresources",
        // Tema do greeter XDM (Fase 8 item 23): paleta escura +
        // acento azul, fontes core XLFD do misc PCF, logo ORRA.
        // Sem diretivas cpp (o xrdb roda com -nocpp).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/Xresources")),
    },
    InitFile {
        path: "/etc/X11/xdm/orra.xpm",
        // Logo do greeter XDM (XPM 280x100, fundo transparente).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xdm-config/orra.xpm")),
    },
    InitFile {
        path: "/bin/xsession",
        // Sessao grafica do usuario (Fase 8 item 23): le
        // /tmp/.xlogin, monta o env e forka os apps do desktop
        // (dbus-daemon, audiod, fvwm, xwallpaper, settingsd,
        // notifyd, st, xfocus) como o usuario logado.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xsession")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/multitest",
        // Teste do item 23 (kill EPERM, perms da VFS, O_APPEND,
        // exec, utmp/wtmp, /var/log/messages) — escreve
        // /home/multitest-result.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/multitest")),
    },
    InitFile {
        path: "/bin/who",
        // Quem esta logado (Fase 8 item 23): le /var/run/utmp.
        // Substitui o link do coreutils (removido de LINKS — o who
        // do coreutils lia o utmp do Linux e nao via ninguem).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/who")),
    },
    InitFile {
        path: "/bin/dbus-daemon",
        // Daemon do barramento de sessao D-Bus (Fase 8 item 31):
        // AUTH EXTERNAL + HELLO + roteamento + org.freedesktop.DBus.
        // Sobe pelo xstart (desktop); o endereco e
        // unix:path=/tmp/dbus-session.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dbus-daemon")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/dbustest",
        // Teste headless do item 31 (barramento + servicos) —
        // escreve /home/dbustest-result.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dbustest")),
    },
    InitFile {
        path: "/bin/dbus-send",
        // Cliente D-Bus de linha de comando (Fase 8 item 31):
        // dbus-send DEST CAMINHO IFACE.METODO [ARGS...].
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dbus-send")),
    },
    // Helpers shell do desktop Toca (Fase 10, acabamento): scripts
    // #!/bin/sh em userland/scripts/ (o initramfs_file_mode da 0755
    // p/ arquivo com shebang — executa direto). Usados pela config
    // do fvwm3 e pelos FvwmScripts (TocaClock, TocaMonitor,
    // TocaCentral, TocaExecutar, menu do sino).
    InitFile {
        path: "/bin/sugere",
        // Sugestoes do Executar: "sugere <texto>" lista os apps que
        // casam; "sugere <texto> <N>" devolve o comando da linha N.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/sugere")),
    },
    InitFile {
        path: "/bin/janelas",
        // Titulos das janelas abertas (Monitor); "-l" devolve a lista
        // separada por "|" p/ o List do FvwmScript.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/janelas")),
    },
    InitFile {
        path: "/bin/programas",
        // Programas do desktop (pid, nome, tempo) p/ o Monitor.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/programas")),
    },
    InitFile {
        path: "/bin/menu-sino",
        // Itens do menu do sino (historico + silenciar + configurar),
        // p/ PipeRead/DynamicPopupAction do MenuNotificacoes.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/menu-sino")),
    },
    InitFile {
        path: "/bin/notif-toggle",
        // Alterna as notificacoes (marcador /tmp/notif-off + chave
        // "notificacoes" no settingsd, variant:string:).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/notif-toggle")),
    },
    InitFile {
        path: "/bin/ler-config",
        // Le uma chave de $HOME/.orra-settings (ou o padrao) — p/
        // os FvwmScripts lerem o settingsd sem D-Bus.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/ler-config")),
    },
    InitFile {
        path: "/bin/troca-papel",
        // Cicla o papel de parede (Aurora -> Entardecer -> Grade).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/troca-papel")),
    },
    InitFile {
        path: "/bin/data-ptbr",
        // Data em portugues ("sex, 13 dez") p/ o relogio do painel.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/data-ptbr")),
    },
    InitFile {
        path: "/bin/meminfo-pct",
        // % de memoria usada (0-100) p/ a barra do Monitor.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/meminfo-pct")),
    },
    InitFile {
        path: "/bin/meminfo-text",
        // "X de Y MiB em uso" p/ o Monitor.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/meminfo-text")),
    },
    InitFile {
        path: "/bin/uptime-text",
        // "Ligado ha Xh YYmin ZZs" p/ o Monitor.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/scripts/uptime-text")),
    },
    InitFile {
        path: "/bin/settingsd",
        // Servico de configuracoes (Fase 8 item 31): org.orra.Settings
        // (Properties Get/Set/GetAll, persistido em /home/etc).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/settingsd")),
    },
    InitFile {
        path: "/bin/display-set",
        // CLI do seletor de resolucao (Fase 9 item 39): grava
        // display.resolution (D-Bus + copia de sistema) e reinicia
        // o desktop no novo modo.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/display-set")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/displaytest",
        // Teste headless do item 39 (modeset + clamp + EBUSY +
        // D-Bus) — imprime "DISPLAYTEST PASS n/n".
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/displaytest")),
    },
    InitFile {
        path: "/bin/display-settings",
        // Janela de configuracoes do display (Fase 9 item 39):
        // lista os modos, delega a aplicacao ao display-set.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/display-settings")),
    },
    InitFile {
        path: "/bin/notifyd",
        // Servico de notificacoes (Fase 8 item 31):
        // org.freedesktop.Notifications (popup no desktop + syslog).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/notifyd")),
    },
    InitFile {
        path: "/bin/lockd",
        // Bloqueador de tela (Fase 8 item 31):
        // org.freedesktop.ScreenSaver (Lock/GetActive, senha do root).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/lockd")),
    },
    InitFile {
        path: "/bin/audiod",
        // Daemon de audio em userspace (Fase 8 item 33): mixer de
        // varios clientes em /tmp/orra-audio, volume por cliente +
        // master, toca o mix no /dev/dsp. Sobe pelo xstart.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/audiod")),
    },
    InitFile {
        path: "/bin/curl",
        // Ferramenta de download estilo curl (Fase 8 item 22):
        // GET HTTP/1.0 em streaming p/ stdout ou arquivo (-o).
        // Sem HTTPS (sem TLS no ORRA ainda).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/curl")),
    },
    InitFile {
        path: "/bin/pkg",
        // Gerenciador de pacotes (Fase 8 item 22): install (do
        // repositorio HTTP, de URL ou de arquivo .orra), remove,
        // list, search, files, repo. Instala em /home (ext2).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/pkg")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/pkgtest",
        // Teste de ponta a ponta do item 22 (curl + install +
        // hello + list + remove + reinstall) — imprime
        // "PKGTEST PASS 8/8".
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/pkgtest")),
    },
    InitFile {
        path: "/bin/mixer",
        // Mixer de linha de comando (Fase 8 item 33): volume
        // master, mute, lista de clientes, volume por cliente.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/mixer")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/audiotest",
        // Teste headless do item 33 (mixagem, volume, mute) —
        // escreve /home/audiotest-<modo>.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/audiotest")),
    },
    InitFile {
        path: "/bin/x11",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/x11.elf")),
    },
    InitFile {
        path: "/bin/Xfbdev",
        // Xfbdev REAL (xorg-server 1.19.6, KDrive, musl estatico, static-pie).
        // Caminho limpo (decisao 2026-12-03 21:11, versao corrigida p/ 1.19.6
        // em 2026-12-04 — o 1.20.x nao tem Xfbdev). Compilado fora com o
        // toolchain musl; ver xorg-build/ e docs/desktop-x11-openbox.md.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/Xfbdev")),
    },
    InitFile {
        path: "/bin/xkbcomp",
        // xkbcomp 1.4.7 (musl estatico, ET_EXEC, -no-pie), compilado fora
        // em 2026-12-04: o Xfbdev chama `xkbcomp` via popen p/ compilar o
        // keymap (ddxLoad.c); sem ele o servidor morria com "Failed to
        // compile keymap" (Fatal server error). Libs: libxkbfile+libX11
        // estaticas do sysroot (xorg-build/sysroot). Fonte:
        // xorg-build/xkbcomp-1.4.7/.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xkbcomp")),
    },
    // Fontes misc PCF (font-misc-misc 1.1.3-r1 + font-cursor-misc
    // 1.0.4-r1, Alpine v3.20) em /usr/share/fonts/X11/misc/: o Xfbdev
    // precisa delas p/ iniciar — sem nenhuma fonte ele cai no caminho
    // de fallback do libXfont que da free() numa string estatica
    // ("bw", 0x6d45c4) e aborta com a_crash (EXC vec=13 rip=0x6a7ac3).
    // fonts.dir gerado com mkfontdir; fonts.alias mapeia "fixed" p/
    // o 6x13. O font path compilado no X tem ${prefix} literal, entao
    // o shell passa -fp /usr/share/fonts/X11/misc ao Xfbdev.
    InitFile {
        path: "/usr/share/fonts/X11/misc/10x20.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/10x20.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/5x7.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/5x7.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/5x8.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/5x8.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/6x10.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/6x10.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/6x12.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/6x12.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/6x13.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/6x13.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/6x13B.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/6x13B.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/6x13O.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/6x13O.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/7x13.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/7x13.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/7x13B.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/7x13B.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/8x13.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/8x13.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/9x15.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/9x15.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/9x15B.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/9x15B.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/cursor.pcf.gz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/cursor.pcf.gz")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/fonts.dir",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/fonts.dir")),
    },
    InitFile {
        path: "/usr/share/fonts/X11/misc/fonts.alias",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/misc/fonts.alias")),
    },
    // Fontes TrueType DejaVu (do host, /usr/share/fonts/truetype/dejavu/)
    // em /usr/share/fonts/truetype/: o fontconfig do fvwm (Xft) procura
    // fontes em /usr/share/fonts; sem TTF, o `DefaultFont
    // "xft:DejaVu Sans:..."` da config do fvwm nao casava com nada e a
    // barra de titulo ficava sem texto. "DejaVu Sans" e a familia real
    // do arquivo (o alias "Sans" precisaria do /etc/fonts/conf.d, que
    // nao existe no initramfs). Fonte: userland/fonts/truetype/.
    InitFile {
        path: "/usr/share/fonts/truetype/DejaVuSans.ttf",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/truetype/DejaVuSans.ttf")),
    },
    InitFile {
        path: "/usr/share/fonts/truetype/DejaVuSans-Bold.ttf",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/truetype/DejaVuSans-Bold.ttf")),
    },
    InitFile {
        path: "/usr/share/fonts/truetype/NotoSans-Regular.ttf",
        // Noto Sans (OFL) — fonte do visual Toca (ui 13/11): a config
        // do fvwm3 usa "xft:Noto Sans:...". Fonte: userland/fonts/truetype/.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/truetype/NotoSans-Regular.ttf")),
    },
    InitFile {
        path: "/usr/share/fonts/truetype/NotoSans-Bold.ttf",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/truetype/NotoSans-Bold.ttf")),
    },
    InitFile {
        path: "/usr/share/fonts/truetype/DejaVuSansMono.ttf",
        // Mono p/ o editor do Geany (Scintilla/Pango pede "monospace";
        // sem fonte mono o editor cai no Sans). Fonte:
        // userland/fonts/truetype/ (copia do host, DejaVu).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/truetype/DejaVuSansMono.ttf")),
    },
    InitFile {
        path: "/etc/fonts/fonts.conf",
        // Config do fontconfig (Fase 10, Geany): sem este arquivo o
        // fontconfig 2.15 cai no fallback embutido (sem aliases) e o
        // "Sans" padrao do GTK/Pango nao casa com nada -> texto em
        // tofu e dialogo gigante. Aliases Sans/serif/monospace p/
        // DejaVu; cache em /tmp (tmpfs gravavel). Fonte:
        // userland/fonts/fonts.conf.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fonts/fonts.conf")),
    },
    InitFile {
        path: "/bin/fvwm",
        // fvwm REAL 2.6.9 (musl estatico, ET_EXEC, -no-pie, stripped,
        // 3,3 MB, base 0x32000000), compilado fora em 2026-12-04 com
        // a pilha do sysroot (libX11/libXft/freetype/fontconfig +
        // libXt/libSM/libICE, compilados p/ o sysroot p/ o fvwm).
        // WM alternativo ao Openbox: nao usa pango (usa Xft/freetype),
        // entao desvia da thread do pango/fontconfig do openbox,
        // suspeita de corromper o heap do X no espaco compartilhado.
        // Fonte: xorg-build/src/fvwm-2.6.9/ (autotools, --disable-nls
        // --disable-sm --disable-rsvg --disable-bidi --disable-perllib
        // --without-readline; modulos FvwmIconMan/FvwmButtons/FvwmPager
        // compilados em 2026-12-04, estaticos ET_EXEC, bases
        // 0x33000000/0x34000000/0x35000000 — ver abaixo).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/fvwm")),
    },
    InitFile {
        path: "/usr/libexec/fvwm/2.6.9/FvwmIconMan",
        // Modulo da barra de tarefas (musl estatico, ET_EXEC, -no-pie,
        // stripped, base 0x33000000). Procurado no ModulePath padrao
        // do build (/usr/libexec/fvwm/2.6.9).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmIconMan")),
    },
    InitFile {
        path: "/usr/libexec/fvwm/2.6.9/FvwmButtons",
        // Modulo de paineis de botoes (musl estatico, ET_EXEC, -no-pie,
        // stripped, base 0x34000000). Compilado; sem painel na config
        // por enquanto (a barra usa o FvwmIconMan).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmButtons")),
    },
    InitFile {
        path: "/usr/libexec/fvwm/2.6.9/FvwmPager",
        // Modulo do pager (musl estatico, ET_EXEC, -no-pie, stripped,
        // base 0x35000000). Visao do desktop no canto superior direito.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmPager")),
    },
    InitFile {
        path: "/usr/share/fvwm/config",
        // Config do fvwm (adaptada do fvwm3, com barra de tarefas
        // FvwmIconMan + pager FvwmPager; DesktopSize 1x1, EdgeScroll 0).
        // Fonte: userland/fvwm-config.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fvwm-config.txt")),
    },
    InitFile {
        path: "/usr/share/fvwm/ConfigFvwmDefaults",
        // Defaults do fvwm (estilos, cores, botoes da barra de titulo):
        // o fvwm le este arquivo ao iniciar e sem ele os estilos
        // padrao nao carregam. Fonte: userland/xorg-data/fvwm-2.6.9/ (vendorizado de xorg-build/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm-2.6.9/ConfigFvwmDefaults")),
    },
    InitFile {
        path: "/bin/fvwm3",
        // fvwm3 REAL 1.1.1 (meson 1.5.1, musl estatico, ET_EXEC, -no-pie,
        // stripped, 3,4 MB, base 0x37000000) — WM do desktop estilo Toca
        // (Fase 10). O xsession tenta o fvwm3 e cai no /bin/fvwm (2.6.9)
        // se ele nao subir. Sem pango; sem nls/bidi/sm/svg/golang/
        // readline. Fonte: xorg-build/src/fvwm3-1.1.1/ (meson, --prefix=/usr).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/fvwm3")),
    },
    InitFile {
        path: "/usr/libexec/fvwm3/1.1.1/FvwmIconMan",
        // Barra de tarefas (musl estatico, ET_EXEC, stripped, base
        // 0x37400000). Engolida pelo painel FvwmButtons.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmIconMan")),
    },
    InitFile {
        path: "/usr/libexec/fvwm3/1.1.1/FvwmButtons",
        // Painel + dock (musl estatico, ET_EXEC, stripped, base 0x37800000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmButtons")),
    },
    InitFile {
        path: "/usr/libexec/fvwm3/1.1.1/FvwmPager",
        // Paginador das 4 areas (musl estatico, ET_EXEC, stripped, base
        // 0x37C00000). Engolido pelo painel.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmPager")),
    },
    InitFile {
        path: "/usr/libexec/fvwm3/1.1.1/FvwmScript",
        // Widgets: relogio TocaClock, dialogo AteLogo (musl estatico,
        // ET_EXEC, stripped, base 0x38400000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmScript")),
    },
    InitFile {
        path: "/usr/libexec/fvwm3/1.1.1/FvwmConsole",
        // Console de comandos (Alt+F2; musl estatico, ET_EXEC, stripped,
        // base 0x38800000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmConsole")),
    },
    InitFile {
        path: "/usr/libexec/fvwm3/1.1.1/FvwmRearrange",
        // Organizar janelas do menu da raiz (Module FvwmRearrange
        // -cascade; musl estatico, ET_EXEC, stripped, base 0x400000
        // — cada execve tem AddrSpace proprio, sem colisao com o
        // Xfbdev que tambem e 0x400000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmRearrange")),
    },
    InitFile {
        path: "/usr/share/fvwm3/config",
        // Config do fvwm3, visual Toca (titulo em degrade azul, painel
        // 40 px com o logo do menu, menu Kickoff, 4 areas, dock de icones).
        // Fonte: userland/fvwm3-config.txt.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/fvwm3-config.txt")),
    },
    // default-config do fvwm3 (fallback se /usr/share/fvwm3/config
    // faltar; scripts de fabrica + TocaClock/AteLogo adaptados).
    // Fonte: userland/xorg-data/fvwm3-1.1.1/default-config/ (vendorizado
    // do tarball 1.1.1; as imagens background/bgicons/icons nao foram
    // embutidas — a config propria nao usa; so o logo do painel).
    InitFile {
        path: "/usr/share/fvwm3/default-config/config",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/config")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-DateTime",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-DateTime")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-ConfirmQuit",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-ConfirmQuit")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-OvsbClock",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-OvsbClock")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-AteLogo",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-AteLogo")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-OvsbMonitor",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-OvsbMonitor")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-OvsbCentral",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-OvsbCentral")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-OvsbSobre",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-OvsbSobre")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-OvsbExecutar",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-OvsbExecutar")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/FvwmScript-ConfirmCopyConfig",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/FvwmScript-ConfirmCopyConfig")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/stalonetrayrc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/stalonetrayrc")),
    },
    InitFile {
        path: "/usr/share/fvwm3/default-config/images/fvwm-logo-small.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xorg-data/fvwm3-1.1.1/default-config/images/fvwm-logo-small.png")),
    },
    // Imagens do desktop OvsbOS (estilo Toca, MIT) — logo "O" + icones
    // 32/48 (e os botoes da barra de titulo em 16 px). Fonte:
    // userland/toca-assets/.
    InitFile {
        path: "/usr/share/fvwm3/images/toca/terminal-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/terminal-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/terminal-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/terminal-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/editor-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/editor-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/editor-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/editor-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/config-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/config-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/config-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/config-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/monitor-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/monitor-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/monitor-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/monitor-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/ovsb-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/ovsb-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/ovsb-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/ovsb-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/fechar-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/fechar-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/fechar-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/fechar-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/fechar-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/fechar-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/minimizar-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/minimizar-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/minimizar-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/minimizar-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/minimizar-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/minimizar-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/maximizar-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/maximizar-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/maximizar-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/maximizar-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/maximizar-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/maximizar-48.png")),
    },
    // Imagens do menu Kickoff + faixa do dock (Fase 10, acabamento):
    // PNGs pre-renderizados (faixa lateral azul, cartao "Ola, user!",
    // itens com icone + nome + descricao, normal e hover). Gerados
    // por userland/toca-assets/kickoff/gen-kickoff-pngs.py.
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-faixa.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-faixa.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/dock-faixa.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/dock-faixa.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-cabecalho.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-cabecalho.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-terminal.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-terminal.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-terminal-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-terminal-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-editor.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-editor.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-editor-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-editor-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-monitor.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-monitor.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-monitor-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-monitor-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-xinfo.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-xinfo.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-xinfo-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-xinfo-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-config.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-config.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-config-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-config-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-executar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-executar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-executar-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-executar-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-sobre.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-sobre.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-sobre-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-sobre-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-rodape-desligar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-rodape-desligar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-rodape-desligar-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-rodape-desligar-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/areas-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/areas-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/areas-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/areas-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/areas-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/areas-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/areas-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/areas-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/computador-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/computador-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/computador-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/computador-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/computador-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/computador-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/computador-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/computador-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/config-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/config-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/config-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/config-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/editor-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/editor-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/editor-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/editor-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/executar-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/executar-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/executar-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/executar-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/executar-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/executar-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/executar-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/executar-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/fechar-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/fechar-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/info-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/info-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/info-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/info-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/info-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/info-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/info-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/info-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/janela-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/janela-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/janela-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/janela-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/janela-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/janela-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/janela-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/janela-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-filler.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-filler.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-config-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-config-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-item-config.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-item-config.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-rodape-desligar-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-rodape-desligar-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-rodape-desligar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-rodape-desligar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/kickoff-separador.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/kickoff/kickoff-separador.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/maximizar-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/maximizar-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/minimizar-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/minimizar-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/monitor-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/monitor-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/monitor-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/monitor-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d0-active.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d0-active.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d0-inactive-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d0-inactive-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d0-inactive.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d0-inactive.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d1-active.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d1-active.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d1-inactive-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d1-inactive-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d1-inactive.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d1-inactive.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d2-active.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d2-active.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d2-inactive-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d2-inactive-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d2-inactive.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d2-inactive.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d3-active.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d3-active.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d3-inactive-hover.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d3-inactive-hover.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pager-d3-inactive.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/pager/pager-d3-inactive.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/panel-bg.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/panel/panel-bg.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/panel-sep.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/panel/panel-sep.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pasta-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/pasta-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pasta-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/pasta-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pasta-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/pasta-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/pasta-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/pasta-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/ovsb-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/ovsb-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/ovsb-160.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/ovsb-160.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/ovsb-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/ovsb-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/ovsb-96.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/ovsb-96.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/reiniciar-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/reiniciar-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/reiniciar-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/reiniciar-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/reiniciar-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/reiniciar-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/reiniciar-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/reiniciar-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sair-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sair-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sair-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sair-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sair-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sair-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sair-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sair-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/servidor_x-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/servidor_x-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/servidor_x-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/servidor_x-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/servidor_x-32.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/servidor_x-32.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/servidor_x-48.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/servidor_x-48.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-22-off.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-22-off.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-1.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-1.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-2.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-2.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-3.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-3.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-4.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-4.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-5.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-5.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-6.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-6.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-7.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-7.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-8.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-8.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/sino-badge-9.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/sino-badge-9.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-0-sel.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-0-sel.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-0.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-0.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-1-sel.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-1-sel.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-1.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-1.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-2-sel.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-2-sel.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-2.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-2.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-3-sel.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-3-sel.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-3.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-3.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-4-sel.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-4-sel.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-atelogo-desligar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-atelogo-desligar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-atelogo-recarregar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-atelogo-recarregar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-atelogo-reiniciar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-atelogo-reiniciar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-cancelar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-cancelar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-enviar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-enviar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-executar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-executar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-fechar-escuro.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-fechar-escuro.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-fechar.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-fechar.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-mais.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-mais.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/btn-menos.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/btn-menos.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/chip-alt-f2.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/chip-alt-f2.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/chip-alt-tab.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/chip-alt-tab.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/chip-ctrl-alt.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/chip-ctrl-alt.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/chip-ctrl-f1.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/chip-ctrl-f1.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/chip-menu-janela.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/chip-menu-janela.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/chip-rodinha.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/buttons/chip-rodinha.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/task-focus.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/panel/task-focus.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/task-plain.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/panel/task-plain.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/swatch-4.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/swatch-4.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/terminal-16.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/terminal-16.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/terminal-22.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/icons/terminal-22.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/title-active.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/panel/title-active.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/title-inactive.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/panel/title-inactive.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/wallpaper-thumb-0.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/wallpaper-thumb-0.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/wallpaper-thumb-1.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/wallpaper-thumb-1.png")),
    },
    InitFile {
        path: "/usr/share/fvwm3/images/toca/wallpaper-thumb-2.png",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/toca-assets/central/wallpaper-thumb-2.png")),
    },
    InitFile {
        path: "/bin/st",
        // st 0.9.2 (suckless terminal, musl estatico, ET_EXEC, -no-pie,
        // stripped, 2,2 MB), compilado fora em 2026-12-04 com libX11/
        // libXft/fontconfig/freetype do sysroot. Terminal X p/ rodar
        // em janela do Openbox (no lugar do xterm — o xterm precisaria
        // de libXaw/libXmu/libXt, que nao estao no sysroot).
        // BLOQUEADO: igual ao Openbox (CR3 por processo) + o kernel
        // ainda nao tem pty (/dev/ptmx) — o st usa openpty() p/ o shell
        // dentro da janela. Ver PROGRESS.md.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/st")),
    },
    InitFile {
        path: "/bin/xterm",
        // Wrapper p/ o FvwmConsole: o fvwm3 executa `xterm -title
        // FvwmConsole -name FvwmConsole -e FvwmConsoleC` e sem xterm a
        // janela do console nunca abria (o filho morria com exit 1 no
        // execvp e o FvwmConsole ficava bloqueado no accept()). O
        // script traduz -title/-name p/ -t/-n do st e executa o st.
        // Fonte: userland/xterm.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xterm")),
    },
    InitFile {
        path: "/bin/FvwmConsoleC",
        // Cliente do FvwmConsole (roda dentro do xterm/st e se conecta
        // de volta ao socket do FvwmConsole em $FVWM_USERDIR). O
        // FvwmConsole executa `xterm -e FvwmConsoleC`, entao o binario
        // precisa estar no PATH. Compilado junto com o FvwmConsole
        // (musl estatico, ET_EXEC, stripped).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/FvwmConsoleC")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/hello-pie",
        // Teste de ET_DYN static-PIE (sem ld-musl) — validado no item 8.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/hello-pie")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/poptest",
        // TEMP (2026-12-04): teste de popen() p/ diagnosticar o xkbcomp
        // do Xfbdev. Remover quando o X estiver estavel.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/poptest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/pipetest",
        // TEMP (2026-12-04): diagnostico minimo do pipe (popen manual:
        // modo direto e modo exec). Remover quando o X estiver estavel.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/pipetest")),
    },
    InitFile {
        path: "/bin/wm",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/wm.elf")),
    },
    InitFile {
        path: "/bin/term",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/term.elf")),
    },
    InitFile {
        path: "/bin/busybox",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/busybox")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/dynhello",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dynhello")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/dyntest",
        // Teste de binario DINAMICO maior (item 8): PIE musl com
        // malloc em volume, printf, strings, qsort, getenv, errno.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dyntest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/dltest",
        // Teste de dlopen de .so de plugin (MATE Etapa 1): loader
        // PIE musl que carrega /lib/libdlplug.so em runtime, resolve
        // simbolos (funcao, dado, TLS), chama, faz dlclose e recarrega.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dltest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/lib/libdlplug.so",
        // Plugin .so do dltest (MATE Etapa 1). NEEDED "libc.so"
        // (o ld-musl resolve p/ ele mesmo).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/libdlplug.so")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/linuxtest",
        // Teste da camada Linux §8 (Fase 2 item 9): sinais de verdade,
        // eventfd/timerfd/signalfd/inotify, preadv/pwritev, prctl,
        // rlimits, getrusage, sched_*.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/linuxtest")),
    },
    InitFile {
        path: "/bin/gb",
        // Emulador Game Boy (Peanut-GB, musl estatico, ET_EXEC) — teste
        // da compatibilidade Linux (§8): ELF, ROM, /dev/fb0, input.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/gb")),
    },
    InitFile {
        path: "/bin/gbx",
        // Emulador Game Boy como cliente X (Fase 6 item 35): janela
        // 640x576 com XPutImage + teclado pela janela. O /bin/gb em
        // tela cheia no fb0 continua como fallback/teste sem X.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/gbx")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/fbowner",
        // Diagnostico do dono do display (correcao gb/gbx,
        // 2026-12-08): imprime o pid do dono via ioctl
        // FB_OWNER_QUERY (0x460A), ou 0 se livre.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/fbowner.elf")),
    },
    InitFile {
        path: "/bin/fm",
        // Gerenciador de arquivos (Fase 7 item 20): cliente X
        // (musl estatico, libX11, base 0x32200000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/fm")),
    },
    InitFile {
        path: "/bin/imgview",
        // Visualizador/editor de imagens (Fase 7 item 20): cliente X
        // (musl estatico, libX11 + stb_image, base 0x32400000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/imgview")),
    },
    InitFile {
        path: "/bin/web",
        // Navegador de texto (Fase 7 item 20): cliente X (musl
        // estatico, libX11, base 0x32A00000). HTTP + DNS-over-TCP.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/web")),
    },
    InitFile {
        path: "/bin/vidplay",
        // Player de video (Fase 7 item 20): cliente X (musl
        // estatico, libX11, base 0x32C00000). Formato ORRV.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/vidplay")),
    },
    InitFile {
        path: "/bin/wavplay",
        // Player de musica WAV (Fase 7 item 20): musl estatico
        // (base 0x33200000), reamostra p/ 48 kHz no /dev/dsp.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/wavplay")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/appstest",
        // Teste headless dos apps (Fase 7 item 20): musl estatico
        // (base 0x32E00000). WAV/PNG/FS/WEB/VID sem janela.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/appstest")),
    },
    InitFile {
        path: "/music/test.wav",
        // Melodia de teste 44,1 kHz S16 stereo, 4 s (440/660/880/550
        // Hz) — gerada no host por tools/genmedia.py. O /dev/dsp so
        // aceita 48 kHz: o wavplay tem que reamostrar.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/test.wav")),
    },
    InitFile {
        path: "/video/test.ovv",
        // Video de teste ORRV 160x120 RGB24, 12 fps, 5 s (60 frames),
        // testsrc do ffmpeg — gerado no host por tools/genmedia.py.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/test.ovv")),
    },
    InitFile {
        path: "/video/test.wav",
        // Audio do video de teste: 440 Hz 2,5 s + 880 Hz 2,5 s,
        // 44,1 kHz S16 stereo — tools/genmedia.py.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/test-vid.wav")),
    },
    InitFile {
        path: "/bin/wallpaper",
        // Wallpaper PNG (stb_image, musl estatico, ET_EXEC).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/wallpaper")),
    },
    InitFile {
        path: "/bin/xwallpaper",
        // Wallpaper PNG como fundo da raiz do X (cliente X, libX11).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xwallpaper")),
    },
    InitFile {
        path: "/bin/xfocus",
        // Foco inicial do desktop (warp do ponteiro + XSetInputFocus).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xfocus")),
    },
    InitFile {
        path: "/bin/xinfo",
        // Informacoes do X (arvore de janelas + WM check): item
        // "Informacoes do X" do menu do fvwm3 (Fase 10). Cliente X
        // minimo (musl estatico, ET_EXEC, stripped, base 0x31000000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xinfo")),
    },
    InitFile {
        path: "/bin/geany",
        // Geany 2.1.0, editor grafico leve (GTK3, Scintilla
        // embutido): item "Editor de texto" do Kickoff/dock.
        // Estatico musl (-static -no-pie, base 0x37000000).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/geany")),
    },
    InitFile {
        path: "/usr/share/geany/GPL-2",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/GPL-2")),
    },
    InitFile {
        path: "/usr/share/geany/filetype_extensions.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filetype_extensions.conf")),
    },
    InitFile {
        path: "/usr/share/geany/geany.css",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/geany.css")),
    },
    InitFile {
        path: "/usr/share/geany/geany.glade",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/geany.glade")),
    },
    InitFile {
        path: "/usr/share/geany/snippets.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/snippets.conf")),
    },
    InitFile {
        path: "/usr/share/geany/ui_toolbar.xml",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/ui_toolbar.xml")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/abc-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/abc-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/abc-light.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/abc-light.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/alt.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/alt.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/bespin.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/bespin.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/black.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/black.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/carbonfox.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/carbonfox.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/cyber-sugar.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/cyber-sugar.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/darcula.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/darcula.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/dark-colors.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/dark-colors.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/dark-fruit-salad.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/dark-fruit-salad.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/delt-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/delt-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/earthsong.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/earthsong.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/epsilon.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/epsilon.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/evg-ega-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/evg-ega-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/gedit.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/gedit.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/github.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/github.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/grey8.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/grey8.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/gruvbox-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/gruvbox-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/hacker.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/hacker.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/himbeere.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/himbeere.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/inkpot.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/inkpot.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/kugel.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/kugel.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/kurayami.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/kurayami.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/lgpl-2.0.txt",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/lgpl-2.0.txt")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/lgpl-2.1.txt",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/lgpl-2.1.txt")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/matcha.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/matcha.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/mc.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/mc.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/metallic-bottle.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/metallic-bottle.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/notepad-plus-plus.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/notepad-plus-plus.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/oblivion2.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/oblivion2.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/octagon.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/octagon.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/one-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/one-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/pygments.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/pygments.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/retro.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/retro.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/sleepy-pastel.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/sleepy-pastel.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/slushpoppies.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/slushpoppies.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/solarized-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/solarized-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/solarized-light.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/solarized-light.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/spyder-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/spyder-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/steampunk.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/steampunk.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/tango-dark.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/tango-dark.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/tango-light.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/tango-light.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/tinge.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/tinge.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/ubuntu.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/ubuntu.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/underthesea.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/underthesea.conf")),
    },
    InitFile {
        path: "/usr/share/geany/colorschemes/vibrant-ink.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/colorschemes/vibrant-ink.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Arduino.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Arduino.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.CUDA.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.CUDA.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Clojure.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Clojure.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Cython.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Cython.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Dockerfile.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Dockerfile.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Genie.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Genie.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Graphviz.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Graphviz.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Groovy.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Groovy.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.HCL.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.HCL.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.JSON.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.JSON.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Kotlin.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Kotlin.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.LESS.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.LESS.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Meson.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Meson.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.SCSS.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.SCSS.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Scala.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Scala.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.Swift.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.Swift.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.SystemVerilog.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.SystemVerilog.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.TypeScript.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.TypeScript.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.abaqus",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.abaqus")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.abc",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.abc")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.actionscript",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.actionscript")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.ada",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.ada")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.asciidoc",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.asciidoc")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.asm",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.asm")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.autoit",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.autoit")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.batch",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.batch")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.bibtex",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.bibtex")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.c",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.c")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.caml",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.caml")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.cil",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.cil")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.cmake",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.cmake")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.cobol",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.cobol")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.coffeescript",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.coffeescript")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.common",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.common")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.conf",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.conf")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.cpp",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.cpp")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.cs",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.cs")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.css",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.css")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.d",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.d")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.dart",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.dart")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.diff",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.diff")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.docbook",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.docbook")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.erlang",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.erlang")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.f77",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.f77")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.forth",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.forth")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.fortran",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.fortran")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.freebasic",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.freebasic")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.gdscript",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.gdscript")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.glsl",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.glsl")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.go",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.go")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.haskell",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.haskell")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.haxe",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.haxe")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.html",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.html")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.java",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.java")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.javascript",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.javascript")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.julia",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.julia")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.latex",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.latex")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.lisp",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.lisp")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.lua",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.lua")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.makefile",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.makefile")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.markdown",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.markdown")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.matlab",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.matlab")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.nim",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.nim")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.nix",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.nix")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.nsis",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.nsis")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.objectivec",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.objectivec")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.pascal",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.pascal")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.perl",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.perl")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.php",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.php")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.po",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.po")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.powershell",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.powershell")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.prolog",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.prolog")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.python",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.python")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.r",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.r")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.raku",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.raku")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.restructuredtext",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.restructuredtext")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.ruby",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.ruby")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.rust",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.rust")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.sh",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.sh")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.smalltalk",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.smalltalk")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.sql",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.sql")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.tcl",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.tcl")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.toml",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.toml")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.txt2tags",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.txt2tags")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.vala",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.vala")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.verilog",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.verilog")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.vhdl",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.vhdl")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.xml",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.xml")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.yaml",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.yaml")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.zephir",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.zephir")),
    },
    InitFile {
        path: "/usr/share/geany/filedefs/filetypes.zig",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/filedefs/filetypes.zig")),
    },
    InitFile {
        path: "/usr/share/geany/tags/entities.html.tags",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/tags/entities.html.tags")),
    },
    InitFile {
        path: "/usr/share/geany/tags/std.pas.tags",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/tags/std.pas.tags")),
    },
    InitFile {
        path: "/usr/share/geany/tags/std.php.tags",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/tags/std.php.tags")),
    },
    InitFile {
        path: "/usr/share/geany/tags/std.py.tags",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/tags/std.py.tags")),
    },
    InitFile {
        path: "/usr/share/geany/tags/std99.c.tags",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/tags/std99.c.tags")),
    },
    InitFile {
        path: "/usr/share/geany/templates/bsd",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/bsd")),
    },
    InitFile {
        path: "/usr/share/geany/templates/changelog",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/changelog")),
    },
    InitFile {
        path: "/usr/share/geany/templates/fileheader",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/fileheader")),
    },
    InitFile {
        path: "/usr/share/geany/templates/function",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/function")),
    },
    InitFile {
        path: "/usr/share/geany/templates/gpl",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/gpl")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/file.html",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/file.html")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/file.php",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/file.php")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/file.rb",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/file.rb")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/file.tex",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/file.tex")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/file_html5.html",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/file_html5.html")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/main.c",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/main.c")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/main.cxx",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/main.cxx")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/main.d",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/main.d")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/main.java",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/main.java")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/main.md",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/main.md")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/main.py",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/main.py")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/main.vala",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/main.vala")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/module.erl",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/module.erl")),
    },
    InitFile {
        path: "/usr/share/geany/templates/files/program.pas",
        // Dados do Geany 2.1.0 (ver userland/geany-data/).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/templates/files/program.pas")),
    },
    InitFile {
        path: "/usr/share/icons/Tango/16x16/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/Tango/16x16/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/Tango/24x24/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/Tango/24x24/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/Tango/32x32/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/Tango/32x32/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/Tango/48x48/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/Tango/48x48/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/Tango/scalable/actions/geany-save-all.svg",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/Tango/scalable/actions/geany-save-all.svg")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/actions/geany-build.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/actions/geany-build.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/actions/geany-close-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/actions/geany-close-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-class.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-class.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-macro.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-macro.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-member.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-member.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-method.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-method.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-namespace.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-namespace.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-other.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-other.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-struct.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-struct.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/classviewer-var.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/classviewer-var.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/16x16/apps/geany.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/16x16/apps/geany.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/24x24/actions/geany-build.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/24x24/actions/geany-build.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/24x24/actions/geany-close-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/24x24/actions/geany-close-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/24x24/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/24x24/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/24x24/apps/geany.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/24x24/apps/geany.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/32x32/actions/geany-build.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/32x32/actions/geany-build.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/32x32/actions/geany-close-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/32x32/actions/geany-close-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/32x32/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/32x32/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/32x32/apps/geany.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/32x32/apps/geany.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/48x48/actions/geany-build.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/48x48/actions/geany-build.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/48x48/actions/geany-close-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/48x48/actions/geany-close-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/48x48/actions/geany-save-all.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/48x48/actions/geany-save-all.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/48x48/apps/geany.png",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/48x48/apps/geany.png")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/scalable/actions/geany-build.svg",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/scalable/actions/geany-build.svg")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/scalable/actions/geany-close-all.svg",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/scalable/actions/geany-close-all.svg")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/scalable/actions/geany-save-all.svg",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/scalable/actions/geany-save-all.svg")),
    },
    InitFile {
        path: "/usr/share/icons/hicolor/scalable/apps/geany.svg",
        // Icone do Geany 2.1.0.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/geany-data/icons/hicolor/scalable/apps/geany.svg")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/xevtest",
        // Diagnostico do teclado X (grab + imprime keycodes). Teste.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xevtest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/xptr",
        // Diagnostico do mouse: registra a posicao do ponteiro do X
        // (XQueryPointer) em /home/xptr.log. Teste.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xptr")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/xkeypty",
        // Diagnostico: cliente X minimo p/ isolar a digitacao no st.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/xkeypty")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/ximtest",
        // Diagnostico do XIM (XOpenIM/XCreateIC). Teste.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/ximtest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/ptyio",
        // Teste do caminho de dados do pty (master->slave->cat).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/ptyio")),
    },
    InitFile {
        path: "/wallpaper.png",
        // PNG de exemplo 1280x800 gerado no host (PIL).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/wallpaper.png")),
    },
    InitFile {
        path: "/wallpaper-orig.png",
        // Papel de parede anterior (antes da marca OvsbOS):
        // o menu de Configuracoes do fvwm3 volta p/ ele.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/wallpaper-orig.png")),
    },
    InitFile {
        path: "/wallpaper-entardecer.png",
        // Papel "Entardecer na Toca" (fundo.c do Toca): sol + colinas.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/wallpaper-entardecer.png")),
    },
    InitFile {
        path: "/wallpaper-grade.png",
        // Papel "Grade de código" (fundo.c do Toca): grade + brilhos.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/wallpaper-grade.png")),
    },
    InitFile {
        path: "/roms/dmg-acid2.gb",
        // Teste de PPU (MIT, Matt Currie): desenha um rosto, sem input.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/dmg-acid2.gb")),
    },
    InitFile {
        path: "/lib/ld-musl-x86_64.so.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/ld-musl-x86_64.so.1")),
    },
    InitFile {
        path: "/lib/libc.musl-x86_64.so.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/libc.musl-x86_64.so.1")),
    },
    InitFile {
        path: "/hello.txt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/hello.txt")),
    },
    // XKB (xkeyboard-config 2.41): dados de keymap p/ o Xfbdev.
    InitFile {
        path: "/usr/share/X11/xkb/compat/README",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/README")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/accessx",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/accessx")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/basic",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/basic")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/caps",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/caps")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/complete",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/complete")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/iso9995",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/iso9995")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/japan",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/japan")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/ledcaps",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/ledcaps")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/ledcompose",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/ledcompose")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/lednum",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/lednum")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/ledscroll",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/ledscroll")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/level5",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/level5")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/misc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/misc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/mousekeys",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/mousekeys")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/olpc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/olpc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/pc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/pc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/pc98",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/pc98")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/xfree86",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/xfree86")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/compat/xtest",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compat/xtest")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/README",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/README")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/amiga",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/amiga")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/ataritt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/ataritt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/chicony",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/chicony")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/dell",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/dell")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/everex",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/everex")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/fujitsu",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/fujitsu")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/hhk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/hhk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/hp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/hp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/keytronic",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/keytronic")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/kinesis",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/kinesis")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/macintosh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/macintosh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/microsoft",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/microsoft")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/nec",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/nec")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/nokia",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/nokia")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/northgate",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/northgate")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/pc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/pc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/sanwa",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/sanwa")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/sony",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/sony")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/steelseries",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/steelseries")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/sun",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/sun")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/teck",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/teck")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/thinkpad",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/thinkpad")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/typematrix",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/typematrix")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/winbook",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/winbook")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/digital_vndr/lk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/digital_vndr/lk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/digital_vndr/pc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/digital_vndr/pc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/digital_vndr/unix",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/digital_vndr/unix")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/sgi_vndr/O2",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/sgi_vndr/O2")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/sgi_vndr/indigo",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/sgi_vndr/indigo")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/geometry/sgi_vndr/indy",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/geometry/sgi_vndr/indy")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/README",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/README")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/aliases",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/aliases")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/amiga",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/amiga")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/ataritt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/ataritt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/empty",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/empty")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/evdev",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/evdev")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/fujitsu",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/fujitsu")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/hp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/hp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/ibm",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/ibm")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/jolla",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/jolla")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/macintosh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/macintosh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/olpc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/olpc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/sony",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/sony")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/sun",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/sun")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/xfree86",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/xfree86")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/xfree98",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/xfree98")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/digital_vndr/lk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/digital_vndr/lk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/digital_vndr/pc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/digital_vndr/pc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/sgi_vndr/indigo",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/sgi_vndr/indigo")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/sgi_vndr/indy",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/sgi_vndr/indy")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/keycodes/sgi_vndr/iris",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/keycodes/sgi_vndr/iris")),
    },
    // XKB pre-compilado (2026-12-04): o Xfbdev chama `xkbcomp` p/ compilar
    // o keymap, mas nao ha xkbcomp no initramfs; o servidor primeiro tenta
    // abrir `<xkbdir>/compiled/server-0.xkm` (ddxLoad.c, LoadXKM) e so
    // chama o xkbcomp se nao achar. Gerado no host com:
    //   xkbcomp -I userland/xkb -xkm userland/xkb/compiled/server-0.xkb \
    //           userland/xkb/compiled/server-0.xkm
    // Fonte: evdev+pc105+us (ver server-0.xkb ao lado).
    InitFile {
        path: "/usr/share/X11/xkb/compiled/server-0.xkm",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/compiled/server-0.xkm")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/README",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/README")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/base",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/base")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/base.extras.xml",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/base.extras.xml")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/base.lst",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/base.lst")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/base.xml",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/base.xml")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/evdev",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/evdev")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/evdev.extras.xml",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/evdev.extras.xml")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/evdev.lst",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/evdev.lst")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/evdev.xml",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/evdev.xml")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/xfree98",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/xfree98")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/rules/xkb.dtd",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/rules/xkb.dtd")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/af",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/af")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/al",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/al")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/altwin",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/altwin")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/am",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/am")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ancient",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ancient")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/apl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/apl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ara",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ara")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/at",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/at")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/au",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/au")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/az",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/az")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ba",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ba")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/bd",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/bd")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/be",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/be")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/bg",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/bg")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/bqn",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/bqn")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/br",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/br")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/brai",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/brai")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/bt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/bt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/bw",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/bw")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/by",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/by")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ca",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ca")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/capslock",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/capslock")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/cd",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/cd")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ch",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ch")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/cm",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/cm")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/cn",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/cn")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/compose",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/compose")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ctrl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ctrl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/cz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/cz")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/de",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/de")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/dk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/dk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/dz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/dz")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ee",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ee")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/eg",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/eg")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/empty",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/empty")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/epo",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/epo")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/es",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/es")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/et",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/et")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/eu",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/eu")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/eurosign",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/eurosign")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/fi",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/fi")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/fo",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/fo")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/fr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/fr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/gb",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/gb")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ge",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ge")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/gh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/gh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/gn",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/gn")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/gr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/gr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/group",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/group")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/hr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/hr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/hu",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/hu")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/id",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/id")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ie",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ie")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/il",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/il")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/in",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/in")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/inet",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/inet")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/iq",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/iq")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ir",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ir")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/is",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/is")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/it",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/it")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/jp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/jp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ke",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ke")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/keypad",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/keypad")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/kg",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/kg")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/kh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/kh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/kpdl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/kpdl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/kr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/kr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/kz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/kz")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/la",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/la")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/latam",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/latam")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/latin",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/latin")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/level2",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/level2")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/level3",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/level3")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/level5",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/level5")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/lk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/lk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/lt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/lt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/lv",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/lv")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ma",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ma")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/md",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/md")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/me",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/me")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/mk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/mk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ml",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ml")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/mm",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/mm")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/mn",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/mn")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/mt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/mt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/mv",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/mv")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/my",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/my")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/nbsp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/nbsp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ng",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ng")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/nl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/nl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/no",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/no")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/np",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/np")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/nz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/nz")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/olpc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/olpc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/parens",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/parens")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/pc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/pc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ph",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ph")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/pk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/pk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/pl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/pl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/pt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/pt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ro",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ro")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/rs",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/rs")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ru",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ru")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/rupeesign",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/rupeesign")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/se",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/se")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/shift",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/shift")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/si",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/si")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sn",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sn")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/srvr_ctrl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/srvr_ctrl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sy",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sy")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/terminate",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/terminate")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/tg",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/tg")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/th",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/th")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/tj",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/tj")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/tm",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/tm")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/tr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/tr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/trans",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/trans")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/tw",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/tw")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/typo",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/typo")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/tz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/tz")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/ua",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/ua")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/us",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/us")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/uz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/uz")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/vn",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/vn")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/za",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/za")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/digital_vndr/lk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/digital_vndr/lk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/digital_vndr/pc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/digital_vndr/pc")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/digital_vndr/us",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/digital_vndr/us")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/digital_vndr/vt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/digital_vndr/vt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/fujitsu_vndr/jp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/fujitsu_vndr/jp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/fujitsu_vndr/us",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/fujitsu_vndr/us")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/hp_vndr/us",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/hp_vndr/us")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/jolla_vndr/sbj",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/jolla_vndr/sbj")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/apple",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/apple")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/ch",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/ch")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/de",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/de")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/dk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/dk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/fi",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/fi")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/fr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/fr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/gb",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/gb")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/is",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/is")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/it",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/it")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/jp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/jp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/latam",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/latam")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/nl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/nl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/no",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/no")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/pt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/pt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/se",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/se")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/macintosh_vndr/us",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/macintosh_vndr/us")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/nec_vndr/jp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/nec_vndr/jp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/nokia_vndr/rx-44",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/nokia_vndr/rx-44")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/nokia_vndr/rx-51",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/nokia_vndr/rx-51")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/nokia_vndr/su-8w",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/nokia_vndr/su-8w")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sgi_vndr/jp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sgi_vndr/jp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sharp_vndr/sl-c3x00",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sharp_vndr/sl-c3x00")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sharp_vndr/ws003sh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sharp_vndr/ws003sh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sharp_vndr/ws007sh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sharp_vndr/ws007sh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sharp_vndr/ws011sh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sharp_vndr/ws011sh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sharp_vndr/ws020sh",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sharp_vndr/ws020sh")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sony_vndr/us",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sony_vndr/us")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/ara",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/ara")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/be",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/be")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/br",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/br")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/ca",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/ca")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/ch",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/ch")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/cz",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/cz")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/de",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/de")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/dk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/dk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/ee",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/ee")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/es",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/es")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/fi",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/fi")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/fr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/fr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/gb",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/gb")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/gr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/gr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/it",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/it")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/jp",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/jp")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/kr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/kr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/lt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/lt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/lv",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/lv")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/nl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/nl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/no",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/no")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/pl",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/pl")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/pt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/pt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/ro",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/ro")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/ru",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/ru")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/se",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/se")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/sk",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/sk")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/solaris",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/solaris")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/tr",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/tr")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/tw",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/tw")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/ua",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/ua")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/sun_vndr/us",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/sun_vndr/us")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/xfree68_vndr/amiga",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/xfree68_vndr/amiga")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/symbols/xfree68_vndr/ataritt",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/symbols/xfree68_vndr/ataritt")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/README",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/README")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/basic",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/basic")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/cancel",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/cancel")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/caps",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/caps")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/complete",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/complete")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/default",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/default")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/extra",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/extra")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/iso9995",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/iso9995")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/level5",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/level5")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/mousekeys",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/mousekeys")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/nokia",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/nokia")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/numpad",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/numpad")),
    },
    InitFile {
        path: "/usr/share/X11/xkb/types/pc",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/xkb/types/pc")),
    },
    InitFile {
        path: "/bin/coreutils",
        // Ferramentas de terminal (Fase 7 item 32): musl estatico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/coreutils")),
    },
    InitFile {
        path: "/bin/bash",
        // Ferramentas de terminal (Fase 7 item 32): musl estatico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/bash")),
    },
    InitFile {
        path: "/bin/nano",
        // Ferramentas de terminal (Fase 7 item 32): musl estatico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/nano")),
    },
    InitFile {
        path: "/bin/git",
        // Ferramentas de terminal (Fase 7 item 32): musl estatico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/git")),
    },
    InitFile {
        path: "/bin/tmux",
        // Ferramentas de terminal (Fase 7 item 32): musl estatico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/tmux")),
    },
    InitFile {
        path: "/bin/man",
        // Ferramentas de terminal (Fase 7 item 32): musl estatico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/man.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/toolstest",
        // Ferramentas de terminal (Fase 7 item 32): musl estatico.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/toolstest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/cleanisotest",
        // Fase 9 item 36: verifica se a ISO tem (dev) ou nao tem
        // (limpa) os programas de teste em /bin.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/cleanisotest.elf")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/sptest",
        // Diagnostico do socketpair + fork + daemon (item 32, tmux).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/sptest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag3",
        // Diagnostico da escrita do cliente tmux (item 32): sendmsg
        // em lotes com varios iovecs + SCM_RIGHTS e corpo de 9635
        // bytes, com o daemon neto lento (anel de 4 KB enche).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag3")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag2",
        // Diagnostico do padrao do cliente tmux (item 32): poll +
        // read no socketpair enquanto o daemon neto ainda esta
        // subindo (lento) — poe a prova o peer_alive/poll.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag2")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag4",
        // Diagnostico do padrao do cliente tmux (item 32): (A) o
        // poll volta a reportar POLLOUT depois que o anel de 4 KB
        // enche e e drenado (fill/drain + wrap, 20x); (B) rajada
        // sincrona de ~6,1 KB em ~90 iovecs + 49 bytes ("comando")
        // enviados SO via poll(POLLIN|POLLOUT), como o EV_WRITE do
        // libevent — o MSG_COMMAND do tmux so sai por esse caminho.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag4")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag4-bad",
        // Regressao do loader (item 32, 2026-12-09): o MESMO
        // spdiag4 linkado em 0x3f600000, cujo .data cai em
        // 0x3f805f70 — dentro da janela MMIO do xHCI (PD idx 508).
        // Antes do fix o loader o carregava pela metade (o .bss
        // ficava sobre o MMIO e o `__init_libc` morria com 139);
        // agora o execve falha limpo (o toolstest espera rc=127 +
        // "execve falhou"). Binario gerado junto com o spdiag4.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag4-bad")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag5",
        // Diagnostico do epoll do kernel (item 32): ADD + wait +
        // DEL + ADD + wait + MOD + wait com epoll cru, sem o
        // libevent — distingue epoll do kernel do uso do libevent.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag5")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag6",
        // Diagnostico do poll() com peer fechado (item 32): o
        // evtest2 despacha certo mas o timer nunca dispara depois
        // que o peer fecha — isola se o poll do kernel volta com
        // HUP, volta no timeout, ou trava nesse caso.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag6")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag7",
        // Diagnostico do tempo do poll() com timeout (item 32):
        // o heartbeat do evtest2 prova que o processo esta vivo
        // e o relogio anda (1 print/s), mas o timer de 5 s nunca
        // dispara. Hipotese: o poll() conta o timeout em
        // iteracoes de scheduler() (do_poll_inner: max_iter =
        // timeout_ms/10+1) e cada yield leva ~1 s de guest sob
        // carga — um timeout de 5 s levaria ~500 s de guest.
        // Mede poll() sem fd pronto, timeouts 100/1000/2000 ms.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag7")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/spdiag8",
        // Diagnostico do fcntl O_NONBLOCK (item 32): a corrida
        // 21 do evtest2 abortou (rc=-6) no assert do libevent
        // (event.c:385) — fcntl(F_GETFL) nao devolve O_NONBLOCK
        // num fd que o libevent acabou de por em nao-bloqueante.
        // Se o O_NONBLOCK nao pega, os fds do tmux ficam
        // bloqueantes e um read/write no callback trava o loop.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/spdiag8")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/vintrtest",
        // Validacao direta do VINTR->SIGINT no pty (item 32):
        // openpty + filho `sleep 60` no slave; o pai escreve
        // 0x03 no master e espera o filho morrer por SIGINT.
        // Sem X/st/QMP (o dbg-vintr.py via QMP e inconclusivo:
        // os dois PNGs sairam identicos, sem VINTR-OK).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/vintrtest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/evtest",
        // Diagnostico do event_reinit do libevent (item 32, tmux).
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/evtest")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/evtest2",
        // Diagnostico do EV_WRITE do libevent (item 32): replica a
        // forma do cliente tmux (rajada + comando so via EV_WRITE,
        // re-registro del/set/add, evento de sinal, timer 20 s)
        // sem o proc.c do tmux — distingue backend poll do
        // libevent de proc.c.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/evtest2")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/bin/tmuxdiag",
        // Diagnostico passo a passo do server_start do tmux (item
        // 32): replica daemon + clear_signals + event_reinit +
        // socket + poll e diz onde o servidor trava.
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/build/tmuxdiag")),
    },
    InitFile {
        path: "/usr/share/man/man1/appstest.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/appstest.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/arch.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/arch.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/b2sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/b2sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/base32.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/base32.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/base64.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/base64.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/basename.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/basename.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/basenc.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/basenc.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/bash.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/bash.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/bashbug.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/bashbug.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/builtins.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/builtins.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/cat.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/cat.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/chcon.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/chcon.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/chgrp.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/chgrp.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/chmod.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/chmod.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/chown.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/chown.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/chroot.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/chroot.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/cksum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/cksum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/comm.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/comm.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/coreutils.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/coreutils.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/cp.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/cp.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/csplit.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/csplit.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/cut.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/cut.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/date.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/date.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/dd.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/dd.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/df.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/df.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/dir.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/dir.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/dircolors.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/dircolors.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/dirname.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/dirname.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/du.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/du.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/echo.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/echo.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/env.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/env.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/expand.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/expand.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/expr.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/expr.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/factor.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/factor.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/false.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/false.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/fm.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/fm.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/fmt.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/fmt.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/fold.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/fold.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/gbx.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/gbx.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-add.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-add.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-archive.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-archive.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-bisect.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-bisect.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-blame.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-blame.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-branch.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-branch.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-checkout.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-checkout.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-cherry-pick.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-cherry-pick.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-clean.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-clean.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-clone.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-clone.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-commit.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-commit.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-config.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-config.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-describe.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-describe.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-diff.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-diff.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-fetch.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-fetch.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-gc.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-gc.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-init.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-init.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-log.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-log.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-ls-files.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-ls-files.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-merge.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-merge.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-mv.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-mv.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-pull.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-pull.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-push.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-push.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-rebase.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-rebase.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-remote.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-remote.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-reset.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-reset.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-restore.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-restore.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-revert.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-revert.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-rm.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-rm.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-show.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-show.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-stash.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-stash.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-status.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-status.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-submodule.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-submodule.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-switch.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-switch.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-tag.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-tag.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git-worktree.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git-worktree.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/git.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/git.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/groups.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/groups.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/head.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/head.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/hostid.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/hostid.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/hostname.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/hostname.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/id.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/id.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/imgview.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/imgview.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/install.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/install.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/join.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/join.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/kill.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/kill.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/link.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/link.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/ln.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/ln.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/logname.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/logname.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/ls.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/ls.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/man.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/man.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/md5sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/md5sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/mkdir.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/mkdir.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/mkfifo.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/mkfifo.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/mknod.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/mknod.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/mktemp.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/mktemp.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/mv.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/mv.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/nano.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/nano.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/nice.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/nice.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/nl.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/nl.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/nohup.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/nohup.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/nproc.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/nproc.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/numfmt.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/numfmt.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/od.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/od.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/paste.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/paste.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/pathchk.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/pathchk.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/pinky.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/pinky.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/pr.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/pr.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/printenv.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/printenv.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/printf.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/printf.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/ptx.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/ptx.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/pwd.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/pwd.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/rbash.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/rbash.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/readlink.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/readlink.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/realpath.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/realpath.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/rm.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/rm.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/rmdir.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/rmdir.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/rnano.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/rnano.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/runcon.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/runcon.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/seq.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/seq.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sha1sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sha1sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sha224sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sha224sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sha256sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sha256sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sha384sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sha384sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sha512sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sha512sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/shred.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/shred.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/shuf.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/shuf.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sleep.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sleep.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sort.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sort.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/split.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/split.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/stat.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/stat.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/stty.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/stty.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sum.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sum.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/sync.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/sync.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/tac.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/tac.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/tail.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/tail.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/tee.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/tee.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/test.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/test.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/timeout.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/timeout.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/tmux.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/tmux.1")),
    },
    #[cfg(feature = "dev-tests")]
    InitFile {
        path: "/usr/share/man/man1/toolstest.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/toolstest.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/touch.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/touch.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/tr.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/tr.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/true.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/true.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/truncate.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/truncate.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/tsort.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/tsort.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/tty.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/tty.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/uname.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/uname.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/unexpand.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/unexpand.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/uniq.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/uniq.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/unlink.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/unlink.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/uptime.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/uptime.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/users.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/users.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/vdir.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/vdir.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/vidplay.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/vidplay.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/wavplay.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/wavplay.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/wc.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/wc.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/web.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/web.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/who.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/who.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/whoami.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/whoami.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/xstart.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/xstart.1")),
    },
    InitFile {
        path: "/usr/share/man/man1/yes.1",
        data: include_bytes!(concat!(env!("OVSB_OS_ROOT"), "/userland/man/yes.1")),
    },
];

/// Symlinks do BusyBox (applets): caminho -> alvo.
/// O VFS (syscalls.rs) resolve estes links ao abrir/executar/listar.
/// Sao so entradas na tabela — nao ha inodes de link no disco.
pub static LINKS: &[(&str, &str)] = &[
    ("/bin/sh", "/bin/busybox"),
    ("/bin/ash", "/bin/busybox"),
    ("/bin/ps", "/bin/busybox"),
    ("/bin/clear", "/bin/busybox"),
    ("/bin/hostname", "/bin/busybox"),
    ("/bin/grep", "/bin/busybox"),
    ("/bin/find", "/bin/busybox"),
    ("/bin/vi", "/bin/busybox"),
    ("/bin/less", "/bin/busybox"),
    ("/bin/more", "/bin/busybox"),
    ("/bin/dmesg", "/bin/busybox"),
    ("/bin/mount", "/bin/busybox"),
    ("/bin/umount", "/bin/busybox"),
    ("/bin/free", "/bin/busybox"),
    // Fase 10: /bin/top p/ o Monitor do sistema (menu do fvwm3) —
    // o applet top existe no BusyBox (CONFIG_TOP=y).
    ("/bin/top", "/bin/busybox"),
    // Fase 6 do roadmap, item 28: reboot/poweroff/halt do BusyBox —
    // sem esses links o `reboot`/`poweroff` digitado no st nao existe
    // (o applet manda o sinal p/ o PID 1, que desliga/reinicia).
    ("/bin/reboot", "/bin/busybox"),
    ("/bin/poweroff", "/bin/busybox"),
    ("/bin/halt", "/bin/busybox"),
    // Fase 8 item 30: /bin/login e /bin/su NAO sao mais symlinks do
    // BusyBox — sao binarios proprios (ver FILES acima). O `su` do
    // BusyBox nem estava compilado (o symlink era morto).
    // Log de sistema (Fase 8 item 30): applets do BusyBox p/ o
    // syslog — o syslogd escuta o /dev/log e escreve /tmp/messages,
    // o klogd repassa o anel do kernel p/ o syslogd, o logger manda
    // mensagens p/ o /dev/log. O dmesg ja existia (syslog(2)).
    ("/bin/logger", "/bin/busybox"),
    ("/bin/syslogd", "/bin/busybox"),
    ("/bin/klogd", "/bin/busybox"),
    // killall/pidof: o `killall -HUP syslogd` descarrega o buffer
    // do syslogd (o logintest e o harness usam); sem o link o
    // applet existe no BusyBox mas o shell nao o encontra.
    ("/bin/killall", "/bin/busybox"),
    ("/bin/pidof", "/bin/busybox"),
    ("/bin/which", "/bin/busybox"),
    ("/bin/xargs", "/bin/busybox"),
    ("/bin/sed", "/bin/busybox"),
    ("/bin/awk", "/bin/busybox"),
    ("/bin/tar", "/bin/busybox"),
    ("/bin/unxz", "/bin/busybox"),
    ("/bin/gzip", "/bin/busybox"),
    // Ferramentas de terminal (Fase 7 item 32): coreutils
    // multicall — um binario, dispatch por argv[0]. Estes links
    // substituem os applets do BusyBox (que era limitado); o VFS
    // devolve o PRIMEIRO match em LINKS, por isso os links do
    // BusyBox sobrepostos foram REMOVIDOS, nao so sombreados.
    // stdbuf nao entra: precisa de libstdbuf.so (LD_PRELOAD),
    // impossivel estatico. install e alias de ginstall no binario.
    // hostname e arch nao existem no single-binary do coreutils:
    // hostname continua no BusyBox; arch nao existe (use uname -m).
    ("/bin/[", "/bin/coreutils"),
    ("/bin/b2sum", "/bin/coreutils"),
    ("/bin/base32", "/bin/coreutils"),
    ("/bin/base64", "/bin/coreutils"),
    ("/bin/basename", "/bin/coreutils"),
    ("/bin/basenc", "/bin/coreutils"),
    ("/bin/cat", "/bin/coreutils"),
    ("/bin/chcon", "/bin/coreutils"),
    ("/bin/chgrp", "/bin/coreutils"),
    ("/bin/chmod", "/bin/coreutils"),
    ("/bin/chown", "/bin/coreutils"),
    ("/bin/chroot", "/bin/coreutils"),
    ("/bin/cksum", "/bin/coreutils"),
    ("/bin/comm", "/bin/coreutils"),
    ("/bin/cp", "/bin/coreutils"),
    ("/bin/csplit", "/bin/coreutils"),
    ("/bin/cut", "/bin/coreutils"),
    ("/bin/date", "/bin/coreutils"),
    ("/bin/dd", "/bin/coreutils"),
    ("/bin/df", "/bin/coreutils"),
    ("/bin/dir", "/bin/coreutils"),
    ("/bin/dircolors", "/bin/coreutils"),
    ("/bin/dirname", "/bin/coreutils"),
    ("/bin/du", "/bin/coreutils"),
    ("/bin/echo", "/bin/coreutils"),
    ("/bin/env", "/bin/coreutils"),
    ("/bin/expand", "/bin/coreutils"),
    ("/bin/expr", "/bin/coreutils"),
    ("/bin/factor", "/bin/coreutils"),
    ("/bin/false", "/bin/coreutils"),
    ("/bin/fmt", "/bin/coreutils"),
    ("/bin/fold", "/bin/coreutils"),
    ("/bin/ginstall", "/bin/coreutils"),
    ("/bin/groups", "/bin/coreutils"),
    ("/bin/head", "/bin/coreutils"),
    ("/bin/hostid", "/bin/coreutils"),
    ("/bin/id", "/bin/coreutils"),
    ("/bin/join", "/bin/coreutils"),
    ("/bin/kill", "/bin/coreutils"),
    ("/bin/link", "/bin/coreutils"),
    ("/bin/ln", "/bin/coreutils"),
    ("/bin/logname", "/bin/coreutils"),
    ("/bin/ls", "/bin/coreutils"),
    ("/bin/md5sum", "/bin/coreutils"),
    ("/bin/mkdir", "/bin/coreutils"),
    ("/bin/mkfifo", "/bin/coreutils"),
    ("/bin/mknod", "/bin/coreutils"),
    ("/bin/mktemp", "/bin/coreutils"),
    ("/bin/mv", "/bin/coreutils"),
    ("/bin/nice", "/bin/coreutils"),
    ("/bin/nl", "/bin/coreutils"),
    ("/bin/nohup", "/bin/coreutils"),
    ("/bin/nproc", "/bin/coreutils"),
    ("/bin/numfmt", "/bin/coreutils"),
    ("/bin/od", "/bin/coreutils"),
    ("/bin/paste", "/bin/coreutils"),
    ("/bin/pathchk", "/bin/coreutils"),
    ("/bin/pinky", "/bin/coreutils"),
    ("/bin/pr", "/bin/coreutils"),
    ("/bin/printenv", "/bin/coreutils"),
    ("/bin/printf", "/bin/coreutils"),
    ("/bin/ptx", "/bin/coreutils"),
    ("/bin/pwd", "/bin/coreutils"),
    ("/bin/readlink", "/bin/coreutils"),
    ("/bin/realpath", "/bin/coreutils"),
    ("/bin/rm", "/bin/coreutils"),
    ("/bin/rmdir", "/bin/coreutils"),
    ("/bin/runcon", "/bin/coreutils"),
    ("/bin/seq", "/bin/coreutils"),
    ("/bin/sha1sum", "/bin/coreutils"),
    ("/bin/sha224sum", "/bin/coreutils"),
    ("/bin/sha256sum", "/bin/coreutils"),
    ("/bin/sha384sum", "/bin/coreutils"),
    ("/bin/sha512sum", "/bin/coreutils"),
    ("/bin/shred", "/bin/coreutils"),
    ("/bin/shuf", "/bin/coreutils"),
    ("/bin/sleep", "/bin/coreutils"),
    ("/bin/sort", "/bin/coreutils"),
    ("/bin/split", "/bin/coreutils"),
    ("/bin/stat", "/bin/coreutils"),
    ("/bin/stty", "/bin/coreutils"),
    ("/bin/sum", "/bin/coreutils"),
    ("/bin/sync", "/bin/coreutils"),
    ("/bin/tac", "/bin/coreutils"),
    ("/bin/tail", "/bin/coreutils"),
    ("/bin/tee", "/bin/coreutils"),
    ("/bin/test", "/bin/coreutils"),
    ("/bin/timeout", "/bin/coreutils"),
    ("/bin/touch", "/bin/coreutils"),
    ("/bin/tr", "/bin/coreutils"),
    ("/bin/true", "/bin/coreutils"),
    ("/bin/truncate", "/bin/coreutils"),
    ("/bin/tsort", "/bin/coreutils"),
    ("/bin/tty", "/bin/coreutils"),
    ("/bin/uname", "/bin/coreutils"),
    ("/bin/unexpand", "/bin/coreutils"),
    ("/bin/uniq", "/bin/coreutils"),
    ("/bin/unlink", "/bin/coreutils"),
    ("/bin/uptime", "/bin/coreutils"),
    ("/bin/users", "/bin/coreutils"),
    ("/bin/vdir", "/bin/coreutils"),
    ("/bin/wc", "/bin/coreutils"),
    // Fase 8 item 23: /bin/who NAO e mais um link do coreutils — e
    // o who proprio do ORRA (le o utmp do ORRA, ver FILES acima).
    // O who do coreutils lia o utmp do Linux e nao via ninguem.
    ("/bin/whoami", "/bin/coreutils"),
    ("/bin/yes", "/bin/coreutils"),
    ("/bin/install", "/bin/coreutils"),
    // /sys minimo (Fase 7, libdrm): o libdrm faz readlink de
    // .../device/subsystem e espera um alvo terminado em "/pci".
    // O alvo nao precisa existir: so o readlink e usado.
    ("/sys/dev/char/226:0/device/subsystem", "../../../../bus/pci"),
    ("/sys/dev/char/226:128/device/subsystem", "../../../../bus/pci"),
    // WebKitGTK (Frente 1, run10, 2026-12-11): o binario Release foi
    // construido com DEVELOPER_MODE off e IGNORA o WEBKIT_EXEC_PATH —
    // procura os processos no caminho compilado
    // /usr/local/libexec/webkit2gtk-4.1, que nao existe no initramfs.
    // Os processos vivem no disco (/home/webkit2gtk-4.1). Sem estes
    // links o Surf morre com "Unable to spawn a new child process:
    // Failed to spawn ... WebKitNetworkProcess (No such file or
    // directory)" (ver /home/surf-stderr.log da run10) e segfaulta.
    ("/usr/local/libexec/webkit2gtk-4.1/WebKitWebProcess", "/home/webkit2gtk-4.1/WebKitWebProcess"),
    ("/usr/local/libexec/webkit2gtk-4.1/WebKitNetworkProcess", "/home/webkit2gtk-4.1/WebKitNetworkProcess"),
];

/// Procura um arquivo pelo caminho exato. Retorna os bytes ou None.
pub fn find(path: &str) -> Option<&'static [u8]> {
    for f in FILES {
        if f.path == path {
            return Some(f.data);
        }
    }
    None
}

/// Alvo de um symlink, ou None se o caminho nao for um link.
pub fn readlink(path: &str) -> Option<&'static str> {
    for (link, target) in LINKS {
        if *link == path {
            return Some(target);
        }
    }
    None
}

/// Lista os arquivos de um diretorio (para getdents64 de /bin).
/// `out` recebe os nomes (sem o diretorio); retorna a quantidade.
pub fn list_dir(dir: &str, out: &mut [&'static str; 32]) -> usize {
    let mut n = 0;
    for f in FILES {
        if let Some(rest) = f.path.strip_prefix(dir) {
            let rest = rest.strip_prefix('/').unwrap_or(rest);
            if !rest.is_empty() && !rest.contains('/') && n < 32 {
                out[n] = rest;
                n += 1;
            }
        }
    }
    n
}

/// Lista os symlinks de um diretorio (para getdents64 de /bin).
pub fn list_links(dir: &str, out: &mut [&'static str; 128]) -> usize {
    let mut n = 0;
    for (link, _) in LINKS {
        if let Some(rest) = link.strip_prefix(dir) {
            let rest = rest.strip_prefix('/').unwrap_or(rest);
            if !rest.is_empty() && !rest.contains('/') && n < 128 {
                out[n] = rest;
                n += 1;
            }
        }
    }
    n
}
