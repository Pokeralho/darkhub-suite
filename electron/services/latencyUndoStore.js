// Ultra Low Latency undo record on disk. The guardian keeps what it changed (power plan, mouse, DNS, Nagle, QoS,
// FSO/GPU flags, TCP stack) in RAM; if the app quits, crashes or updates while Ultra mode is on, nothing would ever
// revert it. The record is written when the tweaks are applied, cleared when they are reverted, and replayed on the
// next start when it is still there.
//
// The file lives in userData, which unelevated processes of the same user can write, while DarkHub runs elevated:
// every value read back is validated to the exact shape the guardian itself produces (GUIDs, the Tcpip interface
// key, DarkHub's QoS policy names, IP addresses) so a tampered file cannot steer an elevated write elsewhere.
import fs from 'node:fs/promises'

export const UNDO_VERSION = 1

const GUID_RE = /[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}/
const NAGLE_KEY_RE = /^HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\\{[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}$/
const QOS_NAME_RE = /^DarkHub-ULLM-[0-9a-f]{10}$/
const IP_RE = /^(?:\d{1,3}(?:\.\d{1,3}){3}|[0-9A-Fa-f:]{2,39}(?:%\d{1,3})?)$/
const RSC_VALUES = new Set(['enabled', 'disabled'])

const TS_VALUES = new Set(['enabled', 'disabled', 'allowed'])
const ECN_VALUES = new Set(['enabled', 'disabled'])

const isObj = (v) => v != null && typeof v === 'object' && !Array.isArray(v)

/**
 * Global TCP values read before Ultra changed them (netsh int tcp show global): only the words / range netsh accepts,
 * since they end up on an elevated netsh command line. Null when nothing usable.
 */
export function normalizeTcpPrev(p) {
  if (!isObj(p)) return null
  const out = {}
  const ts = String(p.timestamps ?? '').toLowerCase()
  if (TS_VALUES.has(ts)) out.timestamps = ts
  const ecn = String(p.ecn ?? '').toLowerCase()
  if (ECN_VALUES.has(ecn)) out.ecn = ecn
  const syn = Number(p.maxSyn)
  if (Number.isInteger(syn) && syn >= 2 && syn <= 8) out.maxSyn = syn
  for (const k of ['rss', 'fastopen']) {
    const v = String(p[k] ?? '').toLowerCase()
    if (RSC_VALUES.has(v)) out[k] = v
  }
  return Object.keys(out).length ? out : null
}

/**
 * Reads `netsh int tcp show global`, the same source `netsh int tcp set global` writes. Get-NetTCPSetting is not
 * usable for this: it reports the template ("Allowed") even when the global value is "disabled". Labels are
 * localized, so rows are found by position around the "RFC 1323" one, which every language keeps; the two numeric
 * neighbours (initial RTO, SYN retries) confirm the layout. Null when the output is not the expected table.
 */
export function parseNetshTcpGlobal(stdout) {
  const rows = String(stdout ?? '').split(/\r?\n/)
    .map((l) => /^(.*\S)\s*:\s*(\S+)\s*$/.exec(l))
    .filter(Boolean)
    .map((m) => ({ label: m[1], value: m[2].toLowerCase() }))
  const ts = rows.findIndex((r) => /1323/.test(r.label))
  if (ts < 4 || !/^\d+$/.test(rows[ts + 1]?.value ?? '') || !/^\d+$/.test(rows[ts + 4]?.value ?? '')) return null
  return {
    rss: rows[ts - 4].value,
    ecn: rows[ts - 1].value,
    timestamps: rows[ts].value,
    rsc: rows[ts + 2].value,
    maxSyn: Number(rows[ts + 4].value),
    fastopen: rows[ts + 5]?.value ?? null
  }
}
const applied = (v) => isObj(v) && !v.error
const shortStr = (v, max = 512) => (typeof v === 'string' && v.length <= max ? v : null)
const regValue = (v) => (v === undefined || v === null || v === '' ? null : (typeof v === 'string' || typeof v === 'number') && String(v).length <= 64 ? v : undefined)
const dword = (v) => (v === undefined || v === null || v === '' ? null : Number.isInteger(Number(v)) && Number(v) >= 0 && Number(v) <= 0xffffffff ? Number(v) : undefined)

/**
 * Keeps only the tweaks that outlive DarkHub and can be reverted, in a validated, JSON-safe shape. Timer
 * resolution and process priority die with their processes; killed background apps cannot be "un-killed".
 * Returns null when there is nothing to revert.
 */
export function persistableUndo(undo, { exePath = '' } = {}) {
  const u = isObj(undo) ? undo : {}
  const out = {}
  // the exe a per-game value belongs to: a revert that failed is kept while Ultra moves on to another game
  const withExe = (o, src) => (shortStr(src.exePath, 1024) ? { ...o, exePath: src.exePath } : o)
  if (applied(u.powerPlan)) {
    const m = String(u.powerPlan.prev ?? '').match(GUID_RE)
    if (m) out.powerPlan = { prev: m[0] }
  }
  if (applied(u.fullscreen) && 'prev' in u.fullscreen) {
    const prev = u.fullscreen.prev == null ? '' : shortStr(String(u.fullscreen.prev))
    if (prev != null) out.fullscreen = withExe({ prev }, u.fullscreen)
  }
  if (applied(u.mouseAccel) && isObj(u.mouseAccel.prev)) {
    const p = u.mouseAccel.prev
    const prev = {}
    let valid = true
    for (const k of ['MouseSpeed', 'MouseThreshold1', 'MouseThreshold2']) {
      const v = regValue(p[k])
      if (v === undefined) valid = false
      else if (v !== null) prev[k] = String(v)
    }
    if (valid) out.mouseAccel = { prev }
  }
  if (applied(u.gpuPref) && 'prev' in u.gpuPref) {
    const prev = u.gpuPref.prev == null ? '' : shortStr(String(u.gpuPref.prev))
    if (prev != null) out.gpuPref = withExe({ prev }, u.gpuPref)
  }
  if (applied(u.qos) && QOS_NAME_RE.test(String(u.qos.policyName ?? ''))) out.qos = { policyName: u.qos.policyName }
  if (applied(u.nagle) && NAGLE_KEY_RE.test(String(u.nagle.key ?? ''))) {
    const n = { key: u.nagle.key }
    let valid = true
    for (const k of ['TcpAckFrequency', 'TCPNoDelay', 'TcpDelAckTicks']) {
      const v = dword(u.nagle[k])
      if (v === undefined) valid = false
      else n[k] = v
    }
    if (valid) out.nagle = n
  }
  if (applied(u.dns)) {
    const adapter = shortStr(u.dns.adapter, 256)
    const prev = Array.isArray(u.dns.prev) ? u.dns.prev.map(String) : []
    if (adapter && prev.length <= 8 && prev.every((ip) => IP_RE.test(ip))) out.dns = { adapter, prev }
  }
  if (applied(u.tcpStack) && u.tcpStack.optimized === true) {
    const rscPrev = RSC_VALUES.has(String(u.tcpStack.rscPrev ?? '').toLowerCase()) ? String(u.tcpStack.rscPrev).toLowerCase() : null
    const prev = normalizeTcpPrev(u.tcpStack.prev)
    out.tcpStack = prev ? { optimized: true, rscPrev, prev } : { optimized: true, rscPrev }
  }
  if (!Object.keys(out).length) return null
  return { version: UNDO_VERSION, savedAt: Date.now(), exePath: shortStr(String(exePath ?? ''), 1024) ?? '', undo: out }
}

/** Parses a record read from disk; anything that is not exactly what persistableUndo writes is dropped. */
export function parseUndoRecord(text) {
  let raw
  try { raw = JSON.parse(String(text ?? '')) } catch { return null }
  if (!isObj(raw) || raw.version !== UNDO_VERSION || !isObj(raw.undo)) return null
  return persistableUndo(raw.undo, { exePath: typeof raw.exePath === 'string' ? raw.exePath : '' })
}

/** Writes the record atomically (temp + rename); a null record removes the file. */
export async function writeUndoRecord(file, record) {
  if (!record) return clearUndoRecord(file)
  const tmp = `${file}.${process.pid}.tmp`
  await fs.writeFile(tmp, JSON.stringify(record, null, 2), 'utf8')
  await fs.rename(tmp, file)
}

export async function readUndoRecord(file) {
  try { return parseUndoRecord(await fs.readFile(file, 'utf8')) } catch { return null }
}

export async function clearUndoRecord(file) {
  try { await fs.unlink(file) } catch { /* not there */ }
}
