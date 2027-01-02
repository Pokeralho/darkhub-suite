// Turns one DarkHub.HwSensors sample ({"type":"lhm","pawnio":..,"hw":[{kind,name,s:[[type,name,value]]}]}) into the
// few readings DarkHub shows. CPU and Super I/O values are only trusted with the PawnIO driver: without it LHM
// returns placeholders (0 W, fixed VID) that must not be shown as real data.
const find = (s, type, re) => s.find(([t, n]) => t === type && re.test(n));

export function summarizeLhm(payload) {
  const out = { pawnio: Boolean(payload?.pawnio), cpu: null, cpuCores: [], gpus: [], disks: [], fans: [], voltages: [] };
  for (const hw of Array.isArray(payload?.hw) ? payload.hw : []) {
    const s = Array.isArray(hw.s) ? hw.s : [];
    const kind = String(hw.kind || '');
    if (kind === 'Cpu' && out.pawnio) {
      const temps = s.filter(([t]) => t === 'Temperature');
      const main = find(s, 'Temperature', /^(Core \(Tctl\/Tdie\)|CPU Package|Core \(Tctl\)|Package)$/) || temps.sort((a, b) => b[2] - a[2])[0];
      const power = find(s, 'Power', /^(Package|CPU Package)$/);
      if (main && main[2] > 0 && main[2] < 125) out.cpu = { name: hw.name, temp: main[2], power: power && power[2] > 0 ? power[2] : null };
      out.cpuCores = temps.filter(([, n, v]) => /^(Core #\d+|CCD\d+ \(Tdie\)|CCD #\d+)/.test(n) && v > 0 && v < 125).map(([, n, v]) => ({ name: n, temp: v }));
    } else if (/^Gpu/.test(kind)) {
      const g = (re) => { const x = find(s, 'Temperature', re); return x && x[2] > 0 && x[2] < 125 ? x[2] : null; };
      const power = find(s, 'Power', /^(GPU Package|GPU Power|GPU Core)$/);
      const fan = find(s, 'Fan', /GPU Fan/);
      out.gpus.push({ name: hw.name, temp: g(/^GPU Core$/), hotspot: g(/Hot ?Spot/), memory: g(/^GPU Memory( Junction)?$/), power: power && power[2] > 0 ? power[2] : null, fanRpm: fan ? fan[2] : null });
    } else if (kind === 'Storage') {
      const t = find(s, 'Temperature', /./);
      if (t && t[2] > 0 && t[2] < 100) out.disks.push({ name: hw.name, temp: t[2] });
    } else if (kind === 'SuperIO' && out.pawnio) {
      for (const [t, n, v] of s) {
        if (t === 'Fan' && v > 0) out.fans.push({ name: n, rpm: Math.round(v) });
        else if (t === 'Voltage' && v > 0.1 && v < 30) out.voltages.push({ name: n, v });
      }
    }
  }
  return out;
}
