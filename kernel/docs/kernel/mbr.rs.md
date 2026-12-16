# mbr.rs - Parser de MBR (Fase 11)

**Caminho do Código:** `src/kernel/mbr.rs`
**Linguagem:** Rust (`#![no_std]`)
**Depende de:** [../drivers/xhci.rs](../drivers/xhci.rs) (`usbblk_read_sectors`, `usbblk_ready`)
**É dependência de:** [namespaces.rs](namespaces.rs.md) (`mount_home_dev("/dev/usbblk")`)

## 📌 Responsabilidade
- Ler o setor 0 do primeiro pendrive (`/dev/usbblk`) e achar a partição de dados ext2 (LBA inicial em setores de 512 B), para o mount de `/home` somar o offset da partição a cada LBA.
- Sem isso o mount leria o superbloco no offset errado: o ext2 espera o superbloco no byte 1024 **do FS**, e numa partição o FS começa no LBA inicial da partição, não no setor 0 do disco.

## ⚙️ Detalhes de Implementação
- **Seleção:** só partições primárias do MBR (4 entradas; sem estendida/GPT — GPT é extra, o MBR basta pro pendrive); tipo `0x83` (Linux nativa); a primeira `0x83` é o fallback.
- **Desempate por label:** preferência pra partição cujo superbloco ext2 tem o volume label `OVSB-DATA` (lido nos setores `part_lba+2..3`, magic `0xEF53` em 56, label em 120) — se a P1 de boot também for ext2, o label decide.
- **Erros:** `-19` (ENODEV) sem pendrive ou sem partição Linux; `-22` (EINVAL) sem assinatura `55AA`; `-5` (EIO) se a leitura do setor falhar. Tudo logado na serial com o motivo (mount falho não pode ser silencioso — risco P3).
- **Segurança:** só lê do `/dev/usbblk` — nunca de outro disco. Não existe driver AHCI/SATA no kernel, então o disco interno nem aparece; mesmo que um dia apareça, o mount só aceita `/dev/vda` e `/dev/usbblk` (syscall 165).

## 🔗 Interligações
- **Conexão com Kernel:** `namespaces::mount_home_dev("/dev/usbblk")` chama `find_data_partition()` e passa o LBA pra `block::select_usb(lba)` antes do `ext2::mount()`.
- **Conexão com Userland:** nenhuma direta — o `init` só passa `"/dev/usbblk"` na syscall 165; o parse do MBR é interno do kernel.

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** sem GPT, sem partição estendida; se houver outro pendrive espetado, só o primeiro enumerado vira `/dev/usbblk` (bootar com um só pendrive).
