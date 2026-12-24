// Idle timer of the password vault. The minutes are kept in config.json by the main process: before, only the Settings
// screen knew them and every restart went back to 10.
export const DEFAULT_AUTO_LOCK_MINUTES = 10

/** Whole minutes from 0 (never) to 240, or null when the value is not a number. Pure. */
export function normalizeAutoLockMinutes(value) {
  if (value === null || value === undefined || value === '') return null
  const n = Number(value)
  return Number.isFinite(n) ? Math.max(0, Math.min(240, Math.trunc(n))) : null
}

/** isUnlocked(), onExpire(); load() -> saved minutes or undefined; save(minutes). */
export function createVaultAutoLock({ isUnlocked, onExpire, load, save }) {
  let minutes = DEFAULT_AUTO_LOCK_MINUTES
  let saved = false
  let touchedBySet = false
  let timer = null
  let loading = null
  let saving = Promise.resolve()

  const stop = () => { clearTimeout(timer); timer = null }
  const schedule = () => {
    stop()
    if (isUnlocked() && minutes) timer = setTimeout(onExpire, minutes * 60 * 1000)
  }
  const ready = () => (loading ||= Promise.resolve().then(load).then((v) => {
    const n = normalizeAutoLockMinutes(v)
    if (n === null || touchedBySet) return
    minutes = n
    saved = true
    if (timer) schedule()
  }).catch(() => {}))

  return {
    ready,
    stop,
    get minutes() { return minutes },
    /** False until the user's choice was stored once (older versions kept it only in the renderer). */
    get saved() { return saved },
    /** Restarts the countdown. */
    touch() { void ready(); schedule() },
    async set(value) {
      const n = normalizeAutoLockMinutes(value)
      if (n === null) return { ok: false, error: 'Invalid minutes' }
      touchedBySet = true
      minutes = n
      schedule()
      // one save at a time, in order: the last value typed is the one that stays on disk
      const task = saving.then(() => save(n))
      saving = task.catch(() => {})
      try { await task } catch (err) { return { ok: false, error: err?.message ?? String(err) } }
      saved = true
      return { ok: true }
    }
  }
}
