/**
 * A sensor helper can stay alive and stop reporting (driver reset, a counter that blocks): the screen kept the last
 * numbers or went blank until DarkHub was reopened. This kills a child that printed nothing for `ms`; its owner's
 * 'close' handler starts it again. Call the returned function on every line received.
 */
export function silenceWatchdog(child, ms, onSilent) {
  const every = Math.max(1000, Math.round(ms / 4))
  let last = Date.now()
  let lastCheck = Date.now()
  const timer = setInterval(() => {
    const now = Date.now()
    // the PC slept (this timer did not run either): give the helper a full period again
    if (now - lastCheck > every * 2) last = now
    lastCheck = now
    if (now - last < ms) return
    clearInterval(timer)
    onSilent?.(now - last)
    try { child.kill() } catch { /* already gone */ }
  }, every)
  timer.unref?.()
  child.on('close', () => clearInterval(timer))
  child.on('error', () => clearInterval(timer))
  return () => { last = Date.now() }
}
