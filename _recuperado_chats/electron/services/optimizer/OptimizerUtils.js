// Pure helpers shared by the optimizer engines. No Electron / no OS access here,
// so everything in this file is unit-testable on any platform.

/**
 * PowerShell single-quoted literal (safe for any string). PowerShell also treats the
 * typographic quotes U+2018-U+201B as single-quote delimiters, so each of them is
 * doubled too (a doubled quote of any variant is a literal quote inside the string).
 */
export function psQuote(value) {
  return `'${String(value ?? '').replace(/['\u2018\u2019\u201A\u201B]/g, '$&$&')}'`;
}

export const HIVES = {
  HKCU: { ps: 'CurrentUser', native: 'HKEY_CURRENT_USER' },
  HKLM: { ps: 'LocalMachine', native: 'HKEY_LOCAL_MACHINE' },
  HKCR: { ps: 'ClassesRoot', native: 'HKEY_CLASSES_ROOT' },
  HKU: { ps: 'Users', native: 'HKEY_USERS' }
};

/** Splits "HKLM\\SOFTWARE\\X" into { hive: 'HKLM', sub: 'SOFTWARE\\X' }. Returns null when invalid. */
export function splitRegKey(key) {
  const m = /^(HKCU|HKLM|HKCR|HKU)(?:\\(.*))?$/i.exec(String(key || '').trim());
  if (!m) return null;
  const sub = (m[2] || '').replace(/\\+$/, '');
  if (/[\r\n\0]/.test(sub) || sub.includes('\\\\')) return null;
  return { hive: m[1].toUpperCase(), sub };
}

export function isUserHiveKey(key) {
  return splitRegKey(key)?.hive === 'HKCU';
}

const KIND_BY_TYPE = {
  REG_DWORD: 'DWord',
  REG_QWORD: 'QWord',
  REG_SZ: 'String',
  REG_EXPAND_SZ: 'ExpandString',
  REG_BINARY: 'Binary',
  REG_MULTI_SZ: 'MultiString'
};
const TYPE_BY_KIND = Object.fromEntries(Object.entries(KIND_BY_TYPE).map(([t, k]) => [k.toLowerCase(), t]));

export function typeToKind(type) {
  return KIND_BY_TYPE[String(type || 'REG_SZ').toUpperCase()] || null;
}
export function kindToType(kind) {
  return TYPE_BY_KIND[String(kind || '').toLowerCase()] || null;
}

/** DWORD helper: accepts '0x1', '1', 1, -1 ('0xffffffff') and returns the unsigned number. */
export function parseDwordLike(data) {
  if (typeof data === 'number') return data >>> 0;
  const s = String(data ?? '').trim();
  if (/^0x[0-9a-f]+$/i.test(s)) return Number.parseInt(s, 16) >>> 0;
  if (/^-?\d+$/.test(s)) return Number.parseInt(s, 10) >>> 0;
  return Number.NaN;
}

export function parseBinaryLike(data) {
  if (Array.isArray(data)) return data.map((n) => Number(n) & 0xff);
  const s = String(data ?? '').replace(/[^0-9a-f]/gi, '');
  const out = [];
  for (let i = 0; i + 1 < s.length; i += 2) out.push(Number.parseInt(s.slice(i, i + 2), 16));
  return out;
}

/** Canonical string used to compare registry values regardless of how they were read. */
export function canonicalRegValue(type, data) {
  const t = String(type || 'REG_SZ').toUpperCase();
  if (t === 'REG_DWORD') {
    const n = parseDwordLike(data);
    return Number.isNaN(n) ? `nan:${String(data)}` : String(n);
  }
  if (t === 'REG_QWORD') {
    try {
      const s = String(data ?? '').trim();
      return BigInt(/^0x/i.test(s) ? s : s || '0').toString();
    } catch {
      return `nan:${String(data)}`;
    }
  }
  if (t === 'REG_BINARY') return parseBinaryLike(data).map((b) => b.toString(16).padStart(2, '0')).join('');
  if (t === 'REG_MULTI_SZ') return Array.isArray(data) ? data.join('|') : String(data ?? '');
  return String(data ?? '');
}

/**
 * Does the value read from the system (current = { exists, kind|type, value|data }) match the desired change?
 */
export function regValueMatches(change, current) {
  if (!current || !current.exists) return false;
  const type = String(change.type || 'REG_SZ').toUpperCase();
  const curType = current.type || kindToType(current.kind) || type;
  // REG_SZ vs REG_EXPAND_SZ are interchangeable for our purposes; DWORD vs string must not match.
  const sameFamily = (a, b) => a === b || (['REG_SZ', 'REG_EXPAND_SZ'].includes(a) && ['REG_SZ', 'REG_EXPAND_SZ'].includes(b));
  if (!sameFamily(type, String(curType).toUpperCase())) return false;
  const raw = current.value !== undefined ? current.value : current.data;
  return canonicalRegValue(type, raw) === canonicalRegValue(type, change.data);
}

const NAME_OK = /^[^\r\n\0]{0,260}$/;
const KEY_OK = /^[^\r\n\0]{1,1000}$/;
/** Static validation of a registry change definition (defence in depth for persisted snapshots). */
export function validateChange(change) {
  if (!change || typeof change !== 'object') return false;
  if (!KEY_OK.test(String(change.key || '')) || !splitRegKey(change.key)) return false;
  if (change.name !== undefined && !NAME_OK.test(String(change.name))) return false;
  if (change.deleteKey || change.deleteKeyIfEmpty) return true;
  if (change.deleteValue) return true;
  return typeToKind(change.type || 'REG_SZ') !== null;
}

/** PowerShell expression for the value to be written (all literals are quoted/escaped). */
export function psValueLiteral(type, data) {
  const t = String(type || 'REG_SZ').toUpperCase();
  if (t === 'REG_DWORD') {
    const u = parseDwordLike(data);
    const n = Number.isNaN(u) ? 0 : u;
    return `[BitConverter]::ToInt32([BitConverter]::GetBytes([uint32]${n}),0)`;
  }
  if (t === 'REG_QWORD') {
    let b = 0n;
    try { b = BigInt(String(data ?? '0').trim() || '0'); } catch { b = 0n; }
    return `[int64]${b.toString()}`;
  }
  if (t === 'REG_BINARY') return `[byte[]]@(${parseBinaryLike(data).join(',')})`;
  if (t === 'REG_MULTI_SZ') {
    const arr = Array.isArray(data) ? data : String(data ?? '').split('|').filter(Boolean);
    return `[string[]]@(${arr.map(psQuote).join(',')})`;
  }
  return psQuote(data ?? '');
}

/**
 * Builds a PowerShell script (ASCII only) that applies registry operations through the .NET registry API
 * (64-bit view, no reg.exe, no quoting problems) and prints one `DHRES|<index>|ok` / `DHRES|<index>|fail|<msg>` line per op.
 * op: { key, name?, type?, data?, deleteKey?, deleteValue? }
 */
export function buildRegistryScript(ops) {
  const lines = [
    "$ErrorActionPreference = 'Stop'",
    'function DH-Open([string]$hive, [bool]$create, [string]$sub, [bool]$writable) {',
    "  $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]$hive, [Microsoft.Win32.RegistryView]::Registry64)",
    '  if ($create) { return $base.CreateSubKey($sub) }',
    '  return $base.OpenSubKey($sub, $writable)',
    '}'
  ];
  ops.forEach((op, i) => {
    const parts = splitRegKey(op.key);
    if (!parts) {
      lines.push(`Write-Output 'DHRES|${i}|fail|invalid key'`);
      return;
    }
    if (!parts.sub) {
      lines.push(`Write-Output 'DHRES|${i}|fail|refusing to modify a registry hive root'`);
      return;
    }
    const hive = HIVES[parts.hive].ps;
    const sub = psQuote(parts.sub);
    const name = psQuote(op.name || '');
    let body;
    if (op.deleteKeyIfEmpty) {
      body = `$k = DH-Open '${hive}' $false ${sub} $false; if ($k) { $empty = ($k.ValueCount -eq 0 -and $k.SubKeyCount -eq 0); $k.Close(); if ($empty) { $b = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]'${hive}', [Microsoft.Win32.RegistryView]::Registry64); try { $b.DeleteSubKey(${sub}, $false) } finally { $b.Close() } } }`;
    } else if (op.deleteKey) {
      body = `$b = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]'${hive}', [Microsoft.Win32.RegistryView]::Registry64); try { $b.DeleteSubKeyTree(${sub}, $false) } finally { $b.Close() }`;
    } else if (op.deleteValue) {
      body = `$k = DH-Open '${hive}' $false ${sub} $true; if ($k) { try { $k.DeleteValue(${name}, $false) } finally { $k.Close() } }`;
    } else {
      const kind = typeToKind(op.type || 'REG_SZ');
      if (!kind) {
        lines.push(`Write-Output 'DHRES|${i}|fail|invalid type'`);
        return;
      }
      body = `$k = DH-Open '${hive}' $true ${sub} $true; try { $k.SetValue(${name}, ${psValueLiteral(op.type || 'REG_SZ', op.data)}, [Microsoft.Win32.RegistryValueKind]'${kind}') } finally { $k.Close() }`;
    }
    lines.push(`try { ${body}; Write-Output 'DHRES|${i}|ok' } catch { Write-Output ('DHRES|${i}|fail|' + (($_.Exception.Message -replace '[\\r\\n|]+',' '))) }`);
  });
  return lines.join('\r\n');
}

/** Builds the read-only batch script that reports the current value/kind of each entry as JSON. */
export function buildRegistryReadScript(entries) {
  const payload = JSON.stringify(entries.map((e) => ({ key: e.key, name: e.name || '' })));
  return [
    "$ErrorActionPreference = 'SilentlyContinue'",
    `$items = ConvertFrom-Json ${psQuote(payload)}`,
    '$out = @()',
    'foreach ($it in $items) {',
    "  $r = [ordered]@{ key = $it.key; name = $it.name; keyExists = $false; exists = $false; kind = $null; value = $null }",
    "  if ($it.key -match '^(HKCU|HKLM|HKCR|HKU)(\\\\(.*))?$') {",
    "    $hive = switch ($Matches[1].ToUpper()) { 'HKCU' { 'CurrentUser' } 'HKLM' { 'LocalMachine' } 'HKCR' { 'ClassesRoot' } default { 'Users' } }",
    '    $sub = $Matches[3]',
    '    try {',
    "      $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]$hive, [Microsoft.Win32.RegistryView]::Registry64)",
    '      $k = if ($sub) { $base.OpenSubKey($sub, $false) } else { $base }',
    '      if ($k) {',
    '        $r.keyExists = $true',
    '        $names = $k.GetValueNames()',
    '        if ($names -contains $it.name) {',
    '          $r.exists = $true',
    '          $r.kind = [string]$k.GetValueKind($it.name)',
    "          $v = $k.GetValue($it.name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)",
    "          if ($v -is [byte[]]) { $v = (($v | ForEach-Object { $_.ToString('x2') }) -join '') }",
    "          elseif ($v -is [string[]]) { $v = ($v -join '|') }",
    '          $r.value = $v',
    '        }',
    '        $k.Close()',
    '      }',
    '    } catch {}',
    '  }',
    '  $out += [pscustomobject]$r',
    '}',
    'ConvertTo-Json -InputObject @($out) -Compress'
  ].join('\r\n');
}

/** Parses the `DHRES|i|ok` marker lines. Returns Map<index, {ok, message}>. */
export function parseDhResults(stdout) {
  const map = new Map();
  for (const raw of String(stdout || '').split(/\r?\n/)) {
    const m = /^DHRES\|(\d+)\|(ok|fail)(?:\|(.*))?$/.exec(raw.trim());
    if (m) map.set(Number(m[1]), { ok: m[2] === 'ok', message: m[3] || '' });
  }
  return map;
}

/** Parses JSON emitted by the read script into Map<"KEY||name", entry>. */
export function parseRegistryReadOutput(stdout) {
  const text = String(stdout || '').trim();
  const map = new Map();
  if (!text) return map;
  let arr;
  try {
    arr = JSON.parse(text);
  } catch {
    const s = text.indexOf('[');
    const e = text.lastIndexOf(']');
    if (s < 0 || e <= s) return map;
    try { arr = JSON.parse(text.slice(s, e + 1)); } catch { return map; }
  }
  if (!Array.isArray(arr)) arr = [arr];
  for (const it of arr) {
    if (!it || typeof it.key !== 'string') continue;
    map.set(regEntryId(it.key, it.name), {
      key: it.key,
      name: it.name || '',
      keyExists: !!it.keyExists,
      exists: !!it.exists,
      kind: it.kind || null,
      type: it.kind ? kindToType(it.kind) : null,
      value: it.value === undefined ? null : it.value
    });
  }
  return map;
}

export function regEntryId(key, name) {
  return `${String(key).toLowerCase()}||${String(name || '').toLowerCase()}`;
}

/**
 * Turns a snapshot entry (what existed before the tweak) into the operation that restores it.
 * Legacy snapshots stored REG_DWORD data as "0x1" strings - handled by parseDwordLike.
 */
export function snapshotEntryToOps(entry) {
  if (!entry || !validateChange({ key: entry.key, name: entry.name, type: entry.type || 'REG_SZ', deleteValue: !entry.existed })) return [];
  if (!entry.existed) {
    // Remove the value; if the key did not exist before, also remove it when it ends up empty.
    const ops = [{ key: entry.key, name: entry.name || '', deleteValue: true }];
    if (entry.keyExisted === false) ops.push({ key: entry.key, deleteKeyIfEmpty: true });
    return ops;
  }
  const type = String(entry.type || kindToType(entry.kind) || 'REG_SZ').toUpperCase();
  return [{ key: entry.key, name: entry.name || '', type, data: entry.data }];
}