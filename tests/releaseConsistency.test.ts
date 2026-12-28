// @vitest-environment node
import fs from 'node:fs';
import { describe, expect, it } from 'vitest';

// A release bump touches several files by hand. 0.9.5 shipped with install.ps1 still falling back to 0.9.4:
// these checks fail the build when one of them is left behind.
const pkg = JSON.parse(fs.readFileSync('package.json', 'utf8'));
// since 1.0.0 what is published is the Rust edition; package.json is the version of the Electron one
const published = /^version = "([^"]+)"/m.exec(fs.readFileSync('rust/Cargo.toml', 'utf8'))![1];

describe('release files agree on the version', () => {
  it('package-lock.json', () => {
    const lock = JSON.parse(fs.readFileSync('package-lock.json', 'utf8'));
    expect(lock.version).toBe(pkg.version);
    expect(lock.packages[''].version).toBe(pkg.version);
  });

  it('install.ps1 offline fallback', () => {
    const m = /^\s*\$Version = "([^"]+)"/m.exec(fs.readFileSync('install.ps1', 'utf8'));
    expect(m?.[1]).toBe(published);
  });

  it('CHANGELOG.md has the entry', () => {
    for (const v of [pkg.version, published]) expect(fs.readFileSync('CHANGELOG.md', 'utf8')).toMatch(new RegExp(`^## \\[?v?${v.replace(/\./g, '\\.')}\\]`, 'm'));
  });
});
