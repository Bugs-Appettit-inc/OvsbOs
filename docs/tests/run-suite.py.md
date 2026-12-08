# run-suite.py - Runner único da suite de testes (Item 38)

**Caminho do Código:** `tests/run-suite.py` (host, Python 3, só stdlib)
**Linguagem:** Python 3 (`argparse`, `glob`, `subprocess`, `json`)
**Depende de:** `build/ovsbos-orra.iso` (ou `--build` p/ gerar com `make`), `qemu-system-x86_64`, Python 3 + PIL nos harnesses
**É dependência de:** nada em runtime — é a ferramenta do Dev p/ dar o veredito antes de fechar qualquer item ("testes são para o Dev")

## 📌 Responsabilidade
- Descobrir os harnesses sozinho (glob de `tests/dbg-*.py`, sem lista fixa de nomes) e rodar cada um em sequência, um QEMU por vez, com timeout por harness, log próprio por harness (`build/suite/<nome>.log`), resumo em `build/suite/results.json` + `summary.txt`, e exit code 0 só se todos os rodados passaram.
- Dar um veredito legível por máquina p/ cada harness: `PASS`, `FAIL` (com o detalhe) ou `TIMEOUT`. O runner é o veículo da regressão completa — é ele que se roda antes do veredito de que algo funciona.

## ⚙️ Detalhes de Implementação
- **Tiers no cabeçalho do harness** (primeiras 40 linhas, lidos pelo runner):
  - `# SUITE: core` — entra na rodada padrão (valida um item pronto, com veredito legível por máquina). Hoje: 26.
  - `# SUITE: extra` — descoberto, roda com `--tier extra` ou `--all` (variante, diagnóstico útil ou veredito visual no PNG). Hoje: 31.
  - `# SUITE: skip` — nunca entra em `--all`; só com `--only` (repro de bug antigo, trava conhecida, ou depende de rede externa / argv / ISO especial). Hoje: 19.
  - `# SUITE-OK: <regex>` — padrão de sucesso na saída, p/ harnesses que não imprimem FAIL sozinhos (ex.: `desktop iniciado: True`). Sem ele, o veredito é rc + busca por FAIL.
  - `# SUITE-ARGS: <args>` — argv padrão do harness (ex.: `dbg-linux9.py` precisa de comando + tag).
  - `# SUITE-NOTE: <texto>` — motivo do tier, mostrado por `--list`.
  - Sem marcador, o harness cai em `extra` (descoberto e listado, fora da rodada padrão) — um harness novo nunca some da suite por esquecimento, e nunca quebra o gate padrão sem querer.
- **Veredito** (nessa ordem): `TIMEOUT` (estourou `--timeout`, padrão 1800 s; o grupo de processos é morto com SIGKILL) → `FAIL` (rc != 0, ou alguma linha com a palavra `FAIL` — exceto `0 FAIL`/`0 FAILs`, que é contagem zerada — ou o `SUITE-OK` não apareceu) → `PASS` (rc 0, sem FAIL, com `SUITE-OK` quando declarado).
- **Pre-flight:** antes de rodar, o runner exige a ISO (ou `--build`) e verifica `qemu-system-x86_64` + `qemu-img` no PATH **e** `qemu-system-x86_64 --version` (só existir não basta: após um restart da VM as libs do qemu podem estar faltando e o binário morre no boot). Sem isso, aborta com mensagem clara em vez de registrar 26 FAILs falsos.
- **Uso:** `python3 tests/run-suite.py [--tier core|extra|all] [--only N ...] [--exclude N ...] [--list] [--build] [--timeout S] [--resume] [--log-dir DIR] [--fail-fast]`; `N` é o nome sem `dbg-` e sem `.py` (ex.: `--only init login`).
- **Resume:** `results.json` é reescrito a cada harness; `--resume` pula os `PASS` já registrados (mesma ideia do antigo `tests/run-regress-tcpext.sh`, que este runner substitui).
- **Portabilidade (`OVSB_ROOT`):** o runner exporta `OVSB_ROOT=<raiz da árvore>` e roda cada harness com `cwd=<raiz>`. Os 15 harnesses que tinham `os.chdir(.../ovsbk-orra)` hardcoded (a árvore principal) agora usam `OVSB_ROOT` com fallback p/ a raiz derivada de `__file__` — a suite roda em qualquer cópia da árvore, não só na principal. O resto dos harnesses já derivava os caminhos de `__file__`.
- **Segurança contra matar o QEMU alheio:** depois de cada harness, o runner só mata QEMU orfão cuja cmdline contenha o caminho absoluto da ISO **desta** cópia (`pgrep -f <iso>`); o QEMU de outras cópias/agentes não é tocado. Em timeout, mata só o grupo de processos do harness (`start_new_session=True` + `killpg`), que inclui o QEMU filho dele.
- **Sequencial por desenho:** os harnesses amarram as mesmas portas do host (18080–18082, 15353) e o QEMU sem KVM (TCG) já é lento com 1,5 CPU compartilhada — paralelo só travaria tudo e misturaria os logs.

## 🔗 Interligações
- **Harnesses:** todos os `tests/dbg-*.py` (descoberta por glob; o tier e o `SUITE-OK` vivem no cabeçalho de cada um, não no runner).
- **Build:** `--build` roda `make` (kernel + userland + ISO) antes da suite; sem ele, exige a ISO pronta.
- **Substitui:** `tests/run-regress-tcpext.sh` (lista fixa de 12 harnesses, sem veredito — o rc do harness era sempre 0). O script antigo foi mantido no repo por histórico.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** o veredito por `FAIL` na saída só funciona p/ harnesses que imprimem o veredito; os harnesses de veredito visual (ex.: `egl-fb`, `menu-programs` — o `egl-test OK` só aparece na janela do st, no PNG do fb) ficam em `extra` e o runner não tenta adivinhar o PNG. O `SUITE-OK` cobre os casos em que o sinal de sucesso já existe na saída (ex.: `desktop iniciado: True`).
- **Tempo:** a rodada `core` (26 harnesses, cada um com 1–4 boots sob TCG) leva horas; rode em background e use `--resume` se a VM reiniciar no meio. Cada harness tem timeout próprio (padrão 1800 s) p/ um hang não travar a rodada inteira. Medido 2026-12-08: a rodada core levou ~2 h 10 min (24 harnesses) + 10 min (2 restantes) — ~5 min por harness em média, com os waits de desktop expirando.
- **QMP.quit() tolerante (fix 2026-12-08, `b2c3783`):** quando o QEMU morre sozinho antes do `quit`, o `q.cmd({"execute": "quit"})` levantava `BrokenPipeError` e o harness morria com traceback (rc=1) em vez do FAIL limpo. `QMP.quit()` (em `dbg-init.py`, base de 10 harnesses, + `dbg-blk.py`, `dbg-usb.py`, `dbg-windows.py`) engole o erro de socket fechado; os demais harnesses têm o mesmo padrão latente (o `quit` aparece em ~60 arquivos) — só foram corrigidos os 4 com crash observado.
- **Atenção — harnesses sujam arquivos rastreados:** a rodada sobrescreve `prints/snd/snd-a.wav` (o boot do `snd`/`audio` grava o WAV do audiodev ali; com o QEMU morrendo cedo, o arquivo vira um header de 44 bytes). Restaurado com `git checkout` após a rodada; no futuro, apontar as saídas de WAV p/ `build/` em vez de `prints/`.
- **Item 22 pausado:** `dbg-pkg.py` (core) testa só o fluxo local `.oep` (pacote `ola`, repo HTTP no host) — não toca no caminho do pacote real (`tar`/`dpkg-deb`/toybox), que segue travado. `dbg-pkg-proxy.py` e `dbg-pkg-fwdsanity.py` estão em `skip`.
