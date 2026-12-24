// @vitest-environment node
import { describe, it, expect, vi, afterEach } from 'vitest'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { createHash } from 'node:crypto'
// @ts-ignore - plain JS modules
import { downloadArgs, infoArgs, cleanUrl, createProgressParser, classifyError, summarizeInfo } from '../electron/services/youtube/ytdlpCommand.js'
// @ts-ignore
import { ensureYtDlp } from '../electron/ytdlp.js'

const after = (args: string[], flag: string) => args[args.indexOf(flag) + 1]

describe('yt-dlp command line', () => {
  it('leaves the player client to yt-dlp unless the user picks a known one', () => {
    expect(infoArgs('https://x/', {}).join(' ')).not.toContain('player_client')
    expect(infoArgs('https://x/', { client: 'android,web' }).join(' ')).not.toContain('player_client') // stored by old versions; no longer served
    expect(after(infoArgs('https://x/', { client: 'tv' }), '--extractor-args')).toBe('youtube:player_client=tv')
  })

  it('never reads a url as an option and refuses other schemes', () => {
    const args = infoArgs(cleanUrl('youtu.be/abc'), {})
    expect(args.slice(-2)).toEqual(['--', 'https://youtu.be/abc'])
    expect(cleanUrl('--exec=calc')).not.toMatch(/^-/)
    expect(cleanUrl('file:///C:/x')).toBeNull()
  })

  it('asks for a cover only where one can be embedded', () => {
    // WAV and WebM with --embed-thumbnail make yt-dlp fail after the whole download
    expect(downloadArgs('u', { outputDir: 'o', mode: 'audio-wav' })).not.toContain('--embed-thumbnail')
    expect(downloadArgs('u', { outputDir: 'o', mode: 'video', extra: { container: 'webm' } })).not.toContain('--embed-thumbnail')
    expect(downloadArgs('u', { outputDir: 'o', mode: 'audio-mp3' })).toContain('--embed-thumbnail')
  })

  it('MP3 is really 320 kbps, and the resolution limit is applied', () => {
    expect(after(downloadArgs('u', { outputDir: 'o', mode: 'audio-mp3' }), '--audio-quality')).toBe('320K')
    expect(after(downloadArgs('u', { outputDir: 'o', mode: 'video-720p' }), '-S')).toContain('res:720')
  })

  it('a video never has the name an audio download would reuse and delete', () => {
    const name = (mode: string) => after(downloadArgs('u', { outputDir: 'o', mode }), '-o')
    expect(name('video')).toContain('(height& [{}p]| [video])')
    expect(name('audio-mp3')).toBe('%(title).180B.%(ext)s')
  })

  it('first video only of a playlist link downloads one item', () => {
    expect(after(downloadArgs('u', { outputDir: 'o', mode: 'video', playlist: false }), '--playlist-items')).toBe('1')
    expect(downloadArgs('u', { outputDir: 'o', mode: 'video' })).not.toContain('--playlist-items')
  })
})

describe('yt-dlp output', () => {
  it('progress never goes back when the audio starts after the video', () => {
    const p = createProgressParser()
    const seen = [
      'DHP|downloading|50|100|NA|1000|5|avc1|none|NA|NA|NA|NA',
      'DHP|finished|100|100|NA|NA|NA|avc1|none|NA|NA|NA|NA',
      'DHP|downloading|1|100|NA|NA|NA|none|mp4a|NA|NA|NA|NA',
      '[Merger] Merging formats into "x"'
    ].map((l) => p.push(l)!)
    expect(seen.map((s) => s.stage)).toEqual(['video', 'video', 'audio', 'processing'])
    const pct = seen.map((s) => s.percent)
    expect([...pct].sort((a, b) => a - b)).toEqual(pct)
    expect(seen[0]).toMatchObject({ speedBps: 1000, etaSec: 5, totalBytes: 100 })
    p.push('DHF|C:\\v\\é.mp4')
    expect(p.files).toEqual(['C:\\v\\é.mp4'])
  })

  it('spreads a playlist over its items', () => {
    const p = createProgressParser()
    expect(p.push('[download] Downloading item 2 of 4')).toMatchObject({ percent: 25, currentItem: 2, totalItems: 4 })
  })

  it.each([
    ["ERROR: [youtube] x: Sign in to confirm you're not a bot. Use --cookies-from-browser", 'bot'],
    ['ERROR: [youtube] x: Sign in to confirm your age', 'age'],
    ['ERROR: [youtube] x: Private video. Sign in if you have been granted access', 'private'],
    ['ERROR: Could not copy Chrome cookie database', 'cookies-browser'],
    ['ERROR: [youtube] x: Requested format is not available', 'format'],
    ['ERROR: Unsupported URL: https://x', 'unsupported'],
    ['WARNING: whatever\nERROR: something new', 'unknown']
  ])('%s is %s', (stderr, code) => expect(classifyError(stderr).code).toBe(code))

  it('summarizes a video and a playlist', () => {
    const v = summarizeInfo({ title: 'T', formats: [{ format_id: '1', vcodec: 'avc1', width: 1080, height: 1920 }, { format_id: '2', vcodec: 'none' }] })
    expect(v).toMatchObject({ isPlaylist: false, maxHeight: 1080 }) // a vertical 1080p Short, not "1920p"
    expect(v.formats).toHaveLength(1)
    expect(summarizeInfo({ _type: 'playlist', title: 'P', entries: [null, { id: 'a' }] })).toMatchObject({ isPlaylist: true, itemCount: 1 })
  })
})

describe('keeping yt-dlp current', () => {
  const bin = (byte: number) => Buffer.alloc(2 * 1024 * 1024, byte)
  const sha = (b: Buffer) => createHash('sha256').update(b).digest('hex')
  const dirs: string[] = []
  const setup = () => { const d = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-yt-')); dirs.push(d); return d }
  afterEach(() => dirs.splice(0).forEach((d) => fs.rmSync(d, { recursive: true, force: true })))
  const server = (latest: Buffer) => vi.fn(async (u: string, dest: string) => {
    fs.writeFileSync(dest, u.endsWith('SUMS') ? `${sha(latest)}  yt-dlp.exe\n` : latest)
  })

  it('replaces an outdated copy, then waits before checking again', async () => {
    const dir = setup()
    fs.writeFileSync(path.join(dir, 'yt-dlp.exe'), bin(1))
    const net = server(bin(2))
    let now = 1e12
    const run = () => ensureYtDlp(dir, 'win32', { downloadToFile: net, now: () => now })
    const exe = await run()
    expect(sha(fs.readFileSync(exe))).toBe(sha(bin(2)))
    expect(net).toHaveBeenCalledTimes(2)
    now += 3600e3
    await run()
    expect(net).toHaveBeenCalledTimes(2)
    now += 13 * 3600e3
    await run()
    expect(net).toHaveBeenCalledTimes(3) // checksum only: it is already the latest
  })

  it('keeps the installed copy when GitHub cannot be reached, unless the user asked to update', async () => {
    const dir = setup()
    fs.writeFileSync(path.join(dir, 'yt-dlp.exe'), bin(1))
    const down = async () => { throw new Error('offline') }
    await expect(ensureYtDlp(dir, 'win32', { downloadToFile: down })).resolves.toContain('yt-dlp.exe')
    await expect(ensureYtDlp(dir, 'win32', { downloadToFile: down, force: true })).rejects.toThrow('offline')
  })

  it('two callers at once share one download', async () => {
    const net = server(bin(3))
    const dir = setup()
    await Promise.all([ensureYtDlp(dir, 'win32', { downloadToFile: net }), ensureYtDlp(dir, 'win32', { downloadToFile: net })])
    expect(net).toHaveBeenCalledTimes(2)
  })
})
