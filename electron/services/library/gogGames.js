// Installed GOG games from the registry (HKLM, 32-bit view), whatever drive they are on.
import fs from 'node:fs/promises'
import path from 'node:path'
import { runPowerShellJson } from '../PowerShellRunner.js'

const SCRIPT = `
$items = foreach ($k in Get-ChildItem 'HKLM:\\SOFTWARE\\WOW6432Node\\GOG.com\\Games' -ErrorAction SilentlyContinue) {
  $p = Get-ItemProperty -LiteralPath $k.PSPath -ErrorAction SilentlyContinue
  [PSCustomObject]@{ id = $k.PSChildName; name = [string]$p.gameName; path = [string]$p.path; dependsOn = [string]$p.dependsOn }
}
ConvertTo-Json -Compress -InputObject @($items)
exit 0`

/** Game exe named by GOG's own goggame-<id>.info (primary play task), or null. */
async function primaryExe(dir, id) {
  try {
    const info = JSON.parse((await fs.readFile(path.join(dir, `goggame-${id}.info`), 'utf8')).replace(/^\uFEFF/, ''))
    const task = (info.playTasks || []).find((t) => t?.isPrimary && /\.exe$/i.test(String(t.path)))
    if (!task) return null
    const exe = path.resolve(dir, task.path)
    await fs.access(exe)
    return exe
  } catch { return null }
}

/** [{ name, dir, exePath }]; DLCs are left out. findExe(dir) is the fallback when GOG names no exe. */
export async function listGogGames({ findExe, query = () => runPowerShellJson(SCRIPT, { timeoutMs: 20000, fallback: [] }) } = {}) {
  const rows = [].concat((await query())?.data || [])
  const games = []
  for (const r of rows) {
    if (!r?.path || r.dependsOn || !/^\d+$/.test(String(r.id))) continue
    const dir = path.resolve(r.path)
    const exePath = (await primaryExe(dir, r.id)) || (await findExe(dir))
    if (exePath) games.push({ name: r.name || path.basename(dir), dir, exePath })
  }
  return games
}
