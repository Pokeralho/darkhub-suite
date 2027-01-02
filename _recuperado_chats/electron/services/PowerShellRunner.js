

import log from 'electron-log'
import { spawn } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import crypto from 'node:crypto'

/** Longest -EncodedCommand value that keeps the whole command line under Windows' 32767-char limit. */
export const MAX_ENCODED_ARG = 30000

export function runCommand(command, args = [], {
  timeoutMs = 30000,
  spawnOptions = {},
  encoding = 'utf8',
  maxBuffer = 8 * 1024 * 1024,
  trim = false,
  onStdout = null,
  onStderr = null
} = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {
      windowsHide: true,
      ...spawnOptions
    })
    let stdout = ''
    let stderr = ''
    let settled = false

    const finish = (fn, value) => {
      if (settled) return
      settled = true
      if (timer) clearTimeout(timer)
      fn(value)
    }

    const appendChunk = (streamName, current, chunk, callback) => {
      const text = chunk.toString(encoding)
      if (typeof callback === 'function') {
        try {
          callback(text, child)
        } catch (err) {
          log.warn(`Command ${streamName} callback failed`, err?.message ?? String(err))
        }
      }

      if (current.length + text.length > maxBuffer) {
        try {
          child.kill()
        } catch {}
        finish(reject, new Error(`Command ${streamName} exceeded ${maxBuffer} bytes`))
        return current
      }

      return current + text
    }

    const timer = typeof timeoutMs === 'number' && timeoutMs > 0
      ? setTimeout(() => {
          // Kill the whole tree so winget/DISM grandchildren are not orphaned.
          try {
            if (process.platform === 'win32' && child.pid) {
              spawn('taskkill', ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore' }).on('error', () => {})
            }
          } catch {}
          try {
            child.kill()
          } catch {}
          finish(reject, new Error(`Command timed out after ${timeoutMs}ms`))
        }, timeoutMs)
      : null

    child.stdout?.on('data', (chunk) => {
      stdout = appendChunk('stdout', stdout, chunk, onStdout)
    })
    child.stderr?.on('data', (chunk) => {
      stderr = appendChunk('stderr', stderr, chunk, onStderr)
    })
    child.on('error', (err) => {
      finish(reject, err)
    })
    child.on('close', (code) => {
      finish(resolve, {
        code,
        stdout: trim ? stdout.trim() : stdout,
        stderr: trim ? stderr.trim() : stderr
      })
    })
  })
}
