# displaytest.c - Teste headless do item 39 (resolucao do display)

**Caminho do Código:** `userland/apps/displaytest.c`, binário `/bin/displaytest` (base `0x36C00000`)
**Linguagem:** C (compilado como C++ pelo `g++` musl)
**Depende de:** [dbus-lite.c](../dbus/dbus-lite.c.md) (barramento, opcional), `/dev/fb0`
**É dependência de:** nenhum (programa de teste; usado pelo harness `tests/dbg-resolution.py`)

## 📌 Responsabilidade
- Validar o ioctl `FB_SET_RESOLUTION` (0x460B), o clamp ao teto 1920x1080, o -EBUSY com o display reivindicado e o plumbing D-Bus do `display.resolution` — sem depender do login (roda no console com o desktop parado ou no inicio do boot, antes do X subir).

## ⚙️ Detalhes de Implementação
- **Checks:** (1) `FBIOGET_VSCREENINFO` le o tamanho atual; (2) modeset 640x480; (3) volta 1280x800; (4) clamp 2560x1440 -> 1920x1080 e volta; (5) 0x0 -> -EINVAL; (6) com o display reivindicado p/ si mesmo, modeset -> -EBUSY, libera e o modeset volta a funcionar; (7) com barramento, Set/Get/GetAll da chave de teste `displaytest.probe` + persistencia em arquivo.
- **Se o X estiver no ar:** a sonda no-op devolve -EBUSY e o displaytest mata o X uma vez (SIGKILL no pid de `/tmp/xserver.pid`; o wrapper `xdm-server` e o claimer e libera o display quando o X morre; o xdm respawna o servidor depois) e sonda de novo ate ~5 s. So se continuar reivindicado os checks de modeset dao SKIP. A linha digitada no console pelo harness e so `displaytest` — a linha composta `sleep 8; kill -9 ...` nao cabia na janela login->grab (o grab cai no meio da linha e a leitura do ash depois do grab bloqueia p/ sempre).
- **SKIP honesto:** com o X no ar e o kill sem efeito, os checks de modeset dao SKIP (trocar o modo por baixo do X e proibido de proposito); sem barramento os checks D-Bus dao SKIP. A chave de teste e `displaytest.probe` — nao toca em `display.resolution`.
- **Saida:** `DISPLAYTEST PASS n/n (SKIP m)` ou `FAIL ...` no stdout (serial) e em `/home/displaytest-result.txt` (fallback `/tmp/`), lido no host via debugfs. Exit 0/1.

## 🔗 Interligações
- **Conexão com Kernel:** ioctl `FB_SET_RESOLUTION` (0x460B) e `FB_CLAIM_DISPLAY`/`FB_RELEASE_DISPLAY` em `/dev/fb0`.
- **Conexão com Userland:** `settingsd` (Set/Get/GetAll) via `dbus-daemon`.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** o teste muda o modo de verdade e o restaura p/ 1280x800 no fim; rodar com o desktop no ar so valida o EBUSY e o D-Bus (o resto e SKIP). A validacao do `display.resolution` de ponta a ponta (xstart aplica + X sobe no modo) esta no harness, nao aqui.
- **Validado no QEMU 2026-12-08** (`tests/dbg-resolution.py`): ver o PROGRESS.md do item 39.
