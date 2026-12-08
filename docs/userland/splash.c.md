# splash.c - Tela de boot (Fase 9, Item 37)

**Caminho do Código:** `userland/splash.c`, binário `/bin/splash` (base `0x36A00000`, embutido no kernel via `include_bytes!`)
**Linguagem:** C (estático, -nostdlib)
**Depende de:** [init.c](init.c.md) (`/bin/init` escreve `/tmp/splash.progress` e sobe o splash), `/dev/fb0` ([vesa.rs](../../../kernel/docs/drivers/vesa.rs.md)), `shell/font8x8.h`
**É dependência de:** `tests/dbg-splash.py` (harness: screendumps + serial), [splashtest.c](splashtest.c.md) (confere o estado final)

## 📌 Responsabilidade
- Cobrir o padrão de teste da Fase 4 com uma tela de boot gráfica assim que o userspace sobe: logo "OvsbOS / ORRA", lista dos módulos carregando (kernel + serviços do init) com estado, barra de progresso e a versão do `/etc/issue`. Quando o X sobe (`/tmp/xserver.pid`) ou o desktop fica pronto (`/tmp/.desktop-up`), marca o último passo como OK, registra a saída e sai — o X assume a tela direto, sem tela intermediária. O gatilho principal é o `xserver.pid`: o splash TEM que parar de desenhar assim que o X reivindica o display (o flush passa a dar EBUSY e as escritas cairiam no scanout do X); o `desktop-up` depende do greeter (item 23) e é só o segundo sinal.

## ⚙️ Detalhes de Implementação
- **Passos (ordem fixa):** `kernel syslogd klogd getty desktop`. O `kernel` já nasce OK (o splash só roda depois dele); `desktop` fica `loading` desde o spawn do xstart e só vira OK quando o X está no ar (`/tmp/xserver.pid`, escrito pelo xdm-server ao forkar o Xfbdev) ou o desktop está pronto (`/tmp/.desktop-up`, Xsetup_0).
- **Protocolo de progresso:** `/tmp/splash.progress`, uma linha `"nome estado"` por evento (`ok`/`loading`), escrito pelo init; o splash relê o arquivo a cada poll (100 ms) e a última linha de cada nome vence. Na saída o splash anexa `"desktop ok"` e escreve `/tmp/splash.done` (`"ok"` ou `"timeout"`).
- **Desenho:** direto no `/dev/fb0` (open + `FB_INFO` + mmap nativos, int 0x80 — mesmo padrão do console do shell — e `FB_FLUSH` a cada redesenho). Fundo `0x0E1420`, título branco em escala 4x, subtítulo `ORRA` em azul claro, passos em escala 2x com campo de estado fixo (`[OK]` verde / `[|/-\\]` girando em azul / `[  ]` cinza), barra de progresso com borda e preenchimento proporcional a `ok/5`, rodapé com a primeira linha do `/etc/issue`. Layout em função de W/H (o fb do boot é 640x400 no virtio-gpu); telas menores que 640 px usam escala 2x/1x.
- **Arquivos em /tmp pelo ABI Linux** (`openat` — o open nativo não resolve o tmpfs), mesmo híbrido do shell.
- **Marcadores no serial:** `SPLASH: no ar WxH`, `SPLASH: passo <nome> ok` (um por transição), `SPLASH: desktop no ar, saindo`, `SPLASH: timeout sem desktop, saindo` — todos em UMA `write()` só (`line_reset/line_str/line_num/line_write`): o init escreve no serial ao mesmo tempo e os marcadores em várias `putstr/putnum` se intercalavam no meio (run8 do dbg-splash). **O `no ar` só sai depois do primeiro quadro completo** (`draw_all` + `fb_flush` antes do marcador): o desenho escreve direto no fb mapeado, sem back buffer, e o harness captura ao ver o marcador — sem isso a captura pegava o quadro no meio do desenho (fundo pronto, título/barra ainda vazios — run11: título 0 px, barra 0,00).
- **Saída:** exit 0 quando o desktop sobe; exit 1 após 180 s sem desktop (o init NÃO respawna — o splash é one-shot, fora da tabela de serviços); exit 0 sem fb (boot segue com o padrão da Fase 4).

## 🔗 Interligações
- **Conexão com Kernel:** nenhuma além de `/dev/fb0` (mmap/ioctl) e syscalls; o kernel não mudou neste item.
- **Conexão com Userland:** o init sobe o splash antes dos serviços e alimenta o progresso; o XDM/Xsetup_0 cria o `/tmp/.desktop-up` que dispara a saída.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** o padrão de teste da Fase 4 aparece por um instante antes do splash pintar (o kernel desenha antes do init rodar); o splash não limpa o fb ao sair (o greeter repinta tudo); se o usuário logar no console serial durante o boot, o console do shell desenha por cima do splash (semântica de VT pré-existente); sem animação de fade — a troca splash→greeter é direta.
- **Validado no QEMU** (`tests/dbg-splash.py`, TCG): ver PROGRESS.md, item 37.
