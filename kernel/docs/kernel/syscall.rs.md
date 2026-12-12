# syscall.rs - Syscalls nativas (Fase 3)

**Caminho do Código:** `src/kernel/syscall.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [syscall_entry.asm](syscall_entry.asm.md) (monta o `Frame` e chama `syscall_dispatch`), [process.rs](process.rs.md) (FDs, `scheduler`, `find_pid`), [keyboard.rs](keyboard.rs.md) (`read` fd 0), [main.rs](main.rs.md) (`serial_putchar`, `serial_write_*`)
**É dependência de:** [star.rs](../compat/linux/star.rs.md) (tradutor Linux chama `do_read`/`do_write`/`do_mmap`/`do_exit`), [user_test.rs](user_test.rs.md) (processo de teste)

## 📌 Responsabilidade
- Implementar a ABI nativa de syscalls do Redondo via `int 0x80`: `rax` = número, `rdi/rsi/rdx/r10/r8/r9` = args 1..6, retorno em `rax` (negativo = −errno).
- Validar TODOS os ponteiros do userland: inválido retorna `EFAULT`, nunca Page Fault (regra de ultra-estabilidade, Reboot.md §2.7).

## ⚙️ Detalhes de Implementação
- **Números**: 1 exit, 2 write, 3 read, 4 open, 5 mmap, 6 ioctl, 7 close, 8 socket, 9 bind, 10 listen, 11 accept, 12 connect, 13 poll, 14 memfd_create, 15 unlink, 16 munmap, 17 yield, 18 fcntl, 19 brk, 20 waitpid, 21 fork, 22 execve, 23 getpid, 25 socketpair, 26 ftruncate, 27 dup, 28 dup2, 29 pipe, 30 lseek; `FB_FLUSH` = `0x4601`, `FB_INFO` = `0x4600`.
- **`Frame`** (`repr(C)`, 16×8 = 128 bytes): r15, r14, r13, r12, r11, r10, r9, r8, rdi, rsi, rbp, rbx, rdx, rcx, rax, vector — mesma ordem dos pushes de `syscall_entry.asm`.
- **`user_range_ok(ptr, len)`**: `ptr >= 4096` e `ptr+len <= 1 GB` (mapa identidade) com `checked_add`. **Desvio do Redondo**: o Redondo só checava `buf < 4096`; aqui o fim do intervalo também é validado.
- **`user_cstr_eq(ptr, expected)`**: compara string C do userland lendo no máximo 256 bytes dentro do mapa identidade; sem NUL na janela, retorna false (o Redondo lia sem limite).
- **`do_write`**: fd 1 (stdout) e fd 2 (stderr) → serial, cap 4096. **O fd 2 é necessário: o bare `busybox` escreve o usage no stderr** (antes só fd 1 era aceito e o usage se perdia com `-EBADF`). Socket → ring do peer; `/dev/null` → descarta (retorna count); FD_DIR → `-EISDIR`; resto → `-EBADF`.
- **`do_read`**: fd 0 (stdin) = **TTY canônico (linha)**: acumula até `\n` (incluído) ou `max` bytes, cedendo a CPU (`scheduler()`) enquanto espera; backspace (0x08/0x7F) apaga o último caractere da linha. É o comportamento que o `sh` do BusyBox espera (antes retornava no primeiro byte e o shell lia caractere por caractere). Arquivos initramfs, `/dev/input/mice`, `/dev/input/event0`, socket (com bloqueio), `/dev/null` → 0.
- **`do_open`**: `/dev/fb0`, `/dev/input/mice`, `/dev/input/event0`, `/dev/null`, arquivos initramfs (só leitura). **`do_mmap`**: anônimo (arena 0x05000000), fb0, memfd, arquivo. **`do_munmap`**, **`do_brk`**, **`do_poll`**, **`do_memfd_create`**, **`do_ftruncate`**, **`do_waitpid`**, **`do_fork`**, **`do_execve`** (com envp), **`do_getpid`**, **`do_socket`/`do_bind`/`do_listen`/`do_accept`/`do_connect`/`do_socketpair`** (aceita SOCK_STREAM, SOCK_DGRAM e SOCK_SEQPACKET — os três tratados como stream), **`do_dup`**, **`do_dup2`**, **`do_pipe`** (via endpoints AF_UNIX), **`do_lseek`**, **`fd_stat`**.
- **`do_poll`**: bug real corrigido (2026-12-03) — escrevia `revents` no offset +4 (campo `events`) em vez de +6: corrigido para `.add(3)` (i16). O poll do BusyBox via sempre 0.
- **`execve_load(path, argv, envp)`**: carrega o ELF (`elf::load`), aloca stack nova, monta a pilha (`elf::build_stack`), atualiza o PCB (entry, stack, brk, nome, fs_base=0). Compartilhado pelo execve nativo (`do_execve`, que reescreve o frame de interrupção) e pelo execve Linux (`syscalls.rs`, que registra o alvo para o stub fazer sysret). **Trava do execve (WebKitGTK, 2026-12-10):** `execve_arg_lock`/`execve_arg_unlock` serializam os três execves (nativo, Linux, execveat) — os buffers de argv/envp do `copy_user_argv` são estáticos e compartilhados, e o `execve_load` bloqueia em I/O de disco no meio; sem a trava um execve concorrente sobrescrevia os buffers (caminhos/argv misturados, ex.: "`/home/surfit2gtk-4.1/WebKitWebProcess`"). Quem espera cede a CPU via `scheduler()` (não gira — girar travaria o único núcleo); `do_exit` solta a trava se o dono morrer (`execve_arg_release_on_exit`); o caminho vai p/ buffer local (`user_path_owned`).
- **`copy_user_vec(ptr, slot)`**: copia argv/envp do userland via `elf::copy_user_argv` — `slot` 0=argv, 1=envp (buffers separados; ver `elf.rs.md`).
- **`isr_default(frame)`**: loga `EXC vec=N err=M rip=0x...` no serial e para (`cli; hlt`). O `rip` é lido de `base.add(17)` para exceções com error code (8,10,11,12,13,14,17).
- **`syscall_dispatch(frame)`** (`#[no_mangle] extern "C"`): despacha por `frame.rax` e escreve o retorno em `frame.rax`. Número desconhecido → −ENOSYS (−38).
- **`isr_default(frame)`**: loga `EXC vec=N` no serial e para (`cli; hlt`).

## 🔗 Interligações
- **Conexão com Kernel:** entrada via IDT vetor 0x80 (DPL=3) → `isr_common` → este módulo.
- **Conexão com Userland:** é a única porta de entrada do Ring 3 para o kernel (junto com o modo Linux de `star.rs`).

## 💡 Notas e Débitos Técnicos
- `read` bloqueia via `scheduler()` (cooperativo): sem tecla, cede a CPU e tenta de novo.
- Validado no QEMU: `write` OK, `EFAULT OK (buf=1 -> -14)`, `exit pid=3 code=0 found` (ver `build/serial-fase3.log`); Fase 5 (2026-12-03 23:12): shell `ovsb` + BusyBox (`build/serial-bb-full.log`, sem EXC).
- `wait4` com pid específico só reapa o primeiro zombie (limitação conhecida do `do_waitpid`).

## Fase 4
- `irq_dispatch(frame)`: le `frame.vector` e delega a `pic::irq_dispatch`.
- `do_mmap` de /dev/fb0 agora devolve `vesa::mmap(off, len)` (antes retornava 0).
- `do_ioctl`: `FB_FLUSH` (0x4601) chama `vesa::flush()` (0 em sucesso, -EIO em falha) e `FB_INFO` (0x4600) escreve um `FbInfo` no ponteiro do userland (validado com `user_range_ok`). `FB_CLAIM_DISPLAY` (0x4607) / `FB_RELEASE_DISPLAY` (0x4609) reivindicam/liberam o display (Fase 6 item 35); `FB_OWNER_QUERY` (0x460A, correcao gb/gbx 2026-12-08) devolve o pid do dono no retorno (0 = livre).
## Item 23 — kill por uid e O_APPEND
- **`do_kill`:** permissão do kill(2) do Linux (ver `process.rs` — euid 0 ou euid == ruid/suid do alvo; sem permissão -EPERM, inclusive para sig=0). Compartilhado pela syscall Linux 62 e pela nativa 31.
- **`do_write`:** quando o fd tem o bit `FD_APPEND`, o offset é o tamanho atual do arquivo (ext2: `stat_ino` size; tmpfs: `tmp_len`) — fecha o quirk do O_APPEND do item 33. Cobre o `writev` (que chama `do_write` por iovec). O `do_pread_pwrite` faz bypass (o Linux ignora O_APPEND no pwrite).
- **Backstop do execve:** `execve_load` falha o carregamento sem o bit X (a falha vira ENOENT no caminho Linux; o pré-check com EACCES vive em `syscalls.rs`).

## Item 34 — Segurança no execve/kill/exit
- **`execve_load`:** após o bloco setuid/setgid, `caps::apply_execve(pcb)` recalcula os conjuntos (root/setuid-root → efetivo cheio; senão permitido' = herdável & limitante; com `no_new_privs`, permitido' = permitido & limitante).
- **`do_kill`:** além do euid 0 / uid do alvo, `CAP_KILL` no efetivo autoriza o sinal (ver [caps.rs](caps.rs.md)).
- **`do_exit`:** solta os namespaces (`namespaces::release_current()` — o último processo de um namespace de montagem com /home desmonta o ext2) e o filtro seccomp.

- **`execve_load` (item 23, fix do item 36):** resolve o `#!` ANTES de criar o espaco novo (`elf::resolve_shebang`): se o alvo for um script, o interpretador vira o programa carregado e o argv e reescrito como [interp, opt-arg?, script, argv[1..]] (max 4 niveis; o interpretador passa pelo mesmo backstop de bit X). O argv reescrito ganha no max 2 entradas sobre as 16 dos callers (buffer fixo de 18).

- **`do_waitpid` (item 23, fix do RERUN2e):** respeita o pid pedido — usa o `reap_child_match` (filtrado, de `process.rs`) em vez do `reap_child` sem filtro, que devolvia o PRIMEIRO zombie (o `waitpid(fvwm)` do xsession retornava o pid do xfocus e a sessao morria). pid -1/0 = qualquer filho; pid especifico que nao for filho vira ECHILD em vez de esperar para sempre. Status no formato do waitpid (sinal no low byte ou exit_code<<8).
