const { contextBridge, ipcRenderer, webUtils } = require('electron')

// Real on-disk paths of File objects the user dropped/picked (File.path was removed in Electron 32). Taking File
// objects, not strings, means the page cannot grant itself access to an arbitrary path.
const pathsOf = (files) => Array.from(files || []).map((f) => { try { return webUtils.getPathForFile(f) } catch { return '' } }).filter(Boolean)

const darkhubApi = {
  hardware: { 
    onUpdate: (callback) => {
      const handler = (_, data) => callback(data);
      ipcRenderer.on('hardware:update', handler);
      return () => ipcRenderer.removeListener('hardware:update', handler);
    },
    startPolling: () => ipcRenderer.invoke('hardware:startPolling'),
    stopPolling: () => ipcRenderer.invoke('hardware:stopPolling')
  },

  system: {
    getInfo: () => ipcRenderer.invoke('system:getInfo'),
    getMetrics: () => ipcRenderer.invoke('system:getMetrics'),
    getGraphics: () => ipcRenderer.invoke('system:getGraphics'),
    getBios: () => ipcRenderer.invoke('system:getBios'),
    getTemperatures: () => ipcRenderer.invoke('system:getTemperatures'),
    getLatency: (payload) => ipcRenderer.invoke('system:getLatency', payload),
    getNetwork: () => ipcRenderer.invoke('system:getNetwork'),
    getStorage: () => ipcRenderer.invoke('system:getStorage'),
    getJunkEstimate: (payload) => ipcRenderer.invoke('system:getJunkEstimate', payload),
    getSnapshot: () => ipcRenderer.invoke('system:getSnapshot'),
    getAdvancedHardware: () => ipcRenderer.invoke('system:getAdvancedHardware'),
    getDeepHardwareInfo: (forceRefresh = false) => ipcRenderer.invoke('system:getDeepHardwareInfo', forceRefresh),
    getDeepCategory: (category, forceRefresh = false) => ipcRenderer.invoke('system:getDeepCategory', category, forceRefresh),
    enableProcessTracking: (enabled) => ipcRenderer.invoke('system:enableProcessTracking', enabled),
    runBenchmark: () => ipcRenderer.invoke('system:runBenchmark'),
    getLiveStats: () => ipcRenderer.invoke('system:getLiveStats'),
    getMemory: () => ipcRenderer.invoke('system:getMemory')
  },
  app: {
    getAbout: () => ipcRenderer.invoke('app:getAbout'),
    getResourceUsage: () => ipcRenderer.invoke('app:getResourceUsage')
  },
  downloads: {
    list: () => ipcRenderer.invoke('downloads:list'),
    add: (payload) => ipcRenderer.invoke('downloads:add', payload),
    pause: (id) => ipcRenderer.invoke('downloads:pause', { id }),
    resume: (id) => ipcRenderer.invoke('downloads:resume', { id }),
    pauseAll: () => ipcRenderer.invoke('downloads:pauseAll'),
    resumeAll: () => ipcRenderer.invoke('downloads:resumeAll'),
    cancel: (id, deleteFiles = true) => ipcRenderer.invoke('downloads:cancel', { id, deleteFiles }),
    remove: (id, deleteFile = false) => ipcRenderer.invoke('downloads:remove', { id, deleteFile }),
    clearFinished: () => ipcRenderer.invoke('downloads:clearFinished'),
    getSettings: () => ipcRenderer.invoke('downloads:getSettings'),
    setSettings: (patch) => ipcRenderer.invoke('downloads:setSettings', patch),
    showInFolder: (id) => ipcRenderer.invoke('downloads:showInFolder', { id }),
    chooseDir: () => ipcRenderer.invoke('downloads:chooseDir'),
    onUpdate: (cb) => {
      const handler = (_event, list) => cb(list)
      ipcRenderer.on('downloads:update', handler)
      return () => ipcRenderer.removeListener('downloads:update', handler)
    }
  },
  pge: {
    openPortable: () => ipcRenderer.invoke('pge:openPortable')
  },
  settings: {
    getConfig: () => ipcRenderer.invoke('settings:getConfig'),
    updateLiveServices: (payload) => ipcRenderer.invoke('settings:updateLiveServices', payload),
    updateWindowBehavior: (payload) => ipcRenderer.invoke('settings:updateWindowBehavior', payload),
    updateStartupBehavior: (payload) => ipcRenderer.invoke('settings:updateStartupBehavior', payload)
  },
  injector: {
    inject: (payload) => ipcRenderer.invoke('injector:inject', payload)
  },
  
  optimizer: {
    applyTweak: (id) => ipcRenderer.invoke('optimizer:applyTweak', id),
    listOperations: () => ipcRenderer.invoke('optimizer:listOperations'),
    checkOperationsStatus: () => ipcRenderer.invoke('optimizer:checkOperationsStatus'),
    listProfiles: () => ipcRenderer.invoke('optimizer:listProfiles'),
    checkIsAdmin: () => ipcRenderer.invoke('optimizer:checkIsAdmin'),
    createRestorePoint: () => ipcRenderer.invoke('optimizer:createRestorePoint'),
    getAuditLog: (payload) => ipcRenderer.invoke('optimizer:getAuditLog', payload),
    analyze: (payload) => ipcRenderer.invoke('optimizer:analyze', payload),
    run: (payload) => ipcRenderer.invoke('optimizer:run', payload),
    runRoutine: (routineId) => ipcRenderer.invoke('optimizer:runRoutine', routineId),
    dnsBenchmark: (payload) => ipcRenderer.invoke('optimizer:dnsBenchmark', payload),
    getDnsState: () => ipcRenderer.invoke('optimizer:getDnsState'),
    applyDns: (payload) => ipcRenderer.invoke('optimizer:applyDns', payload),
    undoDns: (payload) => ipcRenderer.invoke('optimizer:undoDns', payload),
    onRunEvent: (callback) => {
      const listener = (_event, payload) => callback(payload)
      ipcRenderer.on('optimizer:runEvent', listener)
      return () => ipcRenderer.removeListener('optimizer:runEvent', listener)
    },
    listBloatware: () => ipcRenderer.invoke('optimizer:listBloatware'),
    removeSelectedBloatware: (apps) => ipcRenderer.invoke('optimizer:removeSelectedBloatware', apps),
    getRunningProcesses: () => ipcRenderer.invoke('optimizer:getRunningProcesses'),
    setProcessPriority: (payload) => ipcRenderer.invoke('optimizer:setProcessPriority', payload),
    getGpuPreferences: () => ipcRenderer.invoke('optimizer:getGpuPreferences'),
    setGpuPreference: (payload) => ipcRenderer.invoke('optimizer:setGpuPreference', payload),
    removeGpuPreference: (payload) => ipcRenderer.invoke('optimizer:removeGpuPreference', payload),
    getGpuInfo: () => ipcRenderer.invoke('optimizer:getGpuInfo'),
    getHagsStatus: () => ipcRenderer.invoke('optimizer:getHagsStatus'),
    setHagsStatus: (payload) => ipcRenderer.invoke('optimizer:setHagsStatus', payload),
    revertHags: () => ipcRenderer.invoke('optimizer:revertHags'),
    deepTweaksList: () => ipcRenderer.invoke('optimizer:deepTweaksList'),
    deepTweaksStatus: () => ipcRenderer.invoke('optimizer:deepTweaksStatus'),
    deepTweaksAnalyze: (payload) => ipcRenderer.invoke('optimizer:deepTweaksAnalyze', payload),
    deepTweaksApply: (payload) => ipcRenderer.invoke('optimizer:deepTweaksApply', payload),
    deepTweaksRevert: (payload) => ipcRenderer.invoke('optimizer:deepTweaksRevert', payload),
    deepTweaksUndo: (payload) => ipcRenderer.invoke('optimizer:deepTweaksUndo', payload),
    setDnsServers: (payload) => ipcRenderer.invoke('optimizer:setDnsServers', payload),
    getStartupItems: () => ipcRenderer.invoke('optimizer:getStartupItems'),
    disableStartupItem: (payload) => ipcRenderer.invoke('optimizer:disableStartupItem', payload),
    getServices: () => ipcRenderer.invoke('optimizer:getServices'),
    disableService: (name) => ipcRenderer.invoke('optimizer:disableService', name),
    getInstalledPrograms: () => ipcRenderer.invoke('optimizer:getInstalledPrograms'),
    uninstallProgram: (uninstallString) => ipcRenderer.invoke('optimizer:uninstallProgram', uninstallString),
    uninstallProgramWithLeftovers: (payload) => ipcRenderer.invoke('optimizer:uninstallProgramWithLeftovers', payload),
    advancedNetworkApply: () => ipcRenderer.invoke('optimizer:advancedNetworkApply'),
    advancedNetworkRevert: () => ipcRenderer.invoke('optimizer:advancedNetworkRevert'),
    globalRecommendedTweaks: () => ipcRenderer.invoke('optimizer:globalRecommendedTweaks'),
    getDefenderControlStatus: () => ipcRenderer.invoke('optimizer:getDefenderControlStatus'),
    applyDefenderControl: (payload) => ipcRenderer.invoke('optimizer:applyDefenderControl', payload),
    restoreImageDefender: () => ipcRenderer.invoke('optimizer:restoreImageDefender'),
    openTamperSettings: () => ipcRenderer.invoke('optimizer:openTamperSettings'),
    applyMsiMode: () => ipcRenderer.invoke('optimizer:applyMsiMode'),
    applyExtremeKernelMod: () => ipcRenderer.invoke('optimizer:applyExtremeKernelMod'),
    revertExtremeKernelMod: () => ipcRenderer.invoke('optimizer:revertExtremeKernelMod'),
    revertServicesTweak: () => ipcRenderer.invoke('optimizer:revertServicesTweak'),
    applyExtremeNetworkMod: () => ipcRenderer.invoke('optimizer:applyExtremeNetworkMod'),
    applyCpuUnpark: () => ipcRenderer.invoke('optimizer:applyCpuUnpark')
  },
  darkos: {
    isDarkOS: () => ipcRenderer.invoke('darkos:isDarkOS'),
    getCatalog: (payload) => ipcRenderer.invoke('darkos:getCatalog', payload),
    getManifest: () => ipcRenderer.invoke('darkos:getManifest'),
    latestRelease: () => ipcRenderer.invoke('darkos:latestRelease'),
    getStatus: (payload) => ipcRenderer.invoke('darkos:getStatus', payload),
    applyChange: (payload) => ipcRenderer.invoke('darkos:applyChange', payload),
    revertChange: (payload) => ipcRenderer.invoke('darkos:revertChange', payload),
    reinstallEdge: () => ipcRenderer.invoke('darkos:reinstallEdge'),
    setProfile: (payload) => ipcRenderer.invoke('darkos:setProfile', payload),
    restoreProfile: () => ipcRenderer.invoke('darkos:restoreProfile'),
    getRemovedApps: () => ipcRenderer.invoke('darkos:getRemovedApps'),
    restoreAppx: (payload) => ipcRenderer.invoke('darkos:restoreAppx', payload),
    listSnapshots: () => ipcRenderer.invoke('darkos:listSnapshots'),
    createSnapshot: (payload) => ipcRenderer.invoke('darkos:createSnapshot', payload),
    restoreSnapshot: (payload) => ipcRenderer.invoke('darkos:restoreSnapshot', payload),
    getFailures: () => ipcRenderer.invoke('darkos:getFailures'),
    getRebootPending: () => ipcRenderer.invoke('darkos:getRebootPending'),
    exportDiagnostics: () => ipcRenderer.invoke('darkos:exportDiagnostics'),
    usbDisks: () => ipcRenderer.invoke('darkos:usbDisks'),
    usbFindIsos: () => ipcRenderer.invoke('darkos:usbFindIsos'),
    usbPickIso: () => ipcRenderer.invoke('darkos:usbPickIso'),
    usbHashIso: (payload) => ipcRenderer.invoke('darkos:usbHashIso', payload),
    usbWrite: (payload) => ipcRenderer.invoke('darkos:usbWrite', payload),
    usbCancel: () => ipcRenderer.invoke('darkos:usbCancel'),
    onUsbEvent: (callback) => {
      const listener = (_event, payload) => callback(payload)
      ipcRenderer.on('darkos:usbEvent', listener)
      return () => ipcRenderer.removeListener('darkos:usbEvent', listener)
    },
    onRunEvent: (callback) => {
      const listener = (_event, payload) => callback(payload)
      ipcRenderer.on('darkos:runEvent', listener)
      return () => ipcRenderer.removeListener('darkos:runEvent', listener)
    }
  },
  dialog: {
    selectFiles: (options) => ipcRenderer.invoke('dialog:selectFiles', options),
    selectFolder: (options) => ipcRenderer.invoke('dialog:selectFolder', options),
    saveFile: (options) => ipcRenderer.invoke('dialog:saveFile', options),
    grantDroppedFiles: (files) => ipcRenderer.invoke('dialog:grantDroppedFiles', pathsOf(files)),
    pathsForDroppedFiles: (files) => pathsOf(files)
  },
  files: {
    convertImages: (payload) => ipcRenderer.invoke('files:convertImages', payload),
    convertMedia: (payload) => ipcRenderer.invoke('files:convertMedia', payload),
    checkLibreOffice: () => ipcRenderer.invoke('files:checkLibreOffice'),
    convertDocuments: (payload) => ipcRenderer.invoke('files:convertDocuments', payload),
    cancelConvert: (jobId) => ipcRenderer.invoke('files:cancelConvert', { jobId }),
    converterCapabilities: () => ipcRenderer.invoke('files:converterCapabilities'),
    docTargets: (exts) => ipcRenderer.invoke('files:docTargets', { exts }),
    onConvertProgress: (callback) => {
      const listener = (_event, info) => callback(info)
      ipcRenderer.on('files:convertProgress', listener)
      return () => ipcRenderer.removeListener('files:convertProgress', listener)
    },
    archiveOperation: (payload) => ipcRenderer.invoke('files:archiveOperation', payload)
  },
  youtube: {
    getVideoInfo: (payload) => ipcRenderer.invoke('youtube:getVideoInfo', payload),
    download: (payload) => ipcRenderer.invoke('youtube:download', payload),
    cancel: () => ipcRenderer.invoke('youtube:cancel'),
    engine: (payload) => ipcRenderer.invoke('youtube:engine', payload),
    showLast: () => ipcRenderer.invoke('youtube:showLast'),
    onProgress: (callback) => {
      const listener = (_event, data) => callback(data)
      ipcRenderer.on('youtube:downloadProgress', listener)
      return () => ipcRenderer.removeListener('youtube:downloadProgress', listener)
    }
  },
  ocr: {
    extractText: (payload) => ipcRenderer.invoke('ocr:extractText', payload)
  },
  usb: {
    list: () => ipcRenderer.invoke('usb:list'),
    setDeviceEnabled: (payload) => ipcRenderer.invoke('usb:setDeviceEnabled', payload),
    keepDisabled: (payload) => ipcRenderer.invoke('usb:keepDisabled', payload),
    setStorageBlocked: (payload) => ipcRenderer.invoke('usb:setStorageBlocked', payload),
    setWriteProtect: (payload) => ipcRenderer.invoke('usb:setWriteProtect', payload),
    setSelectiveSuspend: (payload) => ipcRenderer.invoke('usb:setSelectiveSuspend', payload),
    eject: (payload) => ipcRenderer.invoke('usb:eject', payload)
  },
  /** DarkHub extensions: sandboxed pages, their bridge and development folders. */
  ext: {
    doc: (payload) => ipcRenderer.invoke('ext:doc', payload),
    call: (payload) => ipcRenderer.invoke('ext:call', payload),
    log: (payload) => ipcRenderer.invoke('ext:log', payload),
    logs: (payload) => ipcRenderer.invoke('ext:logs', payload),
    devList: () => ipcRenderer.invoke('ext:devList'),
    devAdd: () => ipcRenderer.invoke('ext:devAdd'),
    devRemove: (payload) => ipcRenderer.invoke('ext:devRemove', payload)
  },
  hub: {
    list: () => ipcRenderer.invoke('hub:list'),
    hardware: (payload) => ipcRenderer.invoke('hub:hardware', payload),
    builtins: () => ipcRenderer.invoke('hub:builtins'),
    inspect: (payload) => ipcRenderer.invoke('hub:inspect', payload),
    install: (payload) => ipcRenderer.invoke('hub:install', payload),
    uninstall: (payload) => ipcRenderer.invoke('hub:uninstall', payload),
    exportMine: (payload) => ipcRenderer.invoke('hub:exportMine', payload),
    openFile: () => ipcRenderer.invoke('hub:openFile'),
    saveFile: (payload) => ipcRenderer.invoke('hub:saveFile', payload),
    pendingLink: (payload) => ipcRenderer.invoke('hub:pendingLink', payload),
    onEvent: (cb) => {
      const handler = (_e, m) => cb(m)
      ipcRenderer.on('hub:event', handler)
      return () => ipcRenderer.removeListener('hub:event', handler)
    },
    catalog: {
      server: () => ipcRenderer.invoke('hub:catalog:server'),
      setServer: (payload) => ipcRenderer.invoke('hub:catalog:setServer', payload),
      search: (payload) => ipcRenderer.invoke('hub:catalog:search', payload),
      detail: (payload) => ipcRenderer.invoke('hub:catalog:detail', payload),
      inspect: (payload) => ipcRenderer.invoke('hub:catalog:inspect', payload),
      install: (payload) => ipcRenderer.invoke('hub:catalog:install', payload),
      updates: () => ipcRenderer.invoke('hub:catalog:updates'),
      update: (payload) => ipcRenderer.invoke('hub:catalog:update', payload)
    },
    mcp: {
      status: () => ipcRenderer.invoke('hub:mcp:status'),
      setEnabled: (payload) => ipcRenderer.invoke('hub:mcp:setEnabled', payload),
      regenerate: () => ipcRenderer.invoke('hub:mcp:regenerate'),
      answer: (payload) => ipcRenderer.invoke('hub:mcp:answer', payload)
    }
  },
  kakugan: {
    state: () => ipcRenderer.invoke('kakugan:state'),
    login: (payload) => ipcRenderer.invoke('kakugan:login', payload),
    logout: () => ipcRenderer.invoke('kakugan:logout'),
    dashboard: () => ipcRenderer.invoke('kakugan:dashboard'),
    steamLoginStart: (payload) => ipcRenderer.invoke('kakugan:steamLoginStart', payload),
    steamLoginPoll: (payload) => ipcRenderer.invoke('kakugan:steamLoginPoll', payload),
    steamLoginCode: (payload) => ipcRenderer.invoke('kakugan:steamLoginCode', payload),
    steamLoginCancel: (payload) => ipcRenderer.invoke('kakugan:steamLoginCancel', payload),
    updateAccount: (payload) => ipcRenderer.invoke('kakugan:updateAccount', payload),
    accountInput: (payload) => ipcRenderer.invoke('kakugan:accountInput', payload),
    removeAccount: (payload) => ipcRenderer.invoke('kakugan:removeAccount', payload),
    searchGames: (payload) => ipcRenderer.invoke('kakugan:searchGames', payload),
    gameNames: (payload) => ipcRenderer.invoke('kakugan:gameNames', payload),
    openSite: (payload) => ipcRenderer.invoke('kakugan:openSite', payload),
    getSettings: () => ipcRenderer.invoke('kakugan:getSettings'),
    setSettings: (payload) => ipcRenderer.invoke('kakugan:setSettings', payload)
  },
  restore: {
    status: () => ipcRenderer.invoke('restore:status'),
    install: (payload) => ipcRenderer.invoke('restore:install', payload)
  },
  overlay: {
    status: () => ipcRenderer.invoke('overlay:status'),
    layouts: () => ipcRenderer.invoke('overlay:layouts'),
    saveLayout: (payload) => ipcRenderer.invoke('overlay:saveLayout', payload),
    newLayout: (payload) => ipcRenderer.invoke('overlay:newLayout', payload),
    deleteLayout: (payload) => ipcRenderer.invoke('overlay:deleteLayout', payload),
    activateLayout: (payload) => ipcRenderer.invoke('overlay:activateLayout', payload),
    preview: (payload) => ipcRenderer.invoke('overlay:preview', payload),
    show: (payload) => ipcRenderer.invoke('overlay:show', payload),
    hide: () => ipcRenderer.invoke('overlay:hide'),
    setSettings: (payload) => ipcRenderer.invoke('overlay:setSettings', payload),
    power: () => ipcRenderer.invoke('overlay:power'),
    resetEnergy: () => ipcRenderer.invoke('overlay:resetEnergy'),
    psuCatalogStatus: () => ipcRenderer.invoke('overlay:psuCatalogStatus'),
    psuSearch: (payload) => ipcRenderer.invoke('overlay:psuSearch', payload),
    calibrate: (payload) => ipcRenderer.invoke('overlay:calibrate', payload),
    clearCalibration: () => ipcRenderer.invoke('overlay:clearCalibration'),
    processes: () => ipcRenderer.invoke('overlay:processes'),
    pickLogFolder: () => ipcRenderer.invoke('overlay:pickLogFolder'),
    onEvent: (callback) => {
      const handler = (_e, data) => callback(data)
      ipcRenderer.on('overlay:event', handler)
      return () => ipcRenderer.removeListener('overlay:event', handler)
    }
  },
  saves: {
    scan: (payload) => ipcRenderer.invoke('saves:scan', payload),
    backup: (payload) => ipcRenderer.invoke('saves:backup', payload),
    backupAll: () => ipcRenderer.invoke('saves:backupAll'),
    versions: (payload) => ipcRenderer.invoke('saves:versions', payload),
    previewRestore: (payload) => ipcRenderer.invoke('saves:previewRestore', payload),
    restore: (payload) => ipcRenderer.invoke('saves:restore', payload),
    removeVersion: (payload) => ipcRenderer.invoke('saves:removeVersion', payload),
    setSettings: (payload) => ipcRenderer.invoke('saves:setSettings', payload),
    pickFolder: () => ipcRenderer.invoke('saves:pickFolder'),
    addCustom: (payload) => ipcRenderer.invoke('saves:addCustom', payload),
    removeCustom: (payload) => ipcRenderer.invoke('saves:removeCustom', payload),
    openFolder: (payload) => ipcRenderer.invoke('saves:openFolder', payload),
    onEvent: (callback) => {
      const handler = (_e, data) => callback(data)
      ipcRenderer.on('saves:event', handler)
      return () => ipcRenderer.removeListener('saves:event', handler)
    }
  },
  maint: {
    state: () => ipcRenderer.invoke('maint:state'),
    setTask: (payload) => ipcRenderer.invoke('maint:setTask', payload),
    runNow: (payload) => ipcRenderer.invoke('maint:runNow', payload),
    onEvent: (callback) => {
      const handler = (_e, data) => callback(data)
      ipcRenderer.on('maint:event', handler)
      return () => ipcRenderer.removeListener('maint:event', handler)
    }
  },
  gpubench: {
    status: () => ipcRenderer.invoke('gpubench:status'),
    run: (payload) => ipcRenderer.invoke('gpubench:run', payload),
    stress: (payload) => ipcRenderer.invoke('gpubench:stress', payload),
    ranking: (payload) => ipcRenderer.invoke('gpubench:ranking', payload),
    viewport: (payload) => ipcRenderer.invoke('gpubench:viewport', payload),
    removeStress: (payload) => ipcRenderer.invoke('gpubench:removeStress', payload),
    cancel: () => ipcRenderer.invoke('gpubench:cancel'),
    remove: (payload) => ipcRenderer.invoke('gpubench:remove', payload),
    link: () => ipcRenderer.invoke('gpubench:link'),
    unlink: () => ipcRenderer.invoke('gpubench:unlink'),
    openRanking: (payload) => ipcRenderer.invoke('gpubench:openRanking', payload),
    onEvent: (callback) => {
      const handler = (_e, msg) => callback(msg)
      ipcRenderer.on('gpubench:event', handler)
      return () => ipcRenderer.removeListener('gpubench:event', handler)
    }
  },
  bench: {
    run: (payload) => ipcRenderer.invoke('bench:run', payload),
    cancel: () => ipcRenderer.invoke('bench:cancel'),
    history: () => ipcRenderer.invoke('bench:history'),
    compare: (payload) => ipcRenderer.invoke('bench:compare', payload),
    remove: (payload) => ipcRenderer.invoke('bench:remove', payload),
    onEvent: (callback) => {
      const handler = (_e, data) => callback(data)
      ipcRenderer.on('bench:event', handler)
      return () => ipcRenderer.removeListener('bench:event', handler)
    }
  },
  startup: {
    list: () => ipcRenderer.invoke('startup:list'),
    setEnabled: (payload) => ipcRenderer.invoke('startup:setEnabled', payload),
    undo: (payload) => ipcRenderer.invoke('startup:undo', payload)
  },
  code: {
    runtimes: (payload) => ipcRenderer.invoke('code:runtimes', payload),
    run: (payload) => ipcRenderer.invoke('code:run', payload),
    cancel: () => ipcRenderer.invoke('code:cancel')
  },
  vault: {
    status: () => ipcRenderer.invoke('vault:status'),
    setAutoLockMinutes: (minutes) => ipcRenderer.invoke('vault:setAutoLockMinutes', minutes),
    init: (payload) => ipcRenderer.invoke('vault:init', payload),
    unlock: (payload) => ipcRenderer.invoke('vault:unlock', payload),
    unlockWithRecoveryWords: (payload) => ipcRenderer.invoke('vault:unlockWithRecoveryWords', payload),
    lock: () => ipcRenderer.invoke('vault:lock'),
    onLocked: (callback) => {
      const handler = (_e, info) => callback(info)
      ipcRenderer.on('vault:locked', handler)
      return () => ipcRenderer.removeListener('vault:locked', handler)
    },
    list: () => ipcRenderer.invoke('vault:list'),
    add: (payload) => ipcRenderer.invoke('vault:add', payload),
    update: (payload) => ipcRenderer.invoke('vault:update', payload),
    remove: (payload) => ipcRenderer.invoke('vault:remove', payload),
    reveal: (payload) => ipcRenderer.invoke('vault:reveal', payload),
    copyPassword: (payload) => ipcRenderer.invoke('vault:copyPassword', payload),
    changeMasterPassword: (payload) => ipcRenderer.invoke('vault:changeMasterPassword', payload),
    regenerateRecoveryWords: () => ipcRenderer.invoke('vault:regenerateRecoveryWords'),
    export: (payload) => ipcRenderer.invoke('vault:export', payload),
    import: (payload) => ipcRenderer.invoke('vault:import', payload),
    transferSend: () => ipcRenderer.invoke('vault:transferSend'),
    transferCancel: () => ipcRenderer.invoke('vault:transferCancel'),
    transferReceive: (payload) => ipcRenderer.invoke('vault:transferReceive', payload),
    // browser extension bridge
    bridgeStatus: () => ipcRenderer.invoke('vaultx:bridgeStatus'),
    registerBrowserHost: (browser) => ipcRenderer.invoke('vaultx:registerHost', browser),
    unregisterBrowserHost: (browser) => ipcRenderer.invoke('vaultx:unregisterHost', browser),
    revokeBrowserClient: (clientId) => ipcRenderer.invoke('vaultx:revokeClient', clientId),
    openExtensionFolder: () => ipcRenderer.invoke('vaultx:openExtensionFolder'),
    setBridgeLanguage: (lang) => ipcRenderer.invoke('vaultx:setLanguage', lang),
    onBridgeChanged: (callback) => {
      const listener = () => callback()
      ipcRenderer.on('vaultx:changed', listener)
      return () => ipcRenderer.removeListener('vaultx:changed', listener)
    }
  },
  security: {
    scanProcesses: () => ipcRenderer.invoke('security:scanProcesses'),
    killProcess: (pid) => ipcRenderer.invoke('security:killProcess', pid),
    auditTracking: () => ipcRenderer.invoke('security:auditTracking'),
    blockTracking: () => ipcRenderer.invoke('security:blockTracking'),
    unblockTracking: () => ipcRenderer.invoke('security:unblockTracking'),
    getSecurityScore: () => ipcRenderer.invoke('security:getSecurityScore'),
    getTrackingDomains: () => ipcRenderer.invoke('security:getTrackingDomains'),
    setCustomTrackingDomains: (payload) => ipcRenderer.invoke('security:setCustomTrackingDomains', payload),
    scanUrl: (payload) => ipcRenderer.invoke('security:scanUrl', payload),
    enablePhishingShield: () => ipcRenderer.invoke('security:enablePhishingShield'),
    disablePhishingShield: () => ipcRenderer.invoke('security:disablePhishingShield'),
    getPhishingShieldStatus: () => ipcRenderer.invoke('security:getPhishingShieldStatus'),
    getLiveNetworkConnections: () => ipcRenderer.invoke('security:getLiveNetworkConnections'),
    getCommunityRules: () => ipcRenderer.invoke('security:getCommunityRules'),
    importCommunityRules: (payload) => ipcRenderer.invoke('security:importCommunityRules', payload),
    resetCommunityRules: () => ipcRenderer.invoke('security:resetCommunityRules'),
    advStatus: () => ipcRenderer.invoke('security:advStatus'),
    advSetFeedEnabled: (payload) => ipcRenderer.invoke('security:advSetFeedEnabled', payload),
    advUpdateFeeds: (payload) => ipcRenderer.invoke('security:advUpdateFeeds', payload),
    advApplyHosts: () => ipcRenderer.invoke('security:advApplyHosts'),
    advRestoreHosts: () => ipcRenderer.invoke('security:advRestoreHosts'),
    advApplyFirewall: () => ipcRenderer.invoke('security:advApplyFirewall'),
    advRestoreFirewall: () => ipcRenderer.invoke('security:advRestoreFirewall'),
    advApplyHashes: () => ipcRenderer.invoke('security:advApplyHashes'),
    advRestoreHashes: () => ipcRenderer.invoke('security:advRestoreHashes'),
    advHardeningStatus: () => ipcRenderer.invoke('security:advHardeningStatus'),
    advHardeningApply: (payload) => ipcRenderer.invoke('security:advHardeningApply', payload),
    advHardeningRestore: (payload) => ipcRenderer.invoke('security:advHardeningRestore', payload)
  },
  fs: {
    readFile: (path) => ipcRenderer.invoke('fs:readFile', path),
    writeFile: (payload) => ipcRenderer.invoke('fs:writeFile', payload)
  },
  autoclicker: {
    status: () => ipcRenderer.invoke('autoclicker:status'),
    start: (payload) => ipcRenderer.invoke('autoclicker:start', payload),
    stop: () => ipcRenderer.invoke('autoclicker:stop'),
    toggle: (payload) => ipcRenderer.invoke('autoclicker:toggle', payload),
    getHotkey: () => ipcRenderer.invoke('autoclicker:getHotkey'),
    setHotkey: (payload) => ipcRenderer.invoke('autoclicker:setHotkey', payload),
    setTabActive: (active) => ipcRenderer.invoke('autoclicker:setTabActive', active),
    macroSetConfig: (payload) => ipcRenderer.invoke('autoclicker:macroSetConfig', payload),
    macroRecordStart: () => ipcRenderer.invoke('autoclicker:macroRecordStart'),
    macroRecordStop: () => ipcRenderer.invoke('autoclicker:macroRecordStop'),
    macroPlayStart: (payload) => ipcRenderer.invoke('autoclicker:macroPlayStart', payload),
    macroPlayStop: () => ipcRenderer.invoke('autoclicker:macroPlayStop'),
    macroClear: () => ipcRenderer.invoke('autoclicker:macroClear'),
    macroOpenFile: () => ipcRenderer.invoke('autoclicker:macroOpenFile'),
    macroSaveFile: () => ipcRenderer.invoke('autoclicker:macroSaveFile'),
    macroCompileExe: () => ipcRenderer.invoke('autoclicker:macroCompileExe'),
    waypointsSave: (payload) => ipcRenderer.invoke('autoclicker:waypointsSave', payload),
    waypointsPlay: (payload) => ipcRenderer.invoke('autoclicker:waypointsPlay', payload),
    waypointsPickScreen: (payload) => ipcRenderer.invoke('autoclicker:waypointsPickScreen', payload),
    onChanged: (cb) => {
      const handler = (_event, data) => cb(data)
      ipcRenderer.on('autoclicker:changed', handler)
      return () => ipcRenderer.removeListener('autoclicker:changed', handler)
    }
  },
  latency: {
    getConfig: () => ipcRenderer.invoke('latency:getConfig'),
    setConfig: (payload) => ipcRenderer.invoke('latency:setConfig', payload),
    enableUltra: () => ipcRenderer.invoke('latency:enableUltra'),
    enableUltraStable: (payload) => ipcRenderer.invoke('latency:enableUltraStable', payload),
    disableUltra: () => ipcRenderer.invoke('latency:disableUltra'),
    toggleUltra: () => ipcRenderer.invoke('latency:toggleUltra'),
    boostNow: () => ipcRenderer.invoke('latency:boostNow'),
    launchGameWithProfile: (payload) => ipcRenderer.invoke('latency:launchGameWithProfile', payload),
    queryTimer: () => ipcRenderer.invoke('latency:queryTimer'),
    getCpuTopology: () => ipcRenderer.invoke('latency:getCpuTopology')
  },
  library: {
    list: () => ipcRenderer.invoke('library:list'),
    upsert: (payload) => ipcRenderer.invoke('library:upsert', payload),
    upsertBulk: (payload) => ipcRenderer.invoke('library:upsertBulk', payload),
    remove: (payload) => ipcRenderer.invoke('library:remove', payload),
    discover: () => ipcRenderer.invoke('library:discover'),
    fetchCover: (payload) => ipcRenderer.invoke('library:fetchCover', payload),

    onUpdated: (callback) => {
      const handler = (_, data) => callback(data)
      ipcRenderer.on('library:updated', handler)
      return () => ipcRenderer.removeListener('library:updated', handler)
    },

    onGameStarted: (callback) => {
      const handler = (_, data) => callback(data)
      ipcRenderer.on('library:gameStarted', handler)
      return () => ipcRenderer.removeListener('library:gameStarted', handler)
    },

    onGameStopped: (callback) => {
      const handler = (_, data) => callback(data)
      ipcRenderer.on('library:gameStopped', handler)
      return () => ipcRenderer.removeListener('library:gameStopped', handler)
    },

    onActivityLogged: (callback) => {
      const handler = (_, data) => callback(data)
      ipcRenderer.on('library:activityLogged', handler)
      return () => ipcRenderer.removeListener('library:activityLogged', handler)
    }
  },
  setup: {
    installWinget: (apps) => ipcRenderer.invoke('setup:installWinget', apps),
    detectHardware: () => ipcRenderer.invoke('setup:detectHardware'),
    onInstallProgress: (callback) => {
      const listener = (_event, log) => callback(log);
      ipcRenderer.on('setup:installProgress', listener);
      return () => ipcRenderer.removeListener('setup:installProgress', listener);
    }
  },
  updater: {
    getStatus: () => ipcRenderer.invoke('updater:getStatus'),
    check: () => ipcRenderer.invoke('updater:check'),
    download: () => ipcRenderer.invoke('updater:download'),
    install: () => ipcRenderer.invoke('updater:install'),
    onEvent: (callback) => {
      const listener = (_evt, payload) => callback(payload);
      ipcRenderer.on('updater:event', listener);
      return () => ipcRenderer.removeListener('updater:event', listener);
    }
  },
  optiscaler: {
    analyze: (payload) => ipcRenderer.invoke('optiscaler:analyze', payload),
    apply: (payload) => ipcRenderer.invoke('optiscaler:apply', payload),
    listBackups: (payload) => ipcRenderer.invoke('optiscaler:listBackups', payload),
    restoreBackup: (payload) => ipcRenderer.invoke('optiscaler:restoreBackup', payload),
    deleteBackup: (payload) => ipcRenderer.invoke('optiscaler:deleteBackup', payload),
    createManualBackup: (payload) => ipcRenderer.invoke('optiscaler:createManualBackup', payload),
    checkUpdate: () => ipcRenderer.invoke('optiscaler:checkUpdate'),
    downloadUpdate: (url) => ipcRenderer.invoke('optiscaler:downloadUpdate', url)
  },
  upscale: {
    dlssLatest: () => ipcRenderer.invoke('upscale:dlssLatest'),
    inspectGame: (dir) => ipcRenderer.invoke('upscale:inspectGame', { dir }),
    updateGame: (dir, force) => ipcRenderer.invoke('upscale:updateGame', { dir, force: force === true }),
    restoreGame: (dir) => ipcRenderer.invoke('upscale:restoreGame', { dir }),
    scanLibrary: () => ipcRenderer.invoke('upscale:scanLibrary'),
    autopilotStatus: () => ipcRenderer.invoke('upscale:autopilotStatus'),
    autopilotInstall: () => ipcRenderer.invoke('upscale:autopilotInstall'),
    autopilotLaunch: () => ipcRenderer.invoke('upscale:autopilotLaunch'),
    onLog: (callback) => {
      const handler = (_e, msg) => callback(msg)
      ipcRenderer.on('upscale:log', handler)
      return () => ipcRenderer.removeListener('upscale:log', handler)
    }
  },
  dlss5: {
    getSteamGames: () => ipcRenderer.invoke('dlss5:getSteamGames'),
    detectGpu: () => ipcRenderer.invoke('dlss5:detectGpu'),
    scanGame: (payload) => ipcRenderer.invoke('dlss5:scanGame', payload),
    revert: (payload) => ipcRenderer.invoke('dlss5:revert', payload),
    getRecentGames: () => ipcRenderer.invoke('dlss5:getRecentGames'),
    openFolder: (targetPath) => ipcRenderer.invoke('dlss5:openFolder', targetPath),
    onLog: (callback) => {
      const listener = (_event, msg) => callback(msg);
      ipcRenderer.on('dlss5:log', listener);
      return () => ipcRenderer.removeListener('dlss5:log', listener);
    }
  },
  darkpacer: {
    start: (payload) => ipcRenderer.invoke('framepacer:start', payload),
    stop: () => ipcRenderer.invoke('framepacer:stop'),
    updateConfig: (payload) => ipcRenderer.invoke('framepacer:updateConfig', payload),
    getMetrics: () => ipcRenderer.invoke('framepacer:getMetrics'),
    createOverlay: () => ipcRenderer.invoke('framepacer:createOverlay'),
    closeOverlay: () => ipcRenderer.invoke('framepacer:closeOverlay'),
    toggleOverlay: () => ipcRenderer.invoke('framepacer:toggleOverlay'),
    setOverlayClickThrough: (enabled) => ipcRenderer.invoke('framepacer:setOverlayClickThrough', enabled),
    setOverlayConfig: (config) => ipcRenderer.invoke('framepacer:setOverlayConfig', config),
    getOverlayStatus: () => ipcRenderer.invoke('framepacer:getOverlayStatus'),
    lowLatencyStatus: () => ipcRenderer.invoke('lowlatency:getStatus'),
    lowLatencyApply: (mode) => ipcRenderer.invoke('lowlatency:apply', mode),
    onMetrics: (callback) => {
      const listener = (_event, metrics) => callback(metrics);
      ipcRenderer.on('framepacer:metrics', listener);
      return () => ipcRenderer.removeListener('framepacer:metrics', listener);
    }
  },
  metadata: {
    read: (path) => ipcRenderer.invoke('metadata:read', path),
    remove: (payload) => ipcRenderer.invoke('metadata:remove', payload),
    update: (payload) => ipcRenderer.invoke('metadata:update', payload)
  },
  metax: {
    read: (path) => ipcRenderer.invoke('metax:read', path),
    write: (payload) => ipcRenderer.invoke('metax:write', payload),
    setFileProps: (payload) => ipcRenderer.invoke('metax:setFileProps', payload),
    removeStream: (payload) => ipcRenderer.invoke('metax:removeStream', payload)
  },
  shell: {
    openExternal: (url) => ipcRenderer.invoke('shell:openExternal', url)
  },
  ssh: {
    getState: () => ipcRenderer.invoke('ssh:vault:getState'),
    saveGroup: (payload) => ipcRenderer.invoke('ssh:group:save', payload),
    deleteGroup: (id) => ipcRenderer.invoke('ssh:group:delete', { id }),
    saveHost: (payload) => ipcRenderer.invoke('ssh:host:save', payload),
    deleteHost: (id) => ipcRenderer.invoke('ssh:host:delete', { id }),
    importSshConfig: (payload) => ipcRenderer.invoke('ssh:host:importSshConfig', payload),
    saveCredential: (payload) => ipcRenderer.invoke('ssh:keychain:save', payload),
    generateKey: (payload) => ipcRenderer.invoke('ssh:keychain:generateKey', payload),
    deleteCredential: (id) => ipcRenderer.invoke('ssh:keychain:delete', { id }),
    trustHostKey: (payload) => ipcRenderer.invoke('ssh:knownHosts:trust', payload),
    rejectHostKey: (requestId) => ipcRenderer.invoke('ssh:knownHosts:reject', { requestId }),
    deleteKnownHost: (id) => ipcRenderer.invoke('ssh:knownHosts:delete', { id }),
    connect: (payload) => ipcRenderer.invoke('ssh:session:connect', payload),
    write: (sessionIds, data) => ipcRenderer.invoke('ssh:session:write', { sessionIds, data }),
    resize: (sessionId, cols, rows) => ipcRenderer.invoke('ssh:session:resize', { sessionId, cols, rows }),
    disconnect: (sessionId) => ipcRenderer.invoke('ssh:session:disconnect', { sessionId }),
    sftpOpen: (payload) => ipcRenderer.invoke('ssh:sftp:open', payload),
    sftpListLocal: (dirPath) => ipcRenderer.invoke('ssh:sftp:listLocal', { dirPath }),
    sftpListRemote: (sftpId, remotePath) => ipcRenderer.invoke('ssh:sftp:listRemote', { sftpId, remotePath }),
    sftpTransfer: (payload) => ipcRenderer.invoke('ssh:sftp:transfer', payload),
    sftpCancelTransfer: (transferId) => ipcRenderer.invoke('ssh:sftp:cancelTransfer', { transferId }),
    sftpFsOp: (payload) => ipcRenderer.invoke('ssh:sftp:fsOp', payload),
    sftpClose: (sftpId) => ipcRenderer.invoke('ssh:sftp:close', { sftpId }),
    saveSnippet: (payload) => ipcRenderer.invoke('ssh:snippet:save', payload),
    deleteSnippet: (id, kind = 'snippet') => ipcRenderer.invoke('ssh:snippet:delete', { id, kind }),
    runSnippet: (payload) => ipcRenderer.invoke('ssh:snippet:run', payload),
    saveTunnel: (payload) => ipcRenderer.invoke('ssh:tunnel:save', payload),
    deleteTunnel: (id) => ipcRenderer.invoke('ssh:tunnel:delete', { id }),
    startTunnel: (id) => ipcRenderer.invoke('ssh:tunnel:start', { id }),
    stopTunnel: (id) => ipcRenderer.invoke('ssh:tunnel:stop', { id }),
    setLogging: (sessionId, on) => ipcRenderer.invoke('ssh:session:setLogging', { sessionId, on }),
    respondAuth: (requestId, answers) => ipcRenderer.invoke('ssh:auth:respond', { requestId, answers }),
    serialPorts: () => ipcRenderer.invoke('ssh:serial:listPorts'),
    serialConnect: (payload) => ipcRenderer.invoke('ssh:serial:connect', payload),
    serialBreak: (sessionId) => ipcRenderer.invoke('ssh:serial:break', { sessionId }),
    saveSettings: (payload) => ipcRenderer.invoke('ssh:settings:save', payload),
    openLog: (id) => ipcRenderer.invoke('ssh:logs:open', { id }),
    openLogsFolder: () => ipcRenderer.invoke('ssh:logs:openFolder'),
    sftpReadText: (payload) => ipcRenderer.invoke('ssh:sftp:readText', payload),
    sftpWriteText: (payload) => ipcRenderer.invoke('ssh:sftp:writeText', payload),
    sftpStat: (payload) => ipcRenderer.invoke('ssh:sftp:stat', payload),
    sftpDu: (payload) => ipcRenderer.invoke('ssh:sftp:du', payload),
    sftpEditExternal: (payload) => ipcRenderer.invoke('ssh:sftp:editExternal', payload),
    sftpStopWatch: (watchId) => ipcRenderer.invoke('ssh:sftp:stopWatch', { watchId }),
    // files/folders dropped from Windows Explorer: real paths from File objects only
    pathsOf: (files) => pathsOf(files),
    on: (channel, callback) => {
      const allowed = ['ssh:session:data', 'ssh:session:status', 'ssh:sftp:progress', 'ssh:tunnel:status', 'ssh:hostkey:prompt', 'ssh:hostkey:resolved', 'ssh:auth:prompt', 'ssh:auth:resolved', 'ssh:sftp:watch']
      if (!allowed.includes(channel)) return () => {}
      const handler = (_e, msg) => callback(msg)
      ipcRenderer.on(channel, handler)
      return () => ipcRenderer.removeListener(channel, handler)
    }
  },
  share: {
    state: () => ipcRenderer.invoke('share:state'),
    setConfig: (patch) => ipcRenderer.invoke('share:setConfig', patch),
    pickAndUpload: () => ipcRenderer.invoke('share:pickAndUpload'),
    uploadFiles: (files) => ipcRenderer.invoke('share:uploadPaths', { paths: pathsOf(files) }),
    uploadScreenshot: (file) => ipcRenderer.invoke('share:uploadFile', { file }),
    cancel: (jobId) => ipcRenderer.invoke('share:cancel', { jobId }),
    remove: (id) => ipcRenderer.invoke('share:delete', { id }),
    copy: (text) => ipcRenderer.invoke('share:copy', { text }),
    qr: (text) => ipcRenderer.invoke('share:qr', { text }),
    capture: () => ipcRenderer.invoke('share:capture'),
    captureRegion: () => ipcRenderer.invoke('share:captureRegion'),
    grabRegion: () => ipcRenderer.invoke('share:grabRegion'),
    openFolder: () => ipcRenderer.invoke('share:openFolder'),
    recentShots: () => ipcRenderer.invoke('share:recentShots'),
    displays: () => ipcRenderer.invoke('share:displays'),
    aiStatus: () => ipcRenderer.invoke('share:aiStatus'),
    enhance: (file) => ipcRenderer.invoke('share:enhance', { file }),
    onEvent: (callback) => {
      const handler = (_e, msg) => callback(msg)
      ipcRenderer.on('share:event', handler)
      return () => ipcRenderer.removeListener('share:event', handler)
    }
  },
  realtime: {
    status: () => ipcRenderer.invoke('realtime:status'),
    setConfig: (patch) => ipcRenderer.invoke('realtime:setConfig', patch),
    quarantineList: () => ipcRenderer.invoke('realtime:quarantineList'),
    quarantineRestore: (id) => ipcRenderer.invoke('realtime:quarantineRestore', { id }),
    quarantineDelete: (id) => ipcRenderer.invoke('realtime:quarantineDelete', { id }),
    clamavInstall: () => ipcRenderer.invoke('realtime:clamavInstall'),
    clamavUpdate: () => ipcRenderer.invoke('realtime:clamavUpdate'),
    scanFiles: () => ipcRenderer.invoke('realtime:scanFiles'),
    onEvent: (callback) => {
      const handler = (_e, msg) => callback(msg)
      ipcRenderer.on('realtime:event', handler)
      return () => ipcRenderer.removeListener('realtime:event', handler)
    }
  },
  hwsensors: {
    status: () => ipcRenderer.invoke('hwsensors:status'),
    setEnabled: (payload) => ipcRenderer.invoke('hwsensors:setEnabled', payload)
  },
  sensors: {
    history: (payload) => ipcRenderer.invoke('sensors:history', payload),
    status: () => ipcRenderer.invoke('sensors:status'),
    setAlerts: (payload) => ipcRenderer.invoke('sensors:setAlerts', payload),
    record: (payload) => ipcRenderer.invoke('sensors:record', payload),
    showRecording: () => ipcRenderer.invoke('sensors:showRecording'),
    resetMinMax: () => ipcRenderer.invoke('sensors:resetMinMax')
  },
  diskscan: {
    drives: () => ipcRenderer.invoke('diskscan:drives'),
    pickFolder: () => ipcRenderer.invoke('diskscan:pickFolder'),
    start: (payload) => ipcRenderer.invoke('diskscan:start', payload),
    cancel: () => ipcRenderer.invoke('diskscan:cancel'),
    status: () => ipcRenderer.invoke('diskscan:status'),
    view: (payload) => ipcRenderer.invoke('diskscan:view', payload),
    info: (payload) => ipcRenderer.invoke('diskscan:info', payload),
    tag: (payload) => ipcRenderer.invoke('diskscan:tag', payload),
    open: (payload) => ipcRenderer.invoke('diskscan:open', payload),
    reveal: (payload) => ipcRenderer.invoke('diskscan:reveal', payload),
    trash: (payload) => ipcRenderer.invoke('diskscan:trash', payload),
    deletePermanent: (payload) => ipcRenderer.invoke('diskscan:deletePermanent', payload),
    recycleInfo: (payload) => ipcRenderer.invoke('diskscan:recycleInfo', payload),
    exportReport: (payload) => ipcRenderer.invoke('diskscan:export', payload),
    onProgress: (callback) => {
      const listener = (_e, st) => callback(st)
      ipcRenderer.on('diskscan:progress', listener)
      return () => ipcRenderer.removeListener('diskscan:progress', listener)
    }
  },
  recovery: {
    listDrives: () => ipcRenderer.invoke('recovery:list-drives'),
    inspectDisk: (payload) => ipcRenderer.invoke('recovery:inspect-disk', payload),
    readSector: (payload) => ipcRenderer.invoke('recovery:read-sector', payload),
    writeSector: (payload) => ipcRenderer.invoke('recovery:write-sector', payload),
    repairHeader: (payload) => ipcRenderer.invoke('recovery:repair-header', payload),
    setActive: (payload) => ipcRenderer.invoke('recovery:set-active', payload),
    backupTable: (payload) => ipcRenderer.invoke('recovery:backup-table', payload),
    restoreBackup: (payload) => ipcRenderer.invoke('recovery:restore-backup', payload),
    clone: (payload) => ipcRenderer.invoke('recovery:clone', payload),
    verify: (payload) => ipcRenderer.invoke('recovery:verify', payload),
    surfaceTest: (payload) => ipcRenderer.invoke('recovery:surface-test', payload),
    smart: () => ipcRenderer.invoke('recovery:smart'),
    startCarve: (payload) => ipcRenderer.invoke('recovery:start-carve', payload),
    cancelCarve: () => ipcRenderer.invoke('recovery:cancel-carve'),
    cancel: () => ipcRenderer.invoke('recovery:cancel'),
    status: () => ipcRenderer.invoke('recovery:status'),
    partitionList: () => ipcRenderer.invoke('recovery:list-partitions'),
    partitionLimits: (payload) => ipcRenderer.invoke('recovery:partition-limits', payload),
    partitionPlan: (payload) => ipcRenderer.invoke('recovery:partition-plan', payload),
    partitionApply: (payload) => ipcRenderer.invoke('recovery:partition-apply', payload),
    pickFolder: () => ipcRenderer.invoke('recovery:pick-folder'),
    pickImage: (payload) => ipcRenderer.invoke('recovery:pick-image', payload),
    onProgress: (callback) => {
      const listener = (_e, ev) => callback(ev)
      ipcRenderer.on('recovery:progress', listener)
      return () => ipcRenderer.removeListener('recovery:progress', listener)
    }
  },
  cleaner: {
    status: () => ipcRenderer.invoke('cleaner:status'),
    updateDefinitions: () => ipcRenderer.invoke('cleaner:update-definitions'),
    removeDefinitions: () => ipcRenderer.invoke('cleaner:remove-definitions'),
    listTargets: () => ipcRenderer.invoke('cleaner:list-targets'),
    scan: (payload) => ipcRenderer.invoke('cleaner:scan', payload),
    clean: (payload) => ipcRenderer.invoke('cleaner:clean', payload),
    browsers: (payload) => ipcRenderer.invoke('cleaner:browsers', payload),
    regScan: () => ipcRenderer.invoke('cleaner:reg-scan'),
    regClean: (payload) => ipcRenderer.invoke('cleaner:reg-clean', payload),
    listBackups: () => ipcRenderer.invoke('cleaner:list-backups'),
    restoreBackup: (payload) => ipcRenderer.invoke('cleaner:restore-backup', payload),
    openBackups: () => ipcRenderer.invoke('cleaner:open-backups')
  },
  wintools: {
    listFeatures: () => ipcRenderer.invoke('wintools:listFeatures'),
    setFeature: (payload) => ipcRenderer.invoke('wintools:setFeature', payload),
    run: (payload) => ipcRenderer.invoke('wintools:run', payload),
    openPanel: (payload) => ipcRenderer.invoke('wintools:openPanel', payload),
    diagnoseWu: () => ipcRenderer.invoke('wintools:diagnoseWu')
  },
  driver: {
    detect: () => ipcRenderer.invoke('driver:detect'),
    openOfficial: (payload) => ipcRenderer.invoke('driver:openOfficial', payload),
    cameraStatus: () => ipcRenderer.invoke('driver:cameraStatus'),
    repairCamera: () => ipcRenderer.invoke('driver:repairCamera'),
    scanMissing: () => ipcRenderer.invoke('driver:scanMissing'),
    findDrivers: (payload) => ipcRenderer.invoke('driver:findDrivers', payload),
    install: (payload) => ipcRenderer.invoke('driver:install', payload),
    onInstallEvent: (callback) => {
      const listener = (_event, payload) => callback(payload)
      ipcRenderer.on('driver:installEvent', listener)
      return () => ipcRenderer.removeListener('driver:installEvent', listener)
    }
  },
  powershell: {
    getPolicies: () => ipcRenderer.invoke('powershell:getPolicies'),
    listScripts: () => ipcRenderer.invoke('powershell:listScripts'),
    getSignature: (payload) => ipcRenderer.invoke('powershell:getSignature', payload),
    runScript: (payload) => ipcRenderer.invoke('powershell:runScript', payload),
    openElevatedTerminal: (payload) => ipcRenderer.invoke('powershell:openElevatedTerminal', payload),
    previewTool: (payload) => ipcRenderer.invoke('powershell:previewTool', payload),
    runTool: (payload) => ipcRenderer.invoke('powershell:runTool', payload),
    pickFolder: (payload) => ipcRenderer.invoke('powershell:pickFolder', payload),
    pickSavePath: (payload) => ipcRenderer.invoke('powershell:pickSavePath', payload),
    exportResult: (payload) => ipcRenderer.invoke('powershell:export', payload),
    revealFile: (payload) => ipcRenderer.invoke('powershell:revealFile', payload),
    openReport: (payload) => ipcRenderer.invoke('powershell:openReport', payload),
    wifiKey: (payload) => ipcRenderer.invoke('powershell:wifiKey', payload),
    hostsRead: () => ipcRenderer.invoke('powershell:hostsRead'),
    hostsBackup: (payload) => ipcRenderer.invoke('powershell:hostsBackup', payload),
    hostsPreview: (payload) => ipcRenderer.invoke('powershell:hostsPreview', payload),
    hostsWrite: (payload) => ipcRenderer.invoke('powershell:hostsWrite', payload),
    customStart: (payload) => ipcRenderer.invoke('powershell:customStart', payload),
    customStop: () => ipcRenderer.invoke('powershell:customStop'),
    customStatus: () => ipcRenderer.invoke('powershell:customStatus'),
    onCustomEvent: (callback) => {
      const listener = (_event, payload) => callback(payload)
      ipcRenderer.on('powershell:customEvent', listener)
      return () => ipcRenderer.removeListener('powershell:customEvent', listener)
    },
    snippetsList: () => ipcRenderer.invoke('powershell:snippetsList'),
    snippetSave: (payload) => ipcRenderer.invoke('powershell:snippetSave', payload),
    snippetDelete: (payload) => ipcRenderer.invoke('powershell:snippetDelete', payload)
  },
  window: {
    minimize: () => ipcRenderer.invoke('window:minimize'),
    maximize: () => ipcRenderer.invoke('window:maximize'),
    isMaximized: () => ipcRenderer.invoke('window:isMaximized'),
    close: () => ipcRenderer.invoke('window:close')
  },
  network: {
    ping: (host) => ipcRenderer.invoke('network:ping', host),
    portScan: (payload) => ipcRenderer.invoke('network:portScan', payload),
    flushDns: () => ipcRenderer.invoke('network:flushDns'),
    resetTcp: () => ipcRenderer.invoke('network:resetTcp'),
    dnsInfo: () => ipcRenderer.invoke('network:dnsInfo'),
    tracert: (host) => ipcRenderer.invoke('network:tracert', host),
    adapterInfo: () => ipcRenderer.invoke('network:adapterInfo'),
    renewIp: () => ipcRenderer.invoke('network:renewIp'),
    latencyPresets: () => ipcRenderer.invoke('network:latencyPresets'),
    probe: (payload) => ipcRenderer.invoke('network:probe', payload),
    traceHops: (payload) => ipcRenderer.invoke('network:traceHops', payload),
    bufferbloat: (payload) => ipcRenderer.invoke('network:bufferbloat', payload),
    mtuDiscover: (payload) => ipcRenderer.invoke('network:mtuDiscover', payload),
    latencyState: () => ipcRenderer.invoke('network:latencyState'),
    applyLatencyTweak: (payload) => ipcRenderer.invoke('network:applyLatencyTweak', payload),
    restoreLatencyTweak: (payload) => ipcRenderer.invoke('network:restoreLatencyTweak', payload)
  },
}

darkhubApi.framepacer = darkhubApi.darkpacer

// Dev-only IPC trace (main registers these channels only when not packaged).
darkhubApi.dev = {
  getTrace: () => ipcRenderer.invoke('dev:getTrace'),
  clearTrace: () => ipcRenderer.invoke('dev:clearTrace'),
  onIpcTrace: (callback) => {
    const handler = (_, entry) => callback(entry)
    ipcRenderer.on('dev:ipcTrace', handler)
    return () => ipcRenderer.removeListener('dev:ipcTrace', handler)
  }
}

contextBridge.exposeInMainWorld('darkhub', darkhubApi)
