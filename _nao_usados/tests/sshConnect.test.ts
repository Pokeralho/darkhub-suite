// @vitest-environment node
// Connection behaviour of DarkHub SSH against an in-process ssh2 server that answers like OpenSSH
// ("publickey,password", late answer to a wrong password): first-try connection, retry only for transient network
// failures, in-place password retry, prompt time not counted as a slow server, cancelling, drops and flow control.
import { describe, it, expect, beforeAll, afterAll } from 'vitest'
import net from 'node:net'
import crypto from 'node:crypto'
import { createRequire } from 'node:module'
// @ts-ignore - plain JS module
import { SshVaultStore } from '../electron/services/ssh/SshVaultStore.js'
// @ts-ignore - plain JS module
import { SshSessionManager, PHASE_TIMEOUT_MS } from '../electron/services/ssh/SshSessionManager.js'
// @ts-ignore - plain JS module
import { describeError, isTransient, maxAttemptsFor, statusOf } from '../electron/services/ssh/sshErrors.js'

const require = createRequire(import.meta.url)
const { Server, utils } = require('ssh2')
const KEY = crypto.randomBytes(32)
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

let server: any
let port = 0
let connections = 0
let methodsSeen: string[] = []
const sockets = new Set<any>()
const extra: net.Server[] = []

beforeAll(async () => {
  server = new Server({ hostKeys: [utils.generateKeyPairSync('ed25519').private] }, (client: any) => {
    connections += 1
    sockets.add(client)
    let user = ''
    client.on('authentication', (ctx: any) => {
      user = ctx.username
      methodsSeen.push(ctx.method)
      if (ctx.method === 'none') return ctx.reject(['publickey', 'password'])
      if (ctx.method === 'password') return void setTimeout(() => (ctx.password === 'pw' ? ctx.accept() : ctx.reject(['publickey', 'password'])), ctx.password === 'pw' ? 5 : 120)
      return ctx.reject(['publickey', 'password'])
    })
    client.on('ready', () => {
      client.on('session', (accept: any) => {
        const session = accept()
        const size = { cols: 0, rows: 0 }
        session.on('pty', (a: any, _r: any, i: any) => { size.cols = i.cols; size.rows = i.rows; a && a() })
        session.on('window-change', (a: any, _r: any, i: any) => { size.cols = i.cols; size.rows = i.rows; a && a() })
        session.on('shell', (a: any) => {
          setTimeout(() => {
            const stream = a()
            stream.write('ready\r\n')
            stream.on('data', (d: Buffer) => {
              const cmd = d.toString().trim()
              if (cmd === 'size') stream.write(`size=${size.cols}x${size.rows}\r\n`)
              else if (cmd === 'exit') { stream.exit(0); stream.end() }
              else if (cmd === 'die') client._sock.destroy()
              else if (cmd === 'flood') {
                const line = `${'x'.repeat(1022)}\r\n`
                let left = 6 * 1024
                const pump = () => { while (left > 0) { left -= 1; if (!stream.write(line)) { stream.once('drain', pump); return } } stream.write('flood-done\r\n') }
                pump()
              }
            })
          }, user === 'slowsh' ? 300 : 0)
        })
      })
    })
    client.on('error', () => {})
    client.on('close', () => sockets.delete(client))
  })
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', () => r()))
  port = server.address().port
})

afterAll(() => {
  for (const s of extra) s.close()
  for (const c of sockets) { try { c.end() } catch { /* gone */ } }
  server?.close()
})

function listen(handler: (s: net.Socket) => void) {
  return new Promise<number>((resolve) => {
    const srv = net.createServer(handler)
    extra.push(srv)
    srv.listen(0, '127.0.0.1', () => resolve((srv.address() as net.AddressInfo).port))
  })
}

function setup(hostPort = port, username = 'dh') {
  const store = new SshVaultStore({ getKey: () => KEY, persist: false })
  const logs: string[] = []
  const manager = new SshSessionManager({ store, logger: { info: (_t: string, m: string) => logs.push(m), warn: (_t: string, m: string) => logs.push(m) } })
  manager.on('hostkey', (p: any) => manager.resolveHostKey(p.requestId, true))
  const host = store.saveHost({ hostname: '127.0.0.1', port: hostPort, username })
  const events: any[] = []
  let out = ''
  const send = (ch: string, p: any) => { if (ch === 'ssh:session:data') out += p.data; else events.push(p) }
  return { store, manager, host, events, send, logs, output: () => out }
}

describe('error reasons', () => {
  it('maps what net / ssh2 throw to stable codes', () => {
    const code = (err: any, phase = 'tcp') => describeError(err, phase).code
    expect(code(Object.assign(new Error('connect ECONNREFUSED 1.2.3.4:22'), { code: 'ECONNREFUSED' }))).toBe('CONNECTION_REFUSED')
    expect(code(Object.assign(new Error('connect ETIMEDOUT'), { code: 'ETIMEDOUT' }))).toBe('CONNECT_TIMEOUT')
    expect(code(Object.assign(new Error('connect EHOSTUNREACH'), { code: 'EHOSTUNREACH' }))).toBe('HOST_UNREACHABLE')
    expect(code(Object.assign(new Error('getaddrinfo ENOTFOUND x'), { code: 'ENOTFOUND' }))).toBe('DNS_FAILED')
    expect(code(Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }), 'handshake')).toBe('CONNECTION_RESET')
    expect(code(Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }), 'session')).toBe('CONNECTION_LOST')
    expect(code(Object.assign(new Error('All configured authentication methods failed'), { level: 'client-authentication' }), 'auth')).toBe('AUTH_FAILED')
    // SSH_MSG_DISCONNECT from the server arrives with a numeric code
    expect(code(Object.assign(new Error('Too many authentication failures'), { code: 2 }), 'auth')).toBe('AUTH_TOO_MANY')
    expect(code(Object.assign(new Error('Keepalive timeout'), { level: 'client-timeout' }), 'session')).toBe('CONNECTION_LOST')
    expect(code(Object.assign(new Error('Handshake failed: no matching key exchange algorithm'), { level: 'handshake' }), 'handshake')).toBe('KEX_FAILED')
    expect(code(Object.assign(new Error('Failed to connect to agent'), { level: 'agent' }), 'auth')).toBe('AGENT_UNAVAILABLE')
    expect(code(new Error('Unable to open shell'), 'shell')).toBe('SHELL_FAILED')
    // several addresses tried: the refusal tells more than the timeout
    expect(code(Object.assign(new Error('agg'), { errors: [Object.assign(new Error('t'), { code: 'ETIMEDOUT' }), Object.assign(new Error('r'), { code: 'ECONNREFUSED' })] }))).toBe('CONNECTION_REFUSED')
  })

  it('retries only what a second try can fix', () => {
    expect(isTransient('CONNECTION_RESET', 'tcp')).toBe(true)
    expect(isTransient('CLOSED_EARLY', 'handshake')).toBe(true)
    expect(isTransient('CONNECTION_RESET', 'auth')).toBe(false)
    for (const c of ['AUTH_FAILED', 'HOSTKEY_REJECTED', 'CONNECTION_REFUSED', 'DNS_FAILED', 'KEX_FAILED', 'CONNECT_TIMEOUT']) expect(isTransient(c, 'tcp')).toBe(false)
    expect(maxAttemptsFor('HANDSHAKE_TIMEOUT')).toBe(2)
    expect(statusOf('AUTH_TOO_MANY')).toBe('auth_failed')
    expect(statusOf('HOSTKEY_MISMATCH')).toBe('hostkey_rejected')
    expect(statusOf('CONNECTION_REFUSED')).toBe('error')
  })
})

describe('connecting', () => {
  it('connects on the first try and reports each phase', async () => {
    const { manager, host, events, send, output } = setup()
    methodsSeen = []
    const before = connections
    const r = await manager.openSession({ sessionId: 'c1', hostId: host.id, password: 'pw' }, send)
    expect(r).toMatchObject({ ok: true })
    expect(connections - before).toBe(1)
    expect(events.filter((e) => e.status === 'connecting').map((e) => e.phase)).toEqual(['tcp', 'handshake', 'auth', 'shell'])
    expect(events.at(-1)).toMatchObject({ status: 'connected', attempts: 1 })
    // only what the server offers is tried: no keyboard-interactive against "publickey,password"
    expect(methodsSeen).toEqual(['none', 'password'])
    await sleep(60)
    expect(output()).toContain('ready')
    manager.disposeAll()
  })

  it('retries a connection reset before the handshake, with backoff, and says so', async () => {
    let seen = 0
    const flaky = await listen((s) => {
      seen += 1
      if (seen <= 2) { s.resetAndDestroy(); return }
      const up = net.connect(port, '127.0.0.1')
      s.pipe(up).pipe(s)
      const end = () => { s.destroy(); up.destroy() }
      s.on('error', end); up.on('error', end)
    })
    const { manager, host, events, send, logs } = setup(flaky)
    const r = await manager.openSession({ sessionId: 'c2', hostId: host.id, password: 'pw' }, send)
    expect(r).toMatchObject({ ok: true })
    expect(seen).toBe(3)
    expect(events.filter((e) => e.phase === 'retry').map((e) => [e.attempt, e.maxAttempts])).toEqual([[2, 3], [3, 3]])
    expect(events.at(-1)).toMatchObject({ status: 'connected', attempts: 3 })
    expect(logs.some((l) => /transient failure/.test(l))).toBe(true)
    manager.disposeAll()
  }, 15000)

  it('never retries a refused login: one connection, AUTH_FAILED', async () => {
    const { manager, host, events, send } = setup()
    const before = connections
    const r = await manager.openSession({ sessionId: 'c3', hostId: host.id, password: 'nope' }, send)
    expect(r).toMatchObject({ ok: false, code: 'AUTH_FAILED', phase: 'auth' })
    expect(connections - before).toBe(1)
    expect(events.at(-1)).toMatchObject({ status: 'auth_failed', code: 'AUTH_FAILED' })
    expect(events.some((e) => e.phase === 'retry')).toBe(false)
  })

  it('asks for the password again in place after a wrong one, on the same connection', async () => {
    const { manager, host, send } = setup()
    const asked: any[] = []
    manager.on('auth', (p: any) => { asked.push(p); manager.resolveAuthPrompt(p.requestId, [asked.length === 1 ? 'still-wrong' : 'pw']) })
    const before = connections
    const r = await manager.openSession({ sessionId: 'c4', hostId: host.id, password: 'nope' }, send)
    expect(r).toMatchObject({ ok: true })
    expect(connections - before).toBe(1)
    expect(asked.map((p) => [p.kind, p.retry, p.username])).toEqual([['password', true, 'dh'], ['password', true, 'dh']])
    manager.disposeAll()
  })

  it('asks for a password the host does not have, and cancelling ends as AUTH_CANCELLED', async () => {
    const a = setup()
    a.manager.on('auth', (p: any) => { expect(p).toMatchObject({ kind: 'password', retry: false }); a.manager.resolveAuthPrompt(p.requestId, ['pw']) })
    expect(await a.manager.openSession({ sessionId: 'c5', hostId: a.host.id }, a.send)).toMatchObject({ ok: true })
    a.manager.disposeAll()

    const b = setup()
    b.manager.on('auth', (p: any) => b.manager.resolveAuthPrompt(p.requestId, null))
    expect(await b.manager.openSession({ sessionId: 'c6', hostId: b.host.id }, b.send)).toMatchObject({ ok: false, code: 'AUTH_CANCELLED' })
  })

  it('time spent reading the fingerprint or typing a password is not a slow server', async () => {
    const saved = { ...PHASE_TIMEOUT_MS }
    Object.assign(PHASE_TIMEOUT_MS, { handshake: 250, auth: 250 })
    try {
      const store = new SshVaultStore({ getKey: () => KEY, persist: false })
      const manager = new SshSessionManager({ store })
      manager.on('hostkey', (p: any) => setTimeout(() => manager.resolveHostKey(p.requestId, true), 600))
      manager.on('auth', (p: any) => setTimeout(() => manager.resolveAuthPrompt(p.requestId, ['pw']), 600))
      const host = store.saveHost({ hostname: '127.0.0.1', port, username: 'dh' })
      const r = await manager.openSession({ sessionId: 'c7', hostId: host.id }, () => {})
      expect(r).toMatchObject({ ok: true })
      manager.disposeAll()
    } finally { Object.assign(PHASE_TIMEOUT_MS, saved) }
  })

  it('a server that accepts TCP and stays silent fails as HANDSHAKE_TIMEOUT after one retry', async () => {
    const saved = { ...PHASE_TIMEOUT_MS }
    Object.assign(PHASE_TIMEOUT_MS, { handshake: 200 })
    let seen = 0
    const stall = await listen((s) => { seen += 1; s.on('error', () => {}) })
    try {
      const { manager, host, send, events } = setup(stall)
      const r = await manager.openSession({ sessionId: 'c8', hostId: host.id, password: 'pw' }, send)
      expect(r).toMatchObject({ ok: false, code: 'HANDSHAKE_TIMEOUT', phase: 'handshake' })
      expect(seen).toBe(2)
      expect(events.at(-1)).toMatchObject({ status: 'error', code: 'HANDSHAKE_TIMEOUT' })
    } finally { Object.assign(PHASE_TIMEOUT_MS, saved) }
  })

  it('a closed port says CONNECTION_REFUSED at once, without retrying', async () => {
    const closed = await listen(() => {})
    extra.pop()!.close()
    await sleep(30)
    const { manager, host, send } = setup(closed)
    const t0 = Date.now()
    const r = await manager.openSession({ sessionId: 'c9', hostId: host.id, password: 'pw' }, send)
    expect(r).toMatchObject({ ok: false, code: 'CONNECTION_REFUSED', phase: 'tcp', port: closed })
    expect(Date.now() - t0).toBeLessThan(3000)
  })

  it('closing the pane while it connects stops the attempt and frees the socket', async () => {
    let open = 0
    const stall = await listen((s) => { open += 1; s.on('close', () => { open -= 1 }); s.on('error', () => {}) })
    const { manager, host, send, store } = setup(stall)
    const pending = manager.openSession({ sessionId: 'c10', hostId: host.id, password: 'pw' }, send)
    await sleep(150)
    expect(open).toBe(1)
    expect(manager.disconnect('c10')).toBe(true)
    expect(await pending).toMatchObject({ ok: false, code: 'CANCELLED' })
    await sleep(100)
    expect(open).toBe(0)
    expect(manager.listSessions()).toEqual([])
    // logged as closed by the user, not as an error
    expect(store.getState().sessionLogs[0]).toMatchObject({ status: 'closed' })
  })
})

describe('live sessions', () => {
  it('a resize made while connecting reaches the shell', async () => {
    const { manager, host, send, output } = setup(port, 'slowsh')
    const pending = manager.openSession({ sessionId: 's1', hostId: host.id, cols: 80, rows: 24, password: 'pw' }, send)
    await sleep(150)
    expect(manager.resize('s1', 132, 43)).toBe(true)
    expect(await pending).toMatchObject({ ok: true })
    manager.write(['s1'], 'size\r')
    await sleep(120)
    expect(output()).toContain('size=132x43')
    expect(manager.resize('s1', 100, 30)).toBe(true)
    manager.write(['s1'], 'size\r')
    await sleep(120)
    expect(output()).toContain('size=100x30')
    manager.disposeAll()
  })

  it('tells a dropped connection (CONNECTION_LOST) from a shell that exited (closed)', async () => {
    const a = setup()
    await a.manager.openSession({ sessionId: 's2', hostId: a.host.id, password: 'pw' }, a.send)
    a.manager.write(['s2'], 'die\r')
    await sleep(200)
    expect(a.events.at(-1)).toMatchObject({ status: 'error', code: 'CONNECTION_LOST', wasConnected: true })
    expect(a.store.getState().sessionLogs[0]).toMatchObject({ status: 'error', errorCode: 'CONNECTION_LOST' })

    const b = setup()
    await b.manager.openSession({ sessionId: 's3', hostId: b.host.id, password: 'pw' }, b.send)
    b.manager.write(['s3'], 'exit\r')
    await sleep(200)
    expect(b.events.at(-1)).toMatchObject({ status: 'closed', exitCode: 0 })
    expect(b.store.getState().sessionLogs[0]).toMatchObject({ status: 'closed' })
  })

  it('pauses the remote stream until the terminal acknowledges what it drew', async () => {
    const { manager, host } = setup()
    let received = 0
    let done = false
    const send = (ch: string, p: any) => { if (ch === 'ssh:session:data') { received += p.data.length; if (p.data.includes('flood-done')) done = true } }
    await manager.openSession({ sessionId: 's4', hostId: host.id, password: 'pw' }, send)
    manager.write(['s4'], 'flood\r') // ~6 MB
    await sleep(900)
    // nothing acknowledged: the stream stopped a little past the high-water mark instead of sending everything
    expect(done).toBe(false)
    expect(received).toBeGreaterThan(1024 * 1024)
    expect(received).toBeLessThan(3 * 1024 * 1024)
    // a terminal that keeps up: acknowledge as it arrives
    let acked = 0
    for (let i = 0; i < 200 && !done; i += 1) { manager.ack('s4', received - acked); acked = received; await sleep(15) }
    expect(done).toBe(true)
    expect(received).toBeGreaterThan(6 * 1024 * 1024)
    manager.disposeAll()
  }, 15000)

  it('sessions do not interfere: one dropping leaves the other working', async () => {
    const { manager, host, send, output, events } = setup()
    await Promise.all([
      manager.openSession({ sessionId: 'm1', hostId: host.id, password: 'pw' }, send),
      manager.openSession({ sessionId: 'm2', hostId: host.id, password: 'pw' }, send)
    ])
    manager.write(['m1'], 'die\r')
    await sleep(200)
    expect(events.find((e) => e.sessionId === 'm1' && e.code === 'CONNECTION_LOST')).toBeTruthy()
    expect(manager.listSessions().map((s: any) => s.sessionId)).toEqual(['m2'])
    manager.write(['m2'], 'size\r')
    await sleep(120)
    expect(output()).toContain('size=80x24')
    manager.disposeAll()
  })
})
