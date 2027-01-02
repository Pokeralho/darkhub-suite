import { it, vi } from 'vitest';
vi.mock('electron', () => ({ default: { app: { getPath: () => '/tmp/dh-test', isPackaged: false } }, app: { getPath: () => '/tmp/dh-test', isPackaged: false } }));
// @ts-ignore
import * as SysOps from '../electron/services/optimizer/SysOps.js';
// @ts-ignore
import DeepTweaks from '../electron/services/optimizer/DeepTweaksEngine.js';
SysOps._configure({ integrity: () => null });
it('bench', async () => {
  const out: string[] = [];
  const k = 'HKCU\\Software\\DarkHub-SysOpsBench';
  const entries = DeepTweaks.listTweaks().flatMap((t: any) => DeepTweaks._entriesFor(DeepTweaks.getDefinition(t.id)));
  out.push(`status entries ${entries.length}`);
  for (const eng of ['powershell', 'native', 'powershell', 'native']) {
    SysOps.setEngine(eng);
    let t = Date.now(); await DeepTweaks.checkTweaksStatus(); const st = Date.now() - t;
    const ops = Array.from({ length: 40 }, (_, i) => ({ key: k, name: `v${i}`, type: 'REG_DWORD', data: String(i) }));
    t = Date.now(); const r = await DeepTweaks.runRegistryOps(ops); const wr = Date.now() - t;
    await DeepTweaks.runRegistryOps([{ key: k, deleteKey: true }]);
    out.push(`${eng}: status ${st} ms; write 40 values ${wr} ms (ok ${r.filter((x: any) => x?.ok).length})`);
  }
  console.log(out.join('\n'));
}, 120000);
