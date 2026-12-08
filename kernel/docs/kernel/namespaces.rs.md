# namespaces.rs - Namespaces UTS e de montagem (Fase 8 item 34)

**Caminho do Código:** `src/kernel/namespaces.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [process.rs](process.rs.md) (PCB: `uts_ns`, `mount_ns`), [ext2.rs](ext2.rs.md) (mount/umount real do /home), [caps.rs](caps.rs.md) (`CAP_SYS_ADMIN`)
**É dependência de:** [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md) (unshare, clone, sethostname, uname, mount/umount), [syscall.rs](syscall.rs.md) (`do_exit` libera os namespaces)

## 📌 Responsabilidade
- Namespaces Linux (unshare(2) 272, clone `CLONE_NEW*`): cada processo pertence a um namespace UTS e a um namespace de montagem; o fork herda (refcount), o unshare/clone cria um novo (cópia do atual). O isolamento é real, não só número: hostname e visibilidade do /home diferem por namespace.

## ⚙️ Detalhes de Implementação
- **Tabelas fixas:** 16 entradas cada (`UtsNs` com hostname/domainname de 64 bytes + refs; `MountNs` com `home_mounted` + refs). O slot 0 é o namespace inicial e nunca é liberado — processos criados fora do fork (init) o usam sem refcount. `init()` (kmain, após `process_init`) cria o slot 0 com hostname `"ovsbos"`; os acessos têm `ensure_init()` preguiçoso como cinto de segurança.
- **UTS (`CLONE_NEWUTS 0x04000000`):** `sethostname` (170) / `setdomainname` (171) escrevem no namespace atual (len ≤ 64, exigem `CAP_SYS_ADMIN`); `uname` (63) lê dele (sysname/release/version/machine fixos; nodename e domainname do namespace).
- **Montagem (`CLONE_NEWNS 0x00020000`):** a tabela de montagens é por namespace — por enquanto só /home (ext2) existe. `mount_home()`/`umount_home()` (usados pelos arms 165/166, que exigem `CAP_SYS_ADMIN`) operam no namespace atual; o estado do FS (superbloco, `STATE` do ext2) é compartilhado, como no Linux (o superbloco é um só; a TABELA é que difere). Um umount num namespace não desmonta nos outros: o `ext2::unmount()` real só roda quando o último namespace com /home montado some (refcount `HOME_MOUNT_REFS`). O `ext2::mounted()` responde "montado NO MEU namespace" (via `home_mounted()`; sem PCB, vale o estado global) — é o que faz open/stat/execve enxergarem (ou não) o /home por namespace. O flush do reboot usa `mounted_global()` (o disco é um só).
- **Fork/clone:** o `fork_current` compartilha os namespaces do pai (`share_uts`/`share_mount`, +1 ref). O clone com `NEWUTS`/`NEWNS` pré-aloca os novos antes do fork (`prealloc_for_clone` — falha limpa com ENOMEM sem criar processo) e o filho os adota (`adopt_preallocated`, soltando as refs compartilhadas). Thread (`CLONE_VM`) com flag de namespace devolve EINVAL; criar namespace exige `CAP_SYS_ADMIN`.
- **Saída:** `do_exit` chama `release_current()` (solta as refs; o último processo de um namespace de montagem com /home desmonta o ext2 de verdade) e limpa o filtro seccomp.
- **unshare (272):** só `NEWUTS`/`NEWNS`; outros `CLONE_NEW*` devolvem EINVAL no arm. Aloca antes de trocar (falha limpa).

## 💡 Notas e Débitos Técnicos
- **Não implementados (EINVAL honesto):** PID (`CLONE_NEWPID 0x20000000`), user (`CLONE_NEWUSER`), net (`CLONE_NEWNET`), IPC (`CLONE_NEWIPC`), cgroup (`CLONE_NEWCGROUP`), time (`CLONE_NEWTIME`). PID ns exigiria numeração de pids por namespace (getpid/kill/waitpid traduzidos); user ns, mapeamento uid/gid; net ns, pilha TCP/IP por namespace — cada um é um projeto próprio, fora deste item.
- **setns (308):** ENOSYS — sem nsfs (não há fds de namespace em `/proc/<pid>/ns`). O unshare cobre criar e entrar em namespace novo no mesmo processo.
- **Só /home é montável:** o mount só aceita ext2 em /home a partir de /dev/vda (regra pré-existente); o namespace de montagem herda essa limitação.
