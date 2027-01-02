// Partitioning (Disk Studio): the Windows Storage module's view of disks, partitions and volumes. This file only
// READS. Partition numbers here are the ones Windows uses; they can differ from the slot numbers of the Rust engine
// (`inspect`), so anything that acts on a partition must take its number from this listing.
import { runPowerShell } from '../PowerShellRunner.js'

const GIB = 1024 ** 3
const MIB = 1024 ** 2
/** Gaps smaller than this are alignment leftovers, not usable free space. */
export const MIN_FREE_BYTES = 8 * MIB

const GPT_ROLES = {
  'c12a7328-f81f-11d2-ba4b-00a0c93ec93b': 'esp',
  'e3c9e316-0b5c-4db8-817d-f92df00215ae': 'msr',
  'de94bba4-06d1-4d40-a16a-bfd50179d6ac': 'recovery',
  'ebd0a0a2-b9e5-4433-87c0-68b6b72699c7': 'basic',
  '5808c8aa-7e8f-42e0-85d2-e1e90434cfb3': 'dynamic',
  'af9b60a0-1431-4f62-bc68-3311714a69ad': 'dynamic',
  'e75caf8f-f680-4cee-afa3-b001e56efc2d': 'spaces',
  '0fc63daf-8483-4772-8e79-3d69d8477de4': 'linux',
  '0657fd6d-a4ab-43c4-84e5-0933c84b4f4f': 'linux',
  'e6d6d379-f507-44c2-a23c-238f2a3df928': 'linux',
  '4f68bce3-e8cd-4db1-96e7-fbcaf984b709': 'linux'
}
const MBR_ROLES = { 5: 'extended', 15: 'extended', 66: 'dynamic', 39: 'recovery', 131: 'linux', 130: 'linux', 142: 'linux', 239: 'esp' }

/** What a partition is for. Anything not recognised is 'unknown', and later stages must treat that as protected. */
export function partitionRole({ gptType, mbrType }) {
  if (gptType) return GPT_ROLES[String(gptType).replace(/[{}]/g, '').toLowerCase()] ?? 'unknown'
  if (mbrType === null || mbrType === undefined) return 'unknown'
  return MBR_ROLES[Number(mbrType)] ?? 'basic'
}

/** WMI ConversionStatus 0 = fully decrypted. A suspended volume has ProtectionStatus 0 but is still encrypted. */
export function bitlockerState(row) {
  if (!row) return 'unknown'
  return Number(row.conversion) === 0 && Number(row.protection) === 0 ? 'off' : 'on'
}

/** Free gaps of a disk, from the end of the first MiB to the last usable byte. */
export function freeGaps(partitions, diskSize, style) {
  const start = MIB
  const end = style === 'GPT' ? diskSize - MIB : diskSize
  const gaps = []
  let cursor = start
  for (const p of [...partitions].sort((a, b) => a.offset - b.offset)) {
    if (p.offset > cursor) gaps.push({ offset: cursor, size: p.offset - cursor })
    cursor = Math.max(cursor, p.offset + p.size)
  }
  if (end > cursor) gaps.push({ offset: cursor, size: end - cursor })
  return gaps.filter((g) => g.size >= MIN_FREE_BYTES)
}

const asList = (v) => (Array.isArray(v) ? v : v === null || v === undefined ? [] : [v])
const letterOf = (v) => {
  const s = String(v ?? '').trim().toUpperCase()
  return /^[A-Z]$/.test(s) ? s : null
}

/** Raw rows from LIST_SCRIPT -> disks with their partitions, in disk-number order. */
export function shapeListing(raw) {
  const volumes = asList(raw.volumes)
  const encryption = new Map(asList(raw.encryption).map((e) => [String(e.path).toLowerCase(), e]))
  const pagefiles = new Set(asList(raw.pagefiles).map((p) => String(p).toUpperCase()))
  const systemLetter = letterOf(raw.systemDrive)
  const parts = asList(raw.partitions)

  const disks = asList(raw.disks).map((d) => {
    const style = String(d.style || 'Unknown')
    const partitions = parts.filter((p) => p.disk === d.number).map((p) => {
      const accessPaths = asList(p.accessPaths).map(String)
      const volumePath = accessPaths.find((a) => /^\\\\\?\\Volume\{/i.test(a)) ?? null
      const vol = volumePath ? volumes.find((v) => String(v.path).toLowerCase() === volumePath.toLowerCase()) : null
      const letter = letterOf(p.letter)
      return {
        number: p.number,
        offset: p.offset,
        size: p.size,
        role: partitionRole(p),
        letter,
        mountPaths: accessPaths.filter((a) => a !== volumePath && !/^[A-Za-z]:\\$/.test(a)),
        isBoot: !!p.isBoot,
        isSystem: !!p.isSystem,
        isActive: !!p.isActive,
        isHidden: !!p.isHidden,
        fileSystem: vol?.fs || null,
        label: vol?.label || '',
        free: vol ? vol.free : null,
        volumePath,
        bitlocker: !vol ? 'none' : raw.encryptionRead ? bitlockerState(encryption.get(String(vol.path).toLowerCase())) : 'unknown',
        hasPagefile: !!letter && pagefiles.has(letter),
        isWindows: !!letter && letter === systemLetter
      }
    }).sort((a, b) => a.offset - b.offset)
    return {
      number: d.number,
      name: String(d.name || '').trim(),
      serial: String(d.serial || '').trim(),
      uniqueId: String(d.uniqueId || ''),
      bus: String(d.bus || ''),
      style,
      size: d.size,
      sectorSize: d.sectorSize || 512,
      isBoot: !!d.isBoot,
      isSystem: !!d.isSystem,
      isOffline: !!d.isOffline,
      isReadOnly: !!d.isReadOnly,
      isClustered: !!d.isClustered,
      partitions,
      free: freeGaps(partitions, d.size, style)
    }
  }).sort((a, b) => a.number - b.number)
  return { elevated: !!raw.elevated, disks }
}

/** No input reaches this script. BitLocker is read through WMI because the cmdlet is missing from some builds. */
export const LIST_SCRIPT = `
$ErrorActionPreference = 'Stop'
$id = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$enc = @(); $encRead = $false
try {
  $enc = @(Get-CimInstance -Namespace 'root\\cimv2\\security\\microsoftvolumeencryption' -ClassName Win32_EncryptableVolume | ForEach-Object {
    [pscustomobject]@{ path = $_.DeviceID; protection = [int]$_.ProtectionStatus; conversion = [int]$_.ConversionStatus }
  })
  $encRead = $true
} catch { }
$pf = @()
try { $pf = @(Get-CimInstance Win32_PageFileUsage | ForEach-Object { ([string]$_.Name).Substring(0, 1) }) } catch { }
[pscustomobject]@{
  elevated = $id.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
  systemDrive = ([string]$env:SystemDrive).Substring(0, 1)
  encryptionRead = $encRead
  encryption = $enc
  pagefiles = $pf
  disks = @(Get-Disk | ForEach-Object {
    [pscustomobject]@{
      number = [int]$_.Number; name = $_.FriendlyName; serial = $_.SerialNumber; uniqueId = $_.UniqueId; bus = [string]$_.BusType
      style = [string]$_.PartitionStyle; size = [double]$_.Size; sectorSize = [int]$_.LogicalSectorSize
      isBoot = [bool]$_.IsBoot; isSystem = [bool]$_.IsSystem; isOffline = [bool]$_.IsOffline
      isReadOnly = [bool]$_.IsReadOnly; isClustered = [bool]$_.IsClustered
    }
  })
  partitions = @(Get-Partition | ForEach-Object {
    [pscustomobject]@{
      disk = [int]$_.DiskNumber; number = [int]$_.PartitionNumber; offset = [double]$_.Offset; size = [double]$_.Size
      letter = [string]$_.DriveLetter; gptType = $_.GptType; mbrType = $_.MbrType; accessPaths = @($_.AccessPaths)
      isBoot = [bool]$_.IsBoot; isSystem = [bool]$_.IsSystem; isActive = [bool]$_.IsActive; isHidden = [bool]$_.IsHidden
    }
  })
  volumes = @(Get-Volume | ForEach-Object {
    [pscustomobject]@{ path = $_.Path; fs = [string]$_.FileSystemType; label = $_.FileSystemLabel; free = [double]$_.SizeRemaining }
  })
} | ConvertTo-Json -Compress -Depth 4`

export class PartitionService {
  constructor({ powershell = runPowerShell } = {}) {
    this.powershell = powershell
  }

  async list() {
    const r = await this.powershell(LIST_SCRIPT, { timeoutMs: 60000, trim: true })
    try {
      return { ok: true, ...shapeListing(JSON.parse(r.stdout)) }
    } catch {
      return { ok: false, error: (r.stderr || 'Não foi possível ler os discos.').trim() }
    }
  }
}

export { GIB }
export default PartitionService
