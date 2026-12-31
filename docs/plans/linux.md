# Plano: DarkHub no Linux

Status (2026-12-31): **só a base existe.** `rust/linux` tem um motor e uma linha de comando (`darkhub-linux`) com 14 ajustes, simulação por padrão e desfazer exato. Os testes passam no Windows, sobre árvores de arquivos inventadas. **Nunca foi compilado nem rodado num Linux**: este PC não tem WSL nem alvo Linux do Rust, e nada foi instalado. Windows e DarkOS continuam na frente; nada do programa do Windows mudou.

Fontes: **[lida]** foi aberta e conferida para este plano; **[link]** só foi conferido que a página existe, e precisa ser lida antes de virar código.

## 1. Quanto do código depende do Windows

Medido com `git grep` por `windows::`, `winreg::`, `os::windows` e `extern "system"`, arquivo por arquivo, na árvore de 1.2.1 com as mudanças desta noite. "Sem Windows" são as linhas dos arquivos que não têm nenhuma dessas chamadas.

| Parte | Linhas | Sem Windows | Arquivos com API do Windows |
|---|---|---|---|
| `core` | 10.879 | 6.432 (59%) | 13 de 35 |
| `app` | 3.526 | 2.632 (75%) | 3 de 10 |
| `crates/optimizer` | 11.378 | 5.767 (51%) | 9 de 23 |
| `crates/tuning` | 4.284 | 1.703 (40%) | 6 de 16 |
| `crates/hardware` | 29.284 | 16.369 (56%) | 25 de 58 |
| `crates/games` | 27.156 | 12.316 (45%) | 21 de 39 |
| `crates/network` | 26.243 | 12.317 (47%) | 16 de 39 |
| `crates/system` | 20.491 | 8.627 (42%) | 24 de 44 |
| `crates/tools` | 18.014 | 6.174 (34%) | 12 de 22 |
| `crates/media` | 14.599 | 8.202 (56%) | 9 de 27 |
| `crates/devices` | 5.678 | 2.921 (51%) | 7 de 15 |
| `crates/clips` | 5.604 | 2.938 (52%) | 7 de 14 |
| `crates/desk` | 2.729 | 705 (26%) | 2 de 5 |
| `desk/model` | 1.937 | 1.937 (100%) | 0 de 8 |
| `desk/engine` | 10.825 | 0 | 23 de 23 |
| `files` | 8.096 | 1.871 (23%) | 8 de 10 |
| `setup`, `osetup` | 3.779 | 1.962 (52%) | 6 de 11 |
| **Total** | **204.502** | **92.873 (45%)** | |

O que o número não diz: um arquivo sem API do Windows ainda pode chamar `powercfg.exe`, `winget` ou um caminho `C:\`, e um arquivo grande conta inteiro por uma linha só. **45% é um teto do que se aproveita, não uma promessa.** E hoje nada disso compila fora do Windows, porque todas as partes usam `dh_core`, que depende de `windows` e `winreg`.

### A menor divisão possível

1. No `core`, os 13 arquivos com Windows ficam com as mesmas funções públicas; só o corpo vai para `#[cfg(windows)]`, com um irmão `#[cfg(target_os = "linux")]`. Nenhuma página muda e nenhum crate novo aparece. São 108 linhas de uso; `sys.rs` (31), `user.rs` (25), `proc.rs` (12), `window.rs` (11) e `sensors.rs` (9) são o trabalho de verdade. `i18n`, `keyname`, `motion`, `work` e `settings` se resolvem em poucas linhas cada.
2. `windows` e `winreg` passam para `[target.'cfg(windows)'.dependencies]`.
3. O `app` já liga cada área por uma feature (`dh_tools`, `dh_media`...). A versão Linux começa com `--no-default-features` e liga **uma área por vez**, quando ela compila. O menu já mostra só as páginas que existem.
4. O motor de `rust/linux` vira a página Otimizador do Linux. Ele não vira o motor do Windows: os dois guardam coisas diferentes (registro e serviços de um lado, arquivos do outro).

Risco para o Windows: o passo 1 mexe no `core`, que todas as páginas usam. Só deve ser feito com a bateria completa do Windows rodando antes e depois, e fora de uma semana de lançamento.

## 2. Página por página

**Vai**: a lógica serve, falta a cola do sistema. **Motor**: a tela serve, por baixo é outra coisa. **Não**: não faz sentido.

| Página | | No Linux |
|---|---|---|
| Início, Guia, Opções | Vai | O guia precisa de textos próprios; início com a sessão por [XDG Autostart](https://specifications.freedesktop.org/autostart-spec/latest/) [link] |
| Presets e extensões | Vai | Os perfis apontam para os ajustes do Linux |
| Otimizador | Motor | `rust/linux` (seção 3) |
| FPS máximo | Motor | As dicas de BIOS servem; o que está ligado se lê em `/sys` |
| Overclock da GPU | Motor | AMD por `pp_od_clk_voltage`, NVIDIA por NVML; ou conversar com o LACT |
| Ajuste fino | Motor | Núcleos por jogo com `sched_setaffinity` e cgroups; NVIDIA Profile Inspector não existe |
| Ultra Low Latency | Motor | GameMode e gamescope fazem o papel |
| DarkPacer | Motor | Limite do MangoHud ou do gamescope |
| Upscale | Vai, em parte | Trocar DLL dentro da pasta do jogo é igual; achar o jogo no Proton muda |
| Tempo real | Motor | ClamAV existe; vigiar arquivos é `fanotify`; "liberar RAM" não deve existir |
| Central de drivers | Motor | Drivers vêm do kernel e do gerenciador de pacotes; firmware pelo [fwupd](https://fwupd.org/) [link] |
| Inicialização | Motor | Unidades do systemd e XDG Autostart |
| Biblioteca | Vai | Steam nativa, Heroic, Lutris; a leitura dos arquivos da Steam é a mesma |
| Overlay | Motor | O [MangoHud](https://github.com/flightlessmango/MangoHud) [link] desenha; DarkHub vira o editor dele |
| Clipes | Motor | Portal [ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) [link] e PipeWire |
| Antes e depois, Teste da GPU | Vai | A cena é nossa; os FPS de jogos vêm do MangoHud |
| Saves | Vai | Caminhos do Proton (`compatdata`) |
| Injetor de DLL | Não | Processos do Wine; muito risco de anti-cheat para pouco uso |
| Monitor | Motor | [hwmon](https://docs.kernel.org/hwmon/sysfs-interface.html) [link], amdgpu, NVML |
| Ventoinhas | Motor | `pwm*` do hwmon, com as mesmas travas de segurança do Windows |
| RGB | Motor | [OpenRGB](https://openrgb.org/) [link] já fala com quase tudo |
| Disk Studio | Motor | `smartctl`, UDisks2; particionar fica para o fim |
| Mapa do disco | Vai | Falta trocar a leitura rápida de NTFS pela comum |
| USB | Motor | `/sys/bus/usb`; regras por udev ou USBGuard |
| Tela | Motor | Cada ambiente tem o seu jeito (KDE, GNOME, wlroots); os testes do monitor vão |
| Som | Motor | PipeWire/WirePlumber |
| Controles e teclado | Motor | `evdev` e `hidraw`; a tela de teste vai |
| Programas | Motor | Flatpak primeiro, depois o gerenciador da distribuição |
| Limpeza | Motor | Cache de pacotes, `~/.cache`, runtimes do Flatpak, journal, prefixos do Proton sem jogo |
| Travamentos | Motor | `coredumpctl` e journal |
| Segurança | Motor | Quase tudo é específico do Windows; checar links e arquivos vai |
| Manutenção | Motor | Timers do systemd |
| PowerShell | Não | No lugar, um terminal com reparos prontos |
| Área de trabalho | Não, por ora | O motor é 100% Direct3D e Windows (0% aproveitado); KDE e GNOME já personalizam |
| DarkOS | Não | É o Windows do dono |
| Conversor, Metadados, Texto de imagem, Resumo, Editor | Vai | Trocar os `.exe` embutidos pelos do sistema |
| Senhas | Vai | O cofre é portátil; preencher em outros programas não |
| Dev tools, Cifras | Vai | Sem API do Windows |
| Autoclicker | Motor | `uinput` ou portal; no Wayland é limitado de propósito |
| Rede, SSH, Downloads, Vídeos | Vai | SSH é o mais fácil: a maior parte já não toca no Windows |
| Enviar | Vai | A captura de tela passa pelo portal |
| Kakugan, Anteiku, LuluFlix, Juuzou | Vai | WebKitGTK no lugar do WebView2 |

## 3. Funções próprias do Linux

### Já no motor (`rust/linux/src/tweaks.rs`)

Todos gravam **um arquivo nosso** numa pasta `.d`, nunca editam um arquivo existente, e desfazer apaga o arquivo e devolve o valor anterior. Cada um aparece só no PC onde vale, e se cala quando a distribuição já fez.

| Ajuste | Onde vale | Risco | Fonte |
|---|---|---|---|
| `map-count` (`vm.max_map_count`) | todas; Arch, Fedora e Ubuntu atuais já trazem | baixo; não dá FPS, evita que o jogo feche | [Arch](https://archlinux.org/news/increasing-the-default-vmmax_map_count-value/) [lida] |
| `split-lock` | x86 com a detecção | **médio**: abre espaço para um programa travar o PC | [kernel](https://www.kernel.org/doc/html/latest/admin-guide/sysctl/kernel.html) [lida] |
| `zram-swap` (swappiness 180, page-cluster 0) | só com zram e sem troca em disco | baixo | [kernel](https://www.kernel.org/doc/html/latest/admin-guide/sysctl/vm.html) [lida]; 180 é escolha nossa na faixa de 100 a 200 que ele indica |
| `zram-device` | com o pacote zram-generator e sem zswap | baixo | [zram-generator](https://github.com/systemd/zram-generator/blob/main/man/zram-generator.conf.md) [lida] |
| `ntsync` | kernel 6.14 ou mais novo com o módulo | baixo; ganho depende do jogo | [kernel](https://www.kernel.org/doc/html/latest/userspace-api/ntsync.html) [lida] |
| `gamepads` (udev) | todas sem o pacote steam-devices | baixo | [Valve](https://github.com/ValveSoftware/steam-devices) [lida] |
| `wifi-power` | NetworkManager e Wi-Fi | baixo; bateria | [NetworkManager](https://networkmanager.dev/docs/api/latest/settings-802-11-wireless.html) [lida] |
| `audio-power` | som `snd_hda_intel` | baixo; bateria | [kernel](https://www.kernel.org/doc/html/latest/sound/designs/powersave.html) [lida] |
| `trim` | SSD; Fedora e Ubuntu já fazem | baixo | [Fedora](https://fedoraproject.org/wiki/Changes/EnableFSTrimTimer) [link], [util-linux](https://github.com/util-linux/util-linux/blob/master/sys-utils/fstrim.timer) [lida] |
| `stop-timeout` (45 s) | todas com systemd, menos Fedora 38+ | baixo | [Fedora](https://fedoraproject.org/wiki/Changes/Shorter_Shutdown_Timer) [lida] |
| `dnf-parallel` | Fedora comum, não o imutável | baixo | [dnf5](https://dnf5.readthedocs.io/en/latest/dnf5.conf.5.html) [lida] |
| `cpu-performance` (governor e EPP, até reiniciar) | sem power-profiles-daemon, TuneD, TLP ou auto-cpufreq | **médio**: calor e bateria | [intel_pstate](https://www.kernel.org/doc/html/latest/admin-guide/pm/intel_pstate.html) [lida], [amd-pstate.c](https://github.com/torvalds/linux/blob/master/drivers/cpufreq/amd-pstate.c) [lida] |
| `mesa-cache` (10 GB) | AMD, Intel, nouveau | baixo; disco | [Mesa](https://docs.mesa3d.org/envvars.html) [lida] |
| `nvidia-cache` (10 GB) | driver da NVIDIA | baixo; disco. O README cita a variável, mas não diz o padrão | [NVIDIA](https://download.nvidia.com/XFree86/Linux-x86_64/580.82.07/README/openglenvvariables.html) [lida] |

### Próximas: desempenho

| Função | Distribuições | Risco e como volta | Fonte |
|---|---|---|---|
| GameMode por jogo (`gamemoderun %command%`) | pacote em Arch, Fedora, Debian, Ubuntu | baixo; ele mesmo desfaz ao fechar o jogo | [GameMode](https://github.com/FeralInteractive/gamemode) [lida] |
| gamescope por jogo (escala, limite, HDR) | todas; já é a sessão do SteamOS e do Bazzite | baixo; é só a opção de início do jogo | [gamescope](https://github.com/ValveSoftware/gamescope) [link] |
| Editor do MangoHud | todas | baixo; um arquivo em `~/.config` | [MangoHud](https://github.com/flightlessmango/MangoHud) [link] |
| Perfil de energia pelo serviço do sistema | Fedora (TuneD), Ubuntu, Arch | baixo; guardar o perfil anterior | [power-profiles-daemon](https://upower.pages.freedesktop.org/power-profiles-daemon/) [link], [TuneD](https://tuned-project.org/) [link] |
| Modo do amd-pstate | todas | médio; muda a linha do kernel, precisa reiniciar e de um desfazer que sobreviva a não ligar | [kernel](https://www.kernel.org/doc/html/latest/admin-guide/pm/amd-pstate.html) [lida] |
| Escalonadores `scx` | CachyOS e Bazzite prontos; Fedora e Arch por pacote; kernel 6.12+ | médio; o kernel volta ao padrão se o programa cair. Medir antes de recomendar | [sched_ext](https://docs.kernel.org/scheduler/sched-ext.html) [lida em parte], [scx](https://github.com/sched-ext/scx) [link] |
| Clock, tensão e ventoinha da AMD | todas | **alto**; exige `amdgpu.ppfeaturemask` e modo manual; volta com `r` e ao reiniciar | [amdgpu](https://www.kernel.org/doc/html/latest/gpu/amdgpu/thermal.html) [lida] |
| Clock e ventoinha da NVIDIA (NVML) | todas com o driver da NVIDIA | **alto**; as travas do Windows servem | [nvml-wrapper](https://docs.rs/nvml-wrapper) [link] |
| LACT, se já instalado | todas | o serviço dele já aplica e desfaz; conversar é menor que refazer | [LACT](https://github.com/ilya-zlobintsev/LACT) [lida] |

### Próximas: facilidade

| Função | Distribuições | Risco e como volta | Fonte |
|---|---|---|---|
| Programas por Flatpak, com o gerenciador da distribuição como segunda opção | todas; em SteamOS e Bazzite é o caminho certo | baixo; desinstalar | [Flatpak](https://docs.flatpak.org/en/latest/using-flatpak.html) [link] |
| Atualizar tudo (pacotes, Flatpak, firmware) | um caminho por família | médio; no Arch nunca atualizar em parte | [fwupd](https://fwupd.org/) [link] |
| Driver da NVIDIA por distribuição | Arch, Fedora (RPM Fusion), Ubuntu, Debian; Bazzite já traz na imagem | **alto**: pode ficar sem vídeo. Só pelo pacote da distribuição, nunca o `.run` | [Ubuntu](https://ubuntu.com/server/docs/nvidia-drivers-installation) [link], [RPM Fusion](https://rpmfusion.org/Howto/NVIDIA) [link], [Debian](https://wiki.debian.org/NvidiaGraphicsDrivers) [link] |
| Steam e Proton: instalar, escolher versão, GE com SHA-512 conferido | todas | baixo; apagar a pasta da versão | [Proton](https://github.com/ValveSoftware/Proton) [link], [GE](https://github.com/GloriousEggroll/proton-ge-custom) [link] |
| Limpeza com tamanho antes do sim | todas | apagar não volta: sempre confirmar | [Flatpak](https://docs.flatpak.org/en/latest/using-flatpak.html) [link] |
| Serviços do systemd | todas | médio; guardar o estado, lista do que nunca se desliga | [systemctl](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html) [link] |

**De propósito, fora:** `nmi_watchdog`, BBR, trocar o agendador do disco, desligar mitigações da CPU, "limpar a RAM" e listas de sysctl copiadas. Ou não têm ganho provado em jogo, ou custam segurança.

### Sistemas imutáveis

- **Bazzite e Fedora Atomic** (`/run/ostree-booted`): `/etc` aceita os nossos arquivos e continua nas atualizações. Pacotes: Flatpak; nunca `dnf`.
- **SteamOS**: `/etc` é uma camada por cima, e desde a 3.6 uma atualização só mantém os arquivos de uma lista. Dá para acrescentar os nossos em `/etc/atomic-update.conf.d` ([Igalia](https://blogs.igalia.com/berto/?p=954) [lida]). O motor hoje só avisa; gravar essa lista precisa ser testado num SteamOS.
- **NixOS**: o programa se recusa a mudar qualquer coisa.

## 4. Direitos

- A janela **nunca** roda como root. Diferente do Windows, aqui o normal é pedir a senha só na hora.
- `darkhub-linux` é o ajudante: a janela chama `pkexec /usr/bin/darkhub-linux apply ID --yes --json` e lê a resposta. Uma política nossa em `/usr/share/polkit-1/actions` amarra a ação ao caminho do programa e pede senha de administrador (`auth_admin_keep`). O pkexec limpa o ambiente, mas **não confere os argumentos** ([pkexec](https://polkit.pages.freedesktop.org/polkit/pkexec.1.html) [lida]); por isso o programa só aceita nomes da lista dele, recusa `--root` quando vem do pkexec e nunca recebe caminho nem valor de fora.
- Os ajustes do usuário rodam sem root, e o programa recusa fazê-los como root: o arquivo ficaria na casa errada.
- O ajudante não executa nenhum outro programa. O preço: udev, NetworkManager e módulos só valem depois de reiniciar.

## 5. Distribuição

1. **`.tar.zst` com o binário**, só a linha de comando. Compilar com `x86_64-unknown-linux-musl` evita depender da glibc de cada um.
2. **Pacotes**: AUR, `.rpm` e `.deb`, porque a política do polkit precisa ficar num lugar do sistema.
3. **AppImage** para a janela; o ajudante se instala à parte, com senha.
4. **Flatpak não serve para o Otimizador**: a caixa dele existe para impedir isto ([Flatpak](https://docs.flatpak.org/en/latest/sandbox-permissions.html) [link]). Serviria só para uma edição de ferramentas.

## 6. Fases

| Fase | Tamanho | O que entrega | Pronta quando |
|---|---|---|---|
| 0. Base | P (feita) | motor, 14 ajustes, linha de comando, testes no Windows | os testes passam |
| 1. Linux de verdade | P | compilar, rodar os testes e aplicar e desfazer cada ajuste em Arch/CachyOS, Fedora, Bazzite, Ubuntu e Debian | `diff` de `/etc` e dos valores vazio depois do desfazer, com reinício no meio |
| 2. Linha de comando útil | M | GameMode, MangoHud, Proton-GE, limpeza, Flatpak, perfil de energia | cada função com desfazer e teste em árvore inventada |
| 3. `core` no Linux | M, ~13 arquivos | a janela abre com Início, Dev tools, Cifras, SSH e Rede; polkit | nenhuma diferença nos testes do Windows |
| 4. Otimizador, Monitor e Limpeza na janela | G | as telas atuais sobre motores do Linux | 5 distribuições, KDE e GNOME, Wayland |
| 5. Jogos | G | Biblioteca, Saves, Upscale, editor do MangoHud | jogos reais no Proton |
| 6. Placa de vídeo e ventoinhas | G, risco alto | clocks, curvas, LACT | as provas de segurança do Windows, com placa AMD e NVIDIA na mão |
| Depois | | Clipes, RGB, Som, Tela | |

P: um crate pequeno. M: dezenas de arquivos. G: uma área inteira. A fase 1 é a que mais importa: até ela, tudo aqui é teoria bem testada.

## 7. Como compilar e testar num Linux

```sh
# num Linux com rustup; precisa do Rust 1.89 ou mais novo
cd rust/linux
cargo test --locked
cargo build --release --locked
./target/release/darkhub-linux pc
./target/release/darkhub-linux list
./target/release/darkhub-linux apply map-count             # só mostra
sudo ./target/release/darkhub-linux apply map-count --yes
sudo ./target/release/darkhub-linux undo map-count --yes

# binário que não depende da glibc
rustup target add x86_64-unknown-linux-musl
cargo build --release --locked --target x86_64-unknown-linux-musl
```

Primeiro teste, numa máquina virtual e com uma cópia antes:

```sh
mkdir -p ~/antes; sudo cp -a /etc ~/antes/etc; sysctl -a 2>/dev/null | sort > ~/antes/sysctl
sudo darkhub-linux apply --picks --yes; darkhub-linux apply --picks --yes
# reiniciar, conferir com `darkhub-linux list`, e só então:
sudo darkhub-linux undo --all --yes; darkhub-linux undo --all --yes
sudo diff -r ~/antes/etc /etc; sysctl -a 2>/dev/null | sort | diff ~/antes/sysctl -   # contadores do kernel mudam sozinhos
```

No Windows, os mesmos testes rodam com `cargo test --offline --manifest-path linux/Cargo.toml`, dentro de `rust`.
