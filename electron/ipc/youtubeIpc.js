import path from 'node:path'
import os from 'node:os'
import fs from 'node:fs'
import { randomUUID } from 'node:crypto'
import { ensureYtDlp, runYtDlp, cancelActiveYtDlp, ytDlpStatus } from '../ytdlp.js'
import { cleanUrl, infoArgs, downloadArgs, createProgressParser, classifyError, summarizeInfo } from '../services/youtube/ytdlpCommand.js'

// a playlist may take hours; only silence means it hung (ffmpeg re-encoding a long cut prints nothing for a while)
const SILENCE_MS = 20 * 60 * 1000

/** `youtube:*`: every call resolves to { ok, code?, detail? } so the screen can explain a failure in its language. */
export function registerYoutubeIPC({ app, ipcMain, shell, getToolsDir, getFfmpegPath, assertFileAccessGranted, hasFileAccessGrant, logger } = {}) {
  const settingsFile = () => path.join(app.getPath('userData'), 'youtube.json')
  const readSettings = () => { try { return JSON.parse(fs.readFileSync(settingsFile(), 'utf8')) } catch { return {} } }
  let lastFiles = []
  let busy = false
  let cancelRequested = false

  /**
   * The cookies file chosen in the dialog stays valid after a restart (grants live only in memory, so every lookup
   * failed until the user picked it again). yt-dlp works on a private copy: it rewrites the jar it is given.
   */
  function cookiesCopy(file) {
    if (typeof file !== 'string' || !file.trim()) return null
    if (hasFileAccessGrant(file)) {
      try { fs.writeFileSync(settingsFile(), JSON.stringify({ ...readSettings(), cookiesPath: file })) } catch { /* asked again next time */ }
    } else if (readSettings().cookiesPath !== file) {
      assertFileAccessGranted(file, 'arquivo de cookies')
    }
    if (!fs.existsSync(file)) { const e = new Error(file); e.code = 'cookies-missing'; throw e }
    const copy = path.join(os.tmpdir(), `dh-cookies-${randomUUID()}.txt`)
    fs.copyFileSync(file, copy)
    return copy
  }

  async function prepare(p) {
    const ytdlp = await ensureYtDlp(await getToolsDir(), process.platform)
    const ffmpeg = await getFfmpegPath()
    return {
      ytdlp,
      conn: {
        // YouTube's player code has to be run to get the download links. Electron itself is a Node.js runtime
        // (ELECTRON_RUN_AS_NODE, set for this child only), so nothing else has to be installed.
        jsRuntime: process.execPath,
        ffmpegDir: ffmpeg ? path.dirname(ffmpeg) : null,
        cookiesFile: cookiesCopy(p.cookiesPath),
        cookiesFromBrowser: p.cookiesFromBrowser,
        client: p.client
      }
    }
  }

  const handle = (channel, fn) => ipcMain.handle(channel, async (event, payload) => {
    try { return await fn(payload ?? {}, event) } catch (err) {
      logger?.warn?.('Youtube', `${channel}: ${err?.message ?? err}`)
      return { ok: false, code: err?.code && /^[a-z-]+$/.test(err.code) ? err.code : /timed out/.test(err?.message ?? '') ? 'timeout' : 'unknown', detail: err?.message ?? String(err) }
    }
  })
  const drop = (file) => { if (file) fs.rm(file, { force: true }, () => {}) }

  handle('youtube:getVideoInfo', async (p) => {
    const url = cleanUrl(p.url)
    if (!url) return { ok: false, code: 'bad-url' }
    const { ytdlp, conn } = await prepare(p)
    try {
      const res = await runYtDlp(ytdlp, infoArgs(url, conn), { timeoutMs: 90000 })
      if (res.code !== 0) {
        const e = classifyError(res.stderr)
        logger?.warn?.('Youtube', `lookup failed (${e.code}): ${e.detail}`)
        return { ok: false, ...e }
      }
      return { ok: true, info: summarizeInfo(JSON.parse(res.stdout)) }
    } finally { drop(conn.cookiesFile) }
  })

  handle('youtube:download', async (p, event) => {
    if (busy) return { ok: false, code: 'busy' }
    const url = cleanUrl(p.url)
    if (!url) return { ok: false, code: 'bad-url' }
    assertFileAccessGranted(p.outputDir, 'pasta de destino')
    busy = true
    cancelRequested = false
    let cookies = null
    try {
      const { ytdlp, conn } = await prepare(p)
      cookies = conn.cookiesFile
      const extra = { ...(p.extra && typeof p.extra === 'object' ? p.extra : {}) }
      delete extra.archivePath
      if (extra.skipDownloaded) extra.archivePath = path.join(app.getPath('userData'), 'ytdlp-archive.txt')
      const args = downloadArgs(url, { ...p, playlist: p.downloadEntirePlaylist, extra }, conn)
      if (cancelRequested) return { ok: false, canceled: true, count: 0 }
      const parser = createProgressParser()
      const res = await runYtDlp(ytdlp, args, {
        silenceMs: SILENCE_MS,
        track: true,
        onLine: (line) => {
          const progress = parser.push(line)
          if (progress && !event.sender.isDestroyed()) event.sender.send('youtube:downloadProgress', progress)
        }
      })
      lastFiles = parser.files.map((f) => path.resolve(f))
      const count = lastFiles.length
      if (res.canceled) return { ok: false, canceled: true, count }
      if (res.code !== 0) {
        const e = classifyError(res.stderr)
        const failed = res.stderr.split(/\r?\n/).filter((l) => l.startsWith('ERROR:')).length
        logger?.warn?.('Youtube', `download exit ${res.code} (${e.code}), ${count} saved: ${e.detail}`)
        // one removed video in a playlist must not report the other files as a failed download
        return count ? { ok: true, count, failed: Math.max(1, failed), ...e } : { ok: false, ...e }
      }
      return { ok: true, count, failed: 0, existing: Math.min(count, parser.existing) }
    } finally {
      busy = false
      drop(cookies)
    }
  })

  handle('youtube:cancel', async () => {
    // while the engine is still being prepared there is no process yet: the download stops before it starts
    if (busy) cancelRequested = true
    return { ok: true, stopped: cancelActiveYtDlp() || busy }
  })
  handle('youtube:engine', async (p) => ({ ok: true, ...(await ytDlpStatus(await getToolsDir(), process.platform, { force: p.update === true })) }))
  handle('youtube:showLast', async () => {
    const file = lastFiles.findLast((f) => fs.existsSync(f))
    if (!file) return { ok: false, code: 'file-missing' }
    shell.showItemInFolder(file)
    return { ok: true }
  })
}

export default registerYoutubeIPC
