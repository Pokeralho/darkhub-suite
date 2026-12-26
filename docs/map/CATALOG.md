<!-- GERADO por electron_feature_map.py em 2026-12-26T12:00:12. NAO edite a mao: rode `npm run map`. -->

# Catalogo de operacoes registradas (133)

Cada item do Otimizador/tweaks/etc. com o arquivo e a linha onde e definido e a funcao que ele executa.

## `electron/services/optimizer/DeepTweaksEngine.js`

| id | nome | categoria | risco | linha | executa |
|---|---|---|---|---|---|
| `tweak:taskbarAlignLeft` | Alinhar Barra de Tarefas à Esquerda | customization |  | 71 | `registro: TaskbarAl` |
| `tweak:taskbarEndTask` | Habilitar "Finalizar Tarefa" na Barra de Tarefas | customization |  | 77 | `registro: TaskbarEndTask` |
| `tweak:hideSearchBox` | Ocultar Caixa de Pesquisa da Barra de Tarefas | customization |  | 83 | `registro: SearchboxTaskbarMode` |
| `tweak:hideTaskViewButton` | Ocultar Botão Visão de Tarefas (Task View) | customization |  | 89 | `registro: ShowTaskViewButton` |
| `tweak:hideCopilotButton` | Ocultar Botão do Copilot na Barra de Tarefas | customization |  | 95 | `registro: ShowCopilotButton` |
| `tweak:showSecondsInClock` | Exibir Segundos no Relógio da Barra de Tarefas | customization |  | 101 | `registro: ShowSecondsInSystemClock` |
| `tweak:classicContextMenu` | Menu de Contexto Clássico (estilo Windows 10) | customization |  | 109 |  |
| `tweak:explorerOpenThisPC` | Abrir Explorador no "Este Computador" | customization |  | 116 | `registro: LaunchTo` |
| `tweak:showFileExtensions` | Exibir Extensões de Arquivos Conhecidos | customization |  | 122 | `registro: HideFileExt` |
| `tweak:showHiddenFiles` | Exibir Arquivos Ocultos e Protegidos do Sistema | customization |  | 128 | `registro: Hidden, ShowSuperHidden` |
| `tweak:explorerCompactMode` | Modo de Exibição Compacto no Explorador | customization |  | 134 | `registro: UseCompactMode` |
| `tweak:addCopyMoveToContextMenu` | Adicionar "Copiar Para" e "Mover Para" no Menu de Contexto | customization |  | 140 |  |
| `tweak:desktopIcons` | Exibir Ícones Essenciais na Área de Trabalho | customization |  | 155 |  |
| `tweak:darkModeAndColors` | Modo Escuro Completo no Sistema e Aplicativos | customization |  | 162 | `registro: SystemUsesLightTheme, AppsUseLightTheme, EnableTransparency` |
| `tweak:disableAeroShake` | Desativar Aero Shake (Chacoalhar Janelas) | customization |  | 172 | `registro: DisallowShaking` |
| `tweak:disableLockscreenBlur` | Desativar Desfoque na Tela de Login | customization |  | 178 | `registro: DisableAcrylicBackgroundOnLogon` |
| `tweak:hideHomeGallery` | Remover "Início" e "Galeria" do Explorador | customization |  | 596 | `registro: System.IsPinnedToNameSpaceTree` |
| `tweak:disableFolderDiscovery` | Explorador mais rápido em pastas grandes (sem detecção de tipo de pasta) | customization |  | 605 | `registro: FolderType` |
| `tweak:classicStartMenu` | Menu Iniciar anterior (antes do novo layout do 25H2) | customization |  | 611 | `registro: EnabledState` |
| `tweak:disableLockScreen` | Pular a tela de bloqueio (ir direto para a senha) | customization |  | 617 | `registro: NoLockScreen` |
| `tweak:hideSettingsHome` | Ocultar a página "Início" do app Configurações | customization |  | 623 | `registro: SettingsPageVisibility` |
| `tweak:batteryPercentage` | Porcentagem da bateria na barra de tarefas | customization |  | 629 | `registro: IsBatteryPercentageEnabled` |
| `tweak:scrollbarsAlwaysVisible` | Barras de rolagem sempre visíveis | customization |  | 635 | `registro: DynamicScrollbars` |
| `tweak:disableWindowSnapping` | Desativar o encaixe automático de janelas (Snap) | customization |  | 641 | `registro: WindowArrangementActive` |
| `tweak:numLockOnStartup` | Num Lock ligado ao iniciar | customization |  | 647 | `registro: InitialKeyboardIndicators` |
| `tweak:disableGameDvr` | Desativar Xbox Game DVR / Gravação em Segundo Plano | gaming |  | 256 | `registro: AppCaptureEnabled, GameDVR_Enabled` |
| `tweak:globalTimer` | Timer global (Windows 11) | gaming |  | 265 | `registro: GlobalTimerResolutionRequests` |
| `tweak:mmcssGames` | Prioridade Multimídia (MMCSS) para Jogos | gaming |  | 271 | `registro: NetworkThrottlingIndex, SystemResponsiveness, Priority, Scheduling Category, SFIO Priority` |
| `tweak:disableMouseAcceleration` | Desativar Aceleração do Mouse ("Aprimorar precisão do ponteiro") | gaming |  | 283 | `registro: MouseSpeed, MouseThreshold1, MouseThreshold2` |
| `tweak:disableStickyKeys` | Desativar Atalho das Teclas de Aderência (Shift 5x) | gaming |  | 293 | `registro: Flags` |
| `tweak:disableVBS` | Desativar VBS / Isolamento de Núcleo (HVCI)  [RISCO DE SEGURANÇA] | gaming | high | 299 | `registro: EnableVirtualizationBasedSecurity, Enabled` |
| `tweak:disableMpo` | Desativar Multiplane Overlay (MPO) | gaming |  | 366 | `registro: OverlayTestMode` |
| `group:hags` | HAGS (Agendamento de GPU acelerado por hardware) | gaming |  | 711 | `registro: HwSchMode` |
| `tweak:preferIPv4` | Preferir IPv4 em vez de IPv6 | network |  | 374 | `registro: DisabledComponents` |
| `tweak:disableIPv6` | Desativar IPv6 | network | medium | 380 | `registro: DisabledComponents` |
| `tweak:disableTeredo` | Desativar túnel Teredo | network |  | 387 | `registro: Teredo_State` |
| `tweak:standbyNetworkOff` | Sem rede durante a suspensão moderna (notebooks) | power |  | 400 | `registro: DCSettingIndex, ACSettingIndex` |
| `tweak:s3Sleep` | Usar suspensão S3 clássica em vez do Modern Standby | power | medium | 409 | `registro: PlatformAoAcOverride` |
| `tweak:disableTelemetry` | Reduzir Telemetria da Microsoft ao Mínimo | privacy | medium | 186 | `registro: AllowTelemetry, CEIPEnable` |
| `tweak:disableAiAndAds` | Desativar Recall (IA), Copilot e Sugestões Web na Pesquisa | privacy | medium | 196 | `registro: DisableAIDataAnalysis, AllowCloudSearch, BingSearchEnabled, DisableSearchBoxSuggestions, TurnOffWindowsCopilot` |
| `tweak:disableCortana` | Desativar Assistente Cortana (política legada) | privacy |  | 210 | `registro: AllowCortana` |
| `tweak:disableActivityHistory` | Desativar Histórico de Atividades (Timeline) | privacy |  | 216 | `registro: EnableActivityFeed, PublishUserActivities, UploadUserActivities` |
| `tweak:disableLocation` | Desativar Rastreamento de Localização (política) | privacy | medium | 222 | `registro: DisableLocation` |
| `tweak:disableDeliveryOptimization` | Desativar Otimização de Entrega P2P | privacy |  | 229 | `registro: DODownloadMode` |
| `tweak:disableErrorReporting` | Desativar Relatório de Erros do Windows | privacy |  | 235 | `registro: Disabled` |
| `tweak:blockAdsAndSuggestions` | Bloqueio de Anúncios e Sugestões do Windows | privacy |  | 241 | `registro: SystemPaneSuggestionsEnabled, SoftLandingEnabled, RotatingLockScreenEnabled, RotatingLockScreenOverlayEnabled, SubscribedContent-338388Enabled, SubscribedContent-338389Enabled, SubscribedContent-353694Enabled, SubscribedContent-353696Enabled, Enabled, TailoredExperiencesWithDiagnosticDataEnabled` |
| `tweak:disableStoreSearchResults` | Sem sugestões da Microsoft Store na pesquisa do Iniciar | privacy |  | 418 |  |
| `tweak:disableNotifications` | Desativar Central de Notificações e notificações pop-up | privacy |  | 441 | `registro: DisableNotificationCenter, ToastEnabled` |
| `tweak:blockDeviceMetadata` | Bloquear apps de fabricante baixados ao conectar dispositivos | privacy |  | 450 | `registro: PreventDeviceMetadataFromNetwork` |
| `tweak:blockPeripheralBloat` | Bloquear instalação automática do Razer Synapse e do Logi Download Assistant | privacy |  | 456 | `registro: DisableCoInstallers` |
| `tweak:disableWpbt` | Impedir que o firmware instale programas no Windows (WPBT) | privacy |  | 475 | `registro: DisableWpbtExecution` |
| `tweak:braveDebloat` | Brave sem Rewards, carteira cripto, VPN, IA e telemetria | privacy |  | 481 | `registro: BraveRewardsDisabled, BraveWalletDisabled, BraveVPNDisabled, BraveAIChatEnabled, BraveNewsDisabled, BraveTalkDisabled, TorDisabled, BraveStatsPingEnabled, BraveP3AEnabled, MetricsReportingEnabled, UrlKeyedAnonymizedDataCollectionEnabled, SafeBrowsingExtendedReportingEnabled` |
| `tweak:keepClassicOutlook` | Manter o Outlook clássico (sem migração para o "novo Outlook") | privacy |  | 495 | `registro: UseNewOutlook, HideNewOutlookToggle, DoNewOutlookAutoMigration, NewOutlookMigrationUserSetting` |
| `group:defenderPolicy` | Políticas do Microsoft Defender (desativação) | security | high | 702 | `registro: DisableAntiSpyware, DisableRealtimeMonitoring` |
| `tweak:disableHibernation` | Desativar Hibernação (apaga hiberfil.sys) | storage |  | 310 |  |
| `tweak:preventAutoBitLocker` | Impedir Criptografia Automática de Dispositivo (BitLocker)  [SEGURANÇA] | storage | medium | 322 | `registro: PreventDeviceEncryption` |
| `tweak:disableStorageSense` | Desativar o Sensor de Armazenamento | storage |  | 508 | `registro: 01` |
| `tweak:disableReservedStorage` | Liberar o Armazenamento Reservado (~7 GB) | storage |  | 514 |  |
| `tweak:disableFastStartup` | Desativar Inicialização Rápida (Fast Startup) | system |  | 328 | `registro: HiberbootEnabled` |
| `tweak:setUtcTime` | Relógio do Hardware em UTC (somente dual boot com Linux) | system | medium | 334 | `registro: RealTimeIsUniversal` |
| `tweak:disableBackgroundApps` | Bloquear Aplicativos UWP em Segundo Plano | system |  | 341 | `registro: GlobalUserDisabled, LetAppsRunInBackground` |
| `tweak:edgeOptimizations` | Otimização do Microsoft Edge (políticas) | system |  | 350 | `registro: BackgroundModeEnabled, StartupBoostEnabled, HideFirstRunExperience` |
| `tweak:longPaths` | Permitir caminhos de arquivo com mais de 260 caracteres | system |  | 541 | `registro: LongPathsEnabled` |
| `tweak:registryBackup` | Backup automático do registro (RegBack) | system |  | 547 | `registro: EnablePeriodicBackup` |
| `tweak:detailedBsod` | Tela azul (BSOD) com detalhes técnicos | system |  | 553 | `registro: DisplayParameters, DisableEmoticon` |
| `tweak:verboseLogon` | Mensagens detalhadas ao iniciar e desligar | system |  | 562 | `registro: VerboseStatus` |
| `tweak:legacyBootMenu` | Menu de boot clássico (F8 / Modo de Segurança) | system |  | 568 |  |
| `tweak:ntpPool` | Sincronizar o relógio com pool.ntp.org | system |  | 584 | `registro: NtpServer` |
| `tweak:rdpUnsignedNoWarning` | Sem aviso ao abrir arquivos .rdp não assinados  [SEGURANÇA] | system | medium | 658 | `registro: RedirectionWarningDialogVersion, RdpLaunchConsentAccepted` |
| `group:kernelCore` | Kernel: prioridade de primeiro plano e paginação do executivo | system |  | 677 | `registro: Win32PrioritySeparation, DisablePagingExecutive` |
| `group:visualEffects` | Efeitos visuais: melhor desempenho (usuário atual) | visuals |  | 686 | `registro: VisualFXSetting, UserPreferencesMask, MinAnimate, EnableAeroPeek, TaskbarAnimations, ListviewAlphaSelect, ListviewShadow` |

## `electron/services/optimizer/MoreTweaks.js`

| id | nome | categoria | risco | linha | executa |
|---|---|---|---|---|---|
| `tweak:amdDisableUlps` | AMD: desativar ULPS (economia de energia profunda) |  |  | 396 |  |
| `tweak:amdDisablePowerGating` | AMD: desativar power gating e estados dinâmicos |  |  | 402 |  |
| `tweak:amdDisableClockGating` | AMD: desativar clock gating do codificador de vídeo |  |  | 408 |  |
| `tweak:amdDisableAspm` | AMD: desativar ASPM do PCIe na placa |  |  | 414 |  |
| `tweak:nvidiaDisableDynamicPstate` | NVIDIA: desativar P-states dinâmicos |  |  | 420 |  |
| `tweak:nvidiaDisableAsyncPstates` | NVIDIA: desativar P-states assíncronos |  |  | 426 |  |
| `tweak:intelDisableAsyncFlips` | Intel: desativar async flips |  |  | 432 |  |
| `tweak:intelDisableAdaptiveVsync` | Intel: desativar V-Sync adaptativo do driver |  |  | 438 |  |
| `tweak:fasterMenus` | Menus e inicialização do Explorer mais rápidos | customization |  | 299 | `registro: MenuShowDelay, StartupDelayInMSec` |
| `tweak:hideStartRecommended` | Ocultar a seção "Recomendados" do Iniciar | customization |  | 308 | `registro: HideRecommendedSection` |
| `tweak:hideMeetNow` | Ocultar o botão "Reunir agora" da barra de tarefas | customization |  | 318 | `registro: HideSCAMeetNow` |
| `tweak:disableWidgets` | Desativar Widgets / Notícias e Interesses | customization |  | 324 | `registro: AllowNewsAndInterests` |
| `tweak:fastKeyboardRepeat` | Repetição de teclado mais rápida | gaming |  | 361 | `registro: KeyboardDelay, KeyboardSpeed` |
| `tweak:disableAccessibilityHotkeys` | Desativar atalhos de Teclas de Alternância e Teclas de Filtragem | gaming |  | 370 | `registro: Flags` |
| `tweak:disablePowerThrottling` | Desativar o Power Throttling (limitação de apps em segundo plano) | power |  | 381 | `registro: PowerThrottlingOff` |
| `tweak:usbNoPowerDrainRecovery` | USB: não desligar a porta após sobrecarga de energia | power | medium | 387 | `registro: AttemptRecoveryFromUsbPowerDrain` |
| `tweak:telemetryExtended` | Telemetria: pedidos de feedback, inventário de apps e dados opcionais | privacy |  | 239 | `registro: DoNotShowFeedbackNotifications, AllowCommercialDataPipeline, AllowDeviceNameInTelemetry, MicrosoftEdgeDataOptIn, NumberOfSIUFInPeriod, DisableMFUTracking, DisableInventory, AITEnable, NoExplicitFeedback, NoActiveHelp, HasAccepted, Start_TrackProgs` |
| `tweak:disableTelemetryTasks` | Desativar tarefas agendadas de telemetria | privacy |  | 258 |  |
| `tweak:disableAutoLoggers` | Desativar sessões de log de diagnóstico no boot (AutoLogger) | privacy |  | 266 |  |
| `tweak:disableFindMyDevice` | Desativar "Localizar meu dispositivo" | privacy | medium | 275 | `registro: AllowFindMyDevice` |
| `tweak:disableClickToDo` | Desativar o Click to Do (IA do Windows 11) | privacy |  | 282 | `registro: DisableClickToDo` |
| `tweak:disableSettingsAccountAds` | Sem propagandas do Microsoft 365 e da conta no app Configurações | privacy |  | 291 | `registro: DisableConsumerAccountStateContent` |
| `tweak:longerUpdatePause` | Permitir pausar o Windows Update por mais tempo | system |  | 332 | `registro: FlightSettingsMaxPauseDays` |
| `tweak:svchostGrouping` | Agrupar serviços em menos processos svchost | system |  | 338 |  |
| `tweak:webdavLargeFiles` | WebDAV: permitir arquivos maiores que 50 MB | system |  | 345 | `registro: FileSizeLimitInBytes` |
| `tweak:servicesManual` | Serviços do Windows em modo Manual (lista ampla) | system | medium | 351 |  |

## `electron/services/optimizer/SystemOptimizerService.js`

| id | nome | categoria | risco | linha | executa |
|---|---|---|---|---|---|
| `optimizer:optimizeAudioLatency` | Garantir Prioridade Alta do Áudio (temporário) | audio | safe | 258 | `MemoryEngine.optimizeAudioLatency` |
| `optimizer:disableGameBar` | Desativar Gravação em Segundo Plano (Game DVR) | gaming |  | 249 | `-> tweak:disableGameDvr (electron/services/optimizer/DeepTweaksEngine.js:256)` |
| `optimizer:optimizeGameRoute` | Prioridade Multimídia para Jogos (MMCSS) | gaming | moderate | 270 | `NetworkEngine.optimizeGameRoute`<br>`NetworkEngine.revertGameRoute`<br>`-> tweak:mmcssGames (electron/services/optimizer/DeepTweaksEngine.js:271)` |
| `optimizer:disableMouseAcceleration` | Desativar Aceleração do Mouse (precisão do ponteiro) | gaming |  | 392 | `-> tweak:disableMouseAcceleration (electron/services/optimizer/DeepTweaksEngine.js:283)` |
| `optimizer:kernelExtreme` | Kernel e Latência: prioridade de primeiro plano, MMCSS, NTFS e timer | gaming | moderate | 452 | `SystemEngine.applyExtremeKernelMod`<br>`SystemEngine.revertExtremeKernelMod`<br>`-> group:kernelCore (electron/services/optimizer/DeepTweaksEngine.js:677)`<br>`-> tweak:mmcssGames (electron/services/optimizer/DeepTweaksEngine.js:271)` |
| `optimizer:timerTuning` | Timer: desativar dynamic tick (BCD) | gaming | moderate | 469 | `SystemEngine.applyTimerTuning`<br>`SystemEngine.revertTimerTuning` |
| `optimizer:msiMode` | Modo MSI para a(s) GPU(s)  [AVANÇADO] | gaming | advanced | 530 | `SystemEngine.applyMsiMode`<br>`SystemEngine.revertMsiMode` |
| `optimizer:optimizeRAM` | Liberar Memória RAM (temporário) | memory | safe | 123 | `MemoryEngine.optimizeRAM` |
| `optimizer:flushDns` | Limpar Cache de DNS | network | safe | 97 | `NetworkEngine.flushDns` |
| `optimizer:networkExtreme` | Pilha TCP: RSC desligado, RSS ligado | network | moderate | 485 | `SystemEngine.networkExtremeStatus`<br>`SystemEngine.applyExtremeNetworkMod`<br>`SystemEngine.revertExtremeNetworkMod` |
| `optimizer:advancedNetwork` | Rede: TCP NoDelay/AckFrequency por adaptador, EEE off, QoS | network | moderate | 500 | `NetworkEngine.advancedNetworkApply`<br>`NetworkEngine.advancedNetworkRevert` |
| `optimizer:powerPlanHighPerformance` | Plano de Energia: Alto Desempenho | power | moderate | 135 | `PowerEngine.setHighPerformance`<br>`PowerEngine.restorePrevious`<br>`PowerEngine.isUltimateGuid` |
| `optimizer:powerPlanUltimate` | Plano de Energia: Desempenho Máximo | power | moderate | 153 | `PowerEngine.setUltimate`<br>`PowerEngine.restorePrevious`<br>`PowerEngine.isUltimateGuid` |
| `optimizer:powerPlanBalanced` | Plano de Energia: Equilibrado | power | safe | 171 | `PowerEngine.setBalanced` |
| `optimizer:powerPlanRestore` | Plano de Energia: Restaurar anterior | power | safe | 184 | `PowerEngine.restorePrevious` |
| `optimizer:cpuUnpark` | CPU: manter todos os núcleos ativos (plano atual, na tomada) | power | moderate | 515 | `SystemEngine.cpuUnparkStatus`<br>`SystemEngine.applyCpuUnpark`<br>`SystemEngine.revertCpuUnpark` |
| `optimizer:disableTelemetry` | Reduzir Telemetria ao Mínimo | privacy |  | 198 | `-> tweak:disableTelemetry (electron/services/optimizer/DeepTweaksEngine.js:186)` |
| `optimizer:disableLocation` | Desativar Localização (política) | privacy |  | 207 | `-> tweak:disableLocation (electron/services/optimizer/DeepTweaksEngine.js:222)` |
| `optimizer:disableActivityHistory` | Desativar Histórico de Atividades | privacy |  | 215 | `-> tweak:disableActivityHistory (electron/services/optimizer/DeepTweaksEngine.js:216)` |
| `optimizer:disableCortana` | Desativar Cortana (política legada) | privacy |  | 223 | `-> tweak:disableCortana (electron/services/optimizer/DeepTweaksEngine.js:210)` |
| `optimizer:disableAiAndAds` | Desativar Recall (IA), Copilot e Sugestões Web | privacy |  | 231 | `-> tweak:disableAiAndAds (electron/services/optimizer/DeepTweaksEngine.js:196)` |
| `optimizer:blockAdsAndSuggestions` | Bloquear Anúncios e Sugestões do Windows | privacy |  | 239 | `-> tweak:blockAdsAndSuggestions (electron/services/optimizer/DeepTweaksEngine.js:241)` |
| `optimizer:disableCoreIsolation` | Modo Hardcore: Desativar VBS / Integridade de Memória  [RISCO DE SEGURANÇA] | security | advanced | 306 | `SystemEngine.applyHardcoreGamerMode`<br>`SystemEngine.revertHardcoreGamerMode`<br>`-> tweak:disableVBS (electron/services/optimizer/DeepTweaksEngine.js:299)`<br>`-> tweak:disableHibernation (electron/services/optimizer/DeepTweaksEngine.js:310)` |
| `optimizer:disableServices` | Desativar Serviços Redundantes (WSearch, DiagTrack, CDPSvc, lfsvc) | services | advanced | 286 | `ServicesEngine.applyServicesTweak`<br>`ServicesEngine.revertServicesTweak`<br>`ServicesEngine.readServices` |
| `optimizer:cleanTemp` | Limpar Arquivos Temporários | storage | safe | 109 | `StorageEngine.cleanTempFiles` |
| `optimizer:disableHibernation` | Desativar Hibernação (liberar espaço do hiberfil.sys) | storage | moderate | 411 | `-> tweak:disableHibernation (electron/services/optimizer/DeepTweaksEngine.js:310)` |
| `optimizer:deepCleanOneDrive` | Desinstalar OneDrive | storage | moderate | 421 | `SystemEngine.deepCleanOneDrive` |
| `optimizer:classicContextMenu` | Menu de Contexto Clássico (Windows 11) | system |  | 340 | `-> tweak:classicContextMenu (electron/services/optimizer/DeepTweaksEngine.js:109)` |
| `optimizer:taskbarTweaks` | Barra de Tarefas: Esquerda, sem Pesquisa e sem Visão de Tarefas | system |  | 349 | `-> tweak:taskbarAlignLeft (electron/services/optimizer/DeepTweaksEngine.js:71)`<br>`-> tweak:hideSearchBox (electron/services/optimizer/DeepTweaksEngine.js:83)`<br>`-> tweak:hideTaskViewButton (electron/services/optimizer/DeepTweaksEngine.js:89)`<br>`-> tweak:taskbarEndTask (electron/services/optimizer/DeepTweaksEngine.js:77)` |
| `optimizer:taskbarEndTask` | Habilitar "Finalizar Tarefa" na Barra de Tarefas | system |  | 358 | `-> tweak:taskbarEndTask (electron/services/optimizer/DeepTweaksEngine.js:77)` |
| `optimizer:darkModeAndColors` | Modo Escuro no Sistema e Aplicativos | system |  | 367 | `-> tweak:darkModeAndColors (electron/services/optimizer/DeepTweaksEngine.js:162)` |
| `optimizer:explorerTweaks` | Explorador: Este Computador, Extensões e Itens Ocultos | system |  | 375 | `-> tweak:explorerOpenThisPC (electron/services/optimizer/DeepTweaksEngine.js:116)`<br>`-> tweak:showFileExtensions (electron/services/optimizer/DeepTweaksEngine.js:122)`<br>`-> tweak:showHiddenFiles (electron/services/optimizer/DeepTweaksEngine.js:128)`<br>`-> tweak:explorerCompactMode (electron/services/optimizer/DeepTweaksEngine.js:134)` |
| `optimizer:edgeOptimizations` | Microsoft Edge: Sem Execução em Segundo Plano | system |  | 384 | `-> tweak:edgeOptimizations (electron/services/optimizer/DeepTweaksEngine.js:350)` |
| `optimizer:preventAutoBitLocker` | Impedir Criptografia Automática do Dispositivo (BitLocker) | system |  | 400 | `-> tweak:preventAutoBitLocker (electron/services/optimizer/DeepTweaksEngine.js:322)` |
| `optimizer:removeCapabilities` | Remover Recursos Opcionais Legados & Recall | system | moderate | 435 | `SystemEngine.removeCapabilitiesAndRecall`<br>`SystemEngine.restoreCapabilities` |
| `optimizer:disableVisualEffects` | Efeitos Visuais: Melhor Desempenho | visuals | safe | 325 | `VisualsEngine.disableVisualEffects`<br>`VisualsEngine.revertVisualEffects`<br>`-> group:visualEffects (electron/services/optimizer/DeepTweaksEngine.js:686)` |
