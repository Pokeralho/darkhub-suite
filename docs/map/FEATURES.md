<!-- GERADO por electron_feature_map.py em 2026-12-24T11:14:48. NAO edite a mao: rode `npm run map`. -->

# Mapa de funcionalidades (tela -> IPC -> backend)
Fluxo: `src/pages/*.tsx` chama `window.darkhub.<ns>.<metodo>()` -> `electron/preload.js` -> canal IPC -> handler -> servico.

## Outros

### AutoClicker  (rota `autoclicker`)
- Tela: `src/pages/AutoClicker.tsx`
- Componentes/hooks usados: `src/components/HotkeyCapture.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/utils/hotkey.ts`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/main.js`, `electron/services/autoclicker/PointPicker.js`

| API | canal | handler | chama |
|---|---|---|---|
| `autoclicker.macroClear` | `autoclicker:macroClear` | `electron/main.js:3122` | `autoClicker.macroClear` |
| `autoclicker.macroCompileExe` | `autoclicker:macroCompileExe` | `electron/main.js:3146` | `autoClicker.macroCompileExe`<br>`makePointPicker() (electron/services/autoclicker/PointPicker.js)` |
| `autoclicker.macroOpenFile` | `autoclicker:macroOpenFile` | `electron/main.js:3123` | `autoClicker.state`<br>`autoClicker.macroLoadFromPath` |
| `autoclicker.macroPlayStart` | `autoclicker:macroPlayStart` | `electron/main.js:3120` | `autoClicker.macroPlayStart` |
| `autoclicker.macroPlayStop` | `autoclicker:macroPlayStop` | `electron/main.js:3121` | `autoClicker.macroPlayStop` |
| `autoclicker.macroRecordStart` | `autoclicker:macroRecordStart` | `electron/main.js:3118` | `autoClicker.macroRecordStart` |
| `autoclicker.macroRecordStop` | `autoclicker:macroRecordStop` | `electron/main.js:3119` | `autoClicker.macroRecordStop` |
| `autoclicker.macroSaveFile` | `autoclicker:macroSaveFile` | `electron/main.js:3136` | `autoClicker.macroSaveToPath` |
| `autoclicker.macroSetConfig` | `autoclicker:macroSetConfig` | `electron/main.js:3117` | `autoClicker.macroSetConfig` |
| `autoclicker.onChanged` | `autoclicker:changed` | `nao encontrado` |  |
| `autoclicker.setHotkey` | `autoclicker:setHotkey` | `electron/main.js:3115` | `autoClicker.setHotkey` |
| `autoclicker.setTabActive` | `autoclicker:setTabActive` | `electron/main.js:3116` |  |
| `autoclicker.start` | `autoclicker:start` | `electron/main.js:3111` | `autoClicker.start` |
| `autoclicker.status` | `autoclicker:status` | `electron/main.js:3110` | `autoClicker.state` |
| `autoclicker.stop` | `autoclicker:stop` | `electron/main.js:3112` | `autoClicker.stop` |
| `autoclicker.waypointsPickScreen` | `autoclicker:waypointsPickScreen` | `electron/main.js:3164` | `autoClicker.state`<br>`autoClicker.waypointsAddPicked` |
| `autoclicker.waypointsPlay` | `autoclicker:waypointsPlay` | `electron/main.js:3163` | `autoClicker.waypointsPlay` |
| `autoclicker.waypointsSave` | `autoclicker:waypointsSave` | `electron/main.js:3162` | `autoClicker.waypointsSave` |

### Before/after benchmark  (rota `benchmark`)
- Tela: `src/pages/Benchmark.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Limpeza profunda  (rota `cleaner`)
- Tela: `src/pages/Cleaner.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/recovery/rescueUtils.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### File Converter  (rota `converter`)
- Tela: `src/pages/FileConverter.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/ipc/converterIpc.js`, `electron/main.js`, `electron/services/converter/DocumentConverter.js`, `electron/services/converter/MediaConverter.js`, `electron/services/converter/docRoutes.js`, `electron/services/converter/vendorTools.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.grantDroppedFiles` | `dialog:grantDroppedFiles` | `electron/main.js:1935` | `filePaths.slice`<br>`granted.push` |
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `dialog.selectFolder` | `dialog:selectFolder` | `electron/main.js:1960` |  |
| `files.archiveOperation` | `files:archiveOperation` | `electron/main.js:2190` | `archiveOps.compress`<br>`archiveOps.extract` |
| `files.cancelConvert` | `files:cancelConvert` | `electron/ipc/converterIpc.js:96` | `jobs.get`<br>`job.cancel` |
| `files.convertDocuments` | `files:convertDocuments` | `electron/ipc/converterIpc.js:94` | `documents.convert` |
| `files.convertImages` | `files:convertImages` | `electron/ipc/converterIpc.js:86` | `images.convert` |
| `files.convertMedia` | `files:convertMedia` | `electron/ipc/converterIpc.js:88` | `ffmpegPath.trim`<br>`convertMedia() (electron/services/converter/MediaConverter.js)` |
| `files.converterCapabilities` | `files:converterCapabilities` | `electron/ipc/converterIpc.js:113` | `hw.map`<br>`jobs.values`<br>`job.cancel`<br>`detectHwEncoders() (electron/services/converter/MediaConverter.js)` |
| `files.docTargets` | `files:docTargets` | `electron/ipc/converterIpc.js:108` | `commonOutputs() (electron/services/converter/docRoutes.js)` |
| `files.onConvertProgress` | `files:convertProgress` | `nao encontrado` |  |

### darkos  (rota `darkos`)
- Tela: `src/pages/DarkOSCenter.tsx`
- Componentes/hooks usados: `src/components/darkos/DarkOSConfirmDialog.tsx`, `src/components/darkos/DarkOSProgress.tsx`, `src/components/darkos/DarkOSReleaseCard.tsx`, `src/components/darkos/DarkOSSystemPanel.tsx`, `src/components/darkos/DarkOSUsbCard.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`, `src/utils/darkosData.ts`
- Arquivos de backend: `electron/configManager.js`, `electron/ipc/darkosIpc.js`, `electron/main.js`, `electron/services/PowerShellRunner.js`, `electron/services/UpdateService.js`, `electron/services/downloads/registerDownloadsIPC.js`, `electron/services/optimizer/AppManagerEngine.js`, `electron/services/optimizer/DefenderControlEngine.js`, `electron/services/optimizer/ElevationHelper.js`, `electron/services/optimizer/SystemOptimizerService.js`

| API | canal | handler | chama |
|---|---|---|---|
| `darkos.latestRelease` | `darkos:latestRelease` | `electron/ipc/darkosIpc.js:67` |  |
| `darkos.onRunEvent` | `darkos:runEvent` | `nao encontrado` |  |
| `darkos.reinstallEdge` | `darkos:reinstallEdge` | `electron/ipc/darkosIpc.js:50` | `svc.revertChange`<br>`ElevationHelper.runElevatedPowerShell (electron/services/optimizer/ElevationHelper.js)` |
| `downloads.add` | `downloads:add` | `electron/services/downloads/registerDownloadsIPC.js:49` | `manager.add` |
| `optimizer.getGpuInfo` | `optimizer:getGpuInfo` | `electron/main.js:1993` | `AppManagerEngine.getGpuInfo (electron/services/optimizer/AppManagerEngine.js)` |
| `optimizer.openTamperSettings` | `optimizer:openTamperSettings` | `electron/main.js:2164` | `DefenderControlEngine.openTamperSettings (electron/services/optimizer/DefenderControlEngine.js)` |
| `optimizer.run` | `optimizer:run` | `electron/main.js:790` | `sender.send`<br>`SystemOptimizerService.runTasks (electron/services/optimizer/SystemOptimizerService.js)` |
| `settings.getConfig` | `settings:getConfig` | `electron/main.js:1682` | `loadPersistedConfig() (electron/configManager.js)` |
| `settings.updateStartupBehavior` | `settings:updateStartupBehavior` | `electron/main.js:1762` | `runPowerShell() (electron/services/PowerShellRunner.js)`<br>`stripBom() (electron/services/PowerShellRunner.js)`<br>`loadPersistedConfig() (electron/configManager.js)`<br>`saveConfig() (electron/configManager.js)` |
| `shell.openExternal` | `shell:openExternal` | `electron/main.js:1486` | `RENDERER_SYSTEM_URIS.has`<br>`raw.toLowerCase`<br>`parsed.toString`<br>`cp.spawn` |
| `system.getLiveStats` | `system:getLiveStats` | `electron/main.js:1807` | `liveCpu.sample` |
| `updater.check` | `updater:check` | `electron/services/UpdateService.js:461` |  |
| `updater.download` | `updater:download` | `electron/services/UpdateService.js:462` |  |
| `updater.getStatus` | `updater:getStatus` | `electron/services/UpdateService.js:455` |  |
| `updater.install` | `updater:install` | `electron/services/UpdateService.js:463` | `webContents.send` |
| `updater.onEvent` | `updater:event` | `nao encontrado` |  |

### DarkPacer (FPS Lock)  (rota `darkpacer`)
- Tela: `src/pages/FramePacer.tsx`
- Componentes/hooks usados: `src/components/VulkanLowLatencyCard.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Dashboard  (rota `dashboard`)
- Tela: `src/pages/Dashboard.tsx`
- Componentes/hooks usados: `src/components/ExtensionFrame.tsx`, `src/components/icons/index.tsx`, `src/components/library/Sparkline.tsx`, `src/components/ui/PageHeader.tsx`, `src/hooks/useDialogA11y.ts`, `src/hooks/useJunkScanner.ts`, `src/hooks/useRecentActivity.ts`, `src/hooks/useSecurityScore.ts`, `src/hooks/useSensorHistory.ts`, `src/hooks/useSystemMetrics.ts`, `src/lib/extensions.ts`, `src/utils/sensorReading.ts`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/hal/HardwareHAL.js`, `electron/ipc/hubIpc.js`, `electron/main.js`, `electron/services/HardwareService.js`, `electron/services/optimizer/MemoryEngine.js`, `electron/services/optimizer/StorageEngine.js`, `electron/services/optimizer/SystemEngine.js`

| API | canal | handler | chama |
|---|---|---|---|
| `ext.call` | `ext:call` | `electron/ipc/hubIpc.js:152` | `host.call` |
| `ext.doc` | `ext:doc` | `electron/ipc/hubIpc.js:151` | `host.doc` |
| `ext.log` | `ext:log` | `electron/ipc/hubIpc.js:155` | `host.log` |
| `hardware.onUpdate` | `hardware:update` | `nao encontrado` |  |
| `hardware.startPolling` | `hardware:startPolling` | `electron/services/HardwareService.js:64` | `hookedSenders.has`<br>`hookedSenders.add`<br>`sender.once`<br>`hookedSenders.delete` |
| `hardware.stopPolling` | `hardware:stopPolling` | `electron/services/HardwareService.js:82` | `perSender.get`<br>`perSender.set`<br>`perSender.delete`<br>`HAL.getSnapshot (electron/hal/HardwareHAL.js)` |
| `hub.list` | `hub:list` | `electron/ipc/hubIpc.js:132` | `svc.list` |
| `hub.onEvent` | `hub:event` | `nao encontrado` |  |
| `optimizer.applyTweak` | `optimizer:applyTweak` | `electron/main.js:2003` | `MemoryEngine.optimizeRAM (electron/services/optimizer/MemoryEngine.js)`<br>`StorageEngine.cleanTempFiles (electron/services/optimizer/StorageEngine.js)`<br>`SystemEngine.repairWindows (electron/services/optimizer/SystemEngine.js)` |
| `optimizer.createRestorePoint` | `optimizer:createRestorePoint` | `electron/main.js:805` | `SystemEngine.createRestorePoint (electron/services/optimizer/SystemEngine.js)` |
| `security.getSecurityScore` | `security:getSecurityScore` | `electron/main.js:2866` |  |
| `shell.openExternal` | `shell:openExternal` | `electron/main.js:1486` | `RENDERER_SYSTEM_URIS.has`<br>`raw.toLowerCase`<br>`parsed.toString`<br>`cp.spawn` |
| `system.getJunkEstimate` | `system:getJunkEstimate` | `electron/main.js:1218` |  |

### Decryption  (rota `decryption`)
- Tela: `src/pages/Decryption.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/lib/cipherTools.ts`
- Sem chamadas IPC (tela apenas de interface).

### dev-icons  (rota `dev-icons`)
- Tela: `src/pages/Home.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/EclipseGauge.tsx`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/ipc/driverIpc.js`, `electron/main.js`, `electron/services/PowerShellRunner.js`

| API | canal | handler | chama |
|---|---|---|---|
| `driver.detect` | `driver:detect` | `electron/ipc/driverIpc.js:23` | `svc.detectAdapters` |
| `pge.openPortable` | `pge:openPortable` | `electron/main.js:1550` |  |
| `system.getInfo` | `system:getInfo` | `electron/main.js:865` | `cpuModel.includes`<br>`si.cpu`<br>`runCommand() (electron/services/PowerShellRunner.js)` |
| `system.getMemory` | `system:getMemory` | `electron/main.js:1802` |  |

### Developer Tools  (rota `devtools`)
- Tela: `src/pages/DevTools.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`, `src/devtools/ColorPicker.tsx`, `src/devtools/TextToolViews.tsx`, `src/devtools/UnitConverter.tsx`, `src/devtools/color.ts`, `src/devtools/textTools.ts`, `src/devtools/ui.tsx`, `src/devtools/units.ts`
- Sem chamadas IPC (tela apenas de interface).

### Disk Studio & Rescue  (rota `disk-rescue`)
- Tela: `src/pages/Cleaner.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/recovery/rescueUtils.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### DLL Injector  (rota `dll-injector`)
- Tela: `src/pages/DllInjector.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/main.js`, `electron/services/FramePacerEngine.js`, `electron/services/PowerShellRunner.js`, `electron/services/injectPolicy.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `injector.inject` | `injector:inject` | `electron/main.js:1832` | `i.test`<br>`dllPath.trim`<br>`stdout.includes`<br>`stdout.trim` |

### DLSS Manager  (rota `dlss5`)
- Tela: `src/pages/Dlss5Manager.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/ipc/diskScanIpc.js`, `electron/main.js`

| API | canal | handler | chama |
|---|---|---|---|
| `diskscan.pickFolder` | `diskscan:pickFolder` | `electron/ipc/diskScanIpc.js:15` |  |
| `shell.openExternal` | `shell:openExternal` | `electron/main.js:1486` | `RENDERER_SYSTEM_URIS.has`<br>`raw.toLowerCase`<br>`parsed.toString`<br>`cp.spawn` |

### Download Manager  (rota `downloads`)
- Tela: `src/pages/Downloads.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/services/downloads/registerDownloadsIPC.js`

| API | canal | handler | chama |
|---|---|---|---|
| `downloads.add` | `downloads:add` | `electron/services/downloads/registerDownloadsIPC.js:49` | `manager.add` |
| `downloads.chooseDir` | `downloads:chooseDir` | `electron/services/downloads/registerDownloadsIPC.js:74` | `manager.shutdown` |
| `downloads.list` | `downloads:list` | `electron/services/downloads/registerDownloadsIPC.js:48` | `manager.list`<br>`manager.getSettings` |
| `downloads.onUpdate` | `downloads:update` | `nao encontrado` |  |
| `downloads.setSettings` | `downloads:setSettings` | `electron/services/downloads/registerDownloadsIPC.js:61` | `manager.setSettings` |

### Driver Center  (rota `driver`)
- Tela: `src/pages/DriverCenter.tsx`
- Componentes/hooks usados: `src/components/drivers/MissingDrivers.tsx`, `src/components/icons/index.tsx`, `src/components/optimizer/WuDiagnosis.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/ipc/restoreIpc.js`, `electron/ipc/winToolsIpc.js`, `electron/services/optimizer/wuDiagnose.js`

| API | canal | handler | chama |
|---|---|---|---|
| `restore.status` | `restore:status` | `electron/ipc/restoreIpc.js:12` | `svc.status` |
| `wintools.diagnoseWu` | `wintools:diagnoseWu` | `electron/ipc/winToolsIpc.js:17` | `diagnoseWindowsUpdate() (electron/services/optimizer/wuDiagnose.js)` |
| `wintools.run` | `wintools:run` | `electron/ipc/winToolsIpc.js:15` | `engine.run` |

### framepacer  (rota `framepacer`)
- Tela: `src/pages/FramePacer.tsx`
- Componentes/hooks usados: `src/components/VulkanLowLatencyCard.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### GPU benchmark  (rota `gpubench`)
- Tela: `src/pages/GpuBench.tsx`
- Componentes/hooks usados: `src/components/gpubench/RankingTop.tsx`, `src/components/gpubench/RunOverlay.tsx`, `src/components/gpubench/StressPanel.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/ipc/gpuBenchIpc.js`

| API | canal | handler | chama |
|---|---|---|---|
| `gpubench.onEvent` | `gpubench:event` | `nao encontrado` |  |
| `gpubench.ranking` | `gpubench:ranking` | `electron/ipc/gpuBenchIpc.js:29` | `svc.ranking` |
| `gpubench.viewport` | `gpubench:viewport` | `electron/ipc/gpuBenchIpc.js:30` | `svc.viewport` |

### Home  (rota `home`)
- Tela: `src/pages/Home.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/EclipseGauge.tsx`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/ipc/driverIpc.js`, `electron/main.js`, `electron/services/PowerShellRunner.js`

| API | canal | handler | chama |
|---|---|---|---|
| `driver.detect` | `driver:detect` | `electron/ipc/driverIpc.js:23` | `svc.detectAdapters` |
| `pge.openPortable` | `pge:openPortable` | `electron/main.js:1550` |  |
| `system.getInfo` | `system:getInfo` | `electron/main.js:865` | `cpuModel.includes`<br>`si.cpu`<br>`runCommand() (electron/services/PowerShellRunner.js)` |
| `system.getMemory` | `system:getMemory` | `electron/main.js:1802` |  |

### Juuzou  (rota `juuzou`)
- Tela: `src/pages/Juuzou.tsx`
- Componentes/hooks usados: `src/components/EmbeddedSitePage.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Kakugan  (rota `kakugan`)
- Tela: `src/pages/Kakugan.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Library  (rota `library`)
- Tela: `src/pages/Library.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/icons/index.tsx`, `src/components/library/GameCard.tsx`, `src/components/library/GameDiscoveryModal.tsx`, `src/components/library/GameEditorModal.tsx`, `src/components/library/ProfileEditor.tsx`, `src/components/library/types.ts`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`
- Arquivos de backend: `electron/latencyGuardian.js`, `electron/main.js`, `electron/optiscalerManager.js`, `electron/services/library/gogGames.js`, `electron/services/library/launchGame.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `dialog.selectFolder` | `dialog:selectFolder` | `electron/main.js:1960` |  |
| `latency.launchGameWithProfile` | `latency:launchGameWithProfile` | `electron/latencyGuardian.js:1345` | `pingHost.trim`<br>`launchTrackedGame() (electron/services/library/launchGame.js)`<br>`parseLaunchPayload() (electron/services/library/launchGame.js)` |
| `library.discover` | `library:discover` | `electron/main.js:1361` | `steamSvc.getSteamPath`<br>`steamSvc.getLibraryPaths`<br>`steamPaths.push`<br>`content.matchAll` |
| `library.fetchCover` | `library:fetchCover` | `electron/main.js:1290` | `service.fetchCover`<br>`i.test`<br>`folder.startsWith`<br>`exeKey.startsWith` |
| `library.list` | `library:list` | `electron/main.js:1226` | `webContents.send` |
| `library.onUpdated` | `library:updated` | `nao encontrado` |  |
| `library.remove` | `library:remove` | `electron/main.js:1275` |  |
| `library.upsert` | `library:upsert` | `electron/main.js:1238` |  |
| `library.upsertBulk` | `library:upsertBulk` | `electron/main.js:1256` |  |
| `optiscaler.apply` | `optiscaler:apply` | `electron/optiscalerManager.js:1276` |  |

### LuluFlix  (rota `luluflix`)
- Tela: `src/pages/LuluFlix.tsx`
- Componentes/hooks usados: `src/components/EmbeddedSitePage.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Scheduled maintenance  (rota `maintenance`)
- Tela: `src/pages/Maintenance.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### EXIF Editor  (rota `metadata`)
- Tela: `src/pages/MetaDataEditor.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/ipc/metadataIpc.js`, `electron/main.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.grantDroppedFiles` | `dialog:grantDroppedFiles` | `electron/main.js:1935` | `filePaths.slice`<br>`granted.push` |
| `dialog.saveFile` | `dialog:saveFile` | `electron/main.js:1970` |  |
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `metax.read` | `metax:read` | `electron/ipc/metadataIpc.js:38` | `service.read` |
| `metax.removeStream` | `metax:removeStream` | `electron/ipc/metadataIpc.js:59` | `service.removeStream` |
| `metax.setFileProps` | `metax:setFileProps` | `electron/ipc/metadataIpc.js:54` | `service.setFileProps` |
| `metax.write` | `metax:write` | `electron/ipc/metadataIpc.js:39` | `service.write` |

### System Monitor  (rota `monitor`)
- Tela: `src/pages/SystemMonitor.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/gpubench/RunOverlay.tsx`, `src/components/icons/index.tsx`, `src/components/library/Sparkline.tsx`, `src/components/monitor/AdvancedSensorsPanel.tsx`, `src/components/monitor/LhmSensorTree.tsx`, `src/components/monitor/PowerPanel.tsx`, `src/components/monitor/PsuCatalogPicker.tsx`, `src/components/monitor/SensorHistoryPanel.tsx`, `src/components/monitor/WallCalibration.tsx`, `src/components/ui/PageHeader.tsx`, `src/hooks/useDeepHardware.ts`, `src/hooks/useSensorHistory.ts`, `src/hooks/useSystemMetrics.ts`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/hal/HardwareHAL.js`, `electron/hal/collectors/lhmState.js`, `electron/ipc/gpuBenchIpc.js`, `electron/ipc/hwSensorsIpc.js`, `electron/ipc/overlayIpc.js`, `electron/main.js`, `electron/services/DeepHardwareService.js`, `electron/services/HardwareService.js`

| API | canal | handler | chama |
|---|---|---|---|
| `app.getResourceUsage` | `app:getResourceUsage` | `electron/main.js:1559` | `metrics.map`<br>`processes.reduce` |
| `gpubench.onEvent` | `gpubench:event` | `nao encontrado` |  |
| `gpubench.viewport` | `gpubench:viewport` | `electron/ipc/gpuBenchIpc.js:30` | `svc.viewport` |
| `hardware.onUpdate` | `hardware:update` | `nao encontrado` |  |
| `hardware.startPolling` | `hardware:startPolling` | `electron/services/HardwareService.js:64` | `hookedSenders.has`<br>`hookedSenders.add`<br>`sender.once`<br>`hookedSenders.delete` |
| `hardware.stopPolling` | `hardware:stopPolling` | `electron/services/HardwareService.js:82` | `perSender.get`<br>`perSender.set`<br>`perSender.delete`<br>`HAL.getSnapshot (electron/hal/HardwareHAL.js)` |
| `overlay.show` | `overlay:show` | `electron/ipc/overlayIpc.js:39` |  |
| `sensors.resetMinMax` | `sensors:resetMinMax` | `electron/ipc/hwSensorsIpc.js:63` | `lhmState.resetMinMax (electron/hal/collectors/lhmState.js)` |
| `system.getDeepCategory` | `system:getDeepCategory` | `electron/main.js:927` | `DeepHardwareService.getCategory (electron/services/DeepHardwareService.js)` |
| `system.runBenchmark` | `system:runBenchmark` | `electron/main.js:1041` | `hrtime.bigint`<br>`parentPort.postMessage`<br>`mops.toFixed`<br>`ms.toFixed` |

### Network & Latency  (rota `networktools`)
- Tela: `src/pages/NetworkTools.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/network/LatencyLab.tsx`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`
- Arquivos de backend: `electron/networkIPC.js`, `electron/services/NetLatencyService.js`, `electron/services/PowerShellRunner.js`, `electron/services/network/hostValidation.js`, `electron/services/network/netDiagnostics.js`

| API | canal | handler | chama |
|---|---|---|---|
| `network.adapterInfo` | `network:adapterInfo` | `electron/networkIPC.js:138` | `lines.push`<br>`lines.join` |
| `network.dnsInfo` | `network:dnsInfo` | `electron/networkIPC.js:126` |  |
| `network.flushDns` | `network:flushDns` | `electron/networkIPC.js:102` |  |
| `network.ping` | `network:ping` | `electron/networkIPC.js:25` | `output.match`<br>`runCommand() (electron/services/PowerShellRunner.js)`<br>`assertSafeHost() (electron/services/network/hostValidation.js)` |
| `network.portScan` | `network:portScan` | `electron/networkIPC.js:45` | `net.Socket`<br>`socket.setTimeout`<br>`socket.on`<br>`socket.destroy` |
| `network.renewIp` | `network:renewIp` | `electron/networkIPC.js:152` | `renewIp() (electron/services/network/netDiagnostics.js)` |
| `network.resetTcp` | `network:resetTcp` | `electron/networkIPC.js:107` | `NetLatencyService.resetStack (electron/services/NetLatencyService.js)` |
| `network.tracert` | `network:tracert` | `electron/networkIPC.js:130` | `assertSafeHost() (electron/services/network/hostValidation.js)`<br>`tracertText() (electron/services/network/netDiagnostics.js)` |

### Image OCR  (rota `ocr`)
- Tela: `src/pages/ImageTextExtractor.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/configManager.js`, `electron/ipc/shareIpc.js`, `electron/main.js`, `electron/services/susuya/Screenshot.js`, `electron/services/vault/vaultAutoLock.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `ocr.extractText` | `ocr:extractText` | `electron/main.js:2208` | `base64Data.replace`<br>`img.resize`<br>`img.grayscale`<br>`img.clone` |
| `share.grabRegion` | `share:grabRegion` | `electron/ipc/shareIpc.js:265` | `img.toDataURL`<br>`img.getSize`<br>`grabRegionImage() (electron/services/susuya/Screenshot.js)` |

### System Optimizer  (rota `optimizer`)
- Tela: `src/pages/Optimizer.tsx`
- Componentes/hooks usados: `src/components/darkos/DarkOSOptimizerHint.tsx`, `src/components/icons/index.tsx`, `src/components/optimizer/WindowsToolsPanel.tsx`, `src/components/optimizer/WuDiagnosis.tsx`, `src/components/optimizer/tweakSearch.ts`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`, `src/hooks/useDialogA11y.ts`
- Arquivos de backend: `electron/ipc/darkosIpc.js`, `electron/ipc/winToolsIpc.js`, `electron/main.js`, `electron/services/optimizer/wuDiagnose.js`

| API | canal | handler | chama |
|---|---|---|---|
| `darkos.isDarkOS` | `darkos:isDarkOS` | `electron/ipc/darkosIpc.js:65` | `darkhub.ink` |
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `wintools.diagnoseWu` | `wintools:diagnoseWu` | `electron/ipc/winToolsIpc.js:17` | `diagnoseWindowsUpdate() (electron/services/optimizer/wuDiagnose.js)` |
| `wintools.run` | `wintools:run` | `electron/ipc/winToolsIpc.js:15` | `engine.run` |

### OptiScaler Manager  (rota `optiscaler`)
- Tela: `src/pages/OptiScalerManager.tsx`
- Componentes/hooks usados: `src/components/darkos/DarkOSConfirmDialog.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/main.js`, `electron/optiscalerManager.js`, `electron/services/SecureDownload.js`, `electron/services/dlss5/Dlss5Service.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `dlss5.getSteamGames` | `dlss5:getSteamGames` | `electron/services/dlss5/Dlss5Service.js:739` | `service.getInstalledSteamGames` |
| `dlss5.scanGame` | `dlss5:scanGame` | `electron/services/dlss5/Dlss5Service.js:756` | `service.scanGameDirectory` |
| `library.list` | `library:list` | `electron/main.js:1226` | `webContents.send` |
| `library.remove` | `library:remove` | `electron/main.js:1275` |  |
| `library.upsert` | `library:upsert` | `electron/main.js:1238` |  |
| `optiscaler.analyze` | `optiscaler:analyze` | `electron/optiscalerManager.js:1268` |  |
| `optiscaler.apply` | `optiscaler:apply` | `electron/optiscalerManager.js:1276` |  |
| `optiscaler.checkUpdate` | `optiscaler:checkUpdate` | `electron/optiscalerManager.js:1316` | `i.test`<br>`fetchJson() (electron/services/SecureDownload.js)`<br>`assetSha256() (electron/services/SecureDownload.js)` |
| `optiscaler.createManualBackup` | `optiscaler:createManualBackup` | `electron/optiscalerManager.js:1308` |  |
| `optiscaler.deleteBackup` | `optiscaler:deleteBackup` | `electron/optiscalerManager.js:1300` |  |
| `optiscaler.downloadUpdate` | `optiscaler:downloadUpdate` | `electron/optiscalerManager.js:1329` |  |
| `optiscaler.listBackups` | `optiscaler:listBackups` | `electron/optiscalerManager.js:1284` |  |
| `optiscaler.restoreBackup` | `optiscaler:restoreBackup` | `electron/optiscalerManager.js:1292` |  |

### In-game overlay  (rota `overlay`)
- Tela: `src/pages/GameOverlay.tsx`
- Componentes/hooks usados: `src/components/HotkeyCapture.tsx`, `src/components/gpubench/RunOverlay.tsx`, `src/components/icons/index.tsx`, `src/components/monitor/PowerPanel.tsx`, `src/components/monitor/PsuCatalogPicker.tsx`, `src/components/monitor/WallCalibration.tsx`, `src/components/ui/PageHeader.tsx`, `src/utils/hotkey.ts`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/ipc/gpuBenchIpc.js`

| API | canal | handler | chama |
|---|---|---|---|
| `gpubench.onEvent` | `gpubench:event` | `nao encontrado` |  |
| `gpubench.viewport` | `gpubench:viewport` | `electron/ipc/gpuBenchIpc.js:30` | `svc.viewport` |

### overlay-editor  (rota `overlay-editor`)
- Tela: `src/pages/OverlayEditor.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/overlay/OverlayStage.tsx`, `src/components/overlay/sanitizeCss.ts`, `src/components/ui/PageHeader.tsx`, `src/utils/visibleInterval.ts`
- Sem chamadas IPC (tela apenas de interface).

### Password Vault  (rota `passwords`)
- Tela: `src/pages/PasswordManager.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/components/vault/BrowserExtensionSection.tsx`, `src/components/vault/VaultTransferSection.tsx`
- Arquivos de backend: `electron/ipc/shareIpc.js`, `electron/main.js`, `electron/services/vaultBridge/vaultHardening.js`, `electron/vaultCrypto.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `dialog.selectFolder` | `dialog:selectFolder` | `electron/main.js:1960` |  |
| `share.qr` | `share:qr` | `electron/ipc/shareIpc.js:257` | `s.startsWith`<br>`QRCode.toDataURL` |
| `vault.add` | `vault:add` | `electron/main.js:2516` | `crypto.randomUUID` |
| `vault.changeMasterPassword` | `vault:changeMasterPassword` | `electron/main.js:2600` | `crypto.randomBytes`<br>`recoveryWords.join`<br>`buildKdf() (electron/vaultCrypto.js)`<br>`encryptVaultData() (electron/vaultCrypto.js)` |
| `vault.copyPassword` | `vault:copyPassword` | `electron/main.js:2583` | `clipboard.writeText`<br>`clipboard.readText`<br>`clipboard.clear` |
| `vault.export` | `vault:export` | `electron/main.js:2659` |  |
| `vault.import` | `vault:import` | `electron/main.js:2668` | `backupVaultFile() (electron/services/vaultBridge/vaultHardening.js)` |
| `vault.init` | `vault:init` | `electron/main.js:2409` | `crypto.randomBytes`<br>`recoveryWords.join`<br>`buildKdf() (electron/vaultCrypto.js)`<br>`encryptVaultData() (electron/vaultCrypto.js)` |
| `vault.list` | `vault:list` | `electron/main.js:2501` |  |
| `vault.lock` | `vault:lock` | `electron/main.js:2496` |  |
| `vault.onLocked` | `vault:locked` | `nao encontrado` |  |
| `vault.remove` | `vault:remove` | `electron/main.js:2566` |  |
| `vault.reveal` | `vault:reveal` | `electron/main.js:2575` |  |
| `vault.setAutoLockMinutes` | `vault:setAutoLockMinutes` | `electron/main.js:2405` | `vaultAutoLock.set` |
| `vault.status` | `vault:status` | `electron/main.js:2399` | `vaultAutoLock.ready` |
| `vault.unlock` | `vault:unlock` | `electron/main.js:2444` |  |
| `vault.unlockWithRecoveryWords` | `vault:unlockWithRecoveryWords` | `electron/main.js:2456` | `words.trim`<br>`buildKdf() (electron/vaultCrypto.js)`<br>`derivePasswordFromRecoveryWords() (electron/vaultCrypto.js)`<br>`recoveryDeriveOrder() (electron/vaultCrypto.js)` |
| `vault.update` | `vault:update` | `electron/main.js:2539` | `entries.findIndex`<br>`entries.slice` |

### PowerShell Tools  (rota `powershell`)
- Tela: `src/pages/SystemMonitor.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/gpubench/RunOverlay.tsx`, `src/components/icons/index.tsx`, `src/components/library/Sparkline.tsx`, `src/components/monitor/AdvancedSensorsPanel.tsx`, `src/components/monitor/LhmSensorTree.tsx`, `src/components/monitor/PowerPanel.tsx`, `src/components/monitor/PsuCatalogPicker.tsx`, `src/components/monitor/SensorHistoryPanel.tsx`, `src/components/monitor/WallCalibration.tsx`, `src/components/ui/PageHeader.tsx`, `src/hooks/useDeepHardware.ts`, `src/hooks/useSensorHistory.ts`, `src/hooks/useSystemMetrics.ts`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/hal/HardwareHAL.js`, `electron/hal/collectors/lhmState.js`, `electron/ipc/gpuBenchIpc.js`, `electron/ipc/hwSensorsIpc.js`, `electron/ipc/overlayIpc.js`, `electron/main.js`, `electron/services/DeepHardwareService.js`, `electron/services/HardwareService.js`

| API | canal | handler | chama |
|---|---|---|---|
| `app.getResourceUsage` | `app:getResourceUsage` | `electron/main.js:1559` | `metrics.map`<br>`processes.reduce` |
| `gpubench.onEvent` | `gpubench:event` | `nao encontrado` |  |
| `gpubench.viewport` | `gpubench:viewport` | `electron/ipc/gpuBenchIpc.js:30` | `svc.viewport` |
| `hardware.onUpdate` | `hardware:update` | `nao encontrado` |  |
| `hardware.startPolling` | `hardware:startPolling` | `electron/services/HardwareService.js:64` | `hookedSenders.has`<br>`hookedSenders.add`<br>`sender.once`<br>`hookedSenders.delete` |
| `hardware.stopPolling` | `hardware:stopPolling` | `electron/services/HardwareService.js:82` | `perSender.get`<br>`perSender.set`<br>`perSender.delete`<br>`HAL.getSnapshot (electron/hal/HardwareHAL.js)` |
| `overlay.show` | `overlay:show` | `electron/ipc/overlayIpc.js:39` |  |
| `sensors.resetMinMax` | `sensors:resetMinMax` | `electron/ipc/hwSensorsIpc.js:63` | `lhmState.resetMinMax (electron/hal/collectors/lhmState.js)` |
| `system.getDeepCategory` | `system:getDeepCategory` | `electron/main.js:927` | `DeepHardwareService.getCategory (electron/services/DeepHardwareService.js)` |
| `system.runBenchmark` | `system:runBenchmark` | `electron/main.js:1041` | `hrtime.bigint`<br>`parentPort.postMessage`<br>`mops.toFixed`<br>`ms.toFixed` |

### Presets e módulos  (rota `presets`)
- Tela: `src/pages/Presets.tsx`
- Componentes/hooks usados: `src/components/hub/HubPreview.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/lib/extensions.ts`
- Arquivos de backend: `electron/ipc/hubIpc.js`, `electron/main.js`

| API | canal | handler | chama |
|---|---|---|---|
| `ext.devAdd` | `ext:devAdd` | `electron/ipc/hubIpc.js:158` |  |
| `ext.devList` | `ext:devList` | `electron/ipc/hubIpc.js:157` |  |
| `ext.devRemove` | `ext:devRemove` | `electron/ipc/hubIpc.js:163` | `watchers.get`<br>`watchers.delete` |
| `hub.catalog.inspect` | `hub:catalog:inspect` | `electron/ipc/hubIpc.js:143` | `catalog.inspect` |
| `hub.catalog.install` | `hub:catalog:install` | `electron/ipc/hubIpc.js:144` | `catalog.install` |
| `hub.catalog.search` | `hub:catalog:search` | `electron/ipc/hubIpc.js:141` | `catalog.search` |
| `hub.catalog.setServer` | `hub:catalog:setServer` | `electron/ipc/hubIpc.js:140` | `catalog.setServer` |
| `hub.catalog.update` | `hub:catalog:update` | `electron/ipc/hubIpc.js:146` | `catalog.update` |
| `hub.catalog.updates` | `hub:catalog:updates` | `electron/ipc/hubIpc.js:145` | `catalog.updates` |
| `hub.list` | `hub:list` | `electron/ipc/hubIpc.js:132` | `svc.list` |
| `hub.mcp.regenerate` | `hub:mcp:regenerate` | `electron/ipc/hubIpc.js:150` | `mcp.regenerateToken` |
| `hub.mcp.setEnabled` | `hub:mcp:setEnabled` | `electron/ipc/hubIpc.js:149` | `mcp.setEnabled` |
| `hub.mcp.status` | `hub:mcp:status` | `electron/ipc/hubIpc.js:148` | `mcp.status` |
| `hub.onEvent` | `hub:event` | `nao encontrado` |  |
| `shell.openExternal` | `shell:openExternal` | `electron/main.js:1486` | `RENDERER_SYSTEM_URIS.has`<br>`raw.toLowerCase`<br>`parsed.toString`<br>`cp.spawn` |

### Real-time  (rota `realtime`)
- Tela: `src/pages/Realtime.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/ipc/diskScanIpc.js`

| API | canal | handler | chama |
|---|---|---|---|
| `diskscan.pickFolder` | `diskscan:pickFolder` | `electron/ipc/diskScanIpc.js:15` |  |

### Save backup  (rota `savebackup`)
- Tela: `src/pages/SaveBackup.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Advanced Security  (rota `security`)
- Tela: `src/pages/AdvancedSecurity.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/icons/index.tsx`, `src/components/security/BlocklistsPanel.tsx`, `src/components/security/HardeningPanel.tsx`, `src/components/security/ProtectiveDnsPanel.tsx`, `src/components/security/ui.tsx`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`
- Sem chamadas IPC (tela apenas de interface).

### settings  (rota `settings`)
- Tela: `src/pages/Settings.tsx`
- Componentes/hooks usados: `src/appVersion.ts`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/configManager.js`, `electron/main.js`, `electron/services/PowerShellRunner.js`, `electron/services/UpdateService.js`

| API | canal | handler | chama |
|---|---|---|---|
| `app.getResourceUsage` | `app:getResourceUsage` | `electron/main.js:1559` | `metrics.map`<br>`processes.reduce` |
| `settings.getConfig` | `settings:getConfig` | `electron/main.js:1682` | `loadPersistedConfig() (electron/configManager.js)` |
| `settings.updateLiveServices` | `settings:updateLiveServices` | `electron/main.js:1706` | `autoClicker.load`<br>`autoClicker.arm`<br>`autoClicker.dispose`<br>`loadPersistedConfig() (electron/configManager.js)` |
| `settings.updateStartupBehavior` | `settings:updateStartupBehavior` | `electron/main.js:1762` | `runPowerShell() (electron/services/PowerShellRunner.js)`<br>`stripBom() (electron/services/PowerShellRunner.js)`<br>`loadPersistedConfig() (electron/configManager.js)`<br>`saveConfig() (electron/configManager.js)` |
| `settings.updateWindowBehavior` | `settings:updateWindowBehavior` | `electron/main.js:1743` | `loadPersistedConfig() (electron/configManager.js)`<br>`saveConfig() (electron/configManager.js)` |
| `updater.check` | `updater:check` | `electron/services/UpdateService.js:461` |  |
| `updater.getStatus` | `updater:getStatus` | `electron/services/UpdateService.js:455` |  |
| `updater.onEvent` | `updater:event` | `nao encontrado` |  |
| `vault.setAutoLockMinutes` | `vault:setAutoLockMinutes` | `electron/main.js:2405` | `vaultAutoLock.set` |
| `vault.status` | `vault:status` | `electron/main.js:2399` | `vaultAutoLock.ready` |

### Post-Install Hub  (rota `setuphub`)
- Tela: `src/pages/SetupHub.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/setup/RestoreComponentsPanel.tsx`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`
- Arquivos de backend: `electron/main.js`, `electron/services/PowerShellRunner.js`, `electron/services/setup/hardwareSummary.js`, `electron/services/setup/installQueue.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFolder` | `dialog:selectFolder` | `electron/main.js:1960` |  |
| `setup.detectHardware` | `setup:detectHardware` | `electron/main.js:3347` | `si.cpu`<br>`si.graphics`<br>`si.baseboard`<br>`si.memLayout` |
| `setup.installWinget` | `setup:installWinget` | `electron/main.js:3314` | `sender.isDestroyed`<br>`sender.send`<br>`stdout.on`<br>`d.toString` |
| `setup.onInstallProgress` | `setup:installProgress` | `nao encontrado` |  |

### Susuya  (rota `share`)
- Tela: `src/pages/Share.tsx`
- Componentes/hooks usados: `src/components/HotkeyCapture.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/utils/hotkey.ts`
- Arquivos de backend: `electron/ipc/shareIpc.js`, `electron/main.js`

| API | canal | handler | chama |
|---|---|---|---|
| `share.qr` | `share:qr` | `electron/ipc/shareIpc.js:257` | `s.startsWith`<br>`QRCode.toDataURL` |
| `shell.openExternal` | `shell:openExternal` | `electron/main.js:1486` | `RENDERER_SYSTEM_URIS.has`<br>`raw.toLowerCase`<br>`parsed.toString`<br>`cp.spawn` |

### Disk map  (rota `spacesniffer`)
- Tela: `src/pages/SpaceSniffer/index.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/utils/visibleInterval.ts`
- Sem chamadas IPC (tela apenas de interface).

### DarkHub SSH  (rota `ssh`)
- Tela: `src/pages/Kakugan.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Startup manager  (rota `startup`)
- Tela: `src/pages/StartupManager.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/components/ui/ScrollRow.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Summarizer  (rota `summarizer`)
- Tela: `src/pages/TextSummarizer.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/main.js`, `electron/services/textFile.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `fs.readFile` | `fs:readFile` | `electron/main.js:3045` | `readTextFile() (electron/services/textFile.js)` |

### Text Editor  (rota `texteditor`)
- Tela: `src/pages/TextEditor.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/lib/codeExamples.ts`
- Arquivos de backend: `electron/main.js`, `electron/services/textFile.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.saveFile` | `dialog:saveFile` | `electron/main.js:1970` |  |
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `fs.readFile` | `fs:readFile` | `electron/main.js:3045` | `readTextFile() (electron/services/textFile.js)` |
| `fs.writeFile` | `fs:writeFile` | `electron/main.js:3064` | `devPath.includes`<br>`writeTextFile() (electron/services/textFile.js)` |

### Ultra Low Latency  (rota `ultra-latency`)
- Tela: `src/pages/UltraLowLatency.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/HotkeyCapture.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`, `src/utils/hotkey.ts`, `src/utils/visibleInterval.ts`
- Arquivos de backend: `electron/latencyGuardian.js`, `electron/main.js`, `electron/services/NativeLatencyClient.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `latency.boostNow` | `latency:boostNow` | `electron/latencyGuardian.js:1326` | `parts.push`<br>`parts.join` |
| `latency.disableUltra` | `latency:disableUltra` | `electron/latencyGuardian.js:1307` |  |
| `latency.enableUltra` | `latency:enableUltra` | `electron/latencyGuardian.js:1273` |  |
| `latency.enableUltraStable` | `latency:enableUltraStable` | `electron/latencyGuardian.js:1283` |  |
| `latency.getConfig` | `latency:getConfig` | `electron/latencyGuardian.js:1224` | `nativeLatencyClient.queryTimer (electron/services/NativeLatencyClient.js)` |
| `latency.setConfig` | `latency:setConfig` | `electron/latencyGuardian.js:1258` |  |

### USB ports  (rota `usb`)
- Tela: `src/pages/UsbControl.tsx`
- Componentes/hooks usados: `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Sem chamadas IPC (tela apenas de interface).

### Video Downloader  (rota `youtube`)
- Tela: `src/pages/YoutubeDownloader.tsx`
- Componentes/hooks usados: `src/components/HelpTip.tsx`, `src/components/icons/index.tsx`, `src/components/ui/PageHeader.tsx`
- Arquivos de backend: `electron/ipc/youtubeIpc.js`, `electron/main.js`, `electron/services/youtube/ytdlpCommand.js`, `electron/ytdlp.js`

| API | canal | handler | chama |
|---|---|---|---|
| `dialog.selectFiles` | `dialog:selectFiles` | `electron/main.js:1949` |  |
| `dialog.selectFolder` | `dialog:selectFolder` | `electron/main.js:1960` |  |
| `youtube.cancel` | `youtube:cancel` | `electron/ipc/youtubeIpc.js:118` | `cancelActiveYtDlp() (electron/ytdlp.js)` |
| `youtube.download` | `youtube:download` | `electron/ipc/youtubeIpc.js:76` | `parser.push`<br>`sender.isDestroyed`<br>`sender.send`<br>`files.map` |
| `youtube.engine` | `youtube:engine` | `electron/ipc/youtubeIpc.js:123` | `ytDlpStatus() (electron/ytdlp.js)` |
| `youtube.getVideoInfo` | `youtube:getVideoInfo` | `electron/ipc/youtubeIpc.js:61` | `runYtDlp() (electron/ytdlp.js)`<br>`cleanUrl() (electron/services/youtube/ytdlpCommand.js)`<br>`infoArgs() (electron/services/youtube/ytdlpCommand.js)`<br>`classifyError() (electron/services/youtube/ytdlpCommand.js)` |
| `youtube.onProgress` | `youtube:downloadProgress` | `nao encontrado` |  |
| `youtube.showLast` | `youtube:showLast` | `electron/ipc/youtubeIpc.js:124` | `lastFiles.findLast` |
