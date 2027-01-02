  ipcMain.handle('latency:launchGameWithProfile', async (_event, payload) => {
    if (process.platform !== 'win32') return { ok: false, error: 'Only supported on Windows' }
    const exePath = String(payload?.exePath ?? '').trim()
    if (!exePath) return { ok: false, error: 'exePath inválido' }
    const args = payload?.argsArray && Array.isArray(payload.argsArray) ? payload.argsArray.map(String) : splitArgs(payload?.args)
    const workingDir = String(payload?.workingDir ?? '').trim()
    const profile = payload?.profile && typeof payload.profile === 'object' ? payload.profile : {}

    if (launchedGame?.proc) {
      return { ok: false, error: 'Já existe um jogo lançado pelo DarkHub rodando.' }
    }

    const prevConfig = { ...config }
    const prevUltra = Boolean(state.ultraEnabled)

    config.gameExePath = exePath
    config.auto = false
    if (typeof profile.pingHost === 'string' && profile.pingHost.trim()) config.pingHost = profile.pingHost.trim()
    if (typeof profile.overlayEnabled === 'boolean') config.overlayEnabled = profile.overlayEnabled
    if (typeof profile.shieldEnabled === 'boolean') config.shieldEnabled = profile.shieldEnabled
    if (profile.shieldDeltaMs != null) config.shieldDeltaMs = clampInt(profile.shieldDeltaMs, 5, 300, 30)
    if (profile.shieldMinMs != null) config.shieldMinMs = clampInt(profile.shieldMinMs, 10, 500, 80)
    if (typeof profile.shieldBeep === 'boolean') config.shieldBeep = profile.shieldBeep
    if (profile.smartCleanMinutes != null) config.smartCleanMinutes = clampInt(profile.smartCleanMinutes, 0, 240, 10)
    if (typeof profile.smartCleanDuringGaming === 'boolean') config.smartCleanDuringGaming = profile.smartCleanDuringGaming
    if (typeof profile.gpuPollingEnabled === 'boolean') config.gpuPollingEnabled = profile.gpuPollingEnabled
    if (profile.tweaks && typeof profile.tweaks === 'object') config.tweaks = { ...profile.tweaks }
    normalizeConfig()

    try {
      await saveConfig().catch(() => {})
      registerHotkey()

      const proc = spawn(exePath, args, {
        cwd: workingDir || undefined,
        windowsHide: false,
        detached: false
      })

      // spawn() reports ENOENT/EACCES asynchronously via 'error'; without a
      // listener it is an uncaught exception and launchedGame stays stuck,
      // blocking every future launch.
      const spawnError = await new Promise((resolve) => {
        proc.once('error', resolve)
        proc.once('spawn', () => resolve(null))
      })
      if (spawnError) throw spawnError
      proc.on('error', () => {})

      launchedGame = { proc, exePath, startedAt: now(), prevConfig, prevUltra, gameId: payload?.gameId, gameName: payload?.gameName ?? '' }

      broadcastEvent('library:gameStarted', {
        gameId: payload?.gameId,
        gameName: payload?.gameName ?? '',
        startedAt: launchedGame.startedAt,
        timestamp: Date.now()
      })
      broadcastEvent('library:activityLogged', {
        type: 'gameStarted',
        gameName: payload?.gameName ?? '',
        timestamp: Date.now()
      })

      if (profile.enableUltraOnLaunch) {
        try {
          await ultraEnable(true)
        } catch (e) {
          state.lastError = String(e?.message ?? e)
        }
      }

      proc.on('exit', async () => {
        const g = launchedGame
        launchedGame = null
        if (g?.gameId && typeof getLibraryStore === 'function') {
          try {
            const durationSeconds = Math.floor((now() - g.startedAt) / 1000)
            const { updateGame } = await getLibraryStore()
            const game = await updateGame(app, g.gameId, (entry) => {
              entry.playtimeSeconds = (entry.playtimeSeconds || 0) + Math.max(0, durationSeconds)
              entry.playCount = (entry.playCount || 0) + 1
              entry.lastPlayedAt = Date.now()
            }).catch(() => null)
            if (game) {
              const { loadLibrary } = await getLibraryStore()
              const lib = await loadLibrary(app)

              broadcastEvent('library:gameStopped', {
                gameId: g.gameId,
                gameName: g.gameName ?? '',
                durationSeconds,
                playtimeSeconds: game.playtimeSeconds,
                timestamp: Date.now()
              })
              broadcastEvent('library:updated', {
                reason: 'playtime',
                gameId: g.gameId,
                games: lib.games
              })
              broadcastEvent('library:activityLogged', {
                type: 'gameStopped',
                gameName: g.gameName ?? '',
                durationSeconds,
                timestamp: Date.now()
              })
            }
          } catch (err) {
            console.error('Falha ao salvar horas jogadas', err)
          }
        }
        try {
          if (profile.enableUltraOnLaunch && state.ultraEnabled) await ultraDisable()
        } catch {}
        try {
          config = g?.prevConfig ?? config
          await saveConfig().catch(() => {})
          registerHotkey()
          if (g?.prevUltra && !state.ultraEnabled) {
            try {
              await ultraEnable(false)
            } catch {}
          }
        } catch {}
      })

      return { ok: true, pid: proc.pid, exePath, args, workingDir }
    } catch (e) {
      config = prevConfig
      await saveConfig().catch(() => {})
      registerHotkey()
      return { ok: false, error: String(e?.message ?? e) }
    }
  })

  loadConfig()
    .then(() => {
      normalizeConfig()
      registerHotkey()
      start()
    })