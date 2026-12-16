# Modo compatibilidade Java no OVSB

Documento de desenho. Não é anúncio de recurso pronto: hoje o HotSpot 27 está
provado no OvsbOS-Jey em QEMU, não dentro do OVSB nem no PC real.

## O que é

É um subsistema opcional de userland que faz aplicativo Java virar aplicativo
normal do OVSB, usando a base do Jey: HotSpot 27, camada `os_jey`/POSIX,
Swing e LWJGL/Mesa já provados no Jey.

Não é JVM no kernel, não é trocar o OVSB pelo Jey e não é só colocar um
binário de JVM solto no sistema. Sem integração, o nome honesto é
“HotSpot portado como aplicativo experimental”.

```text
fvwm / gerenciador de arquivos
        ↓
launcher de .jar do OVSB
        ↓
processo HotSpot isolado em ring 3, um por aplicativo
        ↓
camada os_jey/POSIX com backend para o OVSB
        ↓
syscalls e serviços do OVSB: arquivos, X11, rede, áudio, GPU
```

## Como funciona

### Abrir um `.jar`

Clicar num `.jar` chama um launcher em userland, por associação de arquivo.
O kernel não interpreta JAR, manifesto, `Main-Class` nem classpath. Se um
dia existir mecanismo genérico tipo `binfmt_misc`, ele só delega para o
launcher; quem entende Java continua fora do kernel.

O launcher resolve manifesto, classpath/module-path, diretório de trabalho,
argumentos e perfil do aplicativo, e inicia o HotSpot. Também precisa
funcionar no terminal (`java -jar app.jar`), com stdin/stdout/stderr, código
de saída, Ctrl-C e `ProcessBuilder` lançando processo filho.

JAR baixado é código não confiável: nada de privilégio vindo do manifesto,
nada de rodar sozinho sem o usuário mandar. Sem sandbox real no OVSB, o
limite honesto é “roda com as permissões do usuário”, igual a programa
nativo. SecurityManager do Java não é a resposta; ele está morto.

### Processo isolado

Cada aplicativo Java é um processo HotSpot separado em ring 3, com heap,
JIT, threads e arquivos próprios. Crash, vazamento nativo ou `System.exit`
de um não derruba os outros nem o desktop. Compartilha só o que é
somente-leitura: runtime instalado e, se viável, cache de classes.

Isso custa memória por aplicativo. JVM única compartilhada economizaria RAM
e trocaria isolamento por fragilidade; não é o desenho.

### Onde mora a compatibilidade

A camada `os_jey` hoje fala com as syscalls do Jey. No OVSB, o backend
dessa camada passa a chamar syscalls e serviços do OVSB. A tradução mora
dentro do processo, na biblioteca — não numa “personalidade Jey” emulada
pelo kernel, que congelaria duas ABIs e duplicaria manutenção.

Shim não inventa semântica que o sistema não tem. O HotSpot exige do OVSB,
de verdade:

- `mmap` com reserva grande, páginas de guarda `PROT_NONE`, commit sob
  demanda e `mprotect`;
- memória executável para o JIT, como exceção controlada só para o
  processo Java;
- threads, TLS, futex/espera eficiente e pilha com guard page;
- sinais síncronos de falta de página com endereço e contexto, porque o
  HotSpot usa `SIGSEGV`/`SIGBUS` para checagem implícita e safepoint;
- relógio monotônico, timers e sleep precisos;
- `dlopen` de biblioteca nativa;
- pipes, `fork`/`exec` ou equivalente, polling de muitos fds para rede.

Se faltar item dessa lista, o conserto é genérico no OVSB — e serve para
outros runtimes também. Remendo privado dentro do pacote Java é o que
transforma compatibilidade em gambiarra cara de manter.

### Arquivos, janela, som, rede e GPU

- **Arquivos:** o Java enxerga o sistema de arquivos normal do OVSB e a
  home real do usuário. Nada de disco virtual “mundo Jey” separado.
- **Janela:** aplicativo Swing abre como janela normal do X11/fvwm —
  mover, redimensionar, foco, clipboard, fontes, teclado e mouse. Rodar o
  JDistro como desktop inteiro dentro de uma janela não é compatibilidade;
  JDistro serve como aplicativo de teste, em janela própria.
- **Som e rede:** Java Sound/OpenAL caem no serviço de áudio do OVSB;
  sockets, DNS e TLS usam a rede normal do sistema. Sem acesso cru a
  dispositivo pelo processo Java.
- **GPU:** OpenGL vem da pilha gráfica do OVSB, em janela X11. Mesa virgl
  do Jey é backend de máquina virtual; no PC real o caminho é o driver do
  hardware presente. Prova de LWJGL no Jey não é prova de LWJGL no OVSB.

### Limite que não some

Bytecode é portátil; biblioteca nativa não. JAR com `.so` compilado para
Linux (JNI de LWJGL, por exemplo) não carrega só porque é Java: precisa de
build para a ABI do OVSB. JavaFX é pilha separada do Swing — o núcleo do
HMCL está provado no Jey, a GUI dele ainda não. Portanto “qualquer `.jar`
funciona” não é promessa válida; a promessa válida é Java puro e Swing,
com nativo portado caso a caso.

## Por que assim, e não as alternativas

- **JVM no kernel/ring 0:** rejeitado. Bug de JIT, GC ou JNI viraria crash
  ou comprometimento do kernel, destruindo a separação usuário/sistema.
- **Java do TipOS:** rejeitado como base. HotSpot 26 quebrando o boot e
  código novo sem licença declarada, quando o Jey já tem HotSpot 27
  provado em ring 3. No máximo, ideia estudada sem copiar código.
- **Só JVM como aplicativo solto:** caminho honesto e reversível, e é o
  experimento que mostra se a integração vale. Mas sozinho não entrega
  associação de `.jar`, janela integrada, clipboard, sandbox nem
  atualização — é aplicativo, não compatibilidade.
- **Modo compatibilidade:** só merece o nome se entregar o contrato
  acima. Aí o ganho é real: catálogo de software Java sem portar app por
  app, kernel limpo, runtime removível e atualizável.

## Licença

OVSB é GPLv3. HotSpot/OpenJDK é GPLv2 com exceção de classpath. As duas
não se fundem num programa só; a fronteira segura é processo separado
comunicando por syscall/IPC genérico, cada pacote com sua licença e fonte
correspondente.

Cuidados que decorrem disso:

- código GPLv3 do OVSB não entra linkado dentro do processo da JVM;
- o shim próprio (`os_jey` e launcher) fica em licença compatível com os
  dois lados;
- JDistro é GPL-2.0-only: roda como aplicativo separado, não se funde ao
  desktop GPLv3;
- LWJGL (BSD) e Mesa (MIT) são permissivos, mantendo os avisos;
- sem TCK licenciado, não anunciar “Java compatível” como certificação:
  é OpenJDK rodando no OVSB.

## Segurança e recursos

HotSpot + JIT executável + JNI é a maior superfície de ataque do sistema.
O desenho exige usuário sem privilégio, limites de CPU/RAM/threads,
watchdog e política de falta de memória que mate a JVM antes do desktop.
X11 comum não isola: cliente X pode ler tela e teclado, então aplicativo
Java em janela X tem a confiança de qualquer aplicativo nativo — não
vender isso como sandbox. Credencial salva (login Microsoft do HMCL, por
exemplo) fica fora do alcance de JAR qualquer.

Segurança térmica continua requisito: heap grande e JIT comendo CPU em
hardware fraco é calor e travamento, e o desktop nunca pode depender da
JVM para responder.

## O que conta como prova

Enquanto só funcionar no Jey/QEMU, o anúncio é “Java experimental no
Jey”. Para virar recurso do OVSB, a prova é no OVSB: abrir `.jar` comum
pelo gerenciador de arquivos, aplicativo de console com threads/arquivos/
rede, aplicativo Swing sem modificação em janela do fvwm, JIT ligado,
crash de JAR sem derrubar X nem fvwm, dois JARs ao mesmo tempo e arquivos
na home real. Recurso para usuário, só depois da mesma imagem bootar no
PC real até o desktop — boot real do OVSB vem antes de empilhar JVM por
cima, senão todo travamento vira dúvida entre kernel, X, Mesa e HotSpot.

## Consenso da discussão

Sim ao modo compatibilidade como subsistema opcional de userland,
reaproveitando a base do Jey, com processo isolado e tradução na
biblioteca. Não a JVM no kernel, não ao Java do TipOS como base e não a
chamar de compatibilidade o que for só um launcher. Dissenso registrado:
o advogado do diabo põe boot real e desktop utilizável na frente de tudo,
e só aceita o nome “compatibilidade” depois da prova no OVSB acima.
