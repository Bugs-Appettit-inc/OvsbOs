# Item 22 — Prova no PC Gentoo (3 pacotes reais + toybox)

> **Status: PENDENTE — só dá pra fazer com o Mateus acordado, no PC Gentoo.**
> Não rodar no sandbox: a rede do guest lá é bloqueada pelo middlebox
> (rota 1 morta, provado em `tests/dbg-pkg-proxy.py`). O QEMU no PC
> Gentoo tem internet de verdade (tethering USB do celular) e é onde a
> prova fecha.
>
> **Critério de fechamento do item 22:** toybox ✓ (execução já provada
> no QEMU) + **3 pacotes reais baixados e rodados NO GENTOO pelo usuário**
> + suíte completa e fresca. Sem isso o item segue `[~]`.

## ISO a usar

- `build/ovsbos-orra.iso` (dev, com o fix do hang) — **99.606.528 bytes**,
  SHA256 `923cc484c87a02bcc2f3762e04b6c94cdbc8f142d8d8987b9bed1605301b4d45`
  (gerada 2026-12-13 ~06:07 UTC, kernel `55af647` — merge do fix i22).
- Contém o fix do hang (`do_waitpid` devolve `-ECHILD` antes do `0` do
  `WNOHANG`), validado no QEMU com a bateria `runtests5.sh` (T3a/T3/T6/T7
  todos rc=0) e com o Debian busybox-static rodando (rc=0).
- Entrega da ISO ao PC: a definir pelo coordenador (a ISO dev não é a
  ISO limpa de release; ~100 MB — cabe no SwissTransfer como as
  entregas anteriores).

## Pré-requisitos no PC Gentoo

1. QEMU instalado, com a ISO acima como `-cdrom` e um disco virtio-blk
   vazio (o `/home` ext2 é onde os pacotes vão parar; pode ser o mesmo
   `disk/ovsbos-disk.img` dos testes anteriores — o `pkg`/`curl` escrevem
   em `/home`).
2. Internet no host (tethering USB do celular, como no uso normal).
   O guest usa o slirp do QEMU (`10.0.2.2` gateway, DNS real via DHCP).
3. Bootar, esperar o desktop (fvwm), abrir o terminal (st) e logar como
   `mateus` (senha `orra`) — ou como `root`, tanto faz pra prova.

## Os 3 pacotes (URLs verificadas no host em 2026-12-10: HTTP 200, sem redirect)

| # | Pacote | URL | Tamanho | O que prova |
|---|--------|-----|---------|-------------|
| 1 | Debian `busybox-static` 1.37.0-6+b10 | `http://deb.debian.org/debian/pool/main/b/busybox/busybox-static_1.37.0-6+b10_amd64.deb` | 955.668 B | `.deb` real: `dpkg-deb -x` (o hang original) + binário estático grande rodando |
| 2 | Debian `zsh-static` 5.9-8+b26 | `http://deb.debian.org/debian/pool/main/z/zsh/zsh-static_5.9-8+b26_amd64.deb` | 1.212.468 B | 2º `.deb` real, binário diferente (shell completo, 2.596.376 B extraído) |
| 3 | Alpine `busybox` 1.36.1-r31 | `http://dl-cdn.alpinelinux.org/alpine/v3.20/main/x86_64/busybox-1.36.1-r31.apk` | 504.644 B | outro formato (`.apk` = tar.gz): `tar -xzf` + binário rodando |

Mais o toybox (critério original, execução já provada no QEMU com o
binário no disco; aqui prova o **download**):

| 0 | `toybox` 0.8.15 | `http://landley.net/toybox/bin/toybox-x86_64` | 777.976 B | download direto via `curl` + execução |

Todos os binários extraídos ficam **abaixo do teto de 8 MiB** do execve
da VFS (o maior é o `zsh-static`, 2.596.376 B).

## Passo a passo (no st do guest, como mateus)

```sh
# 0. Toybox — download direto + versão
curl -o /home/bin/toybox http://landley.net/toybox/bin/toybox-x86_64
chmod 755 /home/bin/toybox
toybox --version
# esperado: toybox 0.8.15

# 1. Debian busybox-static — download + extração + execução
curl -o /tmp/busybox-static.deb http://deb.debian.org/debian/pool/main/b/busybox/busybox-static_1.37.0-6+b10_amd64.deb
ls -l /tmp/busybox-static.deb
# esperado: 955668 bytes
busybox dpkg-deb -x /tmp/busybox-static.deb /tmp/bb-deb
ls -l /tmp/bb-deb/usr/bin/busybox
# esperado: 2024544 bytes
/tmp/bb-deb/usr/bin/busybox
# esperado: banner "BusyBox v1.37.0 (Debian 1:1.37.0-6+b10)" + lista de applets
/tmp/bb-deb/usr/bin/busybox --list | wc -c
# esperado: 1770 (no QEMU; anotar o valor que sair no Gentoo)

# 2. Debian zsh-static — download + extração + execução
curl -o /tmp/zsh-static.deb http://deb.debian.org/debian/pool/main/z/zsh/zsh-static_5.9-8+b26_amd64.deb
ls -l /tmp/zsh-static.deb
# esperado: 1212468 bytes
busybox dpkg-deb -x /tmp/zsh-static.deb /tmp/zsh-deb
ls -l /tmp/zsh-deb/usr/bin/zsh-static
# esperado: 2596376 bytes
/tmp/zsh-deb/usr/bin/zsh-static --version
# esperado: zsh 5.9 (x86_64-debian-linux-gnu)

# 3. Alpine busybox — download + extração (.apk é tar.gz) + execução
curl -o /tmp/busybox.apk http://dl-cdn.alpinelinux.org/alpine/v3.20/main/x86_64/busybox-1.36.1-r31.apk
ls -l /tmp/busybox.apk
# esperado: 504644 bytes
mkdir -p /tmp/bb-apk
busybox tar -xzf /tmp/busybox.apk -C /tmp/bb-apk
ls -l /tmp/bb-apk/bin/busybox
/tmp/bb-apk/bin/busybox
# esperado: banner "BusyBox v1.36.1 (Alpine ...)" + lista de applets
```

Se a rede do Gentoo exigir proxy (não é o caso do tethering):

```sh
export http_proxy=http://<proxy-da-rede>:<porta>
```

e repetir os `curl` acima.

## O que anotar e mandar de volta (pra fechar o item)

- Saída de cada comando (copiar o texto do terminal ou foto da tela):
  `toybox --version`, os 3 `ls -l` (tamanhos), o banner dos 2 busybox,
  o `zsh-static --version` e o `wc -c` do `--list`.
- Se algum `curl` falhar: a mensagem exata (`curl: falhou` ou o status)
  e se o `curl http://example.com/` (só pra testar a rota) funciona.
- Se algum `dpkg-deb -x`/`tar -xzf` travar: **não matar com Ctrl-C e
  sair** — anotar em qual passo parou e quanto tempo esperou (o hang
  original era exatamente esse; se voltar, é regressão do fix).
- Se tudo passar: o item 22 fecha `[x]` (falta só registrar na
  PROGRESS.md/ROADMAP.md). Se algo falhar: o item segue `[~]` com o
  log do que falhou.

## Por que não dá pra provar no sandbox (resumo)

- O guest só alcança o gateway `10.0.2.2`; qualquer outro `10.0.2.x`
  é inalcançável (ARP não respondido) — o guestfwd não resolve.
- O TCP externo até conecta (handshake provado no pcap do `tcpext`),
  mas o middlebox devolve texto de política em vez do HTTP — o `curl`
  nunca recebe o binário.
- O que JÁ foi provado no QEMU (não precisa repetir no Gentoo): o
  gerenciador inteiro (`curl`/`pkg`/`.orra`/repositório, `pkgtest` 8/8
  + persistência), o execve de binário do ext2, e — com o fix — o
  `tar -tzf`/`tar -xzf`/`dpkg-deb -x` e o busybox-static extraído
  rodando com rc=0 (bateria `runtests5.sh` no disco
  `~/workspace/dpkgtest/test-disk2.raw`, ISO da cópia i22 2026-12-12
  01:12; revalidada na principal 2026-12-13 com a ISO acima).

## Referências

- `PROGRESS.md` — seção "Item 22 (retomada)" (hang, fix, prova Debian).
- `tests/dbg-pkg.py` — harness do gerenciador (suite core).
- `tests/dbg-pkg-proxy.py` / `tests/dbg-pkg-fwdsanity.py` — rota 1
  morta no sandbox (não rodam no Gentoo; servem de registro).
- `~/workspace/dpkgtest/` — `.deb`/`.apk` locais, `runtests5.sh`,
  `test-dpkg2ai.py` (última validação QEMU do fix).
