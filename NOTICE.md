# NOTICE — componentes e referências de terceiros

O OvsbOS/OvsbK é distribuído sob a GPLv3 (ver `LICENSE`). Este arquivo
credita componentes open source de licença compatível (GPLv3/MIT/BSD/
Apache-2.0) reaproveitados ou usados como referência de desenho.
Código de licença incompatível (ex.: Linux, GPL-2.0-only) **não** é
copiado para este projeto.

## Desenho adaptado (sem cópia verbatim de código)

- **FreeBSD** — `sys/dev/usb/controller/xhci.c` / `xhci.h` e
  `sys/dev/atkbdc/` (`atkbdc.c`, `atkbd.c`, `psm.c`),
  SPDX-License-Identifier: **BSD-2-Clause**
  (Copyright (c) The FreeBSD Project; xhci: Hans Petter Selasky).
  Padrões adaptados para a nossa implementação em Rust:
  - xHCI: escrita "neutra" no PORTSC (nunca devolver PED=1, que é
    RW1C e desabilitaria a porta), rescan periódico do root hub além
    do evento de Port Status Change, debounce/retry com backoff no
    attach e teardown com Disable Slot no detach
    (`kernel/src/drivers/xhci.rs`);
  - i8042: sequência de init do controlador (desabilitar portas,
    flush, self-test, config, teste de interface, habilitar,
    scanning) e drain unificado roteando teclado/mouse pelo bit AUX,
    com descarte/ressincronização em erro de paridade/timeout
    (`kernel/src/kernel/keyboard.rs`, `kernel/src/drivers/ps2_mouse.rs`).
  - Especificações públicas também consultadas: xHCI 1.2 (Intel) e a
    documentação do controlador i8042/PS/2.

## Dependências Rust do kernel (`kernel/Cargo.toml`)

- **spin** 0.9 — MIT.
- **x86_64** 0.15 — MIT OR Apache-2.0.

## Texto da BSD-2-Clause (FreeBSD)

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in
   the documentation and/or other materials provided with the
   distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS
FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE
COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT,
INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING,
BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN
ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.
