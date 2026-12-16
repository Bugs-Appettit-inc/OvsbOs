# OvsbOS-ORRA — o sistema operacional

Sistema operacional completo: kernel em Rust + userland em Ring 3,
com X11 real (Xfbdev + fvwm + st), BusyBox, emulador Game Boy e
wallpaper PNG. Boot via GRUB (Multiboot2). Testado no QEMU
(`-vga virtio`).

O que tem aqui:

- Kernel Rust puro (repositório OvsbK, aninhado em `kernel/`)
- Shell em Ring 3, BusyBox e programas estáticos
- Desktop X11 com janela, barra de tarefas e wallpaper
- Compatibilidade com binários Linux estáticos (ELF, `execve`,
  `epoll`, `pty`, sockets)
- Emulador Game Boy como teste da compatibilidade

## Baixar a ISO pronta

A ISO **não** é versionada no git. Ela é gerada pelo GitHub
Actions:

1. Abra a aba **Actions** → **Build ISO** → **Run workflow**.
2. Quando o run terminar, baixe o artefato na página do run — ou,
   se foi um lançamento com tag, baixe a ISO na **Release** da tag.
3. Rode no QEMU: `qemu-system-x86_64 -cdrom ovsbos-orra.iso -serial stdio -m 1024 -vga virtio`

## Build local

```sh
# Dependências do host (Ubuntu): nasm, qemu-system-x86, grub-pc-bin,
# xorriso, mtools. Rust via rustup (target x86_64-unknown-none).
make            # kernel + userland + ISO (build/ovsbos-orra.iso)
make run        # QEMU (serial no stdio)
# Desktop: no prompt `ovsb#`, digite `xstart` (X + fvwm + st)
```

## Árvore

```
.
├── Makefile                             # kernel + userland + ISO
├── VERSION                              # versão da ISO (ver CI)
├── .github/workflows/build-iso.yml      # CI: compila a ISO no GitHub (Run workflow)
├── PROGRESS.md                          # diário do projeto (marcos e bloqueadores)
├── Reboot.md                            # roadmap, contratos e decisões
├── kernel/                              # kernel Rust (repo OvsbK aninhado — ver abaixo)
├── userland/
│   ├── shell/       # shell `ovsb` (Ring 3)
│   ├── build/       # binários embutidos no initramfs (vendored):
│   │                # Xfbdev, xkbcomp, fvwm, st, busybox + *.elf
│   ├── x11/         # servidor X11 mínimo nativo (interino/teste)
│   ├── gameboy/     # emulador Game Boy (Peanut-GB)
│   ├── wallpaper/   # wallpaper PNG
│   ├── fonts/       # fontes PCF e TTF (embutidas no initramfs)
│   └── xkb/         # dados xkeyboard-config
├── tests/           # harnesses QMP de teste
├── docs/            # documentação por módulo
└── prints/          # prints por marco
```

> **Arquivos sem extensão:** só dados (xkeyboard-config em
> `userland/xkb/`, binários vendored em `userland/build/`) — não há
> arquivo de código sem extensão/tipo. `build/`/`target/` não são
> versionados (ver `.gitignore`).

## O kernel aninhado

O diretório `kernel/` é um checkout próprio do repositório
**OvsbK**, com `.git` próprio — o `.git` dele está no
`.gitignore` deste repositório. Os arquivos do kernel são
versionados nos dois repositórios (o mesmo conteúdo, em
`kernel/` aqui e na raiz lá).

Trabalhando com o kernel:

```sh
cd kernel
git status            # estado do repo do kernel (OvsbK)
git commit -m "..."   # commita no OvsbK
git push origin orra  # empurra o kernel
cd ..
git status            # estado do repo do OS (OvsbOs)
git commit -m "..."   # commita no OvsbOs (kernel + resto)
git push origin orra  # empurra o OS
```

Ou seja: uma mudança no kernel gera dois commits (um em cada
repo) — os arquivos são os mesmos no disco, mas cada repo tem
seu histórico. Para atualizar o kernel aqui, basta um `git pull`
dentro de `kernel/`.

## Repositórios

- **OvsbOs** (este): o sistema operacional completo.
- **OvsbK**: só o kernel — ver `kernel/README.md`.
- Branches das versões antigas: `c` (versão C) neste
  repositório, `zig` (versão Zig) no OvsbK.

## Licença

GPLv3 — ver `LICENSE`. Quem mexer e distribuir tem que abrir o código também.
