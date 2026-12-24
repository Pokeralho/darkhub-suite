// @vitest-environment node
import { describe, it, expect } from 'vitest'
// @ts-ignore - plain JS module
import { buildExtraArgs, parseTime } from '../electron/services/ytdlpOptions.js'

describe('ytdlpOptions', () => {
  it('parses times', () => {
    expect(parseTime('1:30')).toBe(90)
    expect(parseTime('01:02:03')).toBe(3723)
    expect(parseTime('45')).toBe(45)
    expect(parseTime('abc')).toBeNull()
    expect(parseTime('')).toBeNull()
  })

  it('builds the expected arguments', () => {
    const { args, container } = buildExtraArgs({
      container: 'mkv', codec: 'h264', subtitles: true, autoSubs: true, subLangs: 'pt.*, en.*, bad;rm',
      chapters: 'embed', sponsorBlock: ['sponsor', 'evil'], trimStart: '1:00', trimEnd: '2:00', playlistItems: '1-5, 9', rateLimit: '5m'
    })
    expect(container).toBe('mkv')
    expect(args).toEqual([
      '-S', 'vcodec:h264,res,acodec:m4a',
      '--write-subs', '--sub-langs', 'pt.*,en.*', '--embed-subs', '--write-auto-subs', '--convert-subs', 'srt',
      '--embed-chapters',
      '--sponsorblock-remove', 'sponsor',
      '--download-sections', '*60-120', '--force-keyframes-at-cuts',
      '--playlist-items', '1-5,9',
      '-r', '5M'
    ])
  })

  it('picks what each container can hold, up to the chosen resolution', () => {
    const sort = (o: object) => { const { args } = buildExtraArgs(o); return args[args.indexOf('-S') + 1] }
    expect(sort({ maxRes: 1080 })).toBe('res:1080,acodec:m4a') // Opus inside MP4 is silent on many players
    expect(sort({ container: 'mkv', maxRes: 2160 })).toBe('res:2160')
    expect(sort({ container: 'webm', codec: 'h264', maxRes: 720 })).toBe('ext:webm:webm,res:720')
    expect(sort({ codec: 'h264' })).toBe('vcodec:h264,res,acodec:m4a')
  })

  it('skips video-only options for audio and rejects bad input', () => {
    expect(buildExtraArgs({ codec: 'h264', subtitles: true }, true).args).toEqual([])
    expect(buildExtraArgs({ trimStart: '30' }, true).args).toEqual(['--download-sections', '*30-inf', '--force-keyframes-at-cuts'])
    expect(() => buildExtraArgs({ trimStart: '2:00', trimEnd: '1:00' })).toThrow()
    expect(() => buildExtraArgs({ trimStart: '1m30' })).toThrow() // used to download the whole video in silence
    expect(() => buildExtraArgs({ playlistItems: '1;calc' })).toThrow()
    expect(() => buildExtraArgs({ rateLimit: '5 MB' })).toThrow()
  })
})
