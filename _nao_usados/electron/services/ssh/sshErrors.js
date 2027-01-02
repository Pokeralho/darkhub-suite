// Turns whatever ssh2 / net / dns throws into a stable code the UI can explain in the user's language.
// The raw English message always travels along (error), the code picks the translated sentence.

export class SshConnectError extends Error {
  constructor(code, message, extra = {}) {
    super(message || code)
    this.code = code
    Object.assign(this, extra)
  }
}

/** Phases of one connection attempt, in order. */
export const PHASES = ['tcp', 'handshake', 'auth', 'shell']

const NET_CODES = {
  ECONNREFUSED: 'CONNECTION_REFUSED',
  ETIMEDOUT: 'CONNECT_TIMEOUT',
  EHOSTUNREACH: 'HOST_UNREACHABLE',
  ENETUNREACH: 'HOST_UNREACHABLE',
  EHOSTDOWN: 'HOST_UNREACHABLE',
  ENETDOWN: 'HOST_UNREACHABLE',
  EADDRNOTAVAIL: 'HOST_UNREACHABLE',
  ECONNRESET: 'CONNECTION_RESET',
  ECONNABORTED: 'CONNECTION_RESET',
  EPIPE: 'CONNECTION_RESET',
  ENOTFOUND: 'DNS_FAILED',
  EAI_NONAME: 'DNS_FAILED',
  EAI_AGAIN: 'DNS_TEMPORARY',
  EAI_FAIL: 'DNS_TEMPORARY'
}

/**
 * Codes worth an automatic retry: the network hiccuped before anything about the login was decided.
 * Never a wrong password, a rejected host key, a closed port or a name that does not exist.
 */
const TRANSIENT = new Set(['CONNECTION_RESET', 'CLOSED_EARLY', 'CONNECT_TIMEOUT', 'HANDSHAKE_TIMEOUT', 'HOST_UNREACHABLE', 'DNS_TEMPORARY'])
/** Timeouts already cost the user a long wait: one more try, not two. */
const SLOW = new Set(['CONNECT_TIMEOUT', 'HANDSHAKE_TIMEOUT'])
export const MAX_ATTEMPTS = 3
export const RETRY_DELAYS_MS = [500, 1500]

export const isTransient = (code, phase) => TRANSIENT.has(code) && (phase === 'tcp' || phase === 'handshake')
export const maxAttemptsFor = (code) => (SLOW.has(code) ? 2 : MAX_ATTEMPTS)

const AUTH_CODES = new Set(['AUTH_FAILED', 'AUTH_TOO_MANY', 'AUTH_CANCELLED', 'AUTH_CLOSED', 'AUTH_TIMEOUT', 'AGENT_UNAVAILABLE', 'KEY_INVALID'])

/** session_logs / pane status for a code. */
export function statusOf(code) {
  if (code === 'HOSTKEY_REJECTED' || code === 'HOSTKEY_MISMATCH') return 'hostkey_rejected'
  if (AUTH_CODES.has(code)) return 'auth_failed'
  return 'error'
}

const text = (err) => String(err?.message ?? err ?? 'error').slice(0, 300)

/** One error out of an AggregateError (connect tried several addresses): the most telling one. */
function pick(err) {
  const list = Array.isArray(err?.errors) ? err.errors : null
  if (!list?.length) return err
  return list.find((e) => e?.code === 'ECONNREFUSED') ?? list.find((e) => e?.code && e.code !== 'ETIMEDOUT') ?? list[0]
}

/**
 * @param err   what was thrown / emitted
 * @param phase 'tcp' | 'handshake' | 'auth' | 'shell' | 'session' (where the attempt was)
 * @returns {{ code: string, message: string, status: string, transient: boolean }}
 */
export function describeError(err, phase = 'tcp') {
  const e = pick(err)
  const message = text(e)
  let code = 'ERROR'
  if (e instanceof SshConnectError) code = e.code
  else if (e?.level === 'agent' || /agent/i.test(message) && /connect|socket|pipe/i.test(message)) code = 'AGENT_UNAVAILABLE'
  else if (typeof e?.code === 'number') {
    // SSH_MSG_DISCONNECT sent by the server, with its own sentence
    code = /too many authentication failures/i.test(message) ? 'AUTH_TOO_MANY' : phase === 'auth' ? 'AUTH_CLOSED' : 'SERVER_DISCONNECT'
  } else if (e?.level === 'client-authentication' || /all configured authentication methods failed/i.test(message)) code = 'AUTH_FAILED'
  else if (/cannot parse privatekey|encrypted private.*key|bad passphrase|unsupported key format/i.test(message)) code = 'KEY_INVALID'
  else if (e?.level === 'client-timeout') code = /keepalive/i.test(message) ? 'CONNECTION_LOST' : 'HANDSHAKE_TIMEOUT'
  else if (e?.level === 'client-dns') code = 'DNS_FAILED'
  else if (typeof e?.code === 'string' && NET_CODES[e.code]) code = NET_CODES[e.code]
  else if (e?.level === 'handshake' || /no matching|handshake failed/i.test(message)) code = 'KEX_FAILED'
  else if (/connection lost before handshake/i.test(message)) code = 'CLOSED_EARLY'
  else if (/identification string|expected newline|header line too long|greeting/i.test(message)) code = 'NOT_SSH'
  else if (/no response from server|not connected|channel is not open/i.test(message)) code = 'CONNECTION_LOST'
  else if (/unable to (open|start) shell|pseudo-terminal|channel open failure|open failed/i.test(message)) code = 'SHELL_FAILED'
  else if (typeof e?.code === 'string' && /^[A-Z][A-Z0-9_]{2,40}$/.test(e.code)) code = e.code

  // "closed" means different things depending on how far the attempt got
  if (code === 'CLOSED') code = phase === 'auth' ? 'AUTH_CLOSED' : phase === 'shell' || phase === 'session' ? 'CONNECTION_LOST' : 'CLOSED_EARLY'
  if (code === 'CONNECTION_RESET' && (phase === 'shell' || phase === 'session')) code = 'CONNECTION_LOST'
  return { code, message, status: statusOf(code), transient: isTransient(code, phase) }
}

/** Back-compat: the session_logs status for an error. */
export function classifyError(err, phase) {
  return describeError(err, phase).status
}
