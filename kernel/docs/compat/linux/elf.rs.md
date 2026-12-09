# elf.rs - Carregador ELF64 (binfmt) + pilha System V (Fase 5)

**Caminho do Código:** `src/compat/linux/elf.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [initramfs.rs](../../kernel/initramfs.rs.md) (`find`, `readlink`), [syscall.rs](../../kernel/syscall.rs.md) (`user_ptr_read`, `user_cstr_copy`), [process.rs](../../kernel/process.rs.md) (`alloc_user_stack`)
**É dependência de:** [syscall.rs](../../kernel/syscall.rs.md) (`execve_load`), [syscalls.rs](syscalls.rs.md) (`do_execve_linux`, `copy_user_vec`), [main.rs](../../kernel/main.rs.md) (`spawn_elf` p/ o shell)

## 📌 Responsabilidade
- Carregar ELFs Linux x86-64 (e ELFs nativos do userland ORRA) do initramfs em Ring 3: parse do ELF64, PT_LOAD, PT_INTERP, montagem da pilha System V (argc/argv/envp/auxv), e cópia de argv/envp do userland.

## ⚙️ Detalhes de Implementação
- **`load(path)`**: resolve symlinks via `initramfs::readlink` (max 8, ex.: `/bin/ls`→`/bin/busybox`) antes de `initramfs::find`; `load_segments(bytes)` → `(entry, brk_base)`; `at_entry` = entry do programa (ou do interpretador, se PT_INTERP). **Fallback VFS (Fase 8 item 22):** se o caminho não está no initramfs, `read_vfs_file` lê o arquivo inteiro para o heap do kernel — `/home/...` via `ext2::lookup_path`/`stat_ino`/`read` (só arquivo regular, teto de 48 MiB desde o item 21 — era 8 MiB — p/ caber o `cc1` do GCC, ~32 MiB stripado), `/tmp/...` via `tmpfs::tmp_lookup`/`tmp_len`/`tmp_read`. É o que permite executar um binário instalado pelo `pkg` em `/home/bin` (antes o `load` só conhecia o initramfs e o execve dava ENOENT). O `do_execve_linux`/`do_execveat_linux` também precisou de fix no mesmo item: o `node_abs_path` retorna 0 p/ `VfsNode::Ext2` (o inode não guarda o nome e o `full_path` só funciona p/ diretório) — os dois execve usam o próprio caminho dado pelo usuário (`abs_str` p/ resolver relativo p/ o cwd, ou o `s` absoluto já calculado) quando o nó é ext2.
- **`load_segments`**: valida `vaddr_ok`: `>= 0x00400000`, `< 0x40000000`, fora do kernel (0x08000000..0x10000000: imagem + heap + arena de stacks) e fora das arenas (0x04000000..0x08000000) e fora das janelas MMIO (0x3F800000..0x40000000: xHCI idx 508/509, virtio-gpu idx 510/511). **Pula** PT_LOAD com `memsz==0` (`continue`) em vez de rejeitar o ELF inteiro — o `link.ld` com PHDRS emite um 2º LOAD vazio para programas sem `.data` (foi o que quebrava o `linux-hello`/`hello` após o PHDRS). O mínimo `0x00400000` (antes 0x01000000) é para o BusyBox não-PIE em 0x400000. **Bug corrigido (item 32, 2026-12-09):** um PT_LOAD sobre janela MMIO era "preservado" pelo `map_anon_keep` (o `is_page_mapped` conta pagina de 2 MB do kernel como mapeada) e o loader copiava o segmento POR CIMA do MMIO — o processo morria em `__init_libc` com #PF de protecao no .bss (exit 139, ex.: spdiag4 linkado em 0x3f600000 com .data em 0x3f805f70). Agora o `map_anon_keep` falha quando a pagina ja mapeada nao e de usuario (`is_user_page_mapped`) e o `vaddr_ok` exclui o MMIO: o execve falha limpo (rc=127, "execve falhou"). Regressao: `/bin/spdiag4-bad` (o mesmo binario em 0x3f600000) no toolstest.
- **ET_DYN / PIE (Fase 6, 2026-12-04):** `load_segments` aceita `ET_DYN` (e_type=3): programa na base `ET_DYN_PROG_BASE = 0x10000000`, interpretador (PT_INTERP) na base `ET_DYN_INTERP_BASE = 0x20000000`; `Loaded` ganhou `phdr`/`phnum` (`phdr = base + e_phoff`, `phnum = e_phnum`) para o auxv. **Bug corrigido:** o tamanho do caminho do PT_INTERP era lido de `ph+16` (p_vaddr = 0x270 = 624, maior que o buffer de 256 e o `load` retornava `None`) — o correto é `ph+32` (p_filesz). Sem isso nenhum binário dinâmico fazia execve.
- **`build_stack(top, argv, envp, entry, at_entry)`**: monta a pilha System V no topo da stack dada (strings, argc/argv/envp/auxv AT_PAGESZ/AT_ENTRY/AT_NULL, RSP 16-alinhado). Retorna o RSP inicial, ou 0 em falha. **Fase 6:** o auxv agora emite também **AT_PHDR (3), AT_PHENT (4), AT_PHNUM (5)** — um PIE (static-pie e ld-musl) precisa deles para se relocar; sem eles o programa trava antes da 1ª syscall (zero syscalls, sem EXC).
- **`spawn_elf(path, argv)`**: carrega e cria o processo user (`create_user_process_at`).
- **`copy_user_argv(ptr, slot)`**: copia um vetor de strings do userland para buffers estáticos do kernel. **`slot` escolhe o buffer: 0=argv (`BUFS_A`), 1=envp (`BUFS_B`)** — dois buffers são obrigatórios: argv e envp são copiados em chamadas separadas, e um único buffer faria o envp sobrescrever o argv (bug real 2026-12-03: argv[0] virava `"SHLVL=1"` e o `sh -c /bin/ls` saía 127 porque o BusyBox não achava o applet). Usa ponteiros crus (`addr_of_mut!` + `from_raw_parts`) porque `&mut` no buffer estático conflita com o borrow checker (o `out` guarda refs `'static` enquanto o loop ainda escreve). Max 64 args de 1024 bytes (item 21: era 16 args de 256 bytes; o collect2 do GCC passa 21 args e o teto de 16 truncava o argv — o link perdia -lgcc/-lc/crtend.o/crtn.o — e o driver exporta LIBRARY_PATH/COMPILER_PATH com ~300-400 bytes, acima do teto de 256 por string, o que dava EFAULT no envp[15] do collect2; o `build_stack` aceita ate 66 = 64 + 2 do shebang e strings de ate 1024 bytes). Em falha de copia (ponteiro/string invalida) o serial recebe `[EXEC] argv ptr/str fail slot=... i=...` (diagnostico do EFAULT do collect2, item 21).
- **Bases dos ELFs de userland** (distintas, `-nostdlib`, `-no-pie`, entry `_start`): shell 0x02000000, hello 0x02100000, x11 0x02200000, wm 0x02300000, term 0x02400000, linux-hello 0x02500000, linux-tls-test 0x02600000. BusyBox: 0x400000 (não-PIE padrão Linux).
- **PT_INTERP**: carrega o interpretador, entry vira o dele, AT_ENTRY = entry do programa. (glibc dinâmica ainda não suportada — ver `syscalls.rs.md`.)

## 🔗 Interligações
- **Conexão com Kernel:** `execve_load` (`syscall.rs`) usa `load` + `build_stack` para substituir a imagem do processo.
- **Conexão com Userland:** é o que sobe qualquer ELF (shell, hello, linux-hello, BusyBox) em Ring 3.

## 💡 Notas e Débitos Técnicos
- Validado no QEMU 2026-12-03 23:12: shell (`pid=4`), hello, linux-hello (dois writes), linux-tls-test, BusyBox (`/bin/busybox` e via symlinks `/bin/ls` etc.) — todos com `execve` OK, sem EXC.
- **ET_DYN/PIE — pendente (Fase 6, 2026-12-04):** o `dynhello` (dinâmico, via ld-musl) faz execve mas o ld-musl gira em userspace sem syscalls (RIP avançando dentro do ld-musl, sem EXC, sem saída após 90 s). Provável relocação do ld-musl incompleta no nosso loader. Não bloqueia os ELFs estáticos (BusyBox, Xfbdev 1.19.6 — que é ET_EXEC, `-no-pie`).
- `userland/linux-hello.c` faz dois writes seguidos (regressão intencional p/ "dois syscalls Linux em sequência").

## Item 34 — fim da recursão p/ o interpretador (KSTACK-OVERFLOW)
- O `load_segments` antigo chamava a si mesmo p/ carregar o
  interpretador (PT_INTERP) — um frame extra de 1912B aninhado. O
  caminho do execve de binário dinâmico somava ~10,8 KB numa stack
  de kernel útil de 8 KB e o kernel parava com KSTACK-OVERFLOW no
  1º execve dinâmico (syslogd ou xstart, conforme o serviço — o
  overflow era marginal). Agora o `load_segments` só REGISTRA o
  caminho do interpretador (`interp_path`/`interp_len`) e o `load()`
  carrega o interpretador EM SEQUÊNCIA (mesmo nível de aninhamento),
  mesclando `entry`/`ibase`/`isegs`/`nisegs` — o comportamento
  observável é o mesmo (entry do interpretador, AT_ENTRY do
  programa, brk_base do programa).
- A stack de kernel foi alargada junto (8 KB → 16 KB úteis, ver
  [process.rs](../../kernel/process.rs.md)): mesmo sem a recursão o
  caminho somava ~8,9 KB > 8 KB.

## Item 23 — suporte a `#!` no execve (fix do item 36)
- **`read_program_bytes(path)`**: le os bytes de um programa (initramfs ou VFS gravavel), resolvendo symlinks (max 8, como o `load()`). Usado pelo suporte a `#!` — o `load()` so sabe ler ELF.
- **`resolve_shebang(path, argv)`**: se o arquivo comecar com `#!`, devolve (interpretador, argv reescrito como [interp, opt-arg?, script, argv[1..]] — a semantica do Linux); senao devolve (path, argv) intactos. Max 4 niveis de interpretador. O interpretador passa pelo mesmo backstop de bit X do alvo (`file_owner_ids` + `perm_ok`). Chamado pelo `execve_load` (syscall.rs) ANTES de criar o espaco novo.
- Causa: o xdm morria apos o login com `can't execute "/etc/X11/xdm/Xsetup_0" (err 2)` — os hooks do XDM sao scripts `#!/bin/sh` e o kernel nao tinha `#!` no execve (o `elf::load` lia o script como ELF). A outra metade do fix e o modo 0755 p/ scripts no `initramfs_file_mode` (syscalls.rs).
