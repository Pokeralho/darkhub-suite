# Plano: DarkHub VRAM, texturas altas em 4K numa placa de 8 GB

Status (2027-01-01): **só plano, nada foi construído nem medido num jogo.** Nome provisório.

Máquina de referência: RTX 5060 8 GB, driver 621.47, Ryzen 7 5700, 32 GB de RAM, placa ligada em **PCIe 3.0 x8** (a placa aceita 5.0, o PC entrega 3.0).

## 1. Resposta curta

- **NTC universal, em qualquer jogo pronto, não é viável.** O modo que economiza VRAM exige trocar os shaders do jogo e recomprimir as texturas por material (seção 2).
- **O objetivo é atacável por outro caminho:** uma camada D3D12 que guarda na VRAM só os níveis de textura que cabem e deixa o resto na RAM, trazendo de volta quando há folga. É isso que este plano constrói.
- **O NTC vira uma trilha de laboratório, um jogo por vez**, e só entra no produto se os números justificarem.
- **Textura é só parte da VRAM.** Em 4K também pesam os alvos de renderização, a geometria e o ray tracing, que nem o NTC nem esta camada reduzem. Para esses, o que ajuda é o DLSS, que o DarkHub já gerencia.

## 2. Por que o NTC não entra sozinho num jogo

O SDK (v0.10.1 beta) tem três modos. Números da NVIDIA para um conjunto de texturas 2K:

| Modo | Disco | VRAM | Serve aqui? |
|---|---|---|---|
| BCn, o que os jogos usam hoje | 12 MB | 12 MB | referência |
| NTC On Load | 2,5 MB | **12 MB** | não: vira BCn ao carregar, só economiza disco |
| NTC On Sample | 2,5 MB | **2,5 MB** | sim, mas exige mudar o jogo |
| NTC On Feedback | 2,5 MB | só os blocos visíveis, até 6x menos, mais o próprio NTC | sim, mas exige mudar o jogo |

O que impede o On Sample de ser universal:

1. **Shader.** O jogo lê a textura com uma instrução da placa. O NTC troca isso por uma rede neural dentro do shader, com outros dados de entrada. Seria preciso reescrever o DXIL de cada shader de material.
2. **Agrupamento.** O ganho vem de comprimir juntos cor, normal, rugosidade etc. do mesmo material (9 a 10 canais). Quem sabe quais texturas formam um material é o jogo.
3. **Filtragem.** O NTC devolve um texel sem filtro. Precisa de filtragem estocástica e de DLSS ou outro denoiser para limpar o ruído.
4. **Treino.** Cada material é comprimido antes, fora do jogo. Com streaming, a camada vê texturas chegando em pedaços e sem nome.
5. **Maturidade.** O caminho acelerado do DX12 (LinAlg) pede Modo de Desenvolvedor, e a NVIDIA escreve para não lançar produto com ele. O caminho liberado no DX12 é o mais lento.
6. **Licença.** O SDK proíbe uso que o sujeite a uma licença de código aberto (item 4.e), e o DarkHub é GPL-3.0. Nada do NTC entra no repositório ou no instalador sem resolver isso.

## 3. Correções ao texto de partida

| O texto diz | Na prática |
|---|---|
| Descartar o Mip 0 corta 75% "sem que o jogo saiba" | Os 75% daquela textura estão certos. Mas o jogo continua copiando para os índices antigos, então todas as cópias, barreiras e views precisam ser remapeadas. Em textura *placed*, comum em motores modernos, o heap já foi reservado no tamanho cheio e **a economia é zero** |
| Chamar `Evict` em recursos secundários ao chegar em 7,2 GB | A GPU não pode tocar em algo despejado. A camada não sabe o que o próximo quadro usa, e só dá para despejar o heap inteiro |
| Ler o orçamento com `QueryVideoMemoryInfo` | Certo, mas ele responde só pelo **processo que chama**. Precisa rodar dentro do jogo |
| Forçar LOD Bias reduz o uso | Muda qual nível é lido, não o que está alocado |
| NTC roda "sem ocupar a VRAM" | Ocupa menos: os dados comprimidos e os pesos ficam na VRAM |

## 4. Já existe algo assim?

[UniversalTextureDownscaler](https://github.com/RoseEden30/UniversalTextureDownscaler) (o README diz MIT) descarta os maiores mips na criação, em D3D11, D3D12 e Vulkan. É a melhor base de estudo e de comparação. Limites que ele mesmo declara: não economiza em texturas *placed*, não atua em texturas virtuais, erra com DirectStorage e corrompe HITMAN 3. Também é fixo: a textura perde qualidade mesmo com VRAM sobrando.

Não encontrei nenhum projeto que coloque NTC num jogo pronto.

## 5. A ideia central: residência dinâmica

Em vez de encolher a textura para sempre:

1. O jogo pede uma textura 4K. A camada cria uma **reserved resource** com o mesmo tamanho, formato e mips. O jogo enxerga exatamente o que pediu, então não há índice para remapear.
2. A memória real vem de um **pool nosso**, em blocos de 64 KB ligados a cada mip.
3. A textura chega inteira, pelo caminho normal do jogo.
4. Quando o orçamento aperta, a camada **copia o mip maior para a RAM**, limita a leitura com `ResourceMinLODClamp`, espera a GPU terminar os quadros em voo e só então solta os blocos.
5. Quando há folga, faz o inverso e a textura volta à qualidade original.

Quanto vale, para uma textura 4096x4096 em BC7:

| Níveis na VRAM | Tamanho |
|---|---|
| todos | 21,3 MB |
| sem o Mip 0 | 5,3 MB |
| sem os Mips 0 e 1 | 1,3 MB |

**Texturas *placed*.** Hipótese a provar: responder um tamanho mínimo em `GetResourceAllocationInfo` para as texturas elegíveis, para o motor reservar heaps menores, e servir a textura pelo nosso pool. Se o motor calcular o tamanho por conta própria ou reutilizar a mesma memória para outra coisa, aquele jogo fica sem esse ganho.

**O barramento limita.** PCIe 3.0 x8 dá cerca de 7,9 GB/s no papel, uns 130 MB por quadro a 60 FPS, divididos com o jogo. Teto inicial de **12 MB por quadro** para a camada, cerca de 190 blocos. Por isso ela decide aos poucos e com histerese, nunca quadro a quadro.

**Quem perde qualidade primeiro:** texturas grandes sem uso recente; depois as maiores; por último as normais. Interface, fontes, alvos de renderização, UAVs, texturas compartilhadas e as menores que 1024 nunca são tocadas. Em jogos *bindless*, o uso recente não é visível sem instrumentar shaders; ali a ordem começa só por tamanho e idade (ver fase 4).

## 6. Peças

| Peça | Onde | Papel |
|---|---|---|
| Camada | `native_vram/` (novo, Rust, `cdylib`) | DLL proxy `d3d12.dll`, hooks de criação, views, filas e `Present`; pool; política |
| Modo diagnóstico | a mesma DLL, sem alterar nada | inventário: MB por tipo, formato, tamanho, *committed*, *placed* ou *reserved* |
| Instalação e volta | `rust/crates/games` | segue o modelo de `optiscaler.rs`: cópia conferida, registro e desfazer |
| Bloqueio de anti-cheat | `fsx::anticheat_near` | recusa o jogo, **sem botão para forçar** |
| Tela | página "VRAM" em Jogos | liga por jogo, perfil, uso ao vivo, botão de desfazer |
| Medição | overlay e PresentMon atuais | FPS, 1% low e VRAM, com e sem a camada |
| Perfis | JSON por jogo | teto, exceções, problemas conhecidos |

DLL proxy em vez do `injector.rs`, porque a camada precisa estar lá antes da criação do device. Um add-on do ReShade serviria para o diagnóstico, mas sua API altera descrições, não troca a memória por trás do recurso.

**Segurança:** se algo falhar na criação, a textura original é criada sem alteração. Se o jogo cair duas vezes seguidas na abertura, a camada se desliga e a tela avisa.

## 7. Fases, com critério de parada

### Fase 0: medir antes de construir
- DLL só de diagnóstico e um programa de teste próprio, que estoura 8 GB de propósito.
- Cyberpunk 2077 em 4K, texturas no alto, com e sem ray tracing, sempre no mesmo trecho.
- Comparar com o UniversalTextureDownscaler no mesmo trecho.
- **Segue se** as texturas elegíveis forem pelo menos 25% da VRAM do jogo e houver estouro de verdade. **Senão, para aqui:** o gargalo seria outro.

### Fase 1: liberar o que já está ocupado
- Ao escrever este plano, a placa estava com **3.976 de 8.151 MB em uso**, com o cliente do TFT, dois navegadores, Discord, Steam, CurseForge e outros abertos.
- Tela que mostra a VRAM por programa e sugere o que fechar antes de jogar. A pessoa escolhe; nada é fechado sozinho.
- Funciona em **qualquer jogo**, inclusive com anti-cheat, porque não entra no processo. É o ganho mais barato e vai ao ar mesmo se o resto parar.

### Fase 2: residência dinâmica, texturas *committed*
- Pool, cópia para a RAM, limite de mip, volta da qualidade, teto de tráfego.
- Primeiro no programa de teste com a camada de validação do D3D12 ligada, depois no Cyberpunk.
- **Segue se** liberar pelo menos 1 GB onde há estouro, com 1% low melhor ou igual, sem textura preta ou trocada em 1 hora de jogo.

### Fase 3: texturas *placed* e mais jogos
- A hipótese do `GetResourceAllocationInfo`, um jogo de Unreal Engine 5 e convivência com DLSS, Streamline e OptiScaler.
- Lista pública de compatibilidade: funciona, parcial, não funciona.
- **Produto lançável aqui**, marcado como experimental.

### Fase 4: saber o que está visível
- Instrumentar o DXIL com *sampler feedback*, para manter em qualidade cheia só o que a câmera vê.
- É o "On Feedback" com o BCn original do jogo no lugar do NTC: sem treino e sem perda nos níveis presentes.
- **Só começa se** a fase 3 mostrar perda visível de nitidez por escolher mal o que reduzir.

### Fase 5: D3D11 e Vulkan
- D3D11 tem `SetResourceMinLOD`, próprio para isso. Vulkan pede uma layer, e o projeto já tem uma como referência em `native_lowlatency/`.

### Trilha N: laboratório de NTC (paralela, fora do produto)
- **N1.** Compilar o SDK numa pasta fora do repositório, comprimir materiais reais e medir na RTX 5060 em 4K: milissegundos por quadro, MB, qualidade (PSNR) e tempo de treino.
- **N2.** Um único jogo sem anti-cheat e com ferramentas de mod, trocando o shader de **um** material.
- **Segue se** custar até 2 ms por quadro em 4K com DLSS e economizar mais que a fase 3 na mesma cena. Aí o formato seria um pacote por jogo, e a licença precisa estar resolvida.
- Avaliar também o TSNC (Intel) e o MiniDXNN (AMD), cujas licenças ainda não li.

## 8. Jogos de teste nesta máquina

| Jogo | Uso |
|---|---|
| Cyberpunk 2077 | **principal**: D3D12, um jogador, tem ray tracing |
| Warhammer 40,000: Darktide | só para provar que o DarkHub **recusa** (online, com anti-cheat) |
| Monster Hunter Wilds | fora no começo: tem modo online e proteção própria a verificar |
| Um jogo de Unreal Engine 5 | falta escolher, para a fase 3 |

## 9. Riscos

| Risco | Resposta |
|---|---|
| **Trocar descritores que a GPU está lendo** (o maior risco técnico) | rastrear as cópias de descritores; atualizar em ponto seguro; se não for confiável, limitar pelo shader |
| O motor já faz streaming e refaz a conta ao ver memória livre | informar ao jogo um orçamento coerente; medir na fase 0 |
| `UpdateTileMappings` causar engasgo | poucos blocos por quadro, em lotes |
| O jogo ler de volta um mip que foi para a RAM | restaurar antes da cópia e excluir aquela textura |
| Banimento em jogo online | recusa sem exceção |
| Antivírus acusar a DLL | sem ofuscação, código aberto, hash conferido |
| Atualização do jogo quebrar | perfil por versão do executável; versão desconhecida volta ao diagnóstico |

## 10. O que dá para prometer

- **Sim:** menos engasgo quando o jogo passa de 8 GB e textura mais alta do que a placa aguentaria, nos jogos compatíveis.
- **Não:** "6,5 GB viram 970 MB" em qualquer jogo. Esse número é de uma demonstração da NVIDIA feita para o NTC.
- **Não:** mais FPS quando a VRAM não está cheia. Se o limite for a GPU, o caminho continua sendo o DLSS.

## Fontes

- [RTXNTC](https://github.com/NVIDIA-RTX/RTXNTC): [On Sample](https://github.com/NVIDIA-RTX/RTXNTC/blob/main/docs/integration/InferenceOnSample.md), [On Load](https://github.com/NVIDIA-RTX/RTXNTC/blob/main/docs/integration/InferenceOnLoad.md), [On Feedback](https://github.com/NVIDIA-RTX/RTXNTC/blob/main/docs/Renderer.md), [licença](https://github.com/NVIDIA-RTX/RTXNTC/blob/main/LICENSE.txt)
- Microsoft: [residência](https://learn.microsoft.com/en-us/windows/win32/direct3d12/residency), [Evict](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-evict), [QueryVideoMemoryInfo](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/nf-dxgi1_4-idxgiadapter3-queryvideomemoryinfo), [tiled resources](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_tiled_resources_tier), [ResourceMinLODClamp](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_tex2d_srv), [SetResourceMinLOD](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-setresourceminlod), [Sampler Feedback](https://microsoft.github.io/DirectX-Specs/d3d/SamplerFeedback.html)
- [UniversalTextureDownscaler](https://github.com/RoseEden30/UniversalTextureDownscaler), [ReShade](https://github.com/crosire/reshade)

Os limites numéricos das fases (25%, 1 GB, 2 ms, 12 MB por quadro) são pontos de partida escolhidos aqui, não medições.
