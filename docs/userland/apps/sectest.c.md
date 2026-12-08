# sectest.c - Teste de seguranca (Fase 8 item 34)

**Caminho do Código:** `userland/apps/sectest.c`
**Linguagem:** C (musl estático, sem X)
**Base:** `0x36A00000` (livre: who `0x36800000`)
**Depende de:** syscalls Linux cruas (`syscall()` — capget/capset, unshare, seccomp, sethostname), `prctl`, `clone`
**É dependência de:** `tests/dbg-sec.py` (harness)

## 📌 Responsabilidade
- Teste headless do item 34: capabilities, namespaces UTS (unshare/clone) e de montagem (/home por namespace), seccomp strict e filter (cBPF, ERRNO/KILL, sobrevivência ao execve). Roda como root no st; cada check destrutivo roda num filho (fork) p/ não sujar o processo principal.
- Escreve o resultado em `/tmp/sectest-result.txt` e `/home/sectest-result.txt` (o segundo só se o /home estiver montado — o harness lê pelo debugfs). Saída: `SECTEST PASS n/n` ou `SECTEST FAIL: <lista>`; cada check imprime `SECTEST <nome>: PASS|FAIL|SKIP <detalhe>`.

## ⚙️ Detalhes de Implementação
- **Checks (16):** `capget-root` (efetivo=permitido=FULL, herdável 0); `proc-caps` (`/proc/self/status` com `CapEff`/`CapBnd` FULL, `Seccomp 0`, `NoNewPrivs 0`); `capset-readmit` (larga `CAP_SYS_ADMIN` do efetivo+permitido → sethostname EPERM; readmite com `CAP_SETPCAP` → ok); `capbset-drop` (DROP do bounding bloqueia readmitir); `uts-unshare` (filho `jaula`/`jaula.lan`, pai continua `ovsbos`); `uts-clone` (`clone(CLONE_NEWUTS)`); `mount-ns` (filho desmonta/remonta o /home no namespace dele; o pai continua vendo o probe `/home/.sectest-mount-probe`); `kill-cap` (uid 1000 + só `CAP_KILL` no permitido com keepcaps sinaliza o init com `kill(1, 0)`; sem o efetivo, EPERM; settimeofday EPERM); `nnp-suid` (exec do `/bin/sectest-suid` sem NNP → euid 0 + CapEff FULL; com NNP → euid 1000 + 0); `seccomp-strict` (write ok, getpid mata com SIGKILL — a saída é pela syscall 60 crua, porque o exit_group não é permitido no strict); `seccomp-filter-errno` (getpid EPERM, openat EACCES, resto ok); `seccomp-filter-kill` (getpid mata com SIGKILL); `seccomp-exec` (o filtro sobrevive ao execve — o modo `--check-getpid-blocked` confirma); `seccomp-nnp` (instalar filtro sem NNP e sem `CAP_SYS_ADMIN` → EACCES; com NNP → ok); `nopriv` (uid 1000: sethostname/unshare EPERM); `negacoes` (unshare `CLONE_NEWPID` → EINVAL, setns → ENOSYS, capget v1 → EINVAL, settimeofday como root → 0).
- **Modos auxiliares** (p/ os filhos que fazem execve): `--check-euid <arquivo>` (escreve euid + CapEff/CapPrm) e `--check-getpid-blocked <arquivo>` (escreve `blocked` se o getpid voltar EPERM).
- **Filtros cBPF** (definidos no arquivo, sem depender de `linux/filter.h`): `filter_errno` (bloqueia getpid/openat), `filter_kill` (mata no getpid), `filter_allow` (permite tudo).
- **`/bin/sectest-suid`:** o mesmo binário com modo 04755 (ver `initramfs_file_mode` em `syscalls.rs`) — p/ o teste no_new_privs x setuid. Sem ele, o exec não subiria o euid p/ 0.

## 💡 Notas e Débitos Técnicos
- O check `mount-ns` é SKIP se o /home não estiver montado (o harness monta no boot via init; rode com /home).
- O filho do `uts-unshare` nunca muda o hostname do namespace compartilhado: o primeiro sethostname após o drop dá EPERM (sem mudança) e o segundo restaura `ovsbos` (o valor que já estava lá).
