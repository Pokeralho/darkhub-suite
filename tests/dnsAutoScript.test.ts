import { describe, expect, it } from 'vitest';
import { dnsAutoScript } from '../electron/services/optimizer/OptimizerUtils.js';

describe('dnsAutoScript', () => {
  it('reads the IPv6 servers before the reset and puts them back after it', () => {
    const s = dnsAutoScript("Ether'net");
    expect(s).toContain("-Name 'Ether''net'");
    expect(s.indexOf('Tcpip6\\Parameters')).toBeLessThan(s.indexOf('-ResetServerAddresses'));
    expect(s.indexOf('-ResetServerAddresses')).toBeLessThan(s.indexOf('-ServerAddresses ($dhV6'));
  });
});
