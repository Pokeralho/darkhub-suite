/** State of a polled sensor on the Dashboard: still waiting, failed, not available on this PC, or a number. */
export type Reading = 'pending' | 'error' | 'unavailable' | number;

/**
 * `group` is one block of the hardware snapshot ({ status, timestamp, values }) and `value` the number read from it.
 * Blocks start with timestamp 0; once one arrives, a missing value means the sensor is not there (a skeleton would never end).
 */
export function readSensor(group: { status?: string; timestamp?: number } | null | undefined, value: unknown): Reading {
  if (group?.status === 'Error') return 'error';
  if (group?.status === 'OK' && value !== null && value !== undefined && value !== '' && Number.isFinite(Number(value))) return Number(value);
  return group?.timestamp ? 'unavailable' : 'pending';
}

export const numberOf = (r: Reading): number | null => (typeof r === 'number' ? r : null);
