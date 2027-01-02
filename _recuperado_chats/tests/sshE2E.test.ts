// @vitest-environment node
// End-to-end: the real SshSessionManager / SftpService / PortForwardService against an in-process ssh2 server
// (shell echo, SFTP backed by a temp folder, direct-tcpip forwarding). No network beyond 127.0.0.1.
import { describe, it, expect, beforeAll, afterAll } from 'vitest'
import fs from 'node:fs'
import os from 'node:os'
import net from 'node:net'
import path from 'node:path'
import crypto from 'node:crypto'
import { createRequire } from 'node:module'
// @ts-ignore - plain JS module
import { SshVaultStore } from '../electron/services/ssh/SshVaultStore.js'
// @ts-ignore - plain JS module
import { SshSessionManager } from '../electron/services/ssh/SshSessionManager.js'
// @ts-ignore - plain JS module
import { SftpService } from '../electron/services/ssh/SftpService.js'
// @ts-ignore - plain JS module
import { PortForwardService } from '../electron/services/ssh/PortForwardService.js'

const require = createRequire(import.meta.url)
const { Server, utils } = require('ssh2')
const { STATUS_CODE, OPEN_MODE } = utils.sftp

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-sshe2e-'))
const remoteDir = path.join(root, 'remote')
const localDir = path.join(root, 'local')
fs.mkdirSync(remoteDir); fs.mkdirSync(localDir)
const toFs = (p: string) => path.join(remoteDir, path.posix.normalize('/' + p))

let server: any
let port = 0
let echoServer: net.Server
let echoPort = 0

function attrsOf(st: fs.Stats) {
  return { mode: st.mode, uid: 0, gid: 0, size: st.size, atime: Math.floor(st.atimeMs / 1000), mtime: Math.floor(st.mtimeMs / 1000) }
}

function sftpHandlers(sftp: any) {
  const handles = new Map<number, { fd?: number; dir?: string; done?: boolean }>()
  let next = 1
  const h = (id: number) => { const b = Buffer.alloc(4); b.writeUInt32BE(id); return b }
  const hid = (b: Buffer) => b.readUInt32BE(0)
  const wrap = (reqid: number, fn: () => void) => { try { fn() } catch (e: any) { sftp.status(reqid, e?.code === 'ENOENT' ? STATUS_CODE.NO_SUCH_FILE : STATUS_CODE.FAILURE) } }
  sftp.on('REALPATH', (reqid: number, p: string) => sftp.name(reqid, [{ filename: path.posix.normalize(p === '.' ? '/' : '/' + p), longname: '', attrs: {} }]))
  sftp.on('STAT', (reqid: number, p: string) => wrap(reqid, () => sftp.attrs(reqid, attrsOf(fs.statSync(toFs(p))))))
  sftp.on('LSTAT', (reqid: number, p: string) => wrap(reqid, () => sftp.attrs(reqid, attrsOf(fs.lstatSync(toFs(p))))))
  sftp.on('OPENDIR', (reqid: number, p: string) => wrap(reqid, () => { fs.readdirSync(toFs(p)); const id = next++; handles.set(id, { dir: toFs(p) }); sftp.handle(reqid, h(id)) }))
  sftp.on('READDIR', (reqid: number, hb: Buffer) => {
    const st = handles.get(hid(hb))!
    if (st.done) return sftp.status(reqid, STATUS_CODE.EOF)
    st.done = true
    sftp.name(reqid, fs.readdirSync(st.dir!).map((n) => ({ filename: n, longname: n, attrs: attrsOf(fs.statSync(path.join(st.dir!, n))) })))
  })
  sftp.on('OPEN', (reqid: number, p: string, flags: number) => wrap(reqid, () => {
    const mode = flags & OPEN_MODE.WRITE ? (flags & OPEN_MODE.APPEND ? 'a' : 'w') : 'r'
    const id = next++; handles.set(id, { fd: fs.openSync(toFs(p), mode) }); sftp.handle(reqid, h(id))
  }))
  sftp.on('READ', (reqid: number, hb: Buffer, offset: number, len: number) => {
    const buf = Buffer.alloc(len)
    const n = fs.readSync(handles.get(hid(hb))!.fd!, buf, 0, len, offset)
    if (!n) sftp.status(reqid, STATUS_CODE.EOF); else sftp.data(reqid, buf.subarray(0, n))
  })
  sftp.on('WRITE', (reqid: number, hb: Buffer, offset: number, data: Buffer) => { fs.writeSync(handles.get(hid(hb))!.fd!, data, 0, data.length, offset); sftp.status(reqid, STATUS_CODE.OK) })
  sftp.on('FSTAT', (reqid: number, hb: Buffer) => sftp.attrs(reqid, attrsOf(fs.fstatSync(handles.get(hid(hb))!.fd!))))
  sftp.on('CLOSE', (reqid: number, hb: Buffer) => { const st = handles.get(hid(hb)); if (st?.fd != null) fs.closeSync(st.fd); handles.delete(hid(hb)); sftp.status(reqid, STATUS_CODE.OK) })
  sftp.on('RENAME', (reqid: number, a: string, b: string) => wrap(reqid, () => { fs.renameSync(toFs(a), toFs(b)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('REMOVE', (reqid: number, p: string) => wrap(reqid, () => { fs.unlinkSync(toFs(p)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('MKDIR', (reqid: number, p: string) => wrap(reqid, () => { fs.mkdirSync(toFs(p)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('RMDIR', (reqid: number, p: string) => wrap(reqid, () => { fs.rmdirSync(toFs(p)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('SETSTAT', (reqid: number) => sftp.status(reqid, STATUS_CODE.OK))
}

beforeAll(async () => {
  const hostKey = utils.generateKeyPairSync('ed25519').private
  server = new Server({ hostKeys: [hostKey] }, (client: any) => {
    client.on('authentication', (ctx: any) => (ctx.method === 'password' && ctx.username === 'dh' && ctx.password === 'pw' ? ctx.accept() : ctx.reject(['password'])))
    client.on('ready', () => {
      client.on('session', (accept: any) => {
        const session = accept()
        session.on('pty', (a: any) => a && a())
        session.on('window-change', (a: any) => a && a())
        session.on('shell', (a: any) => {
          const stream = a()
          stream.write('welcome\r\n')
          stream.on('data', (d: Buffer) => stream.write(`echo:${d.toString()}`))
        })
        session.on('sftp', (a: any) => sftpHandlers(a()))
      })
      client.on('tcpip', (accept: any, _reject: any, info: any) => {
        const sock = net.connect(info.destPort, info.destIP)
        const ch = accept()
        ch.pipe(sock).pipe(ch)
      })
    })
    client.on('error', () => {})
  })
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', () => r()))
  port = server.address().port
  echoServer = net.createServer((s) => s.pipe(s))
  await new Promise<void>((r) => echoServer.listen(0, '127.0.0.1', () => r()))
  echoPort = (echoServer.address() as net.AddressInfo).port
})

afterAll(() => {
  server?.close(); echoServer?.close()
  fs.rmSync(root, { recursive: true, force: true })
})

function setup() {
  const store = new SshVaultStore({ getKey: () => crypto.randomBytes(32), persist: false })
  const manager = new SshSessionManager({ store })
  manager.on('hostkey', (p: any) => manager.resolveHostKey(p.requestId, true)) // auto-trust (TOFU accept)
  const cred = store.saveCredential({ label: 'dh', kind: 'password', username: 'dh', secret: 'pw' })
  const host = store.saveHost({ hostname: '127.0.0.1', port, credentialId: cred.id })
  return { store, manager, host }
}

describe('DarkHub SSH end to end', () => {
  it('opens a PTY shell, streams output and echoes input', async () => {
    const { store, manager, host } = setup()
    let out = ''
    const r = await manager.openSession({ sessionId: 'e2e1', hostId: host.id, cols: 100, rows: 30 }, (ch: string, p: any) => { if (ch === 'ssh:session:data') out += p.data })
    expect(r).toMatchObject({ ok: true })
    expect(store.findKnownHost('127.0.0.1', port)).toBeTruthy()
    manager.write(['e2e1'], 'ls\r')
    await new Promise((res) => setTimeout(res, 150))
    expect(out).toContain('welcome')
    expect(out).toContain('echo:ls')
    expect(manager.resize('e2e1', 120, 40)).toBe(true)
    manager.disposeAll()
  })

  it('rejects a wrong password with AUTH_FAILED', async () => {
    const { store, manager } = setup()
    const bad = store.saveHost({ hostname: '127.0.0.1', port, username: 'dh' })
    const r = await manager.openSession({ sessionId: 'e2e2', hostId: bad.id, password: 'nope' }, () => {})
    expect(r).toMatchObject({ ok: false, code: 'AUTH_FAILED' })
  })

  it('SFTP: lists, uploads, downloads, refuses overwrite, renames and deletes', async () => {
    const { manager, host } = setup()
    const events: any[] = []
    const sftp = new SftpService({ manager, trashItem: async (p: string) => fs.rmSync(p), onProgress: (e: any) => events.push(e) })
    const opened = await sftp.open({ sftpId: 'f1', hostId: host.id })
    expect(opened.remoteCwd).toBe('/')
    const src = path.join(localDir, 'big.bin')
    const payload = crypto.randomBytes(3 * 1024 * 1024)
    fs.writeFileSync(src, payload)

    const up = await sftp.transfer({ transferId: 'u1', sftpId: 'f1', direction: 'upload', localPath: src, remotePath: '/big.bin' })
    expect(up).toMatchObject({ ok: true })
    expect(fs.readFileSync(path.join(remoteDir, 'big.bin')).equals(payload)).toBe(true)
    expect(fs.existsSync(path.join(remoteDir, 'big.bin.part'))).toBe(false)
    expect(events.at(-1)).toMatchObject({ status: 'done', totalBytes: payload.length })

    await expect(sftp.transfer({ transferId: 'u2', sftpId: 'f1', direction: 'upload', localPath: src, remotePath: '/big.bin' })).rejects.toMatchObject({ code: 'EXISTS' })

    const listing = await sftp.listRemote('f1', '/')
    expect(listing.entries.map((e: any) => e.name)).toContain('big.bin')

    const dst = path.join(localDir, 'back.bin')
    const down = await sftp.transfer({ transferId: 'd1', sftpId: 'f1', direction: 'download', localPath: dst, remotePath: '/big.bin' })
    expect(down).toMatchObject({ ok: true })
    expect(fs.readFileSync(dst).equals(payload)).toBe(true)

    await sftp.fsOp({ sftpId: 'f1', side: 'remote', op: 'mkdir', path: '/dir' })
    await sftp.fsOp({ sftpId: 'f1', side: 'remote', op: 'rename', path: '/big.bin', targetPath: '/dir/moved.bin' })
    expect(fs.existsSync(path.join(remoteDir, 'dir', 'moved.bin'))).toBe(true)
    await sftp.fsOp({ sftpId: 'f1', side: 'remote', op: 'delete', path: '/dir' })
    expect(fs.existsSync(path.join(remoteDir, 'dir'))).toBe(false)
    await expect(sftp.fsOp({ sftpId: 'f1', side: 'remote', op: 'delete', path: '/' })).rejects.toMatchObject({ code: 'VALIDATION' })
    sftp.closeAll()
    manager.disposeAll()
  })

  it('local port forwarding carries traffic and reports a busy port', async () => {
    const { store, manager, host } = setup()
    const statuses: any[] = []
    const pf = new PortForwardService({ store, manager, onStatus: (s: any) => statuses.push(s) })
    const probe = net.createServer(); await new Promise<void>((r) => probe.listen(0, '127.0.0.1', () => r()))
    const freePort = (probe.address() as net.AddressInfo).port
    await new Promise((r) => probe.close(r))
    const rule = store.saveTunnel({ hostId: host.id, kind: 'local', bindPort: freePort, targetHost: '127.0.0.1', targetPort: echoPort })
    const st = await pf.start(rule.id)
    expect(st.status).toBe('active')
    const reply = await new Promise<string>((resolve, reject) => {
      const s = net.connect(freePort, '127.0.0.1', () => s.write('ping-through-tunnel'))
      s.on('data', (d) => { resolve(d.toString()); s.end() })
      s.on('error', reject)
    })
    expect(reply).toBe('ping-through-tunnel')

    const clash = store.saveTunnel({ hostId: host.id, kind: 'dynamic', bindPort: freePort })
    await expect(pf.start(clash.id)).rejects.toMatchObject({ code: 'PORT_IN_USE' })
    pf.stopAll()
    expect(pf.status(rule.id).status).toBe('stopped')
    manager.disposeAll()
  })
})
