// @vitest-environment node
import { describe, it, expect } from 'vitest'
import { createRequire } from 'node:module'
import crypto from 'node:crypto'
// @ts-ignore - plain JS module
import { generateSshKeyPair } from '../electron/services/ssh/sshKeys.js'

const { utils } = createRequire(import.meta.url)('ssh2')

describe('generateSshKeyPair', () => {
  // ssh2 alone writes an unreadable ed25519 key about once in 200 tries; 400 keys catch a missing retry most of the time
  it('every ed25519 key it returns can be read back', async () => {
    for (let i = 0; i < 400; i++) {
      const { privateKey, publicKey } = await generateSshKeyPair('ed25519')
      expect(utils.parseKey(privateKey)).not.toBeInstanceOf(Error)
      expect(publicKey).toMatch(/^ssh-ed25519 /)
    }
  }, 60_000)

  it('passphrase-protected keys open with their passphrase', async () => {
    const passphrase = crypto.randomBytes(12).toString('base64url') // random, so no fixed test secret in the repo
    for (let i = 0; i < 8; i++) {
      const { privateKey } = await generateSshKeyPair('ed25519', { passphrase })
      expect(utils.parseKey(privateKey, passphrase)).not.toBeInstanceOf(Error)
    }
  }, 60_000)
})
