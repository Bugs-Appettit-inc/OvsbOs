# caps.rs - Capabilities POSIX (Fase 8 item 34)

**Caminho do Código:** `src/kernel/caps.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [process.rs](process.rs.md) (PCB: os 4 conjuntos + keep_caps)
**É dependência de:** [syscall.rs](syscall.rs.md) (execve_load aplica a transformação), [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md) (capget/capset, prctl, enforcement)

## 📌 Responsabilidade
- Conjuntos de capabilities por processo (41 bits, `CAP_LAST_CAP=40`): efetivo, permitido, herdável e limitante (bounding). O root nasce com tudo (`CAP_FULL = 0x1ffffffffff`); o login/setuid p/ não-root limpa permitido+efetivo (salvo keepcaps).
- `capable(cap)`: o teste de privilégio — o efetivo do processo atual tem o bit. Substitui o `euid == 0` nos pontos que o Linux protege por capability.

## ⚙️ Detalhes de Implementação
- **Constantes:** `CAP_CHOWN 0`, `CAP_DAC_OVERRIDE 1`, `CAP_DAC_READ_SEARCH 2`, `CAP_KILL 5`, `CAP_SETGID 6`, `CAP_SETUID 7`, `CAP_SETPCAP 8`, `CAP_NET_BIND_SERVICE 10`, `CAP_NET_RAW 13`, `CAP_SYS_CHROOT 18`, `CAP_SYS_PTRACE 19`, `CAP_SYS_ADMIN 21`, `CAP_SYS_BOOT 22`, `CAP_SYS_TIME 25`, `CAP_MKNOD 27`, `CAP_SETFCAP 31`.
- **`apply_execve(pcb)`** (chamado em `execve_load`, após o bloco setuid/setgid): sem capabilities de arquivo (não há xattr `security.capability`): com ruid==0 ou euid==0 (root ou binário setuid-root) o conjunto de arquivo é tratado como cheio (permitido' inclui tudo, efetivo' = permitido'); senão, permitido' = (herdável & limitante) e efetivo' = 0. Com `no_new_privs`: permitido' = permitido & limitante, efetivo' = 0. Herdável e limitante não mudam no execve.
- **`apply_setuid(pcb, old_euid)`** (chamado nos arms do setuid e do setresuid — o setresuid NÃO chamava até o RERUN4 do item 23: o filho do multitest virava uid 1000 com o `CAP_DAC_OVERRIDE` ainda no efetivo e o `perm_ok` deixava tudo passar): se algum dos ruid/euid/suid era 0 e depois da mudança os três são != 0, o permitido é limpo (salvo `keep_caps`) e o efetivo é sempre limpo — a regra do capabilities(7).
- **Enforcement (em `syscalls.rs`):** kill (62) exige `CAP_KILL` (além do euid==0 / uid do alvo); mount (165)/umount2 (166) exigem `CAP_SYS_ADMIN`; reboot (169) exige `CAP_SYS_BOOT`; sethostname (170)/setdomainname (171) exigem `CAP_SYS_ADMIN`; settimeofday (164) exige `CAP_SYS_TIME` (com ela, aceita e ignora — sem RTC); setuid/setgid (105/106) aceitam euid 0 OU `CAP_SETUID`/`CAP_SETGID`; `perm_ok` (em `process.rs`) usa `CAP_DAC_OVERRIDE` (e `CAP_DAC_READ_SEARCH` só p/ leitura) em vez do `euid == 0`.
- **capget (125)/capset (126)** (em `syscalls.rs`, `do_capget`/`do_capset`): versão 3 (`0x20080522`), `__user_cap_data_struct[2]` (lo/hi de cada conjunto). capset: efetivo' ⊆ permitido'; sem `CAP_SETPCAP` no efetivo do chamador, permitido' ⊆ permitido e herdável' ⊆ herdável | permitido; e permitido' ⊆ limitante (o teto — sem ele o DROP do bounding não seguraria nada). Outro processo: exige `CAP_SETPCAP` (capset) ou euid 0 / mesmo euid (capget).
- **prctl:** `PR_GET_KEEPCAPS 7` / `PR_SET_KEEPCAPS 8`, `PR_CAPBSET_READ 23` / `PR_CAPBSET_DROP 24` (só desce, nunca sobe; qualquer processo pode largar do próprio limitante). `PR_CAP_AMBIENT 47/48`: ENOSYS.
- **`/proc/<pid>/status`:** `CapInh`/`CapPrm`/`CapEff`/`CapBnd` em `%016x`, `CapAmb` zerado, `NoNewPrivs` e `Seccomp` (ver `procfs.rs`).

## 💡 Notas e Débitos Técnicos
- **Sem capabilities de arquivo:** não há xattr no initramfs/ext2; o privilégio de um binário vem do bit setuid (root), como acima. `CAP_SETFCAP` não tem o que mudar.
- **Sem ambient:** `PR_CAP_AMBIENT` retorna ENOSYS (o conjunto ambiente do Linux não existe aqui).
- O `euid == 0` restante em `do_kill`/`perm_ok` é redundância defensiva: o root tem o efetivo cheio, então `capable()` já o cobre; um root que largou a capability via capset perde o privilégio (o comportamento do Linux).
