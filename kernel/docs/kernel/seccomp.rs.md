# seccomp.rs - Seccomp strict + filter (Fase 8 item 34)

**Caminho do Código:** `src/kernel/seccomp.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [process.rs](process.rs.md) (PCB: `seccomp_mode` + `seccomp_filter`), [syscall.rs](syscall.rs.md) (`die_by_signal` p/ o KILL), [caps.rs](caps.rs.md) (`CAP_SYS_ADMIN` p/ instalar filtro)
**É dependência de:** [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md) (seccomp(2), prctl, o gancho em `linux_syscall_dispatch`)

## 📌 Responsabilidade
- Seccomp compatível com o Linux: modo strict (só read/write/_exit/rt_sigreturn) e modo filter (programa cBPF clássico sobre `struct seccomp_data`). Herdado no fork, mantido no execve. Instalar um filtro exige `no_new_privs` ou `CAP_SYS_ADMIN`.

## ⚙️ Detalhes de Implementação
- **PCB:** `seccomp_mode: u32` (0=desligado, 1=strict, 2=filter) + `seccomp_filter: Option<Arc<SeccompFilter>>` (o Arc é compartilhado no fork; o `do_exit` solta a ref). `PR_GET_SECCOMP` (21) lê o modo; `PR_SET_SECCOMP` (22) instala (1=strict, 2=filter com o `sock_fprog` em arg3); seccomp(2) 317: operação 0=strict, 1=filter (flags em a2, `sock_fprog*` em a3).
- **Gancho:** no início de `linux_syscall_dispatch` (após o `tick_hook`), antes do match: `check_current(nr, args)` decide Allow / Errno / Kill / Trap. KILL morre com SIGKILL via `die_by_signal(9)` (o waitpid vê WIFSIGNALED); TRAP entrega SIGSYS (31) ao próprio processo e a syscall devolve -ENOSYS; ERRNO devolve -errno. Modo 0 passa direto (um branch por syscall).
- **Strict:** permite read (0), write (1), rt_sigreturn (15) e _exit (60). exit_group (231) NÃO entra — a regra do Linux; o `_exit()` do musl usa exit_group, então um programa em strict tem que sair com a syscall 60 crua (ver `sectest`).
- **Interpretador cBPF** (`run_filter`): `LD_W_ABS` (nr em off 0, arch `0xC000003E` em off 4, args[i] low/high em off 16+8i/20+8i; offsets fora do `seccomp_data` devolvem 0), `LD_IMM`, `LDX_IMM`, `LDX_LEN`, ALU K/X (ADD/SUB/MUL/DIV — div por zero devolve 0 — /OR/AND/LSH/RSH/NEG/XOR), `JMP JA`, `JEQ`/`JGT`/`JGE`/`JSET` K e X, `TAX`/`TXA`, `RET_K`/`RET_A`. Teto de 100.000 passos contra loop infinito no filtro.
- **Ações** (`decode_action`): ALLOW `0x7fff0000`, KILL_PROCESS `0x80000000` / KILL_THREAD `0x00000000` (ambos matam — um thread só), TRAP `0x00030000`, ERRNO `0x00050000` (data 0 vira EPERM), LOG `0x7ffc0000` (permite + log no serial), TRACE / USER_NOTIF (sem tracer/listener: -ENOSYS).
- **Validação na instalação:** 1..=4096 instruções, última RET, saltos dentro do programa, opcodes conhecidos; senão EINVAL. Flags: TSYNC e LOG aceitas (no-op); SPEC_ALLOW e NEW_LISTENER devolvem EINVAL.
- **Filtro e seccomp(2)/prctl:** o filtro antigo vale p/ a syscall que instala o novo (como o Linux); um filtro que bloqueie o prctl (157) barra o `PR_SET_SECCOMP` seguinte.

## 💡 Notas e Débitos Técnicos
- **Offset 8 (`instruction_pointer`) não suportado:** o `LD_W_ABS` com off 8 devolve 0. Filtros que inspecionam o RIP não funcionam (limitação documentada).
- **ABI nativa (`int 0x80`) não filtrada:** o gancho vive no dispatch Linux; programas da ABI nativa (shell ORRA e cia.) não passam por ele. O musl e o BusyBox usam a ABI Linux.
- **`BPF_ST`/`STX` (memória do filtro) não suportados:** a validação rejeita (seccomp não usa memória scratch).
