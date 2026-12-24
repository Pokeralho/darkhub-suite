// Starts a library game and tracks its session (playtime, play count, library events). Used by the Latency Guardian,
// which adds its profile around it, and on its own when the Guardian is turned off in Settings.
import { spawn } from 'node:child_process'
import appEvents from '../appEvents.js'

/** Splits a command line by spaces, honouring single and double quotes. */
export function splitArgs(argString) {
  const s = String(argString ?? '').trim()
  const out = []
  let cur = ''
  let quote = null
  for (const ch of s) {
    if (quote) {
      if (ch === quote) quote = null
      else cur += ch
    } else if (ch === '"' || ch === "'") {
      quote = ch
    } else if (ch === ' ') {
      if (cur) out.push(cur)
      cur = ''
    } else cur += ch
  }
  if (cur) out.push(cur)
  return out
}

export function parseLaunchPayload(payload) {
  return {
    exePath: String(payload?.exePath ?? '').trim(),
    args: Array.isArray(payload?.argsArray) ? payload.argsArray.map(String) : splitArgs(payload?.args),
    workingDir: String(payload?.workingDir ?? '').trim(),
    gameId: payload?.gameId,
    gameName: payload?.gameName ?? ''
  }
}

async function saveSession({ app, getLibraryStore, broadcast }, { gameId, gameName, exePath }, durationSeconds) {
  if (!gameId || typeof getLibraryStore !== 'function') return
  const { updateGame, loadLibrary } = await getLibraryStore()
  const game = await updateGame(app, gameId, (entry) => {
    entry.playtimeSeconds = (entry.playtimeSeconds || 0) + Math.max(0, durationSeconds)
    entry.playCount = (entry.playCount || 0) + 1
    entry.lastPlayedAt = Date.now()
  }).catch(() => null)
  if (!game) return
  const lib = await loadLibrary(app)
  appEvents.emit('gameStopped', { gameId, gameName, exePath, durationSeconds })
  broadcast('library:gameStopped', { gameId, gameName, durationSeconds, playtimeSeconds: game.playtimeSeconds, timestamp: Date.now() })
  broadcast('library:updated', { reason: 'playtime', gameId, games: lib.games })
  broadcast('library:activityLogged', { type: 'gameStopped', gameName, durationSeconds, timestamp: Date.now() })
}

/**
 * Resolves with the child process once it really started (spawn reports ENOENT/EACCES asynchronously) and throws
 * otherwise. `onExit` runs after the session was saved.
 */
export async function launchTrackedGame(deps, launch, onExit = null) {
  const { spawnImpl = spawn, broadcast } = deps
  const { exePath, args, workingDir, gameId, gameName } = launch
  const proc = spawnImpl(exePath, args, { cwd: workingDir || undefined, windowsHide: false, detached: false })
  const spawnError = await new Promise((resolve) => {
    proc.once('error', resolve)
    proc.once('spawn', () => resolve(null))
  })
  if (spawnError) throw spawnError
  proc.on('error', () => {})

  const startedAt = Date.now()
  proc.on('exit', async () => {
    try {
      await saveSession(deps, launch, Math.floor((Date.now() - startedAt) / 1000))
    } catch (err) {
      console.error('Falha ao salvar horas jogadas', err)
    }
    await onExit?.()
  })
  appEvents.emit('gameStarted', { gameId, gameName, exePath })
  broadcast('library:gameStarted', { gameId, gameName, startedAt, timestamp: Date.now() })
  broadcast('library:activityLogged', { type: 'gameStarted', gameName, timestamp: Date.now() })
  return proc
}

/** Handler for "launch" while the Latency Guardian is off: the game opens and is tracked, without its profile. */
export function createPlainLauncher(deps, reason) {
  let running = null
  return async (payload) => {
    const launch = parseLaunchPayload(payload)
    if (!launch.exePath) return { ok: false, error: 'exePath inválido' }
    if (running) return { ok: false, error: 'Já existe um jogo lançado pelo DarkHub rodando.' }
    running = launch
    try {
      const proc = await launchTrackedGame(deps, launch, () => { running = null })
      return { ok: true, pid: proc.pid, exePath: launch.exePath, args: launch.args, workingDir: launch.workingDir, profileSkipped: reason() }
    } catch (e) {
      running = null
      return { ok: false, error: String(e?.message ?? e) }
    }
  }
}
