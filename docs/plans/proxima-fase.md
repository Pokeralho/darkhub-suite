# Plano: sensores, área de trabalho, Wallpaper Engine, instalador, jogos e programas

Status (2027-01-02): **só plano. Nada foi construído e nada começa antes do sim do dono.** Base: 1.2.7. O número das próximas versões é escolhido pelo dono.

Regras que valem em todas as fases: resultado visível em cada uma, nada pela metade; NVIDIA, AMD, Intel e vídeo integrado; o que é só do DarkOS se explica no Windows comum; Desk nunca testado no Windows 10; pt-BR e en-US juntos; o que não foi provado é dito como não provado.

## 1. Os pedidos e onde entram

| # | Pedido do dono | Fase |
|---|---|---|
| 1 | Sensores muito mais completos, com detalhes de cada componente (chips, modelos) | 1 (defeito) e 4 |
| 2 | Área de trabalho toda personalizável: criar widgets do zero, mover os que existem, gerenciar cada seção ou criar outras, tudo gráfico, animado e interativo | 3 e 5 |
| 3 | Suporte mais amplo ao Wallpaper Engine | 6 |
| 4 | Auditar tudo para melhorar | em todas, e 7 |
| 5 | Opções já ligadas, chave para cada uma no instalador e escolha de idioma nele | 2 |
| 6 | Ícone ou capa em todo jogo; escolher quais jogos o widget mostra e o tamanho dele; muito mais programas no Pós-instalação, todos com ícone, instalados ou não | 1 e 3 |
| 7 | No instalador, uma chave para cada função em segundo plano, explicando o que cada uma faz | 2 |

## 2. O que existe hoje e o que falta

### Sensores
Código: `rust/core/src/sensors.rs`, `sensors/{lhm,fans}.rs`, `drive.rs`, `rust/crates/hardware/src/{monitor,facts,timings,dies}.rs`, auxiliar `electron/services/hwsensors/DarkHub.HwSensors.cs` (LibreHardwareMonitor 0.9.6 + driver PawnIO).

| Componente | Já mostra | Falta |
|---|---|---|
| Processador | nome, carga por thread, clocks, temperatura e consumo por núcleo (com PawnIO), caches, soquete | codinome, litografia, TDP, instruções, microcódigo, Vcore, limites PL1/PL2/PPT, motivo do throttle |
| Placa de vídeo | NVIDIA completa (NVML); AMD e Intel sozinhas só nome, VRAM e carga, o resto pelo auxiliar | codinome, VBIOS, unidades (shaders, ROPs, TMUs), largura do barramento, tipo e fabricante da memória, várias ventoinhas, link PCIe em AMD e Intel. A página de overclock já lê ADLX, IGCL e NVAPI e não passa isso ao Monitor |
| Placa-mãe | SMBIOS, temperaturas, tensões e ventoinhas do Super-I/O | modelo do Super-I/O, chipset lido de verdade (hoje sai do nome), slots, AGESA/ME, versão do TPM |
| Memória | pente por slot, temperatura, SPD sob pedido (fabricante e die) | latências em uso, FCLK/UCLK, perfis XMP/EXPO, rank, ECC, capacidade máxima |
| Armazenamento | SMART completo NVMe e SATA | link PCIe do NVMe, versão, autoteste, TRIM, rotação |
| Rede, bateria, fonte, monitor, áudio, PCIe | o básico | taxa por adaptador, Wi-Fi em dBm e banda, desgaste e ciclos da bateria, fontes e water coolers com telemetria, série e gama do monitor, codec, árvore PCIe |

- Histórico: 1 hora, só na memória, 15 medidas. Alertas: só temperatura de CPU, GPU e disco.
- **Defeito confirmado no código:** `PawnIoInstalled()` só olha se a chave do serviço existe. Driver instalado mas bloqueado conta como funcionando, e a tela mostra a mensagem errada.
- A base para listar tudo já existe: a Central de Drivers enumera todos os dispositivos (`driver/plan.rs`).

### Área de trabalho (Desk)
Código: `rust/desk/model/src/{shell,theme,custom,files,rules}.rs`, `rust/desk/engine/src/shell/`, `rust/crates/desk/src/{page,mine,pictures,engine}.rs`.

- São 9 widgets fechados (`clock`, `repos`, `ports`, `machine`, `clips-text`, `library`, `last-session`, `gpu`, `player`), um de cada por perfil, só no monitor principal, em três lugares fixos (esquerda, direita, embaixo). A pessoa só muda lado, oculto, tamanho geral (80 a 140%) e fundo.
- Os perfis `code`, `play` e `calm` vêm do tema; não há como criar, renomear nem apagar.
- Barra com 15 itens que só se escondem, dock só embaixo, Iniciar de tamanho fixo, um único tema à escolha.
- `desk.json` não tem versão, coordenada nem identidade por widget, e **perde chaves que não conhece**. Precisa mudar antes de qualquer editor.
- O que ajuda: o desenho é puro e já sai em imagem (`DarkHubDesk.exe picture`), então o editor pode mostrar o widget de verdade. O editor da sobreposição de jogos (`crates/games/src/overlay_editor.rs`, `layout.rs`, 9 tipos de bloco) é o modelo de interação mais próximo.
- Scripts em Luau, pacote `.dhtheme` e temas no Hub: previstos em [desk-rust.md](desk-rust.md), nada ligado.

### Wallpaper Engine
`crates/desk/src/pictures.rs` lista só itens `type: video` de `steamapps\workshop\content\431960`. Cena, web e aplicativo são ignorados, e arquivo dentro de subpasta é recusado. Sem propriedades, listas, som nem escolha por monitor (o motor já aceita um vídeo por monitor por dentro).

### Instalador e padrões
Código: `rust/setup/src/{main,engine}.rs`, `rust/installer.nsi`, `rust/core/src/{i18n,settings,autostart}.rs`, `rust/app/src/{welcome,prefs,carry}.rs`.

- Única escolha hoje: iniciar com o Windows. O idioma vem do Windows, sem seletor (os textos já existem nos dois).
- **Desligados de fábrica:** Desk, sobreposição em jogo, alertas de sensores, replay instantâneo. Já ligados: sensores avançados, PrintScreen, bandeja.
- São 17 funções em segundo plano, as páginas com `fn background()` (trait em `core/src/lib.rs`, lista em `app/src/prefs.rs`).

### Jogos e Pós-instalação
- **Causa das capas que faltam:** o widget lê só `coverPath` de `library.json` (`desk/engine/src/shell/feed.rs`, `games()`). O aplicativo tem uma busca muito melhor (`crates/games/src/covers.rs`, `local()`: cache da Steam, capas baixadas, ícone da loja, ícone do exe) que o widget não usa. Por isso jogos da Riot e alguns da Steam ficam vazios.
- O widget mostra de 4 a 8 jogos recentes, altura fixa, sem escolha. Ubisoft Connect, EA App e Battle.net não são encontrados sozinhos.
- Pós-instalação: 153 programas em 17 categorias (`crates/system/assets/apps.json`), só nome e descrição. O ícone vem do registro de programas instalados; o resto mostra uma letra.
- Medido em 2027-01-02: a lista pública do UniGetUI (MIT) tem ícone para **123 dos 153** por comparação do nome; 14 dos 30 restantes são os programas `gh:storytold/*`.

## 3. Fases

Cada fase fecha com instalador de teste feito no GitHub, imagens das telas e a lista do que só o PC do dono prova.

### Fase 1: capas, ícones e o defeito dos sensores
**Escrita no PR 39; falta o teste no PC do dono.**

O que aparece: nenhum jogo nem programa sem figura.

1. A busca de capas vira uma só, usada pelo aplicativo e pelo widget. O aplicativo resolve e grava o resultado; o widget só lê, e cai no ícone do exe quando não há capa.
2. Widget de jogos: escolher e ordenar os jogos, fixar, esconder, quantidade, e tamanho pequeno, médio ou grande.
3. Achar jogos da Ubisoft, EA e Battle.net pelos registros e manifestos de cada loja.
4. Catálogo de programas ampliado (proposta: de 153 para cerca de 400), cada id conferido no winget por um teste que roda no GitHub, não no PC de quem usa.
5. Ícones: um gerador baixa, converte para 64 px e grava um pacote único com a origem de cada um; um teste reprova programa sem ícone. Instalado usa o ícone real do exe.
6. Sensores: o auxiliar responde se o driver **abriu**, não se está instalado, com mensagem própria para bloqueado, ausente e sem suporte.

Pronto quando: teste cobre jogo de cada loja sem capa; 100% do catálogo com ícone.

### Fase 2: instalador com idioma e chaves
O que aparece: escolher o idioma, ver cada função explicada e sair com tudo do seu jeito.

1. Primeira tela com o idioma (português e inglês), trocando na hora; vale também para o aplicativo.
2. Tela de funções, em grupos com ícone, uma linha dizendo o que faz e quanto pesa, e uma chave para cada. Três atalhos: recomendado, tudo, mínimo.
3. As 17 funções separadas pelo que realmente podem fazer no instalador:

| Grupo | Funções | No instalador |
|---|---|---|
| Ligam sem mais nada | Desk, sobreposição em jogo, alertas de sensores, saves, latência de rede e quedas, captura da tela, manutenção, clicker (só o atalho) | chave, já ligada |
| Gravam ou mudam algo sensível | replay instantâneo (grava a tela), tempo real e latência do sistema (mudam o Windows), ventoinhas, microfone | chave com aviso claro; ligada só se o dono decidir (seção 5) |
| Precisam de conta ou configuração | Kakugan, túneis SSH, regras de ajuste por jogo, limitador de quadros | aparecem explicadas, com "configurar no DarkHub" |

4. Como as escolhas chegam ao aplicativo: o instalador grava um arquivo de passagem por máquina (`%ProgramData%\DarkHub`), com permissão só para administradores, e o aplicativo lê uma vez na primeira abertura de cada usuário.
5. Instalação silenciosa `/S` continua igual, com uma opção nova documentada para o DarkOS.

Armadilhas já achadas: gravar `settings.json` antes da primeira abertura faz pular a importação da edição antiga; o instalador elevado pode ser de **outra conta**; não mudar o padrão do Desk no código (`Config::default().on`), porque arquivo estragado volta ao padrão e quem atualiza teria a área de trabalho trocada sem pedir; no DarkOS, `--drivers` não pode abrir o Desk durante a instalação dos drivers.

Pronto quando: instalação nova, atualização da 1.2.7 e silenciosa passam, e quem atualiza não perde nem ganha nada sem ver.

### Fase 3: editor da área de trabalho
O que aparece: botão "Editar área de trabalho", os widgets se soltam e a pessoa arrasta, redimensiona e configura ali mesmo.

1. Formato novo do `desk.json`: versão, identidade por widget, monitor, âncora e posição em grade, tamanho, opções. Conversão do formato atual com cópia de segurança, e chaves desconhecidas preservadas.
2. Modo de edição sobre a própria área de trabalho: arrastar com encaixe e guias, puxar o canto, duplicar, apagar, desfazer e refazer, galeria com prévia viva, teclado completo.
3. Vários do mesmo widget, em qualquer monitor.
4. Painel de detalhes gerado das opções de cada widget: relógio (formatos, fusos, segundos, data, anel, fonte), jogos (da fase 1), máquina (quais sensores, gráfico ou anel), player (visualizador, letra, capa), e assim por diante.
5. Seções: criar, renomear, duplicar e apagar perfis, e quando cada um entra (horário, programa aberto, monitor ligado).
6. Barra, dock e Iniciar editáveis do mesmo jeito: ordem por arraste, lado do dock, tamanho.
7. Animações de entrar, sair e mover com as molas que já existem em `desk_model`, zeradas quando um jogo abre.

Pronto quando: dá para montar uma área de trabalho diferente sem abrir nenhum arquivo, e voltar atrás em tudo.

### Fase 4: sensores e a ficha de cada componente
O que aparece: página "Componentes", uma ficha por peça com desenho, modelo do chip e leituras vivas.

1. Lista de tudo o que o PC tem, a partir da enumeração que já existe na Central de Drivers.
2. Ficha de processador, placa de vídeo, placa-mãe, memória, discos, rede, monitores, áudio, bateria e fonte, com o que falta na seção 2. Fontes: CPUID e tabelas próprias para codinome; ADLX, IGCL e NVAPI ligados ao Monitor; categorias de bateria, fonte e rede ligadas no auxiliar; SetupAPI para a árvore PCIe.
3. Cada valor diz de onde veio; o que não dá para ler mostra `--` e o motivo.
4. Histórico em disco (dias, compacto), comparação, mínimo, média e máximo, alerta em qualquer sensor, exportar relatório.
5. Qualquer sensor vira widget ou bloco da sobreposição.

Pronto quando: os valores batem com o HWiNFO no PC do dono. AMD e Intel ficam "no papel" até alguém confirmar.

### Fase 5: criar widgets do zero
O que aparece: "Novo widget" abre um quadro em branco com blocos.

1. Blocos: texto, número, anel, barra, gráfico, imagem, ícone, lista, botão, relógio, forma. Posição livre ou em linha e coluna.
2. Cada propriedade aceita um valor fixo ou um dado ao vivo (sensor, hora, jogo, música, clima, arquivo, comando do DarkHub), com formato e condição ("vermelho acima de 80 °C").
3. Interação: clique, rolagem, passar o mouse, com ações de uma lista fechada (abrir programa, mudar perfil, controlar música). Nada executa comando livre vindo de pacote de terceiros.
4. Animação por estado, com prévia.
5. Modelos prontos, exportar e importar em um arquivo, e depois o Hub.
6. Luau só se os blocos não bastarem; a decisão fica para o fim desta fase.

### Fase 6: Wallpaper Engine
O que aparece: todos os itens assinados na lista, com a figura e o tipo, funcionando.

| Tipo | Caminho | Precisa do Wallpaper Engine instalado |
|---|---|---|
| Vídeo | o nosso motor (já existe): aceitar subpastas, som, volume, velocidade, ajuste à tela, um por monitor | não |
| Web | WebView2 em processo separado, sem administrador e sem acesso ao disco, com as propriedades do item | não |
| Cena | controlar o Wallpaper Engine da pessoa pela linha de comando oficial (`wallpaper64.exe -control`: abrir, propriedades, listas, pausar em jogo) | sim |
| Aplicativo | não executar: é programa de terceiros. Mostrar o motivo e abrir no Wallpaper Engine | sim |

Desenhar cenas no nosso motor é projeto à parte: formato fechado, muitos efeitos. Referências: `notscuffed/repkg` (MIT) e `Almamu/linux-wallpaperengine` (GPL-3.0). Só com decisão do dono.

### Fase 7: auditoria
Cada fase audita as telas que toca, pelo método de [docs/audit/rust](../audit/rust/README.md). No fim, uma volta completa pelos itens ainda `open`, `VM` e `read only` dos registros, separando o que o GitHub prova do que só o PC do dono prova.

## 4. Riscos

| Risco | O que fazer |
|---|---|
| Driver de sensores (PawnIO) recusado por anti-cheat: há relato com o FACEIT. Convivência com a Integridade de Memória não confirmada | Instalar só com um sim próprio, explicar no instalador, botão de remover, e tudo funciona sem ele com menos leituras |
| Muita coisa ligada pesa e assusta | Medir CPU, memória e FPS com o conjunto recomendado antes de publicar; tudo some quando um jogo abre |
| Converter `desk.json` e perder a área de trabalho de alguém | Cópia antes, teste com arquivos reais de versões antigas, botão "voltar ao anterior" |
| Ícones são marcas de terceiros | Guardar origem e licença de cada um, usar só para identificar o programa |
| A nuvem é Linux: compila a verificação, mas não abre o DarkHub | Testes e instalador no GitHub (Windows), e a prova final no PC do dono |
| Widget ou papel de parede de estranhos | Lista fechada de ações, processo separado, sem administrador |

## 5. Decisões do dono

1. **Ordem das fases.** Proposta: a deste arquivo, porque a 1 e a 2 aparecem rápido e a 3 depende de um formato novo.
2. **Desk ligado de fábrica para todos ou só em instalação nova?** Proposta: só em instalação nova; quem atualiza recebe um convite.
3. **Replay instantâneo, microfone e funções que mudam o Windows já ligados?** Proposta: aparecem no instalador desligados, com aviso, porque um grava a tela e os outros alteram o sistema.
4. **Driver dos sensores no instalador:** chave própria, desligada, com o aviso do anti-cheat? Proposta: sim.
5. **Ícones dos programas:** dentro do instalador (funciona sem internet, alguns MB a mais) ou baixados ao abrir? Proposta: dentro.
6. **Cenas do Wallpaper Engine:** controlar o programa da pessoa agora, e decidir depois sobre desenhar as nossas? Proposta: sim.
7. **Mais idiomas além de português e inglês?** Cada um pede a tradução do aplicativo inteiro. Proposta: começar com os dois.
