# cleanisotest.c - Teste da ISO limpa (Item 36)

**Caminho do Código:** `userland/cleanisotest.c`, binário `/bin/cleanisotest` (base `0x36A00000`)
**Linguagem:** C (`-nostdlib`, syscalls Linux diretas, mesmo molde do `stattest.c`)
**Depende de:** `kernel/src/kernel/initramfs.rs` (a lista `DEV_ONLY` aqui tem que ser igual às entradas com `#[cfg(feature = "dev-tests")]` de lá)
**É dependência de:** `tests/dbg-cleaniso.py` (boots A e B)

## 📌 Responsabilidade
- Verificar se a ISO tem (dev) ou não tem (limpa) os programas de teste em `/bin`: checa por `openat` cada nome da lista `DEV_ONLY` (54 programas + a man page do toolstest) e cada nome da lista `KEEP` (programas do sistema, que têm que existir nas duas ISOs). Imprime `CLEANISO-OK <modo>` ou `CLEANISO-FAIL <modo>` (com o detalhe) e escreve o veredito em `/home/cleaniso-result.txt` (o harness lê no host via debugfs). Saída 0 = OK, 1 = FAIL.

## ⚙️ Detalhes de Implementação
- **Modos:** sem argumento auto-detecta (se `/bin/toolstest` existe, espera o conjunto dev; senão, o limpo); `dev` exige todos os testes presentes; `clean` exige nenhum teste presente; `install` copia `/bin/cleanisotest` para `/home/cleanisotest` (0755) — o disco ext2 sobrevive ao reboot, então o harness boota a ISO limpa e roda o mesmo teste de lá.
- **Contagem de /bin:** abre `/bin` e conta as entradas via `getdents64` paginado (só informativo, impresso no stdout e no arquivo — o veredito vem das checagens por nome).
- **Sync no fim:** `sync` (162) depois de fechar o arquivo de resultado, para o harness ler no host (não faz `umount` de `/home` como o toolstest: o `install` precisa do `/home` montado no boot seguinte da mesma sessão).
- **Por que `openat` e não `ls`:** o `ls /bin` é paginado e a checagem por nome é exata (presente/ausente por caminho, sem depender da ordem da listagem).

## 🔗 Interligações
- **Conexão com Kernel:** exercita `openat`/`getdents64` sobre o initramfs e a escrita ext2 em `/home` (item 12).
- **Conexão com o item 36:** é o programa de teste do item — ele próprio é dev-only (só entra no initramfs com a feature `dev-tests`).

## 💡 Notas e Débitos Técnicos
- **Limites honestos:** a lista `DEV_ONLY` é duplicada (aqui e no `initramfs.rs`) — se um lado mudar sem o outro, o teste acusa (FAIL dev por falta ou FAIL clean por presença), mas o ideal seria gerar as duas de uma fonte só; não há gerador hoje.
- O `/bin/hello` está na lista de testes (programa de demonstração/diagnóstico; o `multitest` o usa como probe-exec) — na ISO limpa os comandos `hello`/`bghello` do shell ovsb falham com "execve /bin/hello falhou", sem quebrar nada.
