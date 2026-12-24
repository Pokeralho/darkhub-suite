// yt-dlp command lines, output parsing and error classification for the Video Downloader. Pure: no I/O, no Electron.
import { buildExtraArgs } from '../ytdlpOptions.js'

// '' = yt-dlp's own default, which its authors change whenever YouTube does. The app used to force `android,web`,
// which YouTube stopped serving; the ids below are only for someone who wants to try a specific one.
export const PLAYER_CLIENTS = ['', 'tv', 'mweb', 'web_safari', 'web_embedded']
const BROWSERS = ['chrome', 'edge', 'brave', 'firefox', 'opera', 'vivaldi']

// Formats yt-dlp can embed a cover into; asking for it on any other one makes the whole download fail at the end.
const COVER_FORMATS = new Set(['mp3', 'flac', 'opus', 'm4a', 'mp4', 'mkv'])

const AUDIO = {
  'audio-mp3': { ext: 'mp3', args: ['--audio-quality', '320K'] },
  'audio-m4a': { ext: 'm4a', args: [] },
  'audio-opus': { ext: 'opus', args: [] },
  'audio-flac': { ext: 'flac', args: [] },
  'audio-wav': { ext: 'wav', args: [] }
}
const HEIGHTS = { 'video-4k': 2160, 'video-1440p': 1440, 'video-1080p': 1080, 'video-720p': 720, 'video-480p': 480 }

// one machine-readable line per progress update, instead of scraping the human one
const PROGRESS = 'download:DHP|%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(info.vcodec)s|%(info.acodec)s|%(info.playlist_autonumber)s|%(info.n_entries)s|%(progress.fragment_index)s|%(progress.fragment_count)s'

/** Options shared by the lookup and the download. */
export function connectionArgs({ jsRuntime, ffmpegDir, cookiesFile, cookiesFromBrowser, client } = {}) {
  const args = ['--ignore-config', '--encoding', 'utf-8']
  if (jsRuntime) args.push('--js-runtimes', `node:${jsRuntime}`)
  if (ffmpegDir) args.push('--ffmpeg-location', ffmpegDir)
  if (cookiesFile) args.push('--cookies', cookiesFile)
  else if (BROWSERS.includes(cookiesFromBrowser)) args.push('--cookies-from-browser', cookiesFromBrowser)
  if (client && PLAYER_CLIENTS.includes(client)) args.push('--extractor-args', `youtube:player_client=${client}`)
  return args
}

export function cleanUrl(raw) {
  const s = String(raw ?? '').trim()
  let u
  try { u = new URL(/^[a-z][a-z0-9+.-]*:/i.test(s) ? s : `https://${s}`) } catch { return null }
  return u.protocol === 'https:' || u.protocol === 'http:' ? u.href : null
}

export const infoArgs = (url, conn) => [...connectionArgs(conn), '-J', '--flat-playlist', '--', url]

/** @returns {string[]} */
export function downloadArgs(url, { outputDir, mode, formatId, playlist, embedThumbnail = true, embedMetadata = true, sleepIntervalSec, extra = {} }, conn = {}) {
  const audio = AUDIO[mode]
  const { args: extraArgs, container } = buildExtraArgs({ ...extra, maxRes: HEIGHTS[mode] }, Boolean(audio))
  // The resolution is part of the name: asking for 720p with the 1080p file in the folder used to download nothing, and
  // extracting audio reused (and then deleted) a video of the same name.
  const name = audio ? '%(title).180B.%(ext)s' : '%(title).180B%(height& [{}p]| [video])s.%(ext)s'
  const template = playlist ? `%(playlist_title,playlist)s/%(playlist_index)02d - ${name}` : name
  const args = [
    ...connectionArgs(conn),
    '--newline', '--progress', '--no-quiet', '--no-simulate', '--progress-template', PROGRESS,
    '--print', 'after_move:DHF|%(filepath)s',
    '-P', outputDir, '-o', template, '--windows-filenames', '--no-mtime',
    '--retries', '10', '--fragment-retries', '10', '--concurrent-fragments', '4',
    playlist ? '--yes-playlist' : '--no-playlist'
  ]
  // "first video only" of a pure playlist link: --no-playlist has nothing to pick there
  if (playlist === false && !extra?.playlistItems) args.push('--playlist-items', '1')
  if (embedMetadata) args.push('--embed-metadata')
  if (embedThumbnail && COVER_FORMATS.has(audio ? audio.ext : container)) args.push('--embed-thumbnail')

  const sleep = Math.trunc(Number(sleepIntervalSec))
  if (sleep > 0) args.push('--sleep-interval', String(Math.min(20, sleep)), '--max-sleep-interval', String(Math.min(20, sleep)))

  if (audio) {
    args.push('-f', 'ba/b', '-x', '--audio-format', audio.ext, ...audio.args)
  } else {
    const id = String(formatId ?? '').trim()
    if (id && !HEIGHTS[mode]) {
      if (!/^[\w.+-]{1,60}$/.test(id)) throw new Error('Formato inválido.')
      args.push('-f', `${id}+ba/${id}`)
    } else args.push('-f', 'bv*+ba/b')
    args.push('--merge-output-format', container)
  }
  args.push(...extraArgs, '--', url)
  return args
}

const num = (s) => { const n = Number(s); return s === 'NA' || s === '' || s == null || !Number.isFinite(n) ? null : n }

/**
 * Turns yt-dlp output lines into progress events. The video and the audio are separate downloads, so a plain percentage
 * ran 0 to 100 twice; here video fills 0-88, audio 88-96 and conversion the rest, spread over the playlist items.
 */
export function createProgressParser() {
  let item = 1
  let items = 1
  let sawVideoOnly = false
  let last = 0
  const files = []
  let existing = 0
  const overall = (p) => { last = Math.max(last, Math.min(100, ((item - 1) + p / 100) / items * 100)); return last }

  return {
    files,
    get existing() { return existing },
    push(raw) {
      const line = String(raw ?? '').trim()
      if (!line) return null
      if (line.startsWith('DHF|')) { files.push(line.slice(4)); return null }
      const next = line.match(/^\[download\] Downloading item (\d+) of (\d+)/)
      if (next) {
        item = Number(next[1]); items = Math.max(1, Number(next[2])); sawVideoOnly = false
        return { stage: 'item', percent: overall(0), currentItem: item, totalItems: items }
      }
      if (/^\[download\] .* has already been downloaded$/.test(line)) { existing++; return null }
      if (line.startsWith('DHP|')) {
        const [, , done, total, estimate, speed, eta, vcodec, acodec, , , frag, frags] = line.split('|')
        const size = num(total) ?? num(estimate)
        const part = size ? num(done) / size : num(frags) ? num(frag) / num(frags) : 0
        const pct = Math.max(0, Math.min(1, part || 0))
        const videoOnly = vcodec !== 'none' && vcodec !== 'NA' && acodec === 'none'
        if (videoOnly) sawVideoOnly = true
        const audioAfterVideo = !videoOnly && sawVideoOnly
        const local = videoOnly ? pct * 88 : audioAfterVideo ? 88 + pct * 8 : pct * 96
        return {
          stage: videoOnly ? 'video' : vcodec === 'none' ? 'audio' : 'file',
          percent: overall(local), currentItem: item, totalItems: items,
          totalBytes: size, speedBps: num(speed), etaSec: num(eta)
        }
      }
      if (/^\[(ExtractAudio|Merger|VideoConvertor|VideoRemuxer|EmbedThumbnail|ThumbnailsConvertor|Metadata|ModifyChapters|SplitChapters|EmbedSubtitle|SubtitlesConvertor)\]/.test(line)) {
        return { stage: 'processing', percent: overall(97), currentItem: item, totalItems: items }
      }
      return null
    }
  }
}

/** yt-dlp's stderr → a code the screen explains in the user's language, plus the original message. */
export function classifyError(stderr) {
  const text = String(stderr ?? '')
  const errors = text.split(/\r?\n/).filter((l) => l.startsWith('ERROR:'))
  const detail = (errors[errors.length - 1] || text.trim().split(/\r?\n/).pop() || '').replace(/^ERROR:\s*/, '').slice(0, 400)
  const RULES = [
    ['cookies-browser', /could not (find|copy).*cookies?|failed to decrypt|DPAPI|app.?bound|cookies? database|unsupported keyring/i],
    ['age', /confirm your age|age.restricted|inappropriate for some users/i],
    ['bot', /not a bot|sign in to confirm/i],
    ['rate-limit', /HTTP Error 429|too many requests|rate.?limit/i],
    ['private', /private video|members.only|join this channel|login required|requires? (purchase|payment)|premium/i],
    ['geo', /not (made this video )?available in your (country|location)|geo.?restrict/i],
    ['live', /live event will begin|premieres in|is not currently live/i],
    ['unavailable', /video unavailable|has been removed|no longer available|does not exist|HTTP Error 404|HTTP Error 410|account .* terminated/i],
    ['drm', /DRM/],
    ['unsupported', /unsupported url|no video formats found|no suitable extractor/i],
    ['format', /requested format is not available/i],
    ['disk', /no space left|errno 28/i],
    ['network', /getaddrinfo|timed out|connection (reset|refused|aborted)|unable to connect|network is unreachable|failed to resolve/i]
  ]
  const hit = RULES.find(([, re]) => re.test(errors.join('\n') || text))
  return { code: hit ? hit[0] : 'unknown', detail }
}

/** yt-dlp -J → what the screen shows. */
export function summarizeInfo(data) {
  if (data?._type === 'playlist' || Array.isArray(data?.entries)) {
    const entries = (Array.isArray(data.entries) ? data.entries : []).filter(Boolean)
    return {
      isPlaylist: true,
      title: data.title || '',
      author: data.uploader ?? data.channel ?? '',
      thumbnail: data.thumbnails?.at?.(-1)?.url || entries[0]?.thumbnails?.at?.(-1)?.url || '',
      itemCount: entries.length || data.playlist_count || 0,
      entries: entries.slice(0, 200).map((e) => ({ id: e.id, title: e.title || e.id || '', duration: e.duration || 0, uploader: e.uploader || e.channel || '' }))
    }
  }
  const formats = (Array.isArray(data?.formats) ? data.formats : []).filter((f) => f?.format_id && f.vcodec && f.vcodec !== 'none')
  return {
    isPlaylist: false,
    title: data?.title ?? '',
    author: data?.uploader ?? data?.channel ?? '',
    thumbnail: data?.thumbnail ?? '',
    duration: data?.duration ?? 0,
    viewCount: data?.view_count ?? 0,
    maxHeight: formats.reduce((m, f) => Math.max(m, Math.min(Number(f.height) || 0, Number(f.width) || Infinity)), 0),
    formats: formats.map((f) => ({
      id: String(f.format_id), ext: f.ext, vcodec: f.vcodec, acodec: f.acodec,
      resolution: f.resolution ?? (f.width && f.height ? `${f.width}x${f.height}` : null),
      fps: f.fps ?? null, filesize: f.filesize ?? f.filesize_approx ?? null, formatNote: f.format_note ?? null
    })).reverse()
  }
}
