# ext2.rs - Driver ext2 (disco virtio-blk) (Fase 8)

**Caminho do Código:** `src/kernel/ext2.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** `drivers/virtio_blk.rs` (bloco), [process.rs](process.rs.md) (uid/gid do processo atual)
**É dependência de:** [syscalls.rs](../compat/linux/syscalls.rs.md) (open/unlink/mkdir/stat/chmod/chown do `/home`)

## 📌 Responsabilidade
- O driver do sistema de arquivos ext2 do disco virtio-blk (`/home`): leitura/escrita de arquivos e diretórios, criação, remoção, stat, chmod/chown.

## ⚙️ Detalhes de Implementação
- **Inodes:** `ext2::create` / `mkdir` / `symlink` / `unlink` / `stat_ino` / `chmod` / `chown` / `read` / `write` / `truncate`, com cache de blocos em RAM.
- **Item 23 — dono dos arquivos:** `create`/`mkdir`/`symlink` gravam o uid/gid do processo atual (`current_euid`/`current_egid`) no inode — antes tudo nascia root 0/0. `chown(ino, uid, gid)` é real (u32::MAX = mantém o campo; uid/gid > u16::MAX → -EINVAL; atualiza o ctime).
- **Item 23 — O_APPEND:** o write do ext2 escreve no offset que o chamador passa; o bit `FD_APPEND` é resolvido no `do_write` (`syscall.rs`), que passa o tamanho atual do arquivo (`stat_ino`) como offset.

## 🔗 Interligações
- **Conexão com Kernel:** as checagens de permissão (POSIX, item 23) vivem em `syscalls.rs` (`perm_ok`); este módulo só guarda os bits de modo e os ids no inode.
- **Conexão com Userland:** `/home` é o único diretório persistente gravável (`/home/etc/shadow`, `/home/var/log/wtmp`, homes, pacotes).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** sem grupos suplementares no PCB — a checagem de grupo usa só o egid do processo (ver `perm_ok` em `process.rs`).
- **Quirk do O_APPEND (item 33, fechado no item 23):** 4 appends num só arquivo deixavam só a última linha — o write ignorava o bit O_APPEND e escrevia sempre no offset do fd; corrigido no item 23 com o `FD_APPEND` (ver `syscall.rs`).

## Fase 8 item 34 — mounted por namespace
- **`mounted()`** agora responde "montado NO MEU namespace" (via `namespaces::home_mounted()`): o estado global (`STATE.is_some()`) E o flag do namespace de montagem atual. Sem PCB (contexto de kernel), vale o estado global.
- **`mounted_global()`** (novo): só o estado global — usado pelo flush do reboot (o disco é um só) e pelo `namespaces.rs` p/ decidir se precisa montar de verdade.

## Fase 11 — ext2 no pendrive (backend USB + MBR)
- **`mount()`** agora monta do backend selecionado em `block.rs` (virtio-blk ou usbblk + offset da partição MBR) e usa `block::backend_ready()` em vez do `ready()` do `/dev/vda`. `mounted_source()` registra de onde veio (`"/dev/vda"` ou `"/dev/usbblk"`); o `unmount()` volta o backend p/ virtio-blk.
- **Validação no mount (riscos P2/P3):** `read_super_l()` recusa contagens zeradas e `first_ino` inválido; o `mount()` valida a GDT (bitmaps/tabela de inodes dentro do FS) e as contagens livres (não passam do total); `s_state == 2` (FS com erro) só avisa e monta (errors=continue, sem fsck no ORRA). Cada falha loga o motivo na serial — mount falho não é silencioso.
- **Teto de grupos:** era 64 (~8 GiB com blocos de 4 KiB); a P2 do pendrive de 8 GB tem ~60–63 grupos, então o teto subiu pra **256 grupos (32 GiB com blocos de 4 KiB)** — bitmaps alocam por grupo real, o teto não custa memória.
- **`sync()`/`unmount()`** descarregam metadados e dão `block::flush()` — no pendrive, `SYNCHRONIZE CACHE` via BOT (best-effort: nem todo pendrive implementa; os `WRITE(10)` já completaram no device).
