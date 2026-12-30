# Estudo: movimento mais fluido no DarkHub e no Desk

29/12/2026. Lido no código e nas fontes do fim; nada foi implementado. Compare hoje e proposto em `docs/desk/movimento.html`.

## Conclusão

O app já tem um bom sistema (`core/src/motion.rs`). O que mais tira a fluidez está no Desk: o tempo da dock depende do monitor, quase nada tem saída e as mudanças de largura são cortes. Recomendação: uma mola única em Rust para os dois, saídas curtas feitas pelo compositor do Windows, e menos espera no app.

## O que há hoje

| Onde | Achado | Efeito |
|---|---|---|
| Dock, `shell/mod.rs` `wave()` | Anda 28% do que falta **por quadro**, sem olhar o tempo | Acorda em 250 ms a 60 Hz e em 91 ms a 165 Hz (os dois monitores do dono) |
| Menus, `close_pop()` | A janela é destruída no mesmo quadro | Tudo some de uma vez |
| Menus da barra, bandeja, prévias, dicas | Só o menu Iniciar chama `rise()` | Aparecem de uma vez |
| Dock ao abrir, fechar ou arrastar programa | A largura e a ordem mudam num quadro | Os ícones pulam |
| Realce da barra e da dock | `hot` é ligado ou desligado | Pisca ao passar o mouse |
| Perfis Código, Jogo e Foco | Os widgets são trocados num corte | Parece recarregar |
| Papel de parede, `scene.rs` | Relógio de 60 por segundo, sem seguir a tela | A 165 Hz cada quadro fica 2 ou 3 atualizações na tela: treme de leve |
| App, `tween()` | Ao inverter, parte do lugar certo mas com a velocidade no máximo | Tranco: a 25% do caminho vai de +9/s a -21/s num quadro |
| App, `staged()` e `changed()` | 10 cartões, 30 ms entre eles, 260 ms cada, também a cada troca de aba | 0,53 s até o último |
| App, troca de página | A nova entra, a antiga some | Falta a direção de onde se veio |

O que já está certo e fica: respeitar "Efeitos de animação" do Windows, não pedir quadros em repouso, clique valendo pela posição final, e o indicador de trabalho a 30 quadros para poupar energia.

## Métodos

1. **Molas no lugar de duração fixa.** A mola aceita qualquer velocidade inicial, então mudar de ideia no meio não dá tranco (Apple, 2018 e 2023). Começar com amortecimento 100%, sem quicar; quicar só onde houve um gesto ou algo nasceu.
2. **Tempo real, não quadros.** Calcular pelo tempo decorrido em passos pequenos. Conferido: 233 ms a 60 Hz e 230 ms a 165 Hz com a mesma mola.
3. **Entrada e saída diferentes.** A saída é mais curta que a entrada (NN/g). No Windows 11: entrada 167 a 333 ms, saída 167 ms sempre com esmaecer, só opacidade 83 ms.
4. **O que é frequente é mais curto.** 100 ms para retorno simples, 200 a 300 ms para um painel, 500 ms já incomoda (NN/g).
5. **Continuidade.** O painel nasce do botão que o abriu; o que muda de lugar viaja, em vez de sumir e aparecer.
6. **Compositor do Windows.** Posição, escala e opacidade pelo DirectComposition: o DWM anima, e o nosso processo não redesenha. É o que `rise()` já faz.
7. **Ritmo da tela.** Papel de parede num divisor da taxa: 55 ou 82,5 a 165 Hz, 60 a 60 Hz, 72 a 144 Hz. O relógio do compositor existe a partir da compilação 22000 (Windows 11); no Windows 10 fica o `DwmFlush` (só no papel).

## Medidas propostas

| Nome | Resposta | Amortecimento | Uso | Chega em |
|---|---|---|---|---|
| toque | 0,15 s | 1 | apertar | 0,16 s |
| dock | 0,22 s, sai em 0,34 s | 1 | ampliar sob o mouse | 0,23 e 0,35 s |
| mover | 0,26 s | 1 | luz de seleção, chaves, painéis | 0,27 s |
| vivo | 0,36 s | 0,72 | ícone que nasce ou é solto | 0,37 s, passa 4% |

Realce: 80 ms para acender, 150 ms para apagar. Saída de painel: 120 ms, sem segurar o teclado nem o mouse. Cartões: até 6 em fila, 16 ms entre eles, 0,28 s no total; na troca de aba, só 90 ms de esmaecer.

## Ordem

1. **Base e dock, feita em 29/12/2026**: mola em `desk_model`, usada pelo Desk e pelo `motion.rs`; dock pelo tempo; realce suave; saída de menus, dicas e prévias. Maior ganho. Falta medir o quadro da dock na tela de verdade.
2. **Dock viva**: abrir espaço, ícone que nasce, arrastar com os vizinhos deslizando e soltar com a velocidade da mão.
3. **App**: `to()` e `on()` com mola por dentro (as telas não mudam), cartões mais curtos, página com direção.
4. **Cena**: papel de parede no ritmo da tela, troca de perfil e de tom com passagem de 250 ms.
5. **Continuidade**: do ícone do Início para o cabeçalho da página.

Fora: animar janelas de outros programas (pede injeção), desfoque em movimento e movimento contínuo de enfeite.

## Como saber que melhorou

- Teste: mesma duração a 60, 144 e 165 Hz, com diferença de até um quadro.
- Teste: inverter no meio não muda a velocidade de um quadro para o outro.
- No PC: 99% dos quadros da dock abaixo de 6 ms a 165 Hz. **Ainda não medido.**
- Em repouso, nenhum quadro a mais; em jogo ou tela cheia, nada se move.
- Com a animação do Windows desligada, só esmaecer.

## Fontes

- Apple: [Designing Fluid Interfaces](https://developer.apple.com/videos/play/wwdc2018/803/), [Animate with springs](https://developer.apple.com/videos/play/wwdc2023/10158/)
- Microsoft: [Motion in Windows](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/motion), [Compositor clock](https://learn.microsoft.com/en-us/windows/win32/directcomp/compositor-clock/compositor-clock), [DCompositionWaitForCompositorClock](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-dcompositionwaitforcompositorclock)
- Nielsen Norman Group: [Animation duration](https://www.nngroup.com/articles/animation-duration/)

As medidas da tabela são proposta nossa, para ajustar olhando; não vêm prontas das fontes.
