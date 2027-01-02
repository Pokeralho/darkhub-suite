# Trabalhar no DarkHub pela nuvem

Para quem abre uma sessão do Claude Code na nuvem. Escrito em 2027-01-02, na 1.2.7, a partir do que só existia no PC do dono.

- A edição publicada é a **Rust**, em `rust/`. A edição Electron (`electron/`, `src/`) está congelada: serve de especificação e fornece os auxiliares de `electron/services`.
- Antes de programar, leia [rust/PORTING.md](../rust/PORTING.md): estrutura, código, telas e segurança.
- O próximo trabalho está em [plans/proxima-fase.md](plans/proxima-fase.md). Só começa com o sim do dono.
- `npm run map`, `npm run map:find` e o graphify dependem de ferramentas que só existem no PC do dono. Os mapas prontos da edição Electron estão em `docs/PROJECT_MAP.md` e `docs/map/`.

## Regras do dono

- Falar com ele em português, direto.
- Commits e PRs sem atribuição ao Claude: sem `Co-Authored-By`, sem link de sessão, sem "Generated with", com o autor do último commit do dono.
- Número da versão, juntar na `main` e publicar: ele decide. Pergunte.
- Resultado visível em cada entrega, com imagem da tela. Nada de meia fase.
- Dizer o que não foi provado. "Escrito e nunca executado" não é "funciona".
- O repositório é público: nenhum dado pessoal, endereço de rede, chave ou nome de quem testa.
- Fora de escopo: Steam Lua, SteamUnlocker, Goldberg, Steamless.

## O que cada lugar prova

| Onde | Serve para | Não serve para |
|---|---|---|
| Sessão na nuvem (Ubuntu, cerca de 4 núcleos, 16 GB, 30 GB de disco) | escrever código, `cargo xwin check`, documentos | abrir o DarkHub, rodar os testes, ver a tela |
| GitHub Actions `Rust` (Windows) | compilar e testar tudo, a cada PR | placa de vídeo, sensores, dois monitores |
| `Rust`, artefato `screens` | ver as telas que `scripts/screens.ps1` fotografa, com uma biblioteca inventada | animação, cor da placa, a área de trabalho de verdade |
| GitHub Actions `Sensor helper` (Windows) | compilar o `DarkHub.HwSensors.exe`; depois `node scripts/gen-integrity.mjs` | sensores de verdade |
| GitHub Actions `Catalog` (Ubuntu) | conferir no winget cada programa do Post Install Hub, a cada PR que mexe nele e toda segunda | instalar os programas |
| GitHub Actions `Release` (Windows) | gerar o instalador e o rascunho da release | |
| PC do dono | placa, sensores, ventoinhas, luzes, jogos, dois monitores, DarkOS, VM | |

O que só o PC do dono prova vai escrito no PR como uma lista curta de passos para ele fazer com o instalador de teste.

## Ambiente

- Script de preparação: [scripts/cloud-setup.sh](../scripts/cloud-setup.sh), colado no campo **Setup script** do ambiente.
- Rede **Limited** com os gerenciadores de pacotes, mais `aka.ms` e `download.visualstudio.microsoft.com` (cabeçalhos do Windows). Úteis: `learn.microsoft.com`, `docs.rs`, `help.wallpaperengine.io`, `docs.wallpaperengine.io`.
- Variáveis: `XWIN_ARCH=x86_64`, `CARGO_INCREMENTAL=0`, `BASH_DEFAULT_TIMEOUT_MS=600000`, `BASH_MAX_TIMEOUT_MS=1800000`.
- A preparação leva cerca de 20 minutos na primeira vez: quase tudo é abrir os cabeçalhos do Windows, e parece parada em "Downloading MSVC CRT".
- Faltou alguma coisa? `bash scripts/cloud-setup.sh` de novo diz o que falhou.

Conferir antes de enviar, dentro de `rust/`:

```
cargo xwin check --workspace --all-targets --locked --target x86_64-pc-windows-msvc
```

`rust/target` cresce rápido: use `check`, não `build`, e olhe o disco.

## Fluxo

1. Ramo novo a partir da `main`. `main` e `rust` eram iguais até a 1.2.7.
2. Mudança pequena, com teste, e uma linha em `[Unreleased]` do `CHANGELOG.md`.
3. PR. Esperar `CI` e `Rust` verdes.
4. Instalador de teste: Actions → `Release` → Run workflow, no ramo, sem marcar `draft`. O dono baixa, instala e responde.
5. Juntar só com o sim dele.

## Publicar uma versão

1. Perguntar o número. Passos pequenos são o costume (1.2.7 → 1.2.8).
2. Subir em três lugares: `rust/Cargo.toml` (e `Cargo.lock`), `$Version` em `install.ps1`, seção no `CHANGELOG.md`. O teste `releaseConsistency` confere. O `package.json` fica em 0.10.0: é a edição Electron, que não sai mais.
3. Na `main`, Actions → `Release` com `draft` marcado. Sai um rascunho com o instalador, `latest.yml` e `SHA256SUMS.txt`, os três necessários para a atualização automática.
4. O dono lê e publica o rascunho, e isso cria a tag. **Publicar alcança todos os usuários.** A nuvem não consegue enviar tag, por isso este caminho.
5. Conferir o SHA-256 do arquivo público e pôr o novo em `docs/darkos/INTEGRATION.md`.

- O instalador não é assinado (não há certificado).
- O caminho antigo continua valendo no PC: `rust/package.ps1 -Vendor "C:\Program Files\DarkHub\resources"`.
- Não recompile os auxiliares de `electron/services` sem motivo. O aplicativo recusa binário com hash diferente de `integrity.json`, e o `DarkHub.GpuBench.exe` ainda precisa estar na lista aceita pelo Hub antes de a versão sair.

## Testes: armadilhas

- `vm_*` com `#[ignore]` mudam o Windows e exigem a VM do dono. Não tire o `#[ignore]` para o CI passar.
- **No PC do dono** nunca rode os testes de `desk_model`, `desk_engine`, `dh_files` e `dh_desk`: mexem na Lixeira e no registro de verdade. No GitHub a máquina é descartável. O Desk nunca é testado no Windows 10.
- Os testes gravam em `%TEMP%\DarkHub-tests` porque o programa está na pasta do cargo. Copiar ou renomear um programa de teste o faz gravar nos dados de verdade.
- Cada chave de teste `HKCU\Software\DarkHubNativeTest<pid>` precisa de um sufixo próprio.
- Sensíveis a máquina carregada: `dh_clips` (som e imagem a 60 ms) e `dh_tools create_unlock_add_and_lock`. Rode de novo sozinho antes de procurar defeito.
- Texto novo no catálogo: `DH_UPDATE=1 cargo test -p darkhub the_template`.
- Os testes de placa "no papel" precisam de `DH_PAPER_DRIVERS`, que só existe no PC do dono.
- Dois `t.lock()` no mesmo `assert_eq!`, ou escrever em `ctx.data_mut` lendo `ui.input`, travam para sempre.
- O CI da edição Rust nasceu nesta migração. Até a primeira rodada verde, uma falha nele pode ser do ambiente, não do código.

## Decisões do dono

- O DarkHub roda sempre como administrador. O que a pessoa abre (links, jogos, programas) roda sem.
- Aparência inspirada em Tokyo Ghoul, ícones próprios, menos texto e mais figura, resposta ao mouse em tudo, nada que congele.
- A sobreposição em jogo sempre pode ser fechada.
- DarkHub Files: arquivos ocultos e extensões sempre à vista; nenhuma janela branca do Windows; operação nova passa por `shell::work` + `Talk`.
- Discos: qualquer disco com partição EFI é só leitura no particionamento, e recusado como destino de clone. Não afrouxar sem perguntar.
- Overclock e undervolt: sugerir com consentimento, nunca aplicar sozinho.
- Ventoinhas: 100% a 90 °C, e volta à BIOS quando falta qualquer leitura. Nunca prometer "toda placa-mãe".
- Cliques em janela: sem mover janela, foco ou ponteiro. O dono joga enquanto a macro roda.
- Nada de IA automática nas capturas de tela (imagem RGBA derrubou o driver da NVIDIA).
- "Iniciar com o Windows" já vem ligado no instalador. O convite `discord.gg/darkhub` fica à vista; conferir se está vivo antes de publicar.
- Ele julga pelo que muda na tela: mostre o conjunto, não uma parte.

## O que custou caro descobrir

- **Clipes:** captura por Windows.Graphics.Capture com `SetMinUpdateInterval` de **meio** quadro, e um quadro por vez. O codificador da NVIDIA é solto 2 s depois de esvaziado, ou derruba o processo.
- **Desk:** widgets se posicionam pela ordem das janelas, nunca por "quem está na frente"; `Win+D` deixa a área de trabalho por cima. O `winit` registra o teclado como entrada bruta, e o Windows pula os ganchos do próprio processo. Nome de layout desconhecido no `desk.json` desliga tudo.
- **egui:** antes de desenhar, `Popup::is_any_open(ctx)`, não `ctx.any_popup_open()`.
- **Atualização:** o programa antigo costuma ter a própria pasta como pasta de trabalho, e o instalador herda. Ao mexer em `installer.nsi`, teste atualizar com o DarkHub aberto.
- **Drivers no DarkOS:** o Windows Update não baixa (Otimização de Entrega desligada na imagem, erro 80004002). O caminho é o Catálogo da Microsoft.
- **`rust/patches/eframe`:** cópia da 0.38.1 com mudanças marcadas "DarkHub". Leve junto ao atualizar o egui.

## Nunca provado em máquina de verdade

Escrita em placas AMD e Intel, GeForce GTX 600 a 10, ventoinhas e luzes RGB, Alt+Tab e piscar da barra em dois monitores, clipes em AMD e Intel, conta dentro de um DarkOS instalado (`vm_darkos_account`).

## O que ficou só no PC do dono

VM de testes, imagem do DarkOS, drivers de papel (refeitos por `rust/crates/hardware/paper/build.ps1`), grafo do graphify, arte do Discord e a cópia da história antiga do Git. Nada disso é preciso para programar.

Quando o teste precisa do PC, o dono pode liberar a máquina para a sessão da nuvem: aplicativo Claude → Settings → Code → Remote Control → "Let cloud sessions use this computer". Valem então as regras de segurança de `rust/PORTING.md`.
