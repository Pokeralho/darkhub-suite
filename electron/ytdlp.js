import fsRaw from 'node:fs'
import path from 'node:path'
import { createHash } from 'node:crypto'
import { spawn, execFile } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const __filename = fileURLToPath(import.meta.url)
const __dirname = path.dirname(__filename)

const fs = fsRaw.promises

function platformAssetName(platform) {
  if (platform === 'win32') return 'yt-dlp.exe'
  if (platform === 'darwin') return 'yt-dlp_macos'
  return 'yt-dlp_linux'
}

const YTDLP_RELEASE_BASE = 'https://github.com/yt-dlp/yt-dlp/releases/latest/download'
const YTDLP_CHECKSUMS_URL = `${YTDLP_RELEASE_BASE}/SHA2-256SUMS`
// yt-dlp.exe is ~17 MB: anything far smaller left in the tools folder is a broken older download.
const MIN_YTDLP_BYTES = 1024 * 1024

/** Finds the SHA-256 for `assetName` in a SHA2-256SUMS listing, or null. */
export function parseChecksumList(text, assetName) {
  for (const line of String(text ?? '').split(/\r?\n/)) {
    const match = line.trim().match(/^([a-fA-F0-9]{64})\s+\*?(.+)$/)
    if (match && match[2].trim() === assetName) return match[1].toLowerCase()
  }
  return null
}

async function fetchExpectedChecksum(assetName, tmpPath, downloadToFile) {
  try {
    await downloadToFile(YTDLP_CHECKSUMS_URL, tmpPath, { maxBytes: 1024 * 1024, timeoutMs: 30000 })
    return parseChecksumList(await fs.readFile(tmpPath, 'utf8'), assetName)
  } finally {
    await fs.unlink(tmpPath).catch(() => {})
  }
}

const CHECK_EVERY_MS = 12 * 60 * 60 * 1000
const inFlight = new Map()

const sha256File = (file) => new Promise((resolve, reject) => {
  const h = createHash('sha256')
  fsRaw.createReadStream(file).on('error', reject).on('data', (d) => h.update(d)).on('end', () => resolve(h.digest('hex')))
})
const readStamp = async (file) => { try { return JSON.parse(await fs.readFile(file, 'utf8')) } catch { return {} } }

/**
 * Installs yt-dlp from the official GitHub release and keeps it current: YouTube changes every few weeks and an old
 * yt-dlp simply stops working, but the app used to download it once and never again. Twice a day the published
 * SHA2-256SUMS is compared with the installed file. Fails closed: a binary is only put in place after its SHA-256
 * matches (host allow-list, timeout, size cap and length check come from SecureDownload.downloadToFile). When the
 * check itself fails (offline, GitHub down) the installed copy keeps being used.
 */
export function ensureYtDlp(toolsDir, platform, opts = {}) {
  const key = path.join(toolsDir, platformAssetName(platform))
  if (!inFlight.has(key)) inFlight.set(key, installOrUpdate(toolsDir, platform, opts).finally(() => inFlight.delete(key)))
  return inFlight.get(key)
}

async function installOrUpdate(toolsDir, platform, { downloadToFile = null, force = false, now = Date.now } = {}) {
  const asset = platformAssetName(platform)
  const dest = path.join(toolsDir, asset)
  const stampFile = `${dest}.json`
  let installed = false
  try {
    const st = await fs.stat(dest)
    installed = st.isFile() && st.size >= MIN_YTDLP_BYTES
    if (!installed) await fs.unlink(dest).catch(() => {})
  } catch {}
  const stamp = installed ? await readStamp(stampFile) : {}
  if (installed && !force && now() - (stamp.checkedAt || 0) < CHECK_EVERY_MS) return dest

  const download = downloadToFile ?? (await import('./services/SecureDownload.js')).downloadToFile
  await fs.mkdir(toolsDir, { recursive: true })
  const tmpDest = `${dest}.download`
  const saveStamp = (extra = {}) => fs.writeFile(stampFile, JSON.stringify({ ...stamp, checkedAt: now(), ...extra })).catch(() => {})
  try {
    const expected = await fetchExpectedChecksum(asset, `${dest}.sums`, download)
    if (!expected) {
      throw new Error('yt-dlp integrity check unavailable (no published SHA-256 for this file). Download aborted for safety.')
    }
    if (installed && (await sha256File(dest)) === expected) { await saveStamp(); return dest }
    try {
      // downloadToFile removes the partial file itself on any failure (timeout, size, hash).
      await download(`${YTDLP_RELEASE_BASE}/${asset}`, tmpDest, { expectedSha256: expected, timeoutMs: 180000, maxBytes: 200 * 1024 * 1024 })
      // Windows refuses to replace an exe that is running (a download in progress): updated on the next use
      await fs.rename(tmpDest, dest)
    } catch (err) {
      await fs.unlink(tmpDest).catch(() => {})
      throw new Error(`yt-dlp download failed: ${err?.message ?? err}`)
    }
    if (platform !== 'win32') await fs.chmod(dest, 0o755)
    await saveStamp({ updatedAt: now() })
    return dest
  } catch (err) {
    if (!installed || force) throw err
    return dest
  }
}

/** Version of the installed engine; `force` checks for a newer one right now. */
export async function ytDlpStatus(toolsDir, platform, { force = false } = {}) {
  const exe = await ensureYtDlp(toolsDir, platform, { force })
  const { checkedAt = null } = await readStamp(`${exe}.json`)
  const { code, stdout } = await runYtDlp(exe, ['--ignore-config', '--version'], { timeoutMs: 30000 })
  return { version: code === 0 ? stdout.trim() : null, checkedAt }
}

/**
 * ffmpeg for the converter, metadata and yt-dlp: the copy in `toolsDir`, else the bundled ffmpeg-static (copied there).
 * searchPath: also accept an ffmpeg found on PATH. The elevated app passes false: the user's own PATH entries are
 * folders that user can write, and an exe from there would run as admin.
 */
export async function ensureFfmpeg(toolsDir, platform, { searchPath = true } = {}) {
  const binaryName = platform === 'win32' ? 'ffmpeg.exe' : 'ffmpeg'
  const dest = path.join(toolsDir, binaryName)

  if (fsRaw.existsSync(dest)) {
    return dest
  }

  await fs.mkdir(toolsDir, { recursive: true }).catch(() => {})

  const candidatePaths = [
    path.join(process.resourcesPath || '', 'app.asar.unpacked', 'node_modules', 'ffmpeg-static', binaryName),
    path.join(process.resourcesPath || '', 'bin', binaryName),
    path.join(process.cwd(), 'resources', 'app.asar.unpacked', 'node_modules', 'ffmpeg-static', binaryName),
    path.join(process.cwd(), 'node_modules', 'ffmpeg-static', binaryName),
    path.resolve('node_modules', 'ffmpeg-static', binaryName),
    path.resolve(__dirname, '..', 'node_modules', 'ffmpeg-static', binaryName),
    path.resolve(__dirname, '..', '..', 'node_modules', 'ffmpeg-static', binaryName)
  ]

  for (const cPath of candidatePaths) {
    if (cPath && fsRaw.existsSync(cPath)) {
      try {
        await fs.copyFile(cPath, dest)
        if (platform !== 'win32') await fs.chmod(dest, 0o755).catch(() => {})
        return dest
      } catch {}
      return cPath
    }
  }

  try {
    const mod = await import('ffmpeg-static')
    const p = mod.default ?? mod
    if (typeof p === 'string' && fsRaw.existsSync(p)) {
      try {
        await fs.copyFile(p, dest)
        if (platform !== 'win32') await fs.chmod(dest, 0o755).catch(() => {})
        return dest
      } catch {}
      return p
    }
  } catch {}

  if (platform === 'win32' && searchPath) {
    try {
      // async lookup: execSync here blocked the Electron main process
      const stdout = await new Promise((resolve, reject) => {
        execFile('where.exe', ['ffmpeg'], { windowsHide: true, encoding: 'utf8', timeout: 5000 }, (err, out) => (err ? reject(err) : resolve(out)))
      })
      const whereOut = String(stdout ?? '').trim().split(/\r?\n/)[0]
      if (whereOut && fsRaw.existsSync(whereOut)) {
        return whereOut
      }
    } catch {}
  }

  return dest
}

// Only the long-running download is tracked: info probes run alongside and must not
// replace it, or Cancel would stop the probe instead of the download.
let activeYtDlpChild = null

/** Kills a yt-dlp process and its ffmpeg children (Windows: taskkill /T /F). */
function killTree(child) {
  try {
    const pid = child?.pid
    if (process.platform === 'win32' && pid) {
      execFile('taskkill.exe', ['/F', '/T', '/PID', String(pid)], { windowsHide: true }, () => {})
    }
    child.kill('SIGKILL')
  } catch {}
}

export function cancelActiveYtDlp() {
  const child = activeYtDlpChild
  if (!child) return false
  child.dhCanceled = true
  activeYtDlpChild = null
  killTree(child)
  return true
}

/**
 * Runs yt-dlp. `timeoutMs` limits the whole run, `silenceMs` only the time without any output; `onLine` receives each
 * complete stdout line; `track` marks the download that Cancel stops.
 */
export function runYtDlp(ytdlpPath, args, { timeoutMs = 0, silenceMs = 0, onLine = null, track = false, spawnImpl = spawn } = {}) {
  return new Promise((resolve, reject) => {
    // ELECTRON_RUN_AS_NODE: yt-dlp starts Electron as its JavaScript runtime (see youtubeIpc.js)
    const child = spawnImpl(ytdlpPath, args, { windowsHide: true, env: { ...process.env, ELECTRON_RUN_AS_NODE: '1' } })
    if (track) activeYtDlpChild = child
    let stdout = ''
    let stderr = ''
    let pending = ''
    let total = null
    let silence = null

    const settle = () => {
      if (activeYtDlpChild === child) activeYtDlpChild = null
      clearTimeout(total)
      clearTimeout(silence)
    }
    const giveUp = (message) => { settle(); killTree(child); reject(new Error(message)) }
    if (timeoutMs > 0) total = setTimeout(() => giveUp(`yt-dlp timed out after ${timeoutMs}ms`), timeoutMs)
    const alive = () => {
      if (!(silenceMs > 0)) return
      clearTimeout(silence)
      silence = setTimeout(() => giveUp(`yt-dlp timed out: no output for ${silenceMs}ms`), silenceMs)
    }
    alive()

    // stream decoding: a multibyte UTF-8 char (accented titles) split across chunks must not become U+FFFD
    child.stdout?.setEncoding?.('utf8')
    child.stderr?.setEncoding?.('utf8')
    child.stdout?.on('data', (chunk) => {
      alive()
      if (!onLine) { stdout += chunk.toString(); return }
      // a chunk can end in the middle of a line: only complete lines are parsed
      const lines = (pending + chunk.toString()).split(/\r?\n/)
      pending = lines.pop()
      lines.forEach((l) => onLine(l))
    })
    child.stderr?.on('data', (chunk) => {
      alive()
      stderr = (stderr + chunk.toString()).slice(-200000)
    })
    child.on('error', (err) => { settle(); reject(err) })
    child.on('close', (code) => {
      settle()
      if (onLine && pending) onLine(pending)
      resolve({ code, stdout, stderr, canceled: Boolean(child.dhCanceled) })
    })
  })
}
