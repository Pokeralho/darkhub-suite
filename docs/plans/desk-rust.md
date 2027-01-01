# Plano: DarkHub Desk, a personalização do Windows em Rust

Status (2026-12-29): **fases 0 e 1 prontas; barra, dock e widgets do Eclipse (o visível das fases 2 e 3) no lugar da barra do Windows, testados numa VM do Windows 11.** Faltam os scripts em Luau, o teclado e o leitor de tela na barra, e o uso num PC de verdade com dois monitores. Nome provisório. Vale para **Windows 10 22H2 e LTSC 2021 e Windows 11**. O Windows 10 é preparado pela documentação e **não é testado**, por decisão do dono.

- Maquete interativa do tema padrão: [mockup-eclipse.html](../desk/mockup-eclipse.html) (abra no navegador)
- Tema de exemplo no formato proposto: [darkhub-theme.json](../../rust/desk/themes/pokeralho.eclipse/darkhub-theme.json), [eclipse.wgsl](../../rust/desk/themes/pokeralho.eclipse/eclipse.wgsl), [player.luau](../../rust/desk/themes/pokeralho.eclipse/player.luau)

![Perfil Código do tema Eclipse](../desk/eclipse-codigo.png)

## 1. O que é

Um motor de área de trabalho que desenha papel de parede vivo, barra, dock e widgets, veste as janelas dos programas e troca tudo isso por **temas**, que são pacotes de dados, shaders e scripts. Três ideias seguram o projeto:

1. **Some quando um jogo abre.** É o que os concorrentes fazem pela metade e o que mais importa para o público do DarkHub.
2. **O tema não tem poder sobre o PC.** Quem baixa um tema recebe cores, desenho e script numa caixa fechada, nunca uma DLL.
3. **O Windows sempre volta.** Se o motor cair, a barra do Windows reaparece sozinha.

## 2. Decisões de arquitetura

| Decisão | Por quê |
|---|---|
| Programa separado, `DarkHubDesk.exe`, **sem administrador** | O DarkHub sempre roda como administrador. Código de tema dentro dele seria código de estranhos com esse direito. Separado, uma falha também não derruba nenhum dos dois |
| Barra e dock **próprias**; a barra do Windows é escondida, não alterada | Clonar macOS, GNOME ou KDE alterando a barra do Explorer depende de partes internas que mudam a cada atualização. A própria funciona igual no 10 e no 11 |
| **Direct3D 11 + Windows.UI.Composition**, sem egui, wgpu nem WebView2 no motor | O vídeo decodificado já sai em textura D3D11, sem cópia. Animação de posição e opacidade roda no compositor do Windows, sem gastar CPU nossa. O egui redesenha tudo a cada quadro e serve bem ao app, não a algo ligado o dia inteiro |
| Shaders em **WGSL**, traduzidos por `naga` para HLSL | Uma linguagem só, validada antes de rodar. Provado hoje (seção 14) |
| Scripts em **Luau** primeiro, **WASM** (Rust) depois | Luau recarrega ao salvar, foi feito para rodar código de estranhos e muita gente que joga já conhece do Roblox. WASM entra para quem quer escrever em Rust |
| Manifesto em **JSON** com schema | É o formato que o Hub, o validador e o MCP do DarkHub já usam |
| Injeção no Explorer: **só na última fase, opcional, só código nosso** | É o que quebra com atualização, chama antivírus e conversa mal com anti-cheat |

## 3. Tudo o que foi pedido, e como

Fase entre parênteses. "Fora" quer dizer sem intenção de fazer, com o motivo.

| Pedido | Como | Win 10 | Win 11 |
|---|---|---|---|
| Papel de parede em tempo real (1) | shader WGSL, camadas com paralaxe, partículas, reação à música | sim | sim |
| Papel de parede pré-renderizado (1) | o mesmo shader "assado" em vídeo com repetição sem emenda, tocado pelo decodificador da placa | sim | sim |
| Vídeo e GIF próprios, vídeos do Wallpaper Engine já baixados (1) | leitura dos arquivos locais. As cenas `scene.pkg` ficam fora: formato fechado | sim | sim |
| Widgets (2) | nativos nossos, declarados no JSON ou em Luau | sim | sim |
| Player com letra e visualizador (2) | sessões de mídia do Windows (Spotify, navegador, RizeTune), espectro por captura do som do PC, letra do LRCLIB | sim | sim |
| Barra e dock ao estilo macOS, GNOME, KDE, tiling (3) | superfícies próprias em qualquer borda, por monitor | sim | sim |
| Ícones da bandeja na barra nova (3) | janela que recebe o que os programas mandam à bandeja e repassa ao Windows | sim | sim |
| Barra do Windows transparente, sem trocar de barra (3) | atributo de composição por fora no 10; o 11 precisa da fase 6 | sim | fase 6 |
| Editor visual e temas da comunidade (4) | página no DarkHub, pacotes no Hub | sim | sim |
| Cor da borda e do título, cantos, fundo mica (5) | atributos do DWM aplicados de fora | só título escuro | sim |
| Zonas e organização automática de janelas (5) | mover e dimensionar por regras | sim | sim |
| Animação própria de abrir e minimizar (5) | miniatura viva do DWM numa camada nossa, com a animação original desligada na janela | experimental | experimental |
| Cursor, sons, modo escuro, cor de destaque (1) | ajustes oficiais, com volta | sim | sim |
| Ferramentas tipo PowerToys (5) | só o que falta: lançador, sempre visível, histórico de copiados. OCR, conta-gotas, teclas e AutoClicker já existem no app | sim | sim |
| Estilo do menu Iniciar, Explorador e barra originais (6) | módulo nosso no `explorer.exe`, por versão do Windows | não | opcional |
| Mods nativos de terceiros, como no Windhawk | **Fora.** Uma DLL de estranho pode tudo o que a pessoa pode | | |
| Mexer dentro do `dwm.exe` | **Fora.** Uma falha ali derruba a sessão inteira, e anti-cheats vigiam | | |
| Menu do programa no topo, como no macOS | **Fora por enquanto.** Os programas do Windows não expõem isso de modo uniforme. A barra mostra o programa ativo | | |

Os modelos prontos se chamam pelo que são ("Dock", "Painel", "Mosaico"). Nenhum ícone, fonte ou imagem da Apple, Microsoft ou distribuições vai junto.

## 4. Peças

```
DarkHub.exe (administrador)                DarkHubDesk.exe (pessoa, sem administrador)
  página "Área de trabalho"  ─ arquivos ─>   guarda   decide, vigia e devolve o Windows       (fase 1)
                             ── pipe ──>     cena     papel de parede (morre no jogo)         (fase 1)
  sensores, biblioteca, clipes               scripts  Luau e WASM da comunidade               (fase 2)
                                             casca    barra, dock, widgets, janelas           (fase 3)
```

Os quatro são o mesmo executável com argumentos diferentes. `cena` separada devolve toda a memória de vídeo ao encerrar; `scripts` separado pode travar sem congelar a barra.

**Código novo**, três crates no workspace:

| Crate | Conteúdo |
|---|---|
| `rust/desk/model` | formato do tema, validação, cores, perfis. Sem Windows: tudo testável |
| `rust/desk/engine` | o executável: desenho, casca, cena, scripts, guarda |
| `rust/crates/desk` (`dh_desk`) | a página no DarkHub, com `pages()` como as outras áreas |

**O que já existe e será usado**

| Já existe | Uso |
|---|---|
| `core/src/user.rs` `launch` | abrir o Desk com os direitos da pessoa |
| `core/src/autostart.rs` | modelo para iniciar com o Windows (aqui basta a lista da pessoa, sem tarefa elevada) |
| `core/src/theme.rs`, `core/assets/icons.json` | cores e ícones. Um teste compara o tema Eclipse com `P` para nunca divergirem |
| `crates/clips/src/sound.rs` | captura do som do PC. `hear` é privada hoje: a parte de escuta sobe para um módulo comum |
| `crates/clips` (`ff.rs`, escolha do codificador) | assar o papel de parede em vídeo |
| `crates/games` (`library`, `overlay`, `playtime`) | capas, última sessão, qual jogo está aberto |
| `crates/network/src/hub` | instalar, assinar, revisar e atualizar pacotes |

O motor **não** depende de `dh_core`, que traz o egui inteiro; o `DarkHub.exe` tem 92 MB.

**Na fase 1 não há pipe.** A página escreve `desk.json`, o motor escreve `desk\state.json`, cada arquivo com um dono só, e uma mensagem sem conteúdo avisa que algo mudou. É menos código e nada para um programa estranho pedir. O pipe entra na fase 2, com os widgets.

**O pipe (fase 2).** Criado pelo DarkHub, só para a conta da pessoa, sem acesso remoto. Qualquer programa dela consegue falar nele, então ele só aceita o que é inofensivo: ler sensores e a biblioteca, abrir uma página, abrir um jogo **pelo id da biblioteca**, salvar clipe e os mesmos interruptores que já estão no menu da bandeja (`nav::switches`). Nunca um caminho, um comando ou um ajuste do Otimizador. Com o DarkHub fechado, o Desk lê CPU, RAM e rede sozinho e mostra `--` no resto.

## 5. Papel de parede

- **Windows 11 24H2 em diante:** janela em camadas dentro de `Progman`, logo abaixo dos ícones. Neste PC (26H2, 26300) a estrutura já é essa. **Windows 10 e 11 mais antigos:** o caminho clássico, atrás de `WorkerW`. O motor detecta pela estrutura das janelas, não pelo número da versão.
- **`mode: auto`** escolhe: vivo com placa dedicada e na tomada; assado em placa fraca; parado sem driver de vídeo, na bateria, em alto contraste e em sessão remota.
- **Assar:** o tema declara o período em que tudo se repete. O vídeo sai em H.264, porque HEVC e AV1 podem exigir extensão da loja. O tom quase preto ganha ruído ao exibir, senão aparecem faixas. O vídeo sai a 30 quadros e nele o relógio do Eclipse fica parado em 10:09: ele se repete, a hora não.
- **Um quadro parado vira o papel de parede oficial do Windows.** Assim o início da sessão, uma falha ou um jogo mostram a mesma imagem, sem tela preta.
- Só desenha o que se vê: monitor coberto por janela maximizada para de desenhar.

## 6. Barra, dock e volta garantida

- Cada superfície é uma janela nossa que reserva espaço pela API oficial de barras. Tem prévia ao passar o mouse, lista de janelas, arrastar, fixar, avisos, vários monitores com escalas diferentes e um em pé.
- Central de ações, ajustes rápidos e menu Iniciar continuam sendo os do Windows, abertos pela nossa barra. O Explorer segue rodando.
- **Devolver o Windows:** antes de esconder a barra, o estado vai para o disco. A guarda espera a casca terminar e, se foi queda, mostra a barra original e tenta de novo. Três quedas em um minuto desligam o Desk com aviso.
- Saídas de emergência: atalho global, Shift durante o início da sessão, botão no DarkHub e `--give-back` no desinstalador, que já existe para a baixa latência.
- O instalador precisa fechar e reabrir o Desk ao atualizar, com a barra do Windows de volta no meio.

## 7. Janelas

- Regras por programa e classe, aplicadas quando a janela aparece, sem ficar perguntando ao sistema.
- Bordas e cantos por fora só existem no Windows 11. No 10 fica o modo escuro do título; bordas desenhadas por cima viram opção, porque custam desempenho.
- Janelas de administrador não aceitam ordens do Desk. O Windows garante isso e não será contornado; elas ficam com o visual padrão. O DarkHub, que é uma delas, desenha a própria borda.
- O Otimizador já mexe em animação e transparência. O Desk passa pelo mesmo registro de desfazer, senão os dois brigam pelos mesmos valores.

## 8. Criar com código

| Nível | Para quem | Arquivo |
|---|---|---|
| 1. Editor visual | todos | nenhum |
| 2. Tema | quem mexe em JSON | `darkhub-theme.json` |
| 3. Shader | papel de parede e visualizador | `.wgsl` |
| 4. Script | widgets com lógica | `.luau` |
| 5. Módulo | cálculo pesado, em Rust | `.wasm` |

- **Um widget é uma função que devolve a tela.** Só roda quando algo que ele escuta muda. Espectro, animações e progresso são do motor: script nenhum roda a cada quadro.
- **Salvou, atualizou.** `darkhub desk dev <pasta>` recarrega sozinho e mostra erros com linha. O MCP ganha as mesmas ações, para o Claude escrever temas e ver o resultado.
- **Permissões** à vista antes de instalar: `media.read`, `media.control`, `audio.spectrum`, `sensors`, `darkhub.read`, `darkhub.actions`, `git.read`, `ports.read` e `network` só com os endereços declarados. Nunca arquivos, processos, teclado ou captura da tela.
- **Limites por script:** 8 MB e 50 ms por chamada. Quem passa é parado e o widget mostra o erro. Shader que estoura o tempo da placa volta para a imagem parada.
- **Pacotes grandes:** o limite atual do Hub (512 KB por pacote, 2 MB por extensão) não serve para vídeo e fontes. Tema com mídia vira um arquivo `.dhtheme` com hash e assinatura, o que exige mudança também no servidor do Hub.

## 9. Tema padrão: Eclipse

A marca do DarkHub é o relógio: a esfera dá a volta em 12 horas, o anel é mais fino onde ela está e a íris acorda em vermelho quando há música. O resto é grafite com uma luz marfim, como o app.

| Perfil | Esquerda | Centro | Direita |
|---|---|---|---|
| **Código** | repositórios (sem o estado do CI, ainda), portas em uso | relógio, letra, player | CPU, GPU e RAM, últimos copiados |
| **Jogo** | continuar jogando, última sessão | relógio, player | placa de vídeo (faltam overlay, clipe e baixa latência) |
| **Foco** | nada | relógio | nada |

- Barra fina no topo, dock flutuante embaixo com ampliação, a esfera como sinal de programa aberto.
- Os perfis trocam por clique, atalho ou regra: abrir o editor chama Código, ligar o controle chama Jogo.
- Outros widgets da casa, desligados: servidores do DarkHub SSH, bots do Anteiku, downloads, discos, FPS no segundo monitor, temporizador, notas.
- O RizeTune entra como qualquer player. Uma ligação própria para letra por palavra fica para depois.

![Perfil Jogo do tema Eclipse](../desk/eclipse-jogo.png)

## 10. Modo jogo e metas

Quando um jogo ocupa um monitor, `cena` encerra, os scripts param, as superfícies daquele monitor somem e todos os monitores ficam com a imagem parada, que é do Windows: zero quadros nossos. Um jogo é reconhecido por ocupar o monitor inteiro **e** estar numa pasta de jogos ou na lista de jogos do próprio Windows; navegador e player de vídeo nunca contam.

São **metas a medir**, não promessas. A referência é um PC com RTX 5060 e dois monitores.

| Situação | CPU | GPU | Memória |
|---|---|---|---|
| Parado, papel de parede assado | até 0,3% | até 2% | até 150 MB no total |
| Papel de parede vivo a 30 fps | até 0,5% | até 5% | até 200 MB |
| Jogo aberto | até 0,1% | 0 quadros | até 60 MB, sem memória de vídeo da cena |

- Dock: nenhum quadro perdido na taxa do monitor. Início: superfícies na tela em até 1 s depois de o processo abrir.
- O FPS de um jogo com o Desk ligado e desligado precisa ficar dentro da variação normal. O benchmark do DarkHub mede isso antes de cada versão. Passou da meta, não sai.

## 11. Windows 10 e 11

| Assunto | Windows 10 (19044, 19045) | Windows 11 |
|---|---|---|
| Papel de parede, widgets, barra, dock, player, temas | igual | igual |
| Vidro desfocado | recorte já desfocado do nosso papel de parede | também o desfoque real do que está atrás |
| Cantos, borda e cor do título de outros programas | não existe | sim (22000 em diante) |
| Fundo mica em outros programas | não existe | sim (22621 em diante) |
| Estilo da barra original | transparência (não testada) | fase 6: por fora não funciona |

Um tema declara `windows.min` e o que não existe é ignorado com aviso na prévia.

### Preparo do Windows 10, só no papel

Decisão do dono em 29/12/2026: não testar no Windows 10, só deixar pronto. Tudo abaixo vem da documentação da Microsoft ou do código, sem confirmação numa máquina com Windows 10.

| Peça | Existe desde | No Windows 10 |
|---|---|---|
| Dock e superfícies: `DesktopWindowTarget`, molas, cantos | 1803, 1709 e 1809 | igual |
| Sessões de mídia, para o player | 1809 | igual |
| Som do PC inteiro, para o espectro | já usado nos clipes | igual. Som de **um só programa** exige a build 20348: não usar como base |
| Escala por monitor | 1703 | igual |
| Janela em camadas dentro de outra | Windows 8, com manifesto | não é usada no 10; o manifesto do Desk declara o 10 e o 11 mesmo assim |
| Título escuro em outros programas | documentado só na 22000 | o mesmo número costuma valer desde a 2004; se recusar, fica como está |
| Cantos, borda e cor do título | 22000 | não é pedido ao Windows |
| Fundo mica | 22621 | não é pedido ao Windows |
| Relógio do compositor (`DCompositionWaitForCompositorClock`) | 22000 | carregar em tempo de execução ou não usar; importado direto, o programa nem abre no 10 |
| Fontes Segoe UI Variable e Segoe Fluent Icons | vêm com o 11 | temas da casa usam fonte e ícones próprios; em tema de fora, a prévia avisa e troca por Segoe UI |
| Ajustes rápidos e avisos | painéis separados no 11 | um só, a Central de Ações; o botão da nossa barra muda junto |

Regras que valem no código, já aplicadas em `rust/desk/proof`:

- **Área de trabalho pela estrutura, nunca pela versão** (`win.rs`): ícones dentro de `Progman` elevado, ou `WorkerW` logo após os ícones. Qualquer outra forma fica só com a imagem parada, pela função oficial.
- **No caminho clássico a janela é comum**, sem camadas, e ao sair pede que o `WorkerW` se pinte de novo, senão pode sobrar o último quadro.
- **Efeito de janela pela build**, numa tabela com teste para 19041, 19044, 19045, 22000, 22621 e 26300.
- **Nenhuma função exclusiva do 11 importada direto.** Conferi a lista de importações do programa de prova: a mais nova da lista é de 1709. Essa conferência vira teste do `DarkHubDesk.exe`.
- **Se o Explorer reiniciar**, a janela dentro do `WorkerW` morre com ele: criar de novo ao receber `TaskbarCreated`, nos dois Windows.

**Autoteste no lugar do laboratório.** Ao ligar pela primeira vez num PC, o Desk esconde a barra por alguns segundos, confere espaço reservado, volta da barra e lugar atrás dos ícones, e só então fica ligado. Se algo falhar, devolve tudo, desliga só aquela parte e mostra um relatório que a pessoa pode copiar. No Windows 10 a página diz **"experimental"** até haver relatos de uso.

## 12. Segurança e licenças

- **Anti-cheat:** fases 1 a 5 não injetam nada, não usam gancho global de teclado e não tocam em processos de jogos. Na fase 6, só o `explorer.exe`.
- **Assinatura digital:** `DarkHub.exe` e o instalador **não são assinados hoje**. Um programa que mexe na barra e inicia com o Windows atrai mais antivírus e SmartScreen. Recomendo resolver antes da fase 3; é obrigatório para a 6.
- **Letras:** a busca envia título, artista, álbum e duração ao LRCLIB. Vem desligada e pergunta na primeira vez. Os documentos do serviço não dizem a licença das letras, então elas só são exibidas e guardadas neste PC, nunca vão em pacotes.
- **Código dos outros:** o DarkHub era MIT até a 1.2.3 e agora é GPL-3.0. Windhawk, TranslucentTB, Lively e GlazeWM são GPL, Seelen-UI é AGPL e o komorebi não permite redistribuir. Servem de estudo de comportamento, sem copiar código. PowerToys, MicaForEveryone, tacky-borders e `systray-util` são MIT e podem ser aproveitados com o crédito.

## 13. Fases

Cada fase sai utilizável, desligada por padrão. Tamanho relativo: P, M, G.

| Fase | Entrega | Termina quando |
|---|---|---|
| **0. Provas** (P), **concluída** | programas de teste descartáveis: papel de parede, dock com Composition, esconder e devolver a barra, bandeja, pipe | cada item funciona no 11 e está preparado no papel para o 10. A barra volta depois de matar o processo à força |
| **1. Base e papel de parede** (G), **feita, em uso de teste** | os três crates, guarda, autoteste, modo jogo, vivo, assado, vídeo, ajustes oficiais, página com liga e desliga | metas da seção 10 medidas; uma semana de uso sem queda |
| **2. Widgets e player** (G), **em parte**: os do Eclipse são nativos; faltam Luau e permissões | layout, texto, Luau, permissões, widgets da casa, letra e espectro | tema Eclipse roda igual à maquete, menos a dock e a barra; script malicioso de teste é contido |
| **3. Barra e dock** (G), **adiantada a pedido do dono**: faltam teclado, leitor de tela, dois monitores conferidos e as cem trocas (30 feitas) | superfícies, bandeja, prévias, vários monitores, modelos prontos | cem trocas de barra e quedas forçadas sem perder a barra do Windows |
| **4. Temas e editor** (M) | editor visual, `.dhtheme`, Hub, MCP, guia para criadores | uma pessoa de fora publica um tema só com o guia |
| **5. Janelas** (M), **começada a pedido do dono**: cantos, linha, título e exceções | regras, bordas, zonas, mosaico, lançador, animações experimentais | regras não atrasam a abertura das janelas de modo perceptível |
| **6. Avançado** (G) | WASM para Rust; estilo do Explorer no Windows 11, opcional | versão desconhecida do Windows desliga sozinho o estilo do Explorer |

O dono recusou a fase 1 sozinha em 29/12/2026: só com papel de parede e modo escuro, a barra do Windows continuava igual e nada parecia ter mudado. Por isso barra, dock e widgets vieram antes dos scripts, e a primeira versão pública é a que já traz os três.

**Em toda fase:** testes no Windows 11 e, para o 10, tabela de versões, formas de área de trabalho simuladas e conferência das importações; pt-BR e en-US, entrada no guia (`core/src/guide`), volta registrada antes de mudar, `npm run map`, teclado, leitor de tela, alto contraste e animações reduzidas.

**Testes:** formato, regras e perfis são funções puras. Desenho é comparado por imagem fora da tela, como o `--shot`. Esconder barra, bandeja e início de sessão só em VM, com `only_in_vm()`. Matar cada processo em cada estado faz parte da rodada.

## 14. O que já foi provado hoje, e o que não foi

Provado neste PC (Windows 11 26H2, 26300.10251), sem mudar nada nele:

- `eclipse.wgsl` passa na validação do `naga` 31 em cerca de 1 ms, vira HLSL e compila no `d3dcompiler_47` como `vs_5_0` e `ps_5_0`. A maquete usa esse mesmo shader, traduzido para WebGL.
- `player.luau` roda no Luau (`mlua` 0.12) contra uma API de papel: 3,7 µs por chamada. Laço infinito cortado em 51 ms, estouro de 8 MB barrado. O programa de teste, com `naga` e Luau, tem 3,7 MB.
- Um programa comum, sem administrador, muda canto, borda, cor do título, fundo e transição da janela de **outro** processo: todas as chamadas devolveram sucesso. O efeito visual não foi conferido.
- Um programa sem pacote consegue abrir o gerenciador de sessões de mídia do Windows. Nenhuma música foi lida.

### Fase 0: provada no Windows 11

Programa descartável em `rust/desk/proof` (não vai no instalador). Rodado sem administrador numa VM do Windows 11 (26300), em 29/12/2026. O custo da placa foi medido neste PC, fora da tela. A coluna do Windows 10 é o que se **espera** pela documentação; nada ali foi rodado.

| Prova | Windows 11 | Windows 10, no papel |
|---|---|---|
| Papel de parede vivo atrás dos ícones | passou, com o shader do Eclipse; ao sair, a imagem original volta | caminho clássico escrito, atrás do `WorkerW` |
| Dock com Composition | passou; molas em 10 ícones custaram 0,26% de um núcleo e 8 MB | todas as funções existem desde a 1809 |
| Barra nossa no lugar da do Windows, com espaço reservado | passou | mesma função oficial e mesmas janelas |
| Barra do Windows volta depois de matar o processo à força | passou, pela guarda | não depende da versão |
| Bandeja | passou: a janela intermediária recebe os ícones e o Windows continua recebendo tudo | mesma mensagem; é o item mais incerto |
| Pipe com o DarkHub administrador | passou: programa comum entra, programa de baixa confiança não; caminho e comando são recusados | não depende da versão |
| Vestir a janela de outro programa | passou: título, borda e cantos mudaram na tela | só o título escuro |
| Barra original transparente, por fora | **não funciona**: o Windows aceita a ordem e nada muda | técnica conhecida, mas não documentada |

Depois da rodada na VM, a escolha do lugar atrás dos ícones foi reorganizada para o Windows 10. O caminho do 11 continua igual no código, mas não foi rodado de novo.

Custo do shader na RTX 5060: 0,06 ms por quadro em 1080p, 0,11 ms em 1440p e 0,24 ms em 4K, ou 0,2% a 0,7% da placa a 30 fps. O processo ficou em cerca de 0,4% de um núcleo; a memória foi de 69 MB em 1080p a 162 MB em 4K, já com a cópia usada na conferência.

O que as provas mudam na fase 3:

- **O espaço reservado pode se perder**, ao esconder a barra e quando o Explorer reinicia. O Desk precisa conferir a área de trabalho e registrar a barra de novo, tirando o registro antigo antes. Com isso ela voltou sozinha nos testes.
- **Depois de reiniciar, o Explorer mostra a barra dele algumas vezes.** É preciso esconder de novo a cada uma.
- **Se casca e guarda morrerem juntas**, a barra do Windows só volta no próximo início do Desk ou com `restore`. Falta uma terceira via: o DarkHub também confere a dívida quando abre.
- **Pedir os ícones de novo mexe com todos os programas abertos.** Fazer isso uma vez por início, não a cada ajuste.

**Ainda não provado:** tudo no Windows 10, por decisão; vários monitores; quadros perdidos da dock numa placa de verdade; um dia inteiro ligado.

### Fase 1: implementada e testada no Windows 11

Código em `rust/desk/model`, `rust/desk/engine` e `rust/crates/desk`. Rodado sem administrador numa VM do Windows 11 (26300), em 29/12/2026, com um monitor e sem placa de vídeo.

| Teste na VM | Resultado |
|---|---|
| Autoteste, depois Eclipse ao vivo atrás dos ícones | passou nos seis itens; no ar em 7 s |
| Vídeo pronto feito e tocado; GIF da pessoa convertido e tocado | passou |
| Janela em tela cheia, de uma pasta de jogos | cena encerra em 2 s e volta 3 s depois de fechar |
| Explorer morto à força | a cena volta sozinha |
| Guarda morta à força | nada fica rodando |
| Cena derrubada três vezes em um minuto | desliga tudo, devolve o Windows e não volta no próximo início |
| Desligar, e `DarkHub.exe --give-back` do desinstalador | tema, cor, 13 ponteiros, 8 sons e papel de parede idênticos aos de antes |
| Pessoa troca o papel de parede com tudo ligado | a escolha dela fica ao desligar |
| Sessão bloqueada | cena encerra |
| DarkHub administrador acorda o Desk | guarda e cena rodam sem administrador, e seguem com o DarkHub fechado |

Medidas neste PC (RTX 5060, 2560x1440), **fora da tela**, 10 s cada, só a cena e um monitor:

| Situação | CPU | GPU | Memória só dela |
|---|---|---|---|
| Ao vivo, 30 fps | até 0,08% | 0,3% | 11 MB |
| Vídeo pronto, 30 fps | 0,09% a 0,26% | 0,6% a 0,7%, sem contar o decodificador | 52 MB |
| Jogo aberto (só a guarda, na VM) | 0,00% | 0 quadros | 2 MB |

A memória é a do Gerenciador de Tarefas. A reservada chega a 189 MB com vídeo. O vídeo pronto nasceu a 60 quadros e passava da meta de CPU (até 0,55%); por isso saiu a 30.

O que os testes mudaram: sem driver de vídeo o modo automático fica parado, porque o processador gastava 28% a 45% desenhando; e o Destaque do Windows não tem função oficial para ser religado, então a imagem volta e a página avisa a pessoa.

**Falta:** a semana de uso; medir na tela, com os dois monitores; FPS de um jogo com o Desk ligado e desligado; monitor trocado com tudo ligado; o instalador completo com o `DarkHubDesk.exe`; tudo no Windows 10, por decisão. Lá, o teste `rust/desk/engine/tests/imports.rs` recusa qualquer função nova sem versão conferida.

### Barra, dock e widgets do Eclipse: testados no Windows 11

![Na VM do Windows 11, com dados de verdade](../desk/vm-codigo.png)

Código em `rust/desk/engine/src/shell` e `rust/desk/engine/src/taskbar.rs`. Rodado numa VM do Windows 11 (26300) em 29/12/2026, um monitor de 1280x800, sem placa de vídeo. `DarkHubDesk.exe picture <png> <largura> <altura> <perfil>` desenha a área de trabalho inteira fora da tela, com dados de exemplo.

| Teste na VM | Resultado |
|---|---|
| Barra em cima e dock embaixo no lugar da barra do Windows | passou; janela maximizada para entre as duas |
| Iniciar, ajustes rápidos e avisos, por clique | abrem os do Windows |
| Prévias, menu do botão direito, ampliação, Win+D | passou; no Win+D os widgets ficam à vista |
| Código, Jogo e Foco; barra única; ícones da área de trabalho à vista; dock que se esconde | passou |
| Widgets com dados de verdade: Git, porta 5173, copiados, CPU e RAM, última sessão, player com o som do PC | passou |
| Janela em tela cheia | barra, dock e widgets saem, e voltam depois |
| Casca morta à força | barra do Windows de volta em 0,4 s, e a nossa em seguida |
| Casca derrubada três vezes em um minuto | fica a barra do Windows, até a pessoa mudar algo na página |
| Guarda morta à força | a casca devolve a barra e sai |
| As duas mortas juntas | a barra só volta com `give-back` ou no próximo início |
| Explorer morto à força | a barra e a dock ficam, a dele continua escondida |
| Ctrl + Alt + Shift + D | barra do Windows na hora; o papel de parede segue sem piscar |
| Trinta trocas seguidas entre as três barras | nenhuma falha, e o papel de parede nem reiniciou |
| DarkHub administrador liga tudo; `--give-back` do desinstalador | a casca roda sem administrador e segue com o DarkHub fechado; nada sobra |
| Desligar | espaço das janelas, estado da barra, tema e papel de parede iguais aos de antes |

Custo da casca na VM: 0,03% do processador parada, 1,5% com música (tudo desenhado pelo processador, sem placa) e 16 MB.

O que a VM mostrou e foi corrigido:

- O pedido de espaço ao Explorer passava pela nossa janela da bandeja, que tem a mesma classe, e se perdia: janelas maximizadas iam para trás da dock.
- Ler a área de transferência no mesmo instante da cópia fazia **a cópia de outros programas falhar**. Agora espera 0,4 s.
- O Explorer anota no registro que a barra se esconde sozinha, mas não anota quando isso acaba: depois de desligar, a barra da pessoa passaria a se esconder no próximo início. A devolução agora acerta `StuckRects3`.
- Trocar de barra reiniciava o papel de parede.

**Falta provar:** um PC de verdade, com placa e **dois monitores**; ícones da bandeja de vários programas; a capa da música no player; a letra, que precisa de internet e do sim da pessoa. **Falta fazer:** teclado e leitor de tela na barra e na dock (só os menus têm teclado), Luau, estado do CI, botões de overlay, clipe e baixa latência no perfil Jogo.

### Menu Iniciar próprio, íris por faixa, Eclipse marfim e entrada com o Windows: testados no Windows 11

Pedidos do dono em 29/12/2026, testados por clique, teclado e reinício na VM (1280x800, um monitor, sem placa de vídeo).

- **Menu Iniciar** (`shell/start.rs`, `view.rs`): abre sobre a dock ou sobre o botão da barra, pelo clique e pela tecla Windows. Fixos e mais usados, todos os programas (`shell:AppsFolder`), busca de programas (também pelo nome do arquivo: `note` acha o Bloco de notas), páginas de Configurações, comandos, arquivos e web, e energia. As outras combinações seguem do Windows, menos Win+E, que abre o explorador próprio (abaixo). O menu do Windows continua no botão direito do botão. Com um programa em administrador na frente, a tecla Windows abre o do Windows: um programa sem administrador não vê essa tecla.
- **Íris** (`ear.rs`, `eclipse.wgsl`): 48 faixas do som, cada agulha segue a sua. Só escuta quando há som.
- **Marfim**: `tones` no tema; o motor junta a cor à chave do cache.
- **Borda clara nas janelas**: saiu a clara; no lugar veio "Janelas dos programas" (abaixo), com linha escura.
- **Partida**: guarda em 40 ms e barras em cerca de 0,6 s na VM (a primeira vez, 2,3 s). A resposta da placa e o sombreador compilado ficam guardados.
- **Com o Windows**: tarefa agendada sem administrador no logon, no lugar da lista Run (que fica de reserva). Ao filmar a tela num reinício, a tela de boas-vindas passou direto para a área do DarkHub, sem a barra do Windows aparecer. O Explorer continua carregando por baixo: o shell do Winlogon não é trocado.
- **Custo** (RTX 5060, 2560x1440, fora da tela): 0,055 ms por quadro, 0,33% da placa, 69 MB.
- **Achados e corrigidos na VM**: dois fios gravavam `bar.json` ao mesmo tempo (a barra caía e voltava 2 s depois); depois de uma queda de energia o papel de parede do DarkHub ficava ao desligar; a janela do DarkHub abria debaixo da barra de cima; o mouse parado tirava a escolha do teclado no menu.

**Falta provar**: dois monitores (o laço de reinício visto no PC do dono foi corrigido e só tem teste de unidade), consumo com placa de verdade na tela, Windows 10.

### Janelas no tom do tema e explorador próprio

Pedidos do dono em 29/12/2026. Testados por clique e teclado na VM do Windows 11 (1280x800, sem placa de vídeo): título no tom do tema, renomear, Lixeira, desfazer, copiar, colar, arrastar dentro, para o explorador do Windows e dele para cá, lista e grade, 4.652 itens abertos, 110 MB de memória, 0,00 s de processador em 10 s parado. Ao desligar, nenhuma diferença no Windows. **Falta provar:** cantos redondos e a linha acesa (a VM sem placa desenha tudo reto), dois monitores, telas com escala, o instalador e o Windows 10.

- **Janelas** (`dress.rs`): cantos (redondos, pequenos, retos), linha em volta (discreta, acesa na janela em uso, nenhuma) e barra de título na cor do tema, pelos atributos oficiais do DWM. Nada entra nos programas. Ficam de fora os jogos, a lista de exceções e o Windows 10, que não tem esses atributos. Ao desligar, cada janela volta ao padrão do Windows. Programas que desenham o próprio título ficam com o deles, e as janelas de administrador não aceitam a mudança.
- **Explorador** (`rust/files`, `DarkHubFiles.exe`, sem administrador): abas, caminho clicável que vira endereço, busca na pasta e nas de dentro, lista e grade com miniaturas, painel de detalhes com trecho de texto e tamanho da pasta, ramo do git, fixadas, discos, copiar, mover, renomear, Lixeira e desfazer pelo próprio Windows (`IFileOperation`), arrastar dentro dele e de e para outros programas, menu do Windows em "Mais opções", Terminal e VS Code. Uma janela só: abrir outra pasta vira aba.
- **Compactados** (`files/src/pack.rs`): extrair aqui, na pasta com o nome do arquivo ou em outra, e compactar em ZIP ou 7z, com ou sem senha. Quem faz é o 7-Zip oficial que vai junto (`files/fetch-7zip.ps1`), depois o instalado no PC e, sem nenhum, o `tar` do Windows. Sai numa pasta à parte e só então vai para o lugar, com o Windows perguntando sobre o que já existe. A marca de "veio da internet" passa para o que foi extraído. A senha nunca vai na linha de comando.
- **Organização**: seis modos de exibição, classificar e agrupar por nome, data, tipo e tamanho, guardados por pasta. Ocultos e extensões sempre à vista (nome comprido perde o meio, nunca o fim), e programa com nome de imagem ou documento fica em vermelho.
- **Ligação** (`shell/swap.rs`): qualquer pasta que o Windows abrir vem para ele: dock, Iniciar, Win+E (também com um programa em administrador na frente, quando a tecla não chega até nós), área de trabalho e "mostrar na pasta", já com o arquivo escolhido. O Desk ouve a janela do Explorer nascer, deixa transparente, lê onde está e só a fecha quando a nossa está na tela. Nada muda no registro. Lixeira, Painel de Controle e compactados ficam no do Windows; se o nosso não abrir em 12 s, a janela do Windows volta e ele assume por 2 minutos. Janelas do Explorer abertas antes de ligar ficam como estão.
- **Custo**: 100 mil arquivos numa pasta custam cerca de 2 ms por quadro no teste, porque só o que aparece é desenhado.

## 15. Riscos

| Risco | Resposta |
|---|---|
| Windows 10 sem teste | autoteste ao ligar, volta garantida, aviso de experimental e cada parte desligável sozinha |
| Atualização do Windows muda a estrutura da área de trabalho | detectar pela estrutura; sem certeza, só a imagem parada. Testar as versões de prévia |
| Ícones da bandeja incompletos ou ordem de registro | pedir de novo aos programas; manter acesso à bandeja original |
| Escopo grande demais | fases independentes; a 5 e a 6 podem nunca acontecer sem prejudicar o resto |
| Conflito com Wallpaper Engine, Windhawk, ExplorerPatcher ou StartAllBack | detectar e avisar, sem fechar nada dos outros |
| Tema bonito e pesado | a prévia mostra o custo medido; o editor recusa passar da meta sem aviso |

## 16. Decisões do dono

| Pergunta | Recomendação |
|---|---|
| Nome | **Quinque**: no universo dos outros serviços, a ferramenta forjada a partir de outra coisa. Em código fica `desk`, então trocar não custa nada |
| O tema Eclipse segue a maquete? | aprovar ou marcar o que mudar antes da fase 2 |
| Certificado de assinatura | sim, antes da fase 3 |
| Fase 6, estilo do Explorer | decidir só depois da 3, se a barra própria não bastar |

## Fontes

- Papel de parede no 24H2: [Lively #2074](https://github.com/lively-community/lively/issues/2074) (relato de terceiros) e a estrutura medida neste PC
- Injeção e jogos: [Windhawk](https://github.com/ramensoftware/windhawk/wiki/Injection-targets-and-critical-system-processes)
- Bandeja: [systray-util](https://docs.rs/crate/systray-util/latest/source/README.md)
- Letras: [LRCLIB](https://lrclib.net/docs.md), com limite de pedidos por minuto e identificação do programa
- Mídia: [GlobalSystemMediaTransportControlsSessionManager](https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager), Windows 10 1809 em diante
- Versões mínimas: [DesktopWindowTarget](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.desktop.desktopwindowtarget), [CompositionGeometricClip](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositiongeometricclip), [captura de som por programa](https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ne-audioclientactivationparams-audioclient_activation_type), [relógio do compositor](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-dcompositionwaitforcompositorclock), [estilos de janela](https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles)
- Janelas: [DWMWINDOWATTRIBUTE](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute)
- Licenças: páginas dos repositórios de [TranslucentTB](https://github.com/TranslucentTB/TranslucentTB), [komorebi](https://github.com/LGUG2Z/komorebi), [GlazeWM](https://github.com/glzr-io/glazewm), [Seelen-UI](https://github.com/eythaann/Seelen-UI), [PowerToys](https://github.com/microsoft/PowerToys), [MicaForEveryone](https://github.com/MicaForEveryone/MicaForEveryone), [tacky-borders](https://github.com/lukeyou05/tacky-borders)
