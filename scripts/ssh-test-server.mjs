// Dev-only SSH server for exercising DarkHub SSH without a real machine (`node scripts/ssh-test-server.mjs`).
// It is an in-process ssh2 server on 127.0.0.1 with a fake shell: nothing typed in it runs on this PC.
// It behaves like OpenSSH where that matters to a client: methods "publickey,password", a delay after a wrong
// password, MaxAuthTries with "Too many authentication failures", window-change, SFTP over a temp folder and
// direct-tcpip. Users (password "pw" unless noted):
//   dh        normal login                          otp     keyboard-interactive (password "pw" + code 123456)
//   slowauth  the password check takes 4 s          slowsh  the shell takes 6 s to open
//   drop      the connection dies 4 s after login   key     public key only (--authorized <file with .pub lines>)
// Shell commands understood: `size` (prints cols x rows), `flood <MB>`, `colors`, `exit`; anything else is echoed.
// Options: --port 2222, --flaky <port> (second listener: resets the first 2 TCP connections, then works),
//          --stall <port> (accepts TCP and never answers: a host that hangs).
import fs from 'node:fs'
import os from 'node:os'
import net from 'node:net'
import path from 'node:path'
import { createRequire } from 'node:module'

const require = createRequire(import.meta.url)
const { Server, utils } = require('ssh2')
const { STATUS_CODE, OPEN_MODE } = utils.sftp

const argOf = (name, fallback) => { const i = process.argv.indexOf(`--${name}`); return i > 0 ? process.argv[i + 1] : fallback }
const port = Number(argOf('port', 2222))
const flakyPort = Number(argOf('flaky', 0))
const stallPort = Number(argOf('stall', 0))
const MAX_AUTH_TRIES = 6
const log = (...a) => console.log(new Date().toISOString().slice(11, 23), ...a)

const authorized = []
const authFile = argOf('authorized', '')
if (authFile) {
  for (const line of fs.readFileSync(authFile, 'utf8').split(/\r?\n/)) {
    const k = line.trim() ? utils.parseKey(line.trim()) : null
    if (k && !(k instanceof Error)) authorized.push(k)
  }
}

const sftpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-ssh-test-'))
fs.writeFileSync(path.join(sftpRoot, 'hello.txt'), 'hello from the DarkHub SSH test server\n')
fs.mkdirSync(path.join(sftpRoot, 'docs'))
fs.writeFileSync(path.join(sftpRoot, 'docs', 'ação.txt'), 'UTF-8: ação, coração, 日本語\n')

function attrsOf(st) {
  return { mode: st.mode, uid: 1000, gid: 1000, size: st.size, atime: Math.floor(st.atimeMs / 1000), mtime: Math.floor(st.mtimeMs / 1000) }
}

function sftpHandlers(sftp) {
  const toFs = (p) => path.join(sftpRoot, path.posix.normalize('/' + p))
  const handles = new Map()
  let next = 1
  const h = (id) => { const b = Buffer.alloc(4); b.writeUInt32BE(id); return b }
  const hid = (b) => b.readUInt32BE(0)
  const wrap = (reqid, fn) => { try { fn() } catch (e) { sftp.status(reqid, e?.code === 'ENOENT' ? STATUS_CODE.NO_SUCH_FILE : STATUS_CODE.FAILURE) } }
  sftp.on('REALPATH', (reqid, p) => sftp.name(reqid, [{ filename: path.posix.normalize(p === '.' ? '/' : '/' + p), longname: '', attrs: {} }]))
  sftp.on('STAT', (reqid, p) => wrap(reqid, () => sftp.attrs(reqid, attrsOf(fs.statSync(toFs(p))))))
  sftp.on('LSTAT', (reqid, p) => wrap(reqid, () => sftp.attrs(reqid, attrsOf(fs.lstatSync(toFs(p))))))
  sftp.on('OPENDIR', (reqid, p) => wrap(reqid, () => { fs.readdirSync(toFs(p)); const id = next++; handles.set(id, { dir: toFs(p) }); sftp.handle(reqid, h(id)) }))
  sftp.on('READDIR', (reqid, hb) => {
    const st = handles.get(hid(hb))
    if (!st || st.done) return sftp.status(reqid, STATUS_CODE.EOF)
    st.done = true
    sftp.name(reqid, fs.readdirSync(st.dir).map((n) => ({ filename: n, longname: n, attrs: attrsOf(fs.statSync(path.join(st.dir, n))) })))
  })
  sftp.on('OPEN', (reqid, p, flags) => wrap(reqid, () => {
    const mode = flags & OPEN_MODE.WRITE ? (flags & OPEN_MODE.EXCL ? 'wx' : flags & OPEN_MODE.APPEND ? 'a' : 'w') : 'r'
    const id = next++; handles.set(id, { fd: fs.openSync(toFs(p), mode) }); sftp.handle(reqid, h(id))
  }))
  sftp.on('READ', (reqid, hb, offset, len) => wrap(reqid, () => {
    const buf = Buffer.alloc(len)
    const n = fs.readSync(handles.get(hid(hb)).fd, buf, 0, len, offset)
    if (!n) sftp.status(reqid, STATUS_CODE.EOF); else sftp.data(reqid, buf.subarray(0, n))
  }))
  sftp.on('WRITE', (reqid, hb, offset, data) => wrap(reqid, () => { fs.writeSync(handles.get(hid(hb)).fd, data, 0, data.length, offset); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('FSTAT', (reqid, hb) => wrap(reqid, () => sftp.attrs(reqid, attrsOf(fs.fstatSync(handles.get(hid(hb)).fd)))))
  sftp.on('CLOSE', (reqid, hb) => { const st = handles.get(hid(hb)); if (st?.fd != null) fs.closeSync(st.fd); handles.delete(hid(hb)); sftp.status(reqid, STATUS_CODE.OK) })
  sftp.on('RENAME', (reqid, a, b) => wrap(reqid, () => { fs.renameSync(toFs(a), toFs(b)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('REMOVE', (reqid, p) => wrap(reqid, () => { fs.unlinkSync(toFs(p)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('MKDIR', (reqid, p) => wrap(reqid, () => { fs.mkdirSync(toFs(p)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('RMDIR', (reqid, p) => wrap(reqid, () => { fs.rmdirSync(toFs(p)); sftp.status(reqid, STATUS_CODE.OK) }))
  sftp.on('SETSTAT', (reqid) => sftp.status(reqid, STATUS_CODE.OK))
}

function fakeShell(stream, size, user) {
  const prompt = `${user}@dh-test:~$ `
  let line = ''
  stream.write(`Welcome to the DarkHub SSH test server (fake shell, nothing runs here)\r\n${prompt}`)
  const run = (cmd) => {
    const [name, arg] = cmd.trim().split(/\s+/)
    if (name === 'exit') { stream.write('logout\r\n'); stream.exit(0); stream.end(); return }
    if (name === 'size') stream.write(`${size.cols}x${size.rows}\r\n`)
    else if (name === 'colors') stream.write('\x1b[31mred\x1b[0m \x1b[32mgreen\x1b[0m \x1b[1;34mbold blue\x1b[0m \x1b[38;5;208m256\x1b[0m \x1b[38;2;120;200;255mtruecolor\x1b[0m ação 日本語 ✓\r\n')
    else if (name === 'flood') {
      // enough output to need flow control: ~64 bytes per line
      const total = Math.max(1, Math.min(512, Number(arg) || 8)) * 1024 * 1024
      let sent = 0; let n = 0
      const pump = () => {
        while (sent < total) {
          const s = `${String(n++).padStart(9, '0')} the quick brown fox jumps over the lazy dog 0123456789\r\n`
          sent += s.length
          if (!stream.write(s)) { stream.once('drain', pump); return }
        }
        stream.write(`flood-done ${n} lines\r\n${prompt}`)
      }
      pump(); return
    } else if (name) stream.write(`echo:${cmd}\r\n`)
    stream.write(prompt)
  }
  stream.on('data', (d) => {
    for (const ch of d.toString('utf8')) {
      if (ch === '\r' || ch === '\n') { stream.write('\r\n'); const c = line; line = ''; run(c) }
      else if (ch === '\x7f') { if (line) { line = line.slice(0, -1); stream.write('\b \b') } }
      else if (ch === '\x03') { line = ''; stream.write(`^C\r\n${prompt}`) }
      else { line += ch; stream.write(ch) }
    }
  })
}

const hostKey = utils.generateKeyPairSync('ed25519').private
const server = new Server({ hostKeys: [hostKey], ident: 'SSH-2.0-OpenSSH_9.6p1 dh-test' }, (client, info) => {
  let failures = 0
  let user = ''
  log(`connection from ${info.ip}:${info.port}`)
  const reject = (ctx, methods = ['publickey', 'password']) => {
    failures += 1
    if (failures >= MAX_AUTH_TRIES) {
      log(`${ctx.username}: too many authentication failures`)
      try { client._protocol.disconnect(2) } catch { /* closing */ }
      client.end()
      return
    }
    ctx.reject(methods)
  }
  client.on('authentication', (ctx) => {
    user = ctx.username
    if (ctx.method === 'none') return ctx.reject(ctx.username === 'otp' ? ['keyboard-interactive'] : ['publickey', 'password'])
    if (ctx.username === 'otp') {
      if (ctx.method !== 'keyboard-interactive') return reject(ctx, ['keyboard-interactive'])
      return ctx.prompt([{ prompt: 'Password: ', echo: false }, { prompt: 'Verification code: ', echo: true }], (answers) => (answers[0] === 'pw' && answers[1] === '123456' ? ctx.accept() : reject(ctx, ['keyboard-interactive'])))
    }
    if (ctx.method === 'publickey') {
      const match = authorized.find((k) => k.type === ctx.key.algo && k.getPublicSSH().equals(ctx.key.data))
      if (!match) return reject(ctx)
      if (!ctx.signature) return ctx.accept() // key is acceptable, the client now signs
      return match.verify(ctx.blob, ctx.signature, ctx.hashAlgo) === true ? ctx.accept() : reject(ctx)
    }
    if (ctx.method === 'password' && ctx.username !== 'key') {
      const good = ctx.password === 'pw'
      // like pam_unix: a wrong password answers late
      return void setTimeout(() => (good ? ctx.accept() : reject(ctx)), ctx.username === 'slowauth' ? 4000 : good ? 20 : 2000)
    }
    return reject(ctx)
  })
  client.on('ready', () => {
    log(`${user}: authenticated`)
    if (user === 'drop') setTimeout(() => { log('drop: killing the connection'); try { client._sock.destroy() } catch { /* gone */ } }, 4000)
    client.on('session', (accept) => {
      const session = accept()
      const size = { cols: 80, rows: 24 }
      session.on('pty', (a, _r, i) => { size.cols = i.cols; size.rows = i.rows; a && a() })
      session.on('window-change', (a, _r, i) => { size.cols = i.cols; size.rows = i.rows; a && a() })
      session.on('shell', (a) => { setTimeout(() => fakeShell(a(), size, user), user === 'slowsh' ? 6000 : 0) })
      session.on('exec', (a, _r, i) => { const s = a(); s.write(`exec:${i.command}\n`); s.exit(0); s.end() })
      session.on('sftp', (a) => sftpHandlers(a()))
    })
    client.on('tcpip', (accept, rejectTcp, i) => {
      const sock = net.connect(i.destPort, i.destIP)
      sock.once('connect', () => { const ch = accept(); ch.pipe(sock).pipe(ch) })
      sock.once('error', () => { try { rejectTcp() } catch { /* answered */ } })
    })
  })
  client.on('error', (e) => log(`client error: ${e.message}`))
  client.on('close', () => log(`${user || '?'}: closed`))
})

server.listen(port, '127.0.0.1', () => log(`ssh test server on 127.0.0.1:${port} (sftp root ${sftpRoot})`))

if (flakyPort) {
  let seen = 0
  net.createServer((s) => {
    seen += 1
    if (seen <= 2) { log(`flaky: resetting connection #${seen}`); s.resetAndDestroy?.() ?? s.destroy(); return }
    const up = net.connect(port, '127.0.0.1')
    s.pipe(up).pipe(s)
    const end = () => { s.destroy(); up.destroy() }
    s.on('error', end); up.on('error', end)
  }).listen(flakyPort, '127.0.0.1', () => log(`flaky listener on 127.0.0.1:${flakyPort}`))
}
if (stallPort) {
  net.createServer((s) => { log('stall: connection accepted, staying silent'); s.on('error', () => {}) }).listen(stallPort, '127.0.0.1', () => log(`stalling listener on 127.0.0.1:${stallPort}`))
}

process.on('SIGINT', () => { try { fs.rmSync(sftpRoot, { recursive: true, force: true }) } catch { /* in use */ } process.exit(0) })
