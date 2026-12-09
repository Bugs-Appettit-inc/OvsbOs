# pty.rs - Pseudo-terminal (/dev/ptmx + /dev/pts/N, Fase 6)

**Caminho do Código:** `src/kernel/pty.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [socket.rs](socket.rs.md) (endpoints: o pty é um par de endpoints cruzados), [process.rs](process.rs.md) (`deliver_to_pgid`, `pgid_alive`, `current_pgid`)
**É dependência de:** [syscall.rs](syscall.rs.md) (`do_write` na entrada do master), [syscalls.rs](../compat/linux/syscalls.rs.md) (TCGETS/TCSETS/TIOCGPGRP/TIOCSPGRP/TIOCSCTTY do slave, `ioctl_tty`)

## 📌 Responsabilidade
- Par pty master/slave sobre endpoints de socket: o que o master escreve aparece no read do slave e vice-versa (sem ring buffer próprio).
- Termios POR PTY (slave): `iflag`/`oflag`/`lflag`/`vintr` + tamanho da janela + grupo em primeiro plano. O TCSETS do slave atualiza; o TCGETS devolve.
- Disciplina de linha na entrada do master (`pty_filter_input`): VINTR → SIGINT p/ o grupo em primeiro plano e ICRNL (CR → NL).

## ⚙️ Detalhes de Implementação
- **VINTR → SIGINT (item 32, 2026-12-09):** com ISIG ligado (`lflag & 0x1`) e byte == VINTR (padrão 0x03, Ctrl-C), o `do_write` no master NÃO enfileira o byte: entrega SIGINT (`deliver_to_pgid`, sinal 2) ao grupo em primeiro plano registrado do pty e descarta o byte. Sem isso o Ctrl-C do st/harness ficava parado na fila de entrada e nada destravava — o toolstest não lê o stdin, então o byte nunca era consumido. Com ISIG desligado (modo raw, ex.: vim/nano), o byte passa como dado.
- **Sem grupo registrado, sem sinal:** o VINTR usa `pty_fg_pgrp_if_set` (só o grupo registrado e vivo). O fallback "grupo do chamador" do `pty_fg_pgrp` seria o grupo de quem ESCREVE no master (o st) — o Ctrl-C mataria o próprio terminal. Sem grupo, o byte é descartado sem sinal (ainda não há sessão p/ sinalizar).
- **ICRNL:** `CR → NL` na entrada do master quando o `iflag` tem ICRNL (0x100, ligado por padrão) — sem isso o `fgets` nunca retorna e o login trava no "Password:" (bug 2026-12-07, item 30). O filtro é por blocos de 512 bytes (mesmo teto de stack do ONLCR).
- **ONLCR:** `\n → \r\n` na saída do slave (OPOST|ONLCR no `oflag`, padrão 0x3) — ver `do_write` em `syscall.rs`.
- **Termios padrão do slave:** `iflag` 0x500 (BRKINT|ICRNL|IXON), `oflag` 0x3 (OPOST|ONLCR), `lflag` 0xA3B (ISIG|ICANON|ECHO|...), `vintr` 0x03, janela 24x80, sem grupo em primeiro plano.
- **Ciclo de vida:** `pty_destroy_by_master` destrói o endpoint master e remove o pty da tabela; o slave já aberto continua válido e vê EOF (peer morto) no read / EPIPE no write.

## 🔗 Interligações
- **Conexão com Kernel:** o `do_write` do master passa todo byte por `pty_filter_input` antes do `write_to`; o TCSETS do slave (caminho Linux e nativo) grava `iflag`/`oflag`/`lflag`/`vintr` aqui.
- **Conexão com Userland:** o `st` escreve a entrada do usuário no master; o `ash` faz `setsid` + TIOCSCTTY no slave (registra o grupo em primeiro plano) e TCSETS p/ modo raw; o harness manda Ctrl-C pelo QMP p/ destravar o programa em primeiro plano.

## 💡 Notas e Débitos Técnicos
- O TCGETS do slave devolvia `lflag`/`VINTR` FIXOS (0xA3B/3) e o TCSETS os descartava — o ash não conseguia desligar o ISIG no pty. Agora os dois são armazenados por pty (2026-12-09).
- O `ioctl_tty` (caminho nativo, `int 0x80`) aplicava o TCSETS do slave no `lflag` GLOBAL do console — um programa nativo com pty virava o modo do console serial. Agora ele distingue o slave (termios do pty) do console (2026-12-09).
- Só VINTR tem tratamento de sinal (SIGINT); VQUIT (SIGQUIT) e os demais caracteres especiais (VERASE/VKILL/VEOF) não são interpretados pelo kernel — o line editing é do programa (ash) ou inexistente.
