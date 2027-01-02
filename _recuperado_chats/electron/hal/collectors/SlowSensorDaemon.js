import cp from 'node:child_process';
import { EventEmitter } from 'node:events';
import Logger from '../../services/LoggerService.js';
import { encodePowerShellScript } from '../../services/PowerShellRunner.js';

/**
 * SlowSensorDaemon — métricas de baixa frequência, isoladas do caminho crítico.
 *
 * ================== POR QUE UM SEGUNDO PROCESSO ==================
 * Algumas leituras são inerentemente lentas e BLOQUEARIAM o loop de 1 s se
 * ficassem no mesmo processo. Medições nesta máquina:
 *
 *   Get-PhysicalDisk (provedor Storage Management) ......... ~7100 ms (!)
 *   Get-StorageReliabilityCounter (todos os discos) ......... ~690 ms
 *   Get-Process ............................................. ~140 ms
 *   Zonas térmicas ACPI ..................................... ~117 ms
 *   [System.IO.DriveInfo]::GetDrives() ....................... ~34 ms
 *
 * Numa versão intermediária desta refatoração, `Get-PhysicalDisk` no mesmo loop
 * fez o daemon emitir UMA única amostra em 8 segundos em vez de 8 — os gráficos
 * ficariam congelados. Com os processos separados, uma pausa de 7 s aqui não
 * afeta disco/rede/latência/GPU, que continuam fluindo a cada 1 s.
 *
 * A GPU saiu daqui: era uma query WMI de ~540 ms a cada 5 s e agora é lida por
 * contador PDH no FastSensorDaemon, por uma fração do custo.
 *
 * As emissões usam `[Console]::Out.WriteLine` porque `Write-Host` sob
 * `-NonInteractive` passa pelo information stream e é serializado em CLIXML no
 * stderr, duplicando cada linha e poluindo o log.
 *
 * Emite: `procs`, `storage`, `thermalZones`, `hwmonTemps`, `diskTemps`.
 */
class SlowSensorDaemon extends EventEmitter {
  constructor() {
    super();
    this.process = null;
    this.buffer = '';
    this._stopped = true;
    this._restarting = false;
    this._restartDelay = 10000;

    // Cadências em segundos.
    this.procsEvery = 5;
    this.tempsEvery = 15;
    this.storageEvery = 30;
    // Muito espaçado: é a leitura mais cara de todas (~7 s no primeiro acesso).
    this.diskTempsEvery = 120;
  }

  _buildScript() {
    return [
      "$ErrorActionPreference = 'SilentlyContinue'",
      "$ProgressPreference = 'SilentlyContinue'",
      '[System.Threading.Thread]::CurrentThread.CurrentCulture = [System.Globalization.CultureInfo]::InvariantCulture',

      '$out = [System.Console]::Out',
      'function Emit($o) {',
      '  $out.WriteLine(($o | ConvertTo-Json -Compress -Depth 5))',
      '  $out.Flush()',
      '}',

      `$procsEvery = ${this.procsEvery}`,
      `$tempsEvery = ${this.tempsEvery}`,
      `$storageEvery = ${this.storageEvery}`,
      `$diskTempsEvery = ${this.diskTempsEvery}`,

      // ── Detecção de capacidades (feita uma vez, de forma preguiçosa) ─────
      // Sondar um namespace inexistente gera erro e custa alguns segundos.
      // Fazer isso antes do loop atrasaria a primeira amostra de processos e
      // armazenamento, então a sondagem só acontece no primeiro tick de
      // temperaturas — quando o dado é realmente necessário.
      '$ohmNamespace = $null',
      '$ohmProbed = $false',

      '$cores = [Environment]::ProcessorCount',
      'if ($cores -lt 1) { $cores = 1 }',
      '$prevCpu = @{}',
      '$prevStamp = [DateTime]::UtcNow',

      '$tick = 0',
      'while ($true) {',
      '  $tick++',

      // ── Processos ────────────────────────────────────────────────────────
      // O percentual de CPU vem do delta de TotalProcessorTime entre amostras.
      // Só são materializados objetos para os tops (e não para os ~340
      // processos), porque criar PSCustomObject é a parte cara aqui.
      '  if (($tick % $procsEvery) -eq 1) {',
      '    try {',
      '      $procs = Get-Process',
      '      $now = [DateTime]::UtcNow',
      '      $dt = ($now - $prevStamp).TotalSeconds',
      '      if ($dt -le 0) { $dt = 1 }',
      '      $curCpu = @{}',
      '      $pct = @{}',
      '      $byId = @{}',
      '      foreach ($p in $procs) {',
      '        $id = $p.Id',
      '        $byId[$id] = $p',
      '        $cpuSec = 0.0',
      '        try { $cpuSec = $p.TotalProcessorTime.TotalSeconds } catch {}',
      '        $curCpu[$id] = $cpuSec',
      '        $val = 0.0',
      '        if ($prevCpu.ContainsKey($id)) {',
      '          $delta = $cpuSec - $prevCpu[$id]',
      '          if ($delta -gt 0) { $val = [Math]::Round((($delta / $dt) / $cores) * 100, 1) }',
      '          if ($val -gt 100) { $val = 100 }',
      '        }',
      '        $pct[$id] = $val',
      '      }',
      '      $prevCpu = $curCpu',
      '      $prevStamp = $now',

      '      $topCpuIds = @($pct.GetEnumerator() | Sort-Object -Property Value -Descending | Select-Object -First 15 | ForEach-Object { $_.Key })',
      '      $topMemProcs = @($procs | Sort-Object -Property WorkingSet64 -Descending | Select-Object -First 15)',

      '      $topCpu = New-Object System.Collections.ArrayList',
      '      foreach ($id in $topCpuIds) {',
      '        $p = $byId[$id]',
      '        if ($null -eq $p) { continue }',