// The two "Diagnostics" actions that need more than one plain command.
import os from 'node:os'

const utf8 = (command, args) => ['/c', 'chcp', '65001', '>', 'nul', '&&', command, ...args]
const HOPS = 15
const HOP_WAIT_MS = 700
// DHCP clients retransmit after about 4, 8, 16 and 32 s (RFC 2131, 4.1): a 20 s limit gave up in the middle
const RENEW_TIMEOUT_MS = 100000

/** Traceroute as console text. A silent hop costs 3 x 700 ms, and what was printed is kept if the limit is reached. */
export async function tracertText(run, host) {
  let seen = ''
  try {
    const r = await run('cmd.exe', utf8('tracert', ['-d', '-h', String(HOPS), '-w', String(HOP_WAIT_MS), host]), {
      timeoutMs: HOPS * 3 * (HOP_WAIT_MS + 200) + 15000,
      onStdout: (t) => { seen += t }
    })
    return { ok: r.code === 0, output: r.stdout + r.stderr }
  } catch (err) {
    const why = err?.message ?? String(err)
    return { ok: false, output: seen.trim() ? `${seen}\n${why}` : why }
  }
}

/** Names of the adapters that have a usable IPv4 address (not loopback, not 169.254.x.x). Pure. */
export function adaptersWithIp(ifaces) {
  return Object.entries(ifaces || {})
    .filter(([, addrs]) => (addrs || []).some((a) => a.family === 'IPv4' && !a.internal && !a.address.startsWith('169.254.')))
    .map(([name]) => name)
}

/**
 * ipconfig /release + /renew. Success means every adapter that had an address has one again: ipconfig also reports an
 * error for adapters that are simply unplugged. `lost` lists the adapters left without an address.
 */
export async function renewIp(run, { interfaces = () => os.networkInterfaces() } = {}) {
  const ipconfig = async (arg, timeoutMs) => {
    try {
      const r = await run('cmd.exe', utf8('ipconfig', [arg]), { timeoutMs, trim: true })
      return { ok: r.code === 0, output: [r.stdout, r.code === 0 ? '' : r.stderr].filter(Boolean).join('\n') }
    } catch (err) {
      return { ok: false, output: err?.message ?? String(err) }
    }
  }
  const before = adaptersWithIp(interfaces())
  const missing = () => { const now = adaptersWithIp(interfaces()); return before.filter((n) => !now.includes(n)) }

  const parts = ['[Release]', (await ipconfig('/release', 30000)).output]
  let renew = await ipconfig('/renew', RENEW_TIMEOUT_MS)
  parts.push('[Renew]', renew.output)
  if (missing().length || (!before.length && !renew.ok)) {
    renew = await ipconfig('/renew', RENEW_TIMEOUT_MS)
    parts.push('[Renew 2]', renew.output)
  }
  const lost = missing()
  return { ok: before.length ? lost.length === 0 : renew.ok, lost, output: parts.join('\n') }
}
