// GPU stress test configuration: the renderer page sends free-form input, only these values reach the test process.
export const TESTS = ['fur', 'knot', 'vram']
export const PRESETS = {
  '720p': [1280, 720],
  '1080p': [1920, 1080],
  '1440p': [2560, 1440],
  '2160p': [3840, 2160]
}
export const BENCHMARK_SECONDS = 60
export const VRAM_GB = [1, 2, 4, 6, 8, 12, 16, 20, 24]
export const TEMP_LIMITS = [75, 80, 85, 90, 95]

const pick = (v, allowed, fallback) => (allowed.includes(v) ? v : fallback)

export function normalizeConfig(input = {}) {
  const test = pick(input.test, TESTS, 'fur')
  const preset = pick(input.preset, Object.keys(PRESETS), '1080p')
  const [width, height] = PRESETS[preset]
  const benchmark = test !== 'vram' && input.benchmark === true
  // 0 = until stopped; capped at 4 h. Benchmarks always run for the fixed time so scores compare.
  const duration = Math.max(0, Math.min(14400, Math.round(Number(input.durationS) || 0)))
  return {
    test,
    preset,
    width,
    height,
    benchmark,
    durationS: benchmark ? BENCHMARK_SECONDS : duration,
    fullscreen: input.fullscreen === true,
    artifacts: test !== 'vram' && input.artifacts === true,
    vramGb: pick(Number(input.vramGb), VRAM_GB, 2),
    tempLimitC: pick(Number(input.tempLimitC), TEMP_LIMITS, 90),
    logCsv: input.logCsv !== false
  }
}
