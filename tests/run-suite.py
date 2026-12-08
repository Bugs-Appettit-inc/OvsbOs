#!/usr/bin/env python3
"""run-suite.py — runner unico da suite de testes do OvsbOS-ORRA (item 38).

Descobre os harnesses automaticamente (todos os tests/dbg-*.py) e roda
cada um em sequencia, um QEMU por vez, com timeout e veredito por
harness. Nada aqui tem lista fixa de nomes: o que decide se um harness
entra na rodada padrao e o marcador no cabecalho do proprio arquivo:

    # SUITE: core    — entra na rodada padrao (valida um item pronto,
    #                  com veredito legivel por maquina)
    # SUITE: extra   — descoberto, roda com --tier extra ou --all
    #                  (variante, diagnostico util ou veredito visual)
    # SUITE: skip    — nunca entra em --all; so com --only (repro de
    #                  bug antigo, trava conhecida, ou depende de rede
    #                  / argv / ISO especial)
    # SUITE-OK: <regex> — padrao de sucesso na saida (quando o harness
    #                  nao imprime FAIL sozinho, ex.: "desktop iniciado:
    #                  True"). Sem ele, o veredito e rc + busca por FAIL.
    # SUITE-ARGS: <args> — argv padrao do harness (ex.: dbg-linux9.py
    #                  precisa de comando + tag).
    # SUITE-NOTE: <texto> — motivo do tier, lido pelo --list.

Veredito por harness (nessa ordem):
  TIMEOUT  — estourou --timeout (o grupo de processos e morto)
  FAIL     — rc != 0, ou alguma linha com a palavra FAIL (exceto
             "0 FAIL"/"0 FAILs", que e contagem zerada), ou o padrao
             SUITE-OK nao apareceu na saida
  PASS     — rc 0, sem FAIL e com SUITE-OK (quando declarado)

Uso:
  python3 tests/run-suite.py [--tier core|extra|all] [--only N ...]
      [--exclude N ...] [--list] [--build] [--timeout S] [--resume]
      [--log-dir DIR] [--fail-fast]
  N e o nome do harness sem "dbg-" e sem ".py" (ex.: --only init login).

Saida: um log por harness em build/suite/<nome>.log, o resumo em
build/suite/results.json (atualizado a cada harness — --resume pula
os PASS ja registrados) e o sumario impresso no stdout. Exit 0 so
se todos os harnesses rodados passaram.

Sequencial por desenho: os harnesses amarram as mesmas portas do
host (18080-18082, 15353) e o QEMU sem KVM (TCG) ja e lento com
1,5 CPU — rodar em paralelo so travaria tudo e misturaria os logs.
"""
import argparse
import glob
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
TESTS_DIR = HERE
ISO = os.path.join(ROOT, "build", "ovsbos-orra.iso")
DEFAULT_LOG_DIR = os.path.join(ROOT, "build", "suite")
DEFAULT_TIMEOUT = 1800  # s por harness (dbg-init faz 4 boots sob TCG)

# Linhas com a palavra FAIL que NAO sao falha: contagem zerada
# ("0 FAILs no log", "PKGTEST PASS 8/8, 0 FAIL").
FAIL_RE = re.compile(r"\bFAIL\b")
FAIL_OK_RE = re.compile(r"\b0 FAILs?\b")


def parse_header(path):
    """Le os marcadores # SUITE:* das primeiras 40 linhas do harness."""
    meta = {"tier": "extra", "ok": None, "args": [], "note": ""}
    with open(path, encoding="utf-8", errors="replace") as f:
        for i, line in enumerate(f):
            if i > 40:
                break
            line = line.strip()
            m = re.match(r"#\s*SUITE:\s*(\w+)", line)
            if m:
                meta["tier"] = m.group(1)
            m = re.match(r"#\s*SUITE-OK:\s*(.+)", line)
            if m:
                meta["ok"] = m.group(1).strip()
            m = re.match(r"#\s*SUITE-ARGS:\s*(.+)", line)
            if m:
                import shlex
                meta["args"] = shlex.split(m.group(1).strip())
            m = re.match(r"#\s*SUITE-NOTE:\s*(.+)", line)
            if m:
                meta["note"] = m.group(1).strip()
    return meta


def discover():
    """Todos os tests/dbg-*.py, com metadados do cabecalho."""
    out = {}
    for path in sorted(glob.glob(os.path.join(TESTS_DIR, "dbg-*.py"))):
        name = os.path.basename(path)[4:-3]  # dbg-init.py -> init
        out[name] = {"path": path, **parse_header(path)}
    return out


def fail_lines(output):
    """Linhas de falha: contem FAIL, exceto contagem zerada."""
    bad = []
    for line in output.splitlines():
        if FAIL_RE.search(line) and not FAIL_OK_RE.search(line):
            bad.append(line.strip())
    return bad


def verdict(output, rc, ok_pattern):
    """(veredito, detalhe) a partir da saida capturada e do rc."""
    if rc != 0:
        return "FAIL", "rc=%d" % rc
    bad = fail_lines(output)
    if bad:
        return "FAIL", bad[0][:160]
    if ok_pattern:
        if not re.search(ok_pattern, output):
            return "FAIL", "SUITE-OK nao apareceu: %s" % ok_pattern
    return "PASS", ""


def kill_leftover_qemu():
    """Mata QEMU orfao DESTA copia (cmdline com o caminho da nossa ISO).

    O match e pelo caminho absoluto da ISO desta arvore, entao o QEMU
    de outras copias/agentes nao e tocado.
    """
    try:
        r = subprocess.run(["pgrep", "-f", ISO], capture_output=True,
                           text=True)
    except FileNotFoundError:
        return
    for pid in r.stdout.split():
        try:
            os.kill(int(pid), signal.SIGKILL)
        except (ProcessLookupError, ValueError):
            pass


def run_one(name, meta, log_dir, timeout):
    """Roda um harness; devolve o dict de resultado e escreve o log."""
    log_path = os.path.join(log_dir, name + ".log")
    env = dict(os.environ)
    env["OVSB_ROOT"] = ROOT
    # rustup nao esta no PATH padrao; o `make --build` precisa dele.
    cargo_bin = os.path.expanduser("~/.cargo/bin")
    if os.path.isdir(cargo_bin) and cargo_bin not in env.get("PATH", ""):
        env["PATH"] = cargo_bin + ":" + env.get("PATH", "")
    cmd = [sys.executable, meta["path"]] + meta["args"]
    t0 = time.time()
    timed_out = False
    rc = None
    out = ""
    with open(log_path, "w", encoding="utf-8") as lf:
        lf.write("=== run-suite: %s ===\n" % name)
        lf.write("cmd: %s\n" % " ".join(cmd))
        lf.write("cwd: %s  OVSB_ROOT=%s\n" % (ROOT, ROOT))
        lf.flush()
        try:
            p = subprocess.Popen(cmd, cwd=ROOT, env=env,
                                 stdout=lf, stderr=subprocess.STDOUT,
                                 start_new_session=True)
            try:
                rc = p.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                timed_out = True
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                rc = p.wait()
        except OSError as e:
            rc = -1
            lf.write("run-suite: nao consegui rodar o harness: %s\n" % e)
    kill_leftover_qemu()
    with open(log_path, encoding="utf-8", errors="replace") as lf:
        out = lf.read()
    if timed_out:
        v, detail = "FAIL", "TIMEOUT apos %ds" % timeout
    else:
        v, detail = verdict(out, rc, meta["ok"])
    n_pass = len(re.findall(r"\bPASS\b", out))
    n_fail = len(fail_lines(out))
    return {"name": name, "tier": meta["tier"], "verdict": v,
            "detail": detail, "rc": rc,
            "seconds": round(time.time() - t0, 1),
            "log": os.path.relpath(log_path, ROOT),
            "pass_lines": n_pass, "fail_lines": n_fail}


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--tier", default="core", choices=["core", "extra", "all"],
                    help="tier a rodar (padrao: core)")
    ap.add_argument("--only", nargs="+", default=[],
                    help="so estes harnesses (nome sem dbg-/.py)")
    ap.add_argument("--exclude", nargs="+", default=[],
                    help="pula estes harnesses")
    ap.add_argument("--list", action="store_true",
                    help="lista os harnesses descobertos e sai")
    ap.add_argument("--build", action="store_true",
                    help="roda `make` antes (reconstrói kernel+ISO se preciso)")
    ap.add_argument("--timeout", type=int, default=DEFAULT_TIMEOUT,
                    help="timeout por harness em segundos (padrao: %d)" % DEFAULT_TIMEOUT)
    ap.add_argument("--resume", action="store_true",
                    help="pula os PASS ja registrados em results.json")
    ap.add_argument("--log-dir", default=DEFAULT_LOG_DIR,
                    help="onde vao os logs (padrao: build/suite)")
    ap.add_argument("--fail-fast", action="store_true",
                    help="para no primeiro FAIL")
    a = ap.parse_args()

    all_h = discover()
    if a.list:
        print("%-18s %-6s %s" % ("harness", "tier", "nota / SUITE-OK"))
        for name, m in sorted(all_h.items()):
            extra = []
            if m["ok"]:
                extra.append("OK: %s" % m["ok"])
            if m["args"]:
                extra.append("args: %s" % " ".join(m["args"]))
            if m["note"]:
                extra.append(m["note"])
            print("%-18s %-6s %s" % (name, m["tier"], "; ".join(extra)))
        print("\n%d harnesses descobertos: %d core, %d extra, %d skip"
              % (len(all_h),
                 sum(1 for m in all_h.values() if m["tier"] == "core"),
                 sum(1 for m in all_h.values() if m["tier"] == "extra"),
                 sum(1 for m in all_h.values() if m["tier"] == "skip")))
        return 0

    # --- pre-flight ---
    for tool in ("qemu-system-x86_64", "qemu-img"):
        if shutil.which(tool) is None:
            print("run-suite: sem %s no PATH (a VM reiniciou? reinstale: "
                  "dpkg -i /var/cache/apt/archives/*.deb)" % tool,
                  file=sys.stderr)
            return 2
    # so existir nao basta: apos um restart da VM as libs do qemu
    # podem estar faltando (libndctl.so.6) e o binario morre no boot.
    r = subprocess.run(["qemu-system-x86_64", "--version"],
                       capture_output=True)
    if r.returncode != 0:
        print("run-suite: qemu-system-x86_64 --version falhou (libs "
              "faltando? reinstale: dpkg -i "
              "/var/cache/apt/archives/*.deb)", file=sys.stderr)
        return 2
    if not os.path.exists(ISO):
        if a.build:
            pass  # o make abaixo cria a ISO
        else:
            print("run-suite: sem ISO em %s (rode com --build ou `make`)"
                  % ISO, file=sys.stderr)
            return 2
    if a.build:
        print("run-suite: make ...", flush=True)
        env = dict(os.environ)
        cargo_bin = os.path.expanduser("~/.cargo/bin")
        if os.path.isdir(cargo_bin):
            env["PATH"] = cargo_bin + ":" + env.get("PATH", "")
        r = subprocess.run(["make", "-s"], cwd=ROOT, env=env)
        if r.returncode != 0:
            print("run-suite: make falhou (rc=%d)" % r.returncode,
                  file=sys.stderr)
            return 2
        print("run-suite: ISO pronta: %s" % ISO, flush=True)

    # --- selecao ---
    if a.only:
        unknown = [n for n in a.only if n not in all_h]
        if unknown:
            print("run-suite: harness desconhecido: %s" % ", ".join(unknown),
                  file=sys.stderr)
            return 2
        selected = [n for n in a.only if n in all_h]
    elif a.tier == "all":
        selected = [n for n, m in sorted(all_h.items())
                    if m["tier"] in ("core", "extra")]
    else:
        selected = [n for n, m in sorted(all_h.items())
                    if m["tier"] == a.tier]
    selected = [n for n in selected if n not in a.exclude]
    if not selected:
        print("run-suite: nenhum harness selecionado", file=sys.stderr)
        return 2

    os.makedirs(a.log_dir, exist_ok=True)
    results_path = os.path.join(a.log_dir, "results.json")
    results = {}
    if a.resume and os.path.exists(results_path):
        try:
            with open(results_path) as f:
                results = json.load(f)
        except (OSError, ValueError):
            results = {}

    print("run-suite: %d harness(es) [%s] — logs em %s"
          % (len(selected), ", ".join(selected),
             os.path.relpath(a.log_dir, ROOT)), flush=True)
    t_start = time.time()
    for i, name in enumerate(selected, 1):
        if a.resume and results.get(name, {}).get("verdict") == "PASS":
            print("[%d/%d] %-16s SKIP (PASS ja registrado)"
                  % (i, len(selected), name), flush=True)
            continue
        print("[%d/%d] %-16s ..." % (i, len(selected), name), flush=True)
        res = run_one(name, all_h[name], a.log_dir, a.timeout)
        results[name] = res
        with open(results_path, "w") as f:
            json.dump(results, f, indent=1, sort_keys=True)
        print("[%d/%d] %-16s %-4s %5.1fs %s"
              % (i, len(selected), name, res["verdict"], res["seconds"],
                 res["detail"]), flush=True)
        if res["verdict"] != "PASS" and a.fail_fast:
            print("run-suite: --fail-fast, parando", flush=True)
            break

    # --- sumario ---
    ran = [results[n] for n in selected if n in results]
    npass = sum(1 for r in ran if r["verdict"] == "PASS")
    nfail = [r for r in ran if r["verdict"] != "PASS"]
    print("\n=== run-suite: %d/%d PASS em %.1f min ==="
          % (npass, len(ran), (time.time() - t_start) / 60.0))
    for r in nfail:
        print("  FAIL %-16s %s  (log: %s)" % (r["name"], r["detail"], r["log"]))
    skipped = [n for n in selected if n not in results]
    if skipped:
        print("  nao rodados: %s" % ", ".join(skipped))
    summary_path = os.path.join(a.log_dir, "summary.txt")
    with open(summary_path, "w") as f:
        f.write("run-suite %s tier=%s only=%s\n"
                % (time.strftime("%Y-%m-%d %H:%M"), a.tier, a.only or "-"))
        f.write("PASS %d/%d em %.1f min\n"
                % (npass, len(ran), (time.time() - t_start) / 60.0))
        for r in ran:
            f.write("%-4s %-16s %5.1fs %s\n"
                    % (r["verdict"], r["name"], r["seconds"], r["detail"]))
    print("logs: %s  resumo: %s"
          % (os.path.relpath(a.log_dir, ROOT),
             os.path.relpath(summary_path, ROOT)))
    return 0 if (ran and npass == len(ran)) else 1


if __name__ == "__main__":
    sys.exit(main())
