# surf.conf - Configuracao do Surf

**Caminho do Código:** `userland/surf.conf`, instalado em `/etc/surf.conf` (initramfs, ver `kernel/src/kernel/initramfs.rs`)
**Linguagem:** texto, formato `chave=valor` (uma por linha; `#` comenta)
**Depende de:** nada (lido em runtime por [surf.c](surf/surf.c.md))
**É dependência de:** [surf.c](surf/surf.c.md) (`load_config`, na inicializacao)

## 📌 Responsabilidade
- Definir a pagina inicial, o modelo de busca e o zoom inicial do Surf sem recompilar. Sem o arquivo (ou sem a chave), valem os padroes do `surf.c`.

## ⚙️ Detalhes de Implementação
- **Chaves:** `homepage` (padrao `http://info.cern.ch`), `search_url` (modelo com `%s`, padrao `http://duckduckgo.com/html/?q=%s`), `zoom` (0.3 a 3.0, padrao 1.0; fora da faixa e ignorado). Chave desconhecida e ignorada; linha sem `=` avisa no stderr.
- **`surf -c ARQUIVO`:** usa outro arquivo em vez de `/etc/surf.conf` (util p/ testar sem rebuildar a ISO).
- **Busca:** o endpoint padrao (DuckDuckGo HTML) hoje redireciona p/ HTTPS — a busca so funciona de verdade depois do TLS no ORRA. Aponte `search_url` p/ um buscador HTTP se conhecer um.

## 💡 Notas e Débitos Técnicos
- **Embutido no initramfs (2026-12-08):** a entrada `/etc/surf.conf` existe no kernel antes do binario do surf — o arquivo e texto versionado, nao depende das libs, e estara no lugar quando o surf chegar.
