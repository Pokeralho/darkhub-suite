# --- lines from 60 ---
  it('a GPU without any driver (not identified yet) still shows its vendor and needs a driver', () => {
    const a = D.normalizeAdapter({ name: 'Controlador de vídeo', pnpId: 'PCI\VEN_10DE&DEV_2D05&SUBSYS_53711462\1', status: 'Error', problem: 'code 28', noDriver: true });
    expect(a).toMatchObject({ vendor: 'nvidia', noDriver: true, genericDriver: true, model: 'Placa NVIDIA (sem driver instalado)' });
    expect(D.normalizeAdapter({ name: 'Controlador de vídeo', pnpId: 'PCI\VEN_1AF4&DEV_1050\1', noDriver: true }).model).toBe('Controlador de vídeo (sem driver instalado)');
# --- lines from 180 ---
describe('DriverCenter board partner', () => {
  it('reads the board maker from the PCI subsystem vendor id', () => {
    expect(D.boardPartnerFromPnpId('PCI\VEN_10DE&DEV_2D05&SUBSYS_53711462&REV_A1\4&1C5D7D4&0&0009')).toBe('MSI');
    expect(D.boardPartnerFromPnpId('PCI\VEN_1002&DEV_73EF&SUBSYS_E445174B&REV_C1')).toBe('Sapphire');
    expect(D.normalizeAdapter({ name: 'NVIDIA GeForce RTX', pnpId: 'PCI\VEN_10DE&DEV_2D05&SUBSYS_88811043' }).boardPartner).toBe('ASUS');
  });
  it('returns null for unknown or missing subsystem ids (never guesses)', () => {
    expect(D.boardPartnerFromPnpId('PCI\VEN_10DE&DEV_2D05&SUBSYS_12349999')).toBeNull();
    expect(D.boardPartnerFromPnpId('ROOT\BasicDisplay')).toBeNull();
  });
});
