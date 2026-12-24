// Exports the Optimizer catalogue of the Electron edition to src/catalog.json. Registry rows come from there as they are;
// what its engines do with commands is declared here as "pieces": named settings with a value that can be read and written back.
// src/catalog.json has since been corrected by hand (git log); a new export has to keep those corrections.
// Run from the repository root: node rust/crates/optimizer/export-catalog.mjs
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { pathToFileURL } from 'node:url'

process.env.APPDATA = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-catalog-')) // the engines look for their undo store there
const load = (f) => import(pathToFileURL(path.resolve('electron/services/optimizer', f)).href)
const deep = (await load('DeepTweaksEngine.js')).default
const service = (await load('SystemOptimizerService.js')).default
const { TELEMETRY_TASKS, TELEMETRY_AUTOLOGGERS } = await load('MoreTweaks.js')
const { BLOATWARE_LIST } = await load('AppManagerEngine.js')
const { DNS_PRESETS } = await load('DnsEngine.js')
const { MANAGED_SERVICES } = await load('ServicesEngine.js')
const { WINDOWS_FEATURES, PANELS } = await load('WindowsToolsEngine.js')
const text = Object.fromEntries(['pt-BR', 'en-US'].map((l) => [l, JSON.parse(fs.readFileSync(`rust/core/assets/i18n/${l}.json`, 'utf8'))]))

const PFW = '%ProgramW6432%\\LogiDownloadAssistant'
const START = { auto: '2|0', 'delayed-auto': '2|1', demand: '3|0' }
const LAST_ACCESS = ['lastaccess', '2147483649', '2147483650']
// [piece, value to set, value of a standard Windows (used when DarkHub did not record the previous one; null: unknown)]
const PIECES = {
  'tweak:disableHibernation': [['hibernate', '0', '1']],
  'tweak:disableStoreSearchResults': [['deny:%LOCALAPPDATA%\\Packages\\Microsoft.WindowsStore_8wekyb3d8bbwe\\LocalState\\store.db', 'denied', 'open']],
  'tweak:blockPeripheralBloat': [['denydir:%SystemRoot%\\Installer\\Razer', 'denied', 'open'], [`denydir:${PFW}`, 'denied', 'open']],
  'tweak:disableReservedStorage': [['reservedstorage', 'Disabled', 'Enabled']],
  'tweak:legacyBootMenu': [['bcd:bootmenupolicy', 'Legacy', 'Standard']],
  'tweak:disableTelemetryTasks': TELEMETRY_TASKS.map(([p, n]) => [`task:${p}${n}`, 'off', 'on']),
  'optimizer:powerPlanHighPerformance': [['power', 'high', 'balanced']],
  'optimizer:powerPlanUltimate': [['power', 'ultimate', 'balanced']],
  'optimizer:powerPlanBalanced': [['power', 'balanced', 'balanced']],
  'optimizer:disableServices': MANAGED_SERVICES.map((s) => [`service:${s.name}`, '4', START[s.fallback]]),
  'optimizer:disableCoreIsolation': [LAST_ACCESS],
  'optimizer:kernelExtreme': [LAST_ACCESS, ['bcd:disabledynamictick', 'Yes', '']],
  'optimizer:timerTuning': [['bcd:disabledynamictick', 'Yes', '']],
  'optimizer:networkExtreme': [['tcp:rsc', 'disabled', 'enabled'], ['tcp:rss', 'enabled', 'enabled']],
  'optimizer:removeCapabilities': [...['OneCoreUAP.OneSync', 'App.Support.QuickAssist', 'Hello.Face.18967', 'Hello.Face.Migration.18967', 'Hello.Face.20134', 'Microsoft.Windows.WordPad'].map((n) => [`capability:${n}`, 'NotPresent', null]), ['feature:Recall', 'Disabled', null]]
}
// rows and pieces that depend on the machine, resolved in catalog.rs
const DYNAMIC = { 'tweak:svchostGrouping': 'svchost', 'tweak:disableAutoLoggers': 'existing', 'optimizer:advancedNetwork': 'nics', 'optimizer:cpuUnpark': 'cpu', 'optimizer:msiMode': 'msi' }
// the netsh step of this one only anticipates the restart that the policy needs anyway
const POLICY_ONLY = ['tweak:disableTeredo']
const ROWS = {
  'tweak:disableAutoLoggers': TELEMETRY_AUTOLOGGERS.map((n) => [`HKLM\\SYSTEM\\CurrentControlSet\\Control\\WMI\\Autologger\\${n}`, 'Start', 'REG_DWORD', '0', '1']),
  'optimizer:advancedNetwork': [['HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\Psched', 'NonBestEffortLimit', 'REG_DWORD', '0', null]]
}
const LIVE = { 'tweak:ntpPool': ['w32time'], mouse: ['mouse'], stickykeys: ['stickykeys'], keyboard: ['keyboard'] }
const ACTIONS = ['flushDns', 'cleanTemp', 'optimizeRAM', 'powerPlanRestore', 'optimizeAudioLatency', 'deepCleanOneDrive'].map((x) => `optimizer:${x}`)
const RISK = { low: 'safe', medium: 'moderate', high: 'advanced' }

// what the shared texts have only in Portuguese
const EN = {
  'optimizer:powerPlanUltimate.name': 'Power Plan: Ultimate Performance',
  'optimizer:powerPlanUltimate.desc': 'Turns on the Ultimate Performance plan (hidden, created on demand). Removes every power saving; meant for desktops. The previous plan is remembered and can be restored.',
  'optimizer:powerPlanRestore.name': 'Power Plan: Restore previous',
  'optimizer:powerPlanRestore.desc': 'Goes back to the power plan that was active before DarkHub switched it. With no plan remembered, applies Balanced.',
  'tweak:disableLocation.warning': 'Turns off local weather and maps, automatic time zone and "Find my device".',
  'tweak:setUtcTime.warning': 'Only for dual boot with Linux: on a Windows-only PC the clock will be wrong after a restart.',
  'tweak:disableIPv6.warning': 'May break features that need IPv6 (Xbox party chat, DirectAccess, some VPNs). "Prefer IPv4" is the better choice.',
  'tweak:s3Sleep.warning': 'If the firmware has no S3, the "Sleep" option disappears until you undo this.',
  'tweak:rdpUnsignedNoWarning.warning': 'Fake .rdp files are used in e-mail scams. Apply it only if you often open .rdp files of your own.',
  'tweak:usbNoPowerDrainRecovery.warning': 'The protection exists for a reason: if the device really has a short circuit, the port will not be turned off.',
  'tweak:disableFindMyDevice.warning': 'On laptops, without this feature the device cannot be located through the Microsoft account if it is lost or stolen.'
}
const texts = (kind, id, title, desc, warn) => {
  const base = `optimizer.audit.${kind}.${id}.`
  const out = {}
  for (const [field, key, js] of [['title', kind === 'op' ? 'name' : 'title', title], ['desc', 'desc', desc], ['warning', 'warning', warn]]) {
    if (!js) continue
    const [pt, en] = ['pt-BR', 'en-US'].map((l) => text[l][base + key])
    if (pt && en) continue
    const mine = en ?? EN[`${id}.${key}`] ?? EN[`${id.replace('optimizer:', 'tweak:')}.${key}`]
    if (!mine) throw new Error(`no English text: ${base + key}`)
    out[field] = [pt ?? js, mine]
  }
  return out
}
const same = (a, b) => a.key === b.key && (a.name ?? '') === (b.name ?? '')
const rows = (t) => (t.templateChanges ?? t.changes ?? []).map((c) => {
  const back = (t.templateRevert ?? t.revertChanges ?? []).find((r) => !r.deleteKey && same(c, r))
  return [c.key, c.name ?? '', c.type, c.data, back && !back.deleteValue ? back.data : null]
})
const flags = (o) => Object.fromEntries(Object.entries(o).filter(([, v]) => v && (!Array.isArray(v) || v.length)))

const items = []
for (const t of [...deep.deepTweaks, ...Object.values(deep.internalGroups)]) {
  const known = PIECES[t.id] || DYNAMIC[t.id] || t.gpu || t.serviceTargets || LIVE[t.id] || POLICY_ONLY.includes(t.id)
  if ((t.commands || t.statusOnly) && !known) throw new Error(`${t.id}: command tweak without a declaration here`)
  items.push(flags({
    id: t.id, category: t.category, risk: RISK[t.risk], admin: t.requiresAdmin, reboot: t.requiresReboot, security: t.securityRelated,
    recommended: t.recommended, explorer: t.explorerRestart, relogin: t.needsRelogin, live: LIVE[t.id] ?? LIVE[t.liveAction],
    min_build: t.minBuild, max_build: t.maxBuild, conflicts: t.conflictsWith, group: t.internal,
    rows: ROWS[t.id] ?? rows(t), reset_keys: (t.revertChanges ?? []).filter((r) => r.deleteKey).map((r) => r.key),
    pieces: PIECES[t.id], dynamic: DYNAMIC[t.id] ?? (t.onlyExistingKeys ? 'existing' : undefined), gpu: t.gpu, services: t.serviceTargets,
    ...(t.internal ? {} : texts('tweak', t.id, t.title, t.description, t.warning))
  }))
}
for (const o of service.operations.values()) {
  if (o.id.startsWith('optimizer:revert:')) continue // every item here knows how to undo itself
  if (!(PIECES[o.id] || DYNAMIC[o.id] || o.tweakIds?.length || ACTIONS.includes(o.id))) throw new Error(`${o.id}: operation without a declaration here`)
  items.push(flags({
    id: o.id, category: o.category, risk: o.risk, admin: o.requiresAdmin, reboot: o.requiresReboot, security: o.securityRelated,
    uses: o.tweakIds, rows: ROWS[o.id], pieces: PIECES[o.id], dynamic: DYNAMIC[o.id], action: ACTIONS.includes(o.id),
    ...texts('op', o.id, o.name, o.description, o.warning)
  }))
}
const out = {
  items,
  profiles: Object.values(service.profiles).map((p) => ({ id: p.id, risk: p.risk, items: p.tweakIds })),
  bloatware: BLOATWARE_LIST.map((b) => [b.id, b.name]),
  dns: DNS_PRESETS.map((d) => [d.name, d.primary, d.secondary, d.trusted]),
  features: WINDOWS_FEATURES.map((f) => [f.id, f.capability ? 'capability' : 'feature', f.names ?? [f.capability]]),
  panels: Object.entries(PANELS).map(([id, [exe, args]]) => [id, exe, args])
}
fs.writeFileSync('rust/crates/optimizer/src/catalog.json', JSON.stringify(out, null, 1).replace(/\n\s{4,}/g, ' ').replace(/\n\s*(\]|\})(?=,?\n {3}")/g, ' $1') + '\n')
console.log(items.length, 'items')
fs.rmSync(process.env.APPDATA, { recursive: true, force: true })
process.exit(0)
