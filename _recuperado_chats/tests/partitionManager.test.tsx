import { describe, it, expect, beforeEach, vi } from 'vitest'
import { render, screen, cleanup } from '@testing-library/react'
import React from 'react'
import { I18nProvider } from '../src/i18n/I18nProvider'
import PartitionManager, { layoutOf } from '../src/components/recovery/PartitionManager'
import type { PartitionDisk, PartitionEntry } from '../src/global'

const MIB = 1024 ** 2
const part = (over: Partial<PartitionEntry>): PartitionEntry => ({
  number: 1, offset: MIB, size: 100 * MIB, role: 'basic', letter: 'E', mountPaths: [], isBoot: false, isSystem: false, isActive: false,
  isHidden: false, fileSystem: 'NTFS', label: 'Dados', free: 10 * MIB, volumePath: null, bitlocker: 'off', hasPagefile: false, isWindows: false, ...over
})
const disk = (over: Partial<PartitionDisk> = {}): PartitionDisk => ({
  number: 2, name: 'USB Disk', serial: 'S', uniqueId: 'U', bus: 'USB', style: 'GPT', size: 1000 * MIB, sectorSize: 512, isBoot: false, isSystem: false,
  isOffline: false, isReadOnly: false, isClustered: false, partitions: [part({})], free: [{ offset: 101 * MIB, size: 898 * MIB }], ...over
})
const mount = (disks: PartitionDisk[], diskNumber: number | null = 2, elevated = true) => {
  ;(window as any).darkhub = { recovery: { partitionList: vi.fn(async () => ({ ok: true, elevated, disks })) } }
  return render(<I18nProvider><PartitionManager diskNumber={diskNumber} /></I18nProvider>)
}

describe('Partition tab', () => {
  beforeEach(() => { cleanup(); localStorage.clear() })

  it('orders partitions and free space on the map', () => {
    const items = layoutOf(disk())
    expect(items.map((i) => i.kind)).toEqual(['ntfs', 'unallocated'])
    expect(items[0]).toMatchObject({ index: 1, start_lba: 2048, label: 'E:' })
  })

  it('lists the partitions of the chosen disk', async () => {
    mount([disk()])
    expect(await screen.findByText('NTFS')).toBeTruthy()
    expect(screen.getByText('USB Disk')).toBeTruthy()
  })

  it('warns that a system disk stays read-only', async () => {
    mount([disk({ isSystem: true })])
    expect(await screen.findByText(/read-only|só para leitura/)).toBeTruthy()
  })

  it('explains why BitLocker is unknown without administrator rights', async () => {
    mount([disk({ partitions: [part({ bitlocker: 'unknown' })] })], 2, false)
    expect(await screen.findByText(/BitLocker (state|não)|estado do BitLocker/)).toBeTruthy()
  })

  it('refuses image files', () => {
    mount([], null)
    expect(screen.getByText(/image files|arquivos de imagem/)).toBeTruthy()
  })
})
