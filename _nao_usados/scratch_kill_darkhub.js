import ElevationHelper from './electron/services/optimizer/ElevationHelper.js';

async function main() {
  console.log('Stopping DarkHub processes via ElevationHelper...');
  const res = await ElevationHelper.runElevatedPowerShell('Stop-Process -Name DarkHub -Force -ErrorAction SilentlyContinue; Stop-Process -Id 16448, 13380 -Force -ErrorAction SilentlyContinue');
  console.log('Result:', res);
}

main().catch(console.error);
