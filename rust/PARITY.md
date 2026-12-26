# DarkHub em Rust: paridade com a edição Electron

App nativo (egui), sem Electron nem Node. O WebView2 só entra nos sites (LuluFlix, Juuzou, Anteiku), nas extensões em HTML e na conversão de HTML para PDF. Todas as telas do menu existem nesta edição.

As duas edições usam pastas diferentes (`%APPDATA%\DarkHub Native` e a do Electron). O que é importado da antiga é só lido.

## Rodar

```powershell
cd rust; cargo run --release
```

- Testes: `cargo test --workspace`. Os marcados com `#[ignore]` usam a internet ou abrem janelas.
- Foto de uma tela: `DarkHub.exe --shot <tela> <arquivo.png> [segundos] [aba]`.
- Pacote e instalador: `rust\package.ps1` (precisa de `vendor\`, criada pelos scripts `scripts\fetch-*.ps1`, ou de `-Vendor <pasta>`).
- Depois de criar ou mudar textos: `DH_UPDATE=1 cargo test -p darkhub the_template` atualiza o modelo dos tradutores (o teste cobra).
- Textos e ícones vêm da edição Electron: na raiz do repositório, `node rust/export-assets.mjs`.
- Como portar ou mudar uma tela: `rust/PORTING.md`.

## Diferenças por tela

| Tela | O que falta ou mudou |
| --- | --- |
| App | Só abre como administrador: o Windows pergunta ao abrir. O que ele abre para a pessoa (jogos, links, pastas) roda sem administrador |
| Drivers | Intel: o site recusa o DarkHub, então o usuário baixa o pacote e o DarkHub confere a assinatura e instala. AMD: abre a ferramenta dela, como na edição Electron. NVIDIA: uma versão mais antiga abre o instalador dela |
| Mapa de disco | Só move para a Lixeira; não há exclusão permanente |
| DarkPacer, Overlay | CSS próprio: um subconjunto é desenhado, e a aba CSS lista o que não é. Ele sempre ganha do tema |
| Benchmark de GPU | A cena abre em janela própria. O ranking online não tem servidor no ar |
| Biblioteca | Nagle, DNS e QoS por jogo ficam no Ultra Low Latency |
| Descriptografia | A mais: hash de qualquer arquivo |
| Senhas | A mais: aviso de senha fraca ou repetida |
| OCR | Tesseract ou o OCR do Windows (padrão, sem nota de confiança) |
| Presets | Pacotes do Electron vêm com o que ele guardou para desfazer. Os que só valem como oficiais esperam a assinatura do Hub |
| DarkHub SSH | Túneis trazidos do Electron não começam sozinhos |

## Vindo da edição Electron

O instalador (`installer.nsi`) é a atualização do Electron: o atualizador dele o chama com `--updated --force-run`. Ele remove o programa antigo com o desinstalador dele, mantém `%APPDATA%\darkhub-suite`, usa a mesma pasta, mantém o início com o Windows numa tarefa agendada desta conta (abre já como administrador) e reabre. Na primeira abertura:

- **Senhas**: o cofre é copiado e abre com a mesma senha mestra. Se o antigo mudar depois, o que falta vem ao desbloquear. Nada some daqui.
- **Extensão do navegador**: os navegadores pareados continuam pareados.
- **Fechar para a bandeja e idioma** são mantidos. As outras telas leem os dados antigos na primeira vez.

Para publicar, os três arquivos de `dist` vão juntos na versão do GitHub: `DarkHub-Setup-x.y.z.exe`, `latest.yml` e `SHA256SUMS.txt`. Sem o `latest.yml` a edição Electron não instala.

## Ainda em executáveis à parte

Já em Rust ou C# no projeto e usados como estão: `FrameLimiter` e `PacerHook` (DarkPacer), `GpuBench`, `HwSensors` (LibreHardwareMonitor), `VaultBridgeHost`, `HotkeyWatch`, `Mcp`, `SysOps`. Mais os programas de terceiros: ffmpeg, ExifTool, LibreOffice, texconv, LibRaw, Real-ESRGAN, yt-dlp, PresentMon. O módulo do DarkOS continua em PowerShell, porque é o mesmo que o sistema usa.

## Testado em VM (dezembro de 2026)

Windows 11 26300 comum, sem driver de vídeo e sem Visual C++, com administrador. Os testes `vm_*` (`#[ignore]`) mudam o Windows e só rodam na VM: exigem o arquivo `C:\dh\vm-ok`.

- **Janela**: bandeja, segunda cópia, iniciar com o Windows, idioma, menu só com ícones, tela de 1280x800, 960x600, reabrir como administrador, teclado.
- **Otimizador e latência**: cerca de 110 ajustes aplicados e desfeitos; 25 juntos com reinício; modo de baixa latência devolvido após encerramento forçado.
- **Segurança, Manutenção, DarkOS**: hosts, firewall, DNS, reforços (menos smb1), quarentena; 39 mods do DarkOS aplicados e desfeitos em Windows comum.
- **Hardware**: partições, recuperação de arquivos, drivers do catálogo, câmera, USB, inicialização.
- **Jogos, Rede, Mídia, Utilitários**: limitador, overlay, injetor, OptiScaler e DLSS (arquivos), SSH com o OpenSSH do Windows, downloads, conversões, OCR, seleção de área, AutoClicker, limpeza real.
- **Instalador**: instalar do zero, atualizar com o app aberto e desinstalar com a baixa latência ligada (energia e mouse voltam). Com trabalho em andamento ou um arquivo preso, nada muda e a versão atual fica inteira.
- **Troca do Electron 0.9.7**: pelo atualizador dele, com um GitHub de teste; cofre, início com o Windows, atalhos, link `darkhub://` e ponte do navegador. Depois, Rust para Rust pelo botão.

Sem volta garantida: `removeCapabilities` não terminou de desfazer (o app avisa). O Windows recusa `disableReservedStorage` com atualização pendente e `disableWidgets` sempre.

## Ainda não testado de verdade

- **DarkOS**: a imagem do DarkOS; no Windows comum, cerca de 116 mods, perfis e snapshot; Edge; gravação de USB.
- **Placa de vídeo e sensores reais**: pontuação do benchmark, efeito do DLSS e do OptiScaler, camada Vulkan, codificadores AMD e Intel, temperaturas, ventoinhas, SMART.
- **Contas e envios**: login do Google no YouTube até o fim, Kakugan, LuluFlix, Anteiku, upload do Compartilhar.
- **Segurança e reparos**: ClamAV, EICAR, smb1, limpeza do repositório de componentes, reparo do Windows Update, recursos do Windows além do NFS.
- **Outros**: SSH em servidor Linux, porta serial, pareamento da extensão do navegador, RAW de câmera, reparo de boot offline.
