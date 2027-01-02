# --- lines from 140 ---
    expect(D.isValidDiagnosticsDestination('C:\\x\\diag.txt')).toBe(false);
    expect(D.isValidDiagnosticsDestination('C:\\x\\"evil".zip')).toBe(false);
  });
});

describe('DarkOSRecoveryService', () => {
  it('detects DarkOS by manifest and prefers the installed CLI', () => {
    const { svc } = makeService(async () => out({}));
    expect(svc.isDarkOS()).toBe(true);
    expect(svc.resolveCli()?.source).toBe('installed');
    const { svc: none } = makeService(async () => out({}), { fs: fakeFs([]) });
    expect(none.isDarkOS()).toBe(false);
    expect(none.info().isDarkOS).toBe(false);
  });

  it('falls back to the bundled module copy', () => {
    const fsImpl = fakeFs([`${ROOT}\\Recovery\\manifest.json`, 'D:\\app\\darkos\\DarkOS.Cli.ps1', 'D:\\app\\darkos\\DarkOS.Recovery.psm1']);
    const svc = new D.DarkOSRecoveryService({ root: ROOT, bundledDir: 'D:\\app\\darkos', runner: async () => out({}), fsImpl });
    expect(svc.resolveCli()?.source).toBe('bundled');
  });

  it('refuses to run when not on DarkOS', async () => {
# --- lines from 161 ---
  it('runs the bundled module when it is newer than the installed one', () => {
    const files: Record<string, string> = {
      [`${ROOT}\bin\DarkOS.Recovery.psm1`.toLowerCase()]: '# DarkOS.Recovery.psm1
',
      'd:\app\darkos\darkos.recovery.psm1': '# DarkOS.Recovery.psm1
# ModuleVersion: 2
'
    };
    const present = [`${ROOT}\Recovery\manifest.json`, `${ROOT}\bin\DarkOS.Cli.ps1`, `${ROOT}\bin\DarkOS.Recovery.psm1`, 'D:\app\darkos\DarkOS.Cli.ps1', 'D:\app\darkos\DarkOS.Recovery.psm1'];
    const fsImpl = { ...fakeFs(present), readFileSync: (p: string) => files[String(p).toLowerCase()] ?? '' };
    const svc = new D.DarkOSRecoveryService({ root: ROOT, bundledDir: 'D:\app\darkos', runner: async () => out({}), fsImpl });
    expect(svc.resolveCli()?.source).toBe('bundled');
    files['d:\app\darkos\darkos.recovery.psm1'] = '# no version
';
    expect(svc.resolveCli()?.source).toBe('installed');
  });
# --- lines from 355 ---

describe('DarkOS Windows mode (mods on a stock Windows)', () => {
  const BUNDLED = 'D:\app\darkos';
  const make = (present: string[]) => {
    const runner = vi.fn(async () => out([]));
    const svc = new D.DarkOSRecoveryService({
      mode: 'windows', bundledDir: BUNDLED, runner, isElevated: async () => true,
      fsImpl: { ...fakeFs(present), readFileSync: () => '# ModuleVersion: 3' }
    });
    return { svc, runner };
  };
  const bundled = [`${BUNDLED}\DarkOS.Cli.ps1`, `${BUNDLED}\DarkOS.Recovery.psm1`];

  it('runs without the DarkOS manifest, with its own root and the bundled catalog', async () => {
    const { svc, runner } = make(bundled);
    expect(svc.root).toBe(D.WINMODS_ROOT);
    expect(svc.info()).toMatchObject({ mode: 'windows', isDarkOS: false, cliAvailable: true });
    const r = await svc.getCatalog();
    expect(r.ok).toBe(true);
    const script = runner.mock.calls[0][0].script;
    expect(script).toContain("-Mode Windows");
    expect(script).toContain(`-Root '${D.WINMODS_ROOT}'`);
    expect(script).toContain(`-CatalogPath '${BUNDLED}\policy\catalog.json'`);
  });

  it('never uses an installed DarkOS module (it predates -Mode)', () => {
    const { svc } = make([...bundled, `${D.WINMODS_ROOT}\bin\DarkOS.Cli.ps1`, `${D.WINMODS_ROOT}\bin\DarkOS.Recovery.psm1`]);
    expect(svc.resolveCli()?.source).toBe('bundled');
  });
