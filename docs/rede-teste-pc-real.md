# Teste da rede no PC real (gabicnt-2) — tethering USB (RNDIS)

> **Data:** 2026-12-13 · **Frente:** Fase 11, rede — parte B (driver
> RNDIS) · **Repo:** `~/workspace/ovsbk-orra/` · **Status: driver
> implementado, aguardando este teste.** O driver RNDIS **não**
> valida no QEMU (não há celular em tethering emulado) — **este
> documento é o primeiro teste de verdade dele.**
>
> Documentos irmãos: `docs/rede-pc-real.md` (§2.5, checklist R1–R4)
> e `docs/rede-usb-pesquisa.md` (§1, protocolo RNDIS).

## 0. O que este teste prova

Se o OVSB, bootado pelo pendrive no PC real, consegue usar a
internet do celular (POCO F3 em tethering USB) — ou seja: o driver
RNDIS sobe, o DHCP do celular entrega IP/gateway/DNS, e o DNS
resolve de verdade (o que prova saída pra internet, não só link
local).

## 1. Antes de começar (no Gentoo, gabicnt-2)

### 1.1. Confirmar o que o celular apresenta (R1 — 2 minutos)

Com o POCO F3 espetado numa porta **USB 3.0 (azul)** e o tethering
USB ligado (Configurações → Conexão e compartilhamento →
Tethering USB):

```bash
lsusb -v | grep -A 2 -B 2 -E "bInterfaceClass|RNDIS"   # ou: lsusb -v (inteiro)
dmesg | grep -i -E "rndis|cdc_ncm|usb0"
ip addr show   # a interface (usb0 / enx...) e o IP 192.168.42.x
```

- Se o `dmesg` disser `rndis_host ... register 'rndis_host'` → é
  **RNDIS** (o esperado no POCO F3) e o driver desta parte B é o
  certo.
- Se disser `cdc_ncm ...` → é **CDC-NCM** (2ª etapa, ainda sem
  driver): o OVSB vai detectar, logar "e NCM (proto=2) — sem driver
  ainda" e seguir sem rede. **Nesse caso, parar aqui e avisar o
  Igor** — não é falha do teste, é o outro protocolo.
- Anotar também a saída de `lspci -nn | grep -i net` (decide o
  driver Ethernet do fallback, R5 — não bloqueia este teste).

### 1.2. Gravar a imagem no pendrive

A imagem é `build/ovsbos-orra-usb.img` (7 GiB; o SHA256 e o
caminho exato estão no relatório de entrega da parte B). Ela
chega compactada (`ovsbos-orra-usb.img.xz`, ~16 MB):

```bash
xz -d -k ovsbos-orra-usb.img.xz        # descompacta (7,5 GB)
lsblk                                  # ACHAR o pendrive (ex.: /dev/sdb)
sudo dd if=ovsbos-orra-usb.img of=/dev/sdX bs=4M status=progress conv=fsync
sync
```

**Cuidado:** o `of=` tem que ser o pendrive (8 GB), **nunca** o
disco interno (`sdb4` tem o OvsbK/OvsbOs — não apagar). Conferir
com o `lsblk` antes do `dd`. Depois do `dd`, o pendrive tem 2
partições: P1 FAT32 `OVSB-BOOT` (~200 MiB, bootável) + P2 ext2
`OVSB-DATA` (~6,8 GiB, persistência do `/home`).

## 2. Boot no PC real

1. **BIOS:** gráfica integrada como primária (a HD 2500 — não a
   GT 610) e o monitor na saída da placa-mãe (VGA/DVI/HDMI da
   placa-mãe, não da placa de vídeo).
2. **Boot:** pendrive como primeiro boot (ou menu de boot — F12/F8
   conforme a placa) → entra o GRUB → "OvsbOS ORRA (pendrive)".
3. **Celular:** espetar o POCO F3 numa porta **USB 3.0 (azul)**.
   As portas USB 2.0 (pretas) podem estar roteadas pro EHCI, que
   o OVSB não tem — se o celular for espetado numa porta preta e
   não enumerar, trocar pra azul antes de concluir que o driver
   está quebrado.
4. **Tethering:** ligar o tethering USB **antes do boot** (o caso
   coberto com certeza). Ligar **depois do boot também funciona**:
   o driver re-detecta o celular quando ele re-enumera e o DHCP
   só gasta a tentativa dele quando há link — mas nesse caso
   esperar ~5 s depois de ligar o tethering antes de rodar o
   `nettest`.

Limite de slots USB: o xHCI só tem 4 slots — teclado + mouse +
pendrive + celular = exatamente 4. Se possível, usar teclado e
mouse **PS/2** (o gabicnt-2 tem porta PS/2) pra sobrar slot; com
os 4 ocupados, nenhum outro dispositivo USB enumera.

## 3. O que rodar dentro do OVSB

No terminal do OVSB (o desktop sobe com o fvwm3; abrir o
terminal):

```sh
nettest
dnstest
```

E, se houver como ver o log serial do boot (o log fica na saída
serial do QEMU no teste; no PC real, as linhas `[NET]` aparecem
no boot — fotografar/anotar as linhas `[NET]`):

```
[NET] backend ativo: usbnet
[NET] rndis pronto mac=xx:xx:xx:xx:xx:xx
[NET] dhcp ip=192.168.42.x gw=192.168.42.129 dns=...
```

## 4. O que esperar (e o que NÃO é falha)

### 4.1. `nettest` — vai FALHAR no passo do ping, e isso é esperado

O `nettest` atual foi escrito pro QEMU e tem o gateway do slirp
**fixado** (`10.0.2.2`): o passo 2 pinga `10.0.2.2` e o passo 3
faz HTTP GET em `10.0.2.2:18081`. No PC real não existe
`10.0.2.2` — **mesmo com a internet funcionando, o `nettest`
para no passo 2** com `NETTEST FAIL PING` (ou no passo 3). Isso
**não** é falha do driver RNDIS; é o teste que ainda aponta pro
QEMU (adaptação pendente: pingar o gateway do DHCP e fazer HTTP
num IP real — ver §6).

O que o `nettest` prova no PC real é o **passo 1 (DHCP)** — a
primeira linha que ele imprime:

```
IP 192.168.42.x
```

- `IP 192.168.42.x` (qualquer x da /24 do celular) → **o driver
  RNDIS + DHCP funcionam**. É o resultado principal deste teste.
- `NETTEST FAIL` antes de imprimir o IP (ou sem IP) → o DHCP não
  completou: ver §5 (o que registrar) e voltar com o log.
- Depois do IP, `NETTEST FAIL PING` → esperado (ver acima);
  anotar até onde chegou.

### 4.2. `dnstest` — tem que PASSAR inteiro

O `dnstest` lê o DNS da opção 6 do DHCP (via `getsockopt
SO_ORRA_DNS`) e testa DHCP-UDP/TCP + `8.8.8.8`-UDP/TCP pra
`example.com`. Num PC com internet de verdade, ele **não**
depende do QEMU — se passar tudo (`DNSTEST PASS` ou todos os
passos OK), **a saída pra internet está provada** (o DNS do
celular respondeu e o `8.8.8.8` respondeu por fora).

### 4.3. O que registrar (mandar pro Igor)

1. **IP** que o `nettest` imprimiu (esperado: `192.168.42.x`).
2. **Gateway e DNS** do DHCP: a linha `[NET] dhcp ip=... gw=...
   dns=...` do boot (esperado: gateway `192.168.42.129`, DNS o
   que o celular entregar). **Confirmar que o gateway NÃO é
   `10.0.2.2`** (esse é o fallback do slirp — se aparecer, o
   DHCP não trouxe a opção 3).
3. **Protocolo:** a linha `[NET] rndis pronto mac=...` (RNDIS)
   ou a linha de NCM (ver §1.1). O MAC impresso é o do celular
   em tethering.
4. **Saída completa** do `nettest` e do `dnstest` (até onde cada
   um chegou + o veredito final de cada).
5. **Tempo do DHCP:** quanto tempo entre rodar o `nettest` e
   aparecer o IP (segundos, aproximado).
6. **Slots:** quantos dispositivos USB estavam espetados
   (teclado/mouse USB ou PS/2, pendrive, celular).
7. Se falhar: **fotografar as linhas `[NET]` e `[USB]` do boot**
   (em especial `rndis: INITIALIZE falhou`, `QUERY MAC falhou`,
   `SET packet filter falhou`, `bulk IN falhou`) — elas dizem em
   que passo o driver parou.

## 5. Se não funcionar — checagem rápida (ordem)

1. **Tethering ligado?** No celular, o tethering USB tem que
   estar ativo (e o celular tem que mostrar que está em
   tethering, não só carregando).
2. **Porta azul?** Trocar o cabo pra uma porta USB 3.0 (azul).
   Porta preta = pode não enumerar (EHCI).
3. **O celular aparece?** Se o OVSB tiver um `usbtest` ou
   listagem de dispositivos USB, ver se o celular está lá. Se
   nem aparece, é enumeração (não é o driver RNDIS).
4. **Reboot com o tethering já ligado:** desliga o PC, liga o
   tethering, boota de novo — elimina o caso "ligou depois".
5. **Rodar o `nettest` de novo:** sem link, a tentativa de DHCP
   não é consumida — rodar de novo depois de ligar o tethering
   funciona sem rebootar (mas o passo do ping continua falhando
   por ser `10.0.2.2` — ver §4.1).
6. Se o `dmesg`/`lsusb` no Gentoo disser **NCM** (§1.1): parar —
   falta o driver NCM (2ª etapa).

## 6. Follow-up (não bloqueia este teste)

- **Adaptar o `nettest` pro PC real:** pingar o gateway que o
  DHCP entregou (em vez do `10.0.2.2` fixo) e fazer o HTTP GET
  num IP real da internet (ex.: `example.com:80`, esperando
  `200`). Aí o `nettest` PASS vira o critério do R4, em vez de
  "DHCP OK + dnstest PASS".
- **Surf por HTTP/HTTPS:** com a rede no ar, abrir um site real
  no Surf (HTTP primeiro; HTTPS depende do relógio real pro
  certificado — R6).
- **Driver NCM** (2ª etapa): se algum aparelho apresentar NCM.
- **Driver Ethernet** (fallback, R5): com o celular desplugado e
  o cabo plugado, `nettest` PASS pela placa (depende do `lspci`
  do §1.1).
