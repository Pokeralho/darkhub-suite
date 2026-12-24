/**
 * Network cards for the hardware tab, from systeminformation.networkInterfaces(): real adapter names, connected ones
 * first, without loopback, virtual and Bluetooth PAN entries. speedMbps is null when Windows reports no link. Pure.
 */
export function describeNetworkAdapters(list) {
  return (Array.isArray(list) ? list : [])
    .filter((n) => n && !n.virtual && !n.internal && !/loopback|bluetooth/i.test(`${n.iface} ${n.ifaceName}`))
    .map((n) => ({ model: n.ifaceName || n.iface || '', mac: n.mac, type: n.type, up: n.operstate === 'up', speedMbps: Number(n.speed) > 0 ? Number(n.speed) : null }))
    .sort((a, b) => Number(b.up) - Number(a.up))
}
