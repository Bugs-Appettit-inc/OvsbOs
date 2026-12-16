# process.rs - Process Manager (Fase 3)

**Caminho do Código:** `src/kernel/process.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [memory.rs](memory.rs.md) (alocador global — PCBs via `alloc_zeroed`), [context_switch.asm](context_switch.asm.md) (`context_switch`, `enter_userland_asm`)
**É dependência de:** [main.rs](main.rs.md) (threads init/child, `enter_userland`), [syscall.rs](syscall.rs.md) (FDs, `scheduler` em read/yield/exit)

## 📌 Responsabilidade
- Estado de processo, PCB e escalonador round-robin cooperativo com context switch real.
- Tabela de file descriptors por processo (compartilhada com as syscalls).
- Criação de processos de kernel e de userland (Ring 3, com frame de `iretq`).
- Entrada no Ring 3 via `iretq`.

## ⚙️ Detalhes de Implementação
- **`ProcState`**: `Running`/`Ready`/`Zombie` (mesmo que o Redondo).
- **FDs**: consts `FD_STDIN 0`, `FD_STDOUT 1`, `FD_STDERR 2`, `FD_FIRST 3`, `FD_TABLE_SIZE 64`; kinds `NONE 0`, `FB0 1`, `INPUT_EVENT0 2`, `INPUT_EVENT1 3`, `SOCKET 4`, `MEMPOOL 5`, `FD_FILE=6`, `FD_EPOLL=7`, `FD_NULL=8`, `FD_DIR=9`; `FdEntry` com campo `off: u32` (offset p/ `lseek`/`getdents64`).
- **`Regs`** (`repr(C)`, 24×8 = 192 bytes): rax, rbx, rcx, rdx, rdi, rsi, rbp, rsp, r8–r15, rip, rflags, cs, ss, ds, es, fs, gs — mesma ordem do Redondo (casa com `context_switch.asm`).
- **`PCB`**: pid, ppid, state, is_user, regs, heap, fds (`*mut FdTable` — tabela de FDs com refcount, ver "WebKitGTK — CLONE_FILES" abaixo), next/parent/children, name[64], exit_code, stack[4096]. Alocado com `alloc_zeroed` (não `Box::new` — o PCB tem ~4,8 KB e o `init` por campo evita um frame de stack gigante). Fase 5: ganhou `entry`, `entered`, `user_stack_base`, `user_stack_size`, `kernel_stack_top`, `brk_base`, `brk_end`, `fs_base` (TLS, `arch_prctl` SET_FS), `cwd: [u8; 64]`, `cwd_len`.
- **`create_process()`**: PID sequencial, `regs.rsp` = topo da stack do PCB 16-alinhado, `rflags` = 0x002, insere na cabeça da lista.
- **`create_user_process(entry, name)`**: monta o frame de `iretq` em `top-40`: `[entry, CS 0x1B, RFLAGS 0x002 (IF=0), user_rsp = frame+40, SS 0x23]`.
- **`scheduler()`**: primeiro `RUNNING` com pid != atual; sem outro, retorna (idle). Atualiza `CURRENT_PID` e chama `context_switch(&cur.regs, &next.regs)`. Semântica push+ret (ver context_switch.asm.md): quando o processo volta, `scheduler()` retorna normalmente, sem vazar pilha. Fase 5: atualiza TSS rsp0 + `star::set_linux_stack` + `star::set_fs_base` e usa `switch_to_user_first` na primeira entrada de processo user.
- **`enter_userland(pcb)`**: `enter_userland_asm(&regs)` — `iretq`, nunca retorna. Fase 5: `enter_userland_regs` (asm) restaura todos os registradores do PCB e faz `iretq`; `switch_to_user_first` salva o processo atual e entra no próximo processo user via `iretq` (nunca `ret` para código user). O antigo `enter_userland_asm` foi removido.
- **`fork_current(frame, ret_ctx)`** (Fase 5): clona o PCB; filho recebe cópia da stack do usuário (arena nova 64 KB), frame de iretq próprio apontando para o retorno da syscall, rax=0; pai recebe o pid do filho. **`reap_child()` / `has_child()`**: reap de filho zombie (waitpid). **`fd_dup`, `fd_dup2`, `fd_dup_min`**: dup/dup2/dup_min. **`alloc_user_stack()` / `alloc_kernel_stack()`**: arenas 0x04000000 (64 KB/processo) e 0x07000000 (8 KB/processo).
- **Concorrência**: `static mut` sem lock — single-core, cooperativo, sem IRQs até a Fase 4. Com preempção, vira `spin::Mutex`.

## 🔗 Interligações
- **Conexão com Kernel:** `syscall.rs` usa `fd_*`, `scheduler()`, `find_pid()`; `main.rs` cria init (PID 1), child (PID 2) e o processo de teste.
- **Conexão com Userland:** todo processo Ring 3 nasce aqui; `exit` marca ZOMBIE e o scheduler o ignora depois.

## 💡 Notas e Débitos Técnicos
- `remove_process` não devolve o PCB ao heap (vazamento conhecido — o Redondo também não liberava). Liberação de PCBs ZOMBIE é débito da Fase 4.
- `heap`/`heap_size` do PCB existem mas não são usados (o heap do processo é o global por ora).
- `Ready` nunca é usado: processos nascem `Running` (o Redondo fazia o mesmo).

## Fase 4 — IF habilitado
- `create_process` e `create_user_process` passam a usar RFLAGS 0x202 (IF=1): as IRQs do PIC chegam em Ring 3 e nas threads do kernel. Na Fase 3 era 0x002 (IF=0) porque os vetores 32+ estavam zerados.

## Fase 5 — fork/execve, stacks por processo, TLS, cwd
- Ver "Detalhes de Implementação" acima (`fork_current`, `alloc_user_stack`/`alloc_kernel_stack`, `fs_base`, `cwd`, `fd_dup`/`fd_dup2`).
- **Bug real corrigido (2026-12-03): `switch_to_user_first` como `->!` punha `int3` após o call** — o ponto de retomada do processo caía no `int3` (`EXC vec=3` #BP). Agora é função normal com `return;` após o call no scheduler.
- Validado no QEMU 2026-12-03 23:12: `fork` (shell `ovsb` e `sh` do BusyBox), `execve` (shell, hello, linux-hello, BusyBox), `waitpid` (exit codes 0/42 encontrados).
## Item 23 — permissões e kill por uid
- **`FD_APPEND: u8 = 4`** (bit 2 de `FdEntry.spare`, só para `FD_EXT2`/`FD_TMP`; `FD_PROC`/`FD_SYSDYN` usam os bits 2..7 como id). `fd_dup` copia o `spare`, então o bit sobrevive ao `dup`. Exceção (WebKitGTK, 2026-12-11): o `FD_CLOEXEC` (bit 1) é LIMPO pelo `dup`/`dup2`/`F_DUPFD` e só é ligado pelo `F_DUPFD_CLOEXEC` (`fd_dup_min(fd, min, cloexec)`), como no Linux.
- **`perm_ok(mode, uid, gid, want)`:** o check POSIX de permissão — euid 0 sempre passa; senão bits do dono (`mode >> 6`) se euid == uid, do grupo (`mode >> 3`) se egid == gid, senão dos outros; `want`: R=4, W=2, X=1. **Sem grupos suplementares no PCB** (só o egid conta para o grupo).
- **`ruid_suid_of_pid(pid)`:** devolve (ruid, suid) para o `do_kill`.
- **`do_kill` (`syscall.rs`):** permissão do kill(2) do Linux — euid 0 (CAP_KILL) ou euid igual ao ruid ou suid do alvo; sem permissão → -EPERM (inclusive para sig=0); em grupo os alvos sem permissão são pulados; se havia alvo vivo e nenhum recebeu → EPERM, se não havia alvo → ESRCH.


## Fase 8 item 34 — Segurança (capabilities, seccomp, namespaces)
- **PCB:** `cap_effective`/`cap_permitted`/`cap_inheritable`/`cap_bounding` (u64, 41 bits), `keep_caps`, `seccomp_mode` (0/1/2) + `seccomp_filter: Option<Arc<SeccompFilter>>`, `uts_ns`/`mount_ns` (índices em `namespaces.rs`). `create_process` nasce root com tudo (herdável 0); o fork copia tudo (caps, keepcaps, seccomp com `Arc::clone`, namespaces com +1 ref).
- **`perm_ok`:** o bypass de root virou `CAP_DAC_OVERRIDE` (e `CAP_DAC_READ_SEARCH` só p/ leitura) — um root que largou a capability não passa mais (ver [caps.rs](caps.rs.md)).

## WebKitGTK — CLONE_FILES + corrida do execve (2026-12-10/11)
- **`FdTable` (tabela de FDs com refcount, no heap do kernel):** antes a tabela era um array inline no PCB e o `fork_current` a COPIAVA p/ cada thread ("CLONE_FILES aproximado") — um fd aberto por uma thread depois do clone era invisível p/ as outras, e o Surf travava no `RunLoop::create` (o GLib cria o eventfd de wakeup do GMainContext na thread do RunLoop e a main acorda o poll dela escrevendo nesse fd pelo número; com a cópia a main escrevia num fd que não era o eventfd — EBADF silencioso — e o poll nunca retornava). Agora: fork sem CLONE_FILES ganha cópia (`fdtable_fork_copy`); clone com CLONE_FILES (0x400, ex.: pthread_create do musl) compartilha a MESMA tabela (`fdtable_share`); exit solta a ref (`fdtable_release` — só fecha os fds quando chega a 0, uma thread saindo NÃO fecha os fds do grupo); execve desanexa se a tabela é compartilhada (refs > 1). Prova: `clonefilestest` (T1 acordado) + `/proc/<surf>/fd`.
- **Ressalva conhecida:** thread bloqueada num read/poll de um fd que outra thread fecha pode achar o objeto liberado ou o id reutilizado — os lookups validam kind != 0 e devolvem erro limpo, sem crash, mas sem o refcount de `struct file` do Linux o objeto certo não é garantido nesse caso patológico.


## Fase 11 — `for_each_addrspace` (2026-12-13)

- Aplica `f` ao `AddrSpace` de cada PCB vivo (threads de kernel têm
  addrspace nulo e são puladas). Usado por
  `addrspace::sync_mmio_windows` (propagar janelas MMIO instaladas
  depois do spawn do PID 1). Sem travas: chamar só com o escalonador
  parado ou com a lista estável.
