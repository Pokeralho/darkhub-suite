// @vitest-environment node
import { describe, it, expect } from 'vitest';
import { createHash, createHmac } from 'node:crypto';
import CryptoJS from 'crypto-js';
import { transform, morseUnsupported, cipher, hash, identify, decodeJwt, caesarBruteForce, type TextMode } from '../src/lib/cipherTools';

const sample = 'Olá, DarkHub! 123 ✓';

describe('cipherTools', () => {
  it('round-trips every text mode', () => {
    const modes: [TextMode, string][] = [['base64', ''], ['base64url', ''], ['base32', ''], ['base58', ''], ['hex', ''], ['binary', ''], ['url', ''], ['html', ''], ['rot13', ''], ['rot47', ''], ['atbash', ''], ['caesar', '7'], ['vigenere', 'lemon'], ['xor', 'k3y']];
    for (const [m, key] of modes) {
      const enc = transform(m, sample, 'encode', key);
      expect(transform(m, enc, 'decode', key), m).toBe(sample);
    }
  });

  it('matches known values', () => {
    expect(transform('base64', 'hello', 'encode')).toBe('aGVsbG8=');
    expect(transform('base32', 'foobar', 'encode')).toBe('MZXW6YTBOI======');
    expect(transform('base58', 'hello world', 'encode')).toBe('StV1DL6CwTryKyV');
    expect(transform('vigenere', 'ATTACKATDAWN', 'encode', 'LEMON')).toBe('LXFOPVEFRNHR');
    expect(transform('morse', 'SOS HELP', 'encode')).toBe('... --- ... / .... . .-.. .--.');
    expect(transform('morse', '... --- ... / .... . .-.. .--.', 'decode')).toBe('SOS HELP');
    expect(caesarBruteForce('Khoor')[2].text).toBe('Hello');
  });

  it('hashes and HMACs', () => {
    expect(hash('MD5', 'abc')).toBe('900150983cd24fb0d6963f7d28e17f72');
    expect(hash('SHA-256', 'abc')).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
    expect(hash('SHA-256', 'The quick brown fox jumps over the lazy dog', 'key')).toBe('f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8');
  });

  it('SHA3 is FIPS 202, not the original Keccak', () => {
    // NIST FIPS 202 examples
    expect(hash('SHA3-256', 'abc')).toBe('3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532');
    expect(hash('SHA3-256', '')).toBe('a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a');
    expect(hash('SHA3-512', 'abc')).toBe('b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0');
    // the original Keccak keeps its own name (Ethereum)
    expect(hash('Keccak-256', 'abc')).toBe('4e03657aea45a94fc7d47ba826c8d667c0d1e6e33a64a036ec44f58fa12d6c45');
    expect(hash('Keccak-512', sample)).toBe(CryptoJS.SHA3(sample, { outputLength: 512 }).toString());
  });

  it('SHA3 and its HMAC agree with OpenSSL around the block sizes', () => {
    for (const n of [0, 1, 71, 72, 73, 135, 136, 137, 500]) {
      const text = 'ã'.repeat(n);
      for (const [name, alg] of [['SHA3-256', 'sha3-256'], ['SHA3-512', 'sha3-512']] as const) {
        expect(hash(name, text), `${name} ${n}`).toBe(createHash(alg).update(text).digest('hex'));
        expect(hash(name, text, 'k'.repeat(n + 1)), `HMAC ${name} ${n}`).toBe(createHmac(alg, 'k'.repeat(n + 1)).update(text).digest('hex'));
      }
    }
    expect(hash('Keccak-256', 'abc', 'key')).toHaveLength(64);
    expect(hash('Keccak-512', 'abc', 'key')).toBe(CryptoJS.HmacSHA3('abc', 'key').toString());
  });

  it('Morse keeps accented letters and reports what it cannot send', () => {
    expect(transform('morse', 'ação', 'encode')).toBe(transform('morse', 'ACAO', 'encode'));
    expect(morseUnsupported('Olá, você!')).toEqual([]);
    expect(morseUnsupported('a # b ✓')).toEqual(['#', '✓']);
    expect(transform('morse', 'a ✓ b', 'encode')).toBe('.- / -...');
    expect(transform('morse', '.- .......', 'decode')).toBe('A\uFFFD');
  });

  it('AES-GCM authenticates and the CryptoJS ciphers round-trip', async () => {
    const ct = await cipher('aes-gcm', sample, 'encrypt', 'pw');
    expect(await cipher('aes-gcm', ct, 'decrypt', 'pw')).toBe(sample);
    await expect(cipher('aes-gcm', ct, 'decrypt', 'wrong')).rejects.toThrow();
    for (const m of ['aes', 'tripledes', 'rabbit', 'rc4'] as const) {
      expect(await cipher(m, await cipher(m, sample, 'encrypt', 'pw'), 'decrypt', 'pw')).toBe(sample);
    }
    expect(identify(ct)).toContain('cipher:DarkHub AES-256-GCM');
  });

  it('identifies common formats and decodes JWTs', () => {
    expect(identify('900150983cd24fb0d6963f7d28e17f72')[0]).toBe('hash:MD5 / NTLM');
    const jwt = 'eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.sig';
    expect(identify(jwt)[0]).toBe('jwt');
    expect(decodeJwt(jwt).payload).toEqual({ sub: '123' });
    expect(identify('aGVsbG8=')).toContain('base64');
  });
});
