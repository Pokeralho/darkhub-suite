import { describe, it, expect } from 'vitest';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

// Takes a DarkOS 1.0 to the version of the package that comes with DarkHub, on the fake backend of the real module.
const dir = path.resolve(__dirname, '..', 'electron', 'services', 'darkos');
const pack = path.join(dir, 'update');
const update = JSON.parse(fs.readFileSync(path.join(pack, 'update.json'), 'utf8'));
const catalog = JSON.parse(fs.readFileSync(path.join(dir, 'policy', 'catalog.json'), 'utf8'));
const q = (s: string) => `'${s.replace(/'/g, "''")}'`;

describe('DarkOS update package', () => {
  it('only names changes of the catalogue, and what it takes out is in no profile', () => {
    const byId = new Map<string, { profiles: string[] }>(catalog.map((c: { id: string; profiles: string[] }) => [c.id, c]));
    for (const id of [...update.retire, ...update.theme.retire]) expect(byId.get(id)?.profiles, id).toEqual([]);
    for (const id of [...update.add, ...update.reapply, ...update.theme.add]) expect(byId.get(id)?.profiles.length, id).toBeGreaterThan(0);
    for (const f of ['wallpaper.jpg', 'lockscreen.jpg', 'DarkOS.theme', 'darkos.ico', 'oemlogo.bmp']) expect(fs.existsSync(path.join(pack, 'Branding', f)), f).toBe(true);
  });

  it.skipIf(process.platform !== 'win32')('updates once, keeps the choices of the person and can go back', () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dk-update-'));
    const entry = (id: string, source: string, startType: string) => ({ id, status: 'applied', originalState: { present: true, startType, status: 'Running' }, lastResult: { ok: true, source } });
    fs.mkdirSync(path.join(root, 'Recovery', 'policy'), { recursive: true });
    fs.writeFileSync(path.join(root, 'Recovery', 'policy', 'catalog.json'), JSON.stringify(catalog));
    fs.writeFileSync(path.join(root, 'Recovery', 'manifest.json'), JSON.stringify({
      schemaVersion: 1, darkosVersion: '1.0.0', osBuild: '1', createdUtc: 'x', updatedUtc: 'x', activeProfile: 'none', history: [], snapshots: [],
      changes: [entry('svc.lean.spooler', 'provisioning', 'Automatic'), entry('svc.lean.lfsvc', 'darkhub', 'Manual')]
    }));
    fs.writeFileSync(path.join(root, 'dryrun-state.json'), JSON.stringify({
      registry: { 'LocalMachine\\SYSTEM\\CurrentControlSet\\Services\\DoSvc::Start': { type: 'DWord', value: 4 } },
      hardware: { battery: false, cpu: 'Intel(R) Core(TM) i5', ram: 3.9, cores: 4 },
      services: { Spooler: { startType: 'Disabled', status: 'Stopped' }, lfsvc: { startType: 'Disabled', status: 'Stopped' } },
      tasks: {}, appx: {}, appxProvisioned: {}, powerActive: 'x', powerSchemes: [], files: {}, hiveLoaded: {}
    }));
    const script = [
      `Import-Module ${q(path.join(dir, 'DarkOS.Recovery.psm1'))} -Force`,
      `[void](Set-DarkOSEnvironment -Root ${q(root)} -DryRun)`,
      `$a = Get-DarkOSUpdate -Package ${q(pack)}`,
      `$r = Update-DarkOS -Package ${q(pack)}`,
      `$s = Get-Content ${q(path.join(root, 'dryrun-state.json'))} -Raw | ConvertFrom-Json`,
      `$again = Update-DarkOS -Package ${q(pack)}`,
      `$snap = @(Get-DarkOSSnapshot)`,
      `$back = Restore-DarkOSSnapshot -Id $snap[0].id`,
      `$z = Get-Content ${q(path.join(root, 'dryrun-state.json'))} -Raw | ConvertFrom-Json`,
      `[ordered]@{ available = $a.available; undo = @($a.undo); ok = $r.ok; noop = $again.noop; snaps = $snap.Count; back = $back.ok; spooler = $s.services.Spooler.startType; mine = $s.services.lfsvc.startType; dosvc = $s.registry.'LocalMachine\\SYSTEM\\CurrentControlSet\\Services\\DoSvc::Start'.value; was = $z.services.Spooler.startType; light = $s.registry.'CurrentUser\\Control Panel\\Desktop\\WindowMetrics::MinAnimate'.value } | ConvertTo-Json -Compress`
    ].join('; ');
    const out = execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', script], { encoding: 'utf8', timeout: 60000 });
    expect(JSON.parse(out.trim().split(/\r?\n/).pop()!)).toEqual({
      available: true, undo: ['svc.lean.spooler'], ok: true, noop: true, snaps: 1, back: true, spooler: 'Automatic', mine: 'Disabled', dosvc: 3, was: 'Disabled', light: '0'
    });
    expect(fs.existsSync(path.join(root, 'bin', 'DarkOS.Recovery.psm1'))).toBe(true);
    expect(fs.existsSync(path.join(root, 'Branding'))).toBe(false); // the new look was not asked for
  }, 70000);

  it.skipIf(process.platform !== 'win32')('switches hibernation for real both ways, and the default browser has an undo', () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dk-hib-'));
    fs.mkdirSync(path.join(root, 'Recovery', 'policy'), { recursive: true });
    fs.copyFileSync(path.join(dir, 'policy', 'catalog.json'), path.join(root, 'Recovery', 'policy', 'catalog.json'));
    fs.mkdirSync(path.join(root, 'policy'), { recursive: true });
    const ids = `@('power.hibernate.off','assoc.zen.default')`;
    const state = `(Get-Content ${q(path.join(root, 'dryrun-state.json'))} -Raw | ConvertFrom-Json).hibernate`;
    const script = [
      `Import-Module ${q(path.join(dir, 'DarkOS.Recovery.psm1'))} -Force`,
      `[void](Set-DarkOSEnvironment -Root ${q(root)} -DryRun)`,
      `$a = @(Invoke-DarkOSChange -Id ${ids} -Action Apply)`, `$off = ${state}`,
      `$b = @(Invoke-DarkOSChange -Id ${ids} -Action Revert)`, `$on = ${state}`,
      `$m = @((Get-DarkOSManifest).changes | ForEach-Object { $_.status })`,
      `[ordered]@{ off = $off; on = $on; ok = @(@($a) + @($b) | Where-Object { -not $_.ok }).Count; status = $m } | ConvertTo-Json -Compress`
    ].join('; ');
    const out = execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', script], { encoding: 'utf8', timeout: 60000 });
    expect(JSON.parse(out.trim().split(/\r?\n/).pop()!)).toEqual({ off: false, on: true, ok: 0, status: ['reverted', 'reverted'] });
  }, 70000);

  it('every change has a way back', () => {
    for (const c of catalog) expect(['reversible', 'payload'], c.id).toContain(c.reversible);
  });
});
