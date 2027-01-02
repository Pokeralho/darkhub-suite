import { exec } from 'node:child_process';
import { promisify } from 'node:util';
import si from 'systeminformation';
import ElevationHelper from './ElevationHelper.js';
import { runPowerShell as runPowerShellShared } from '../PowerShellRunner.js';

const execAsync = promisify(exec);

class AppManagerEngine {
  constructor() {
    this.allowedStartupRegistryPaths = new Set([
      'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run',
      'HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Run',
      'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce',
      'HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce',
      'HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run'
    ]);
  }

  /**
   * Roda um script PowerShell não elevado via o runner compartilhado
   * (electron/services/PowerShellRunner.js), com timeout e -EncodedCommand
   * (evita os problemas de escaping de aspas do execAsync + -Command usado
   * anteriormente).
   */
  async runPowerShellJson(script, fallback = []) {
    try {
      const { code, stdout } = await runPowerShellShared(script, { timeoutMs: 15000, trim: true });
      if (code !== 0) return { data: fallback };
      return { data: JSON.parse(stdout || 'null') ?? fallback };
    } catch (e) {
      return { data: fallback };
    }
  }

  async runPowerShell(script) {
    try {
      const { code, stdout, stderr } = await runPowerShellShared(script, { timeoutMs: 15000, trim: true });
      return { code, stdout, stderr };
    } catch (e) {
      return { code: 1, stderr: e.message };
    }
  }

  async getStartupItems() {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const script = `
      $items = @()
      $paths = @(
        'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run',
        'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run',
        'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce',
        'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce',
        'HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run'
      )
      foreach ($p in $paths) {
        if (Test-Path $p) {
          $props = Get-ItemProperty $p -ErrorAction SilentlyContinue
          if ($props) {
            $props.PSObject.Properties | Where-Object { $_.Name -notmatch '^PS' } | ForEach-Object {
              $items += [PSCustomObject]@{ name = $_.Name; cmd = $_.Value; type = 'Registry'; path = $p }
            }
          }
        }
      }
      $startupFolders = @([Environment]::GetFolderPath('Startup'), [Environment]::GetFolderPath('CommonStartup'))
      foreach ($folder in $startupFolders) {
        if (Test-Path $folder) {
          Get-ChildItem -Path $folder -Filter *.lnk -ErrorAction SilentlyContinue | ForEach-Object {
            $sh = New-Object -ComObject WScript.Shell
            $target = $sh.CreateShortcut($_.FullName).TargetPath
            $items += [PSCustomObject]@{ name = $_.BaseName; cmd = $target; type = 'Folder'; path = $_.FullName }
          }
        }
      }
      $items | ConvertTo-Json -Compress
    `;
    const { data } = await this.runPowerShellJson(script, []);
    let items = Array.isArray(data) ? data : data ? [data] : [];
    return { ok: true, items };
  }

  async disableStartupItem({ name, type, path }) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    let script = '';
    let verifyScript = '';
    const safePath = path.replace(/'/g, "''");
    const safeName = name.replace(/'/g, "''");

    if (type === 'Registry') {
      // Chaves em HKLM exigem admin; HKCU normalmente não, mas usamos
      // elevação sempre para não depender de detectar o hive na hora e
      // falhar silenciosamente quando for HKLM (bug anterior: rodava via
      // execAsync não elevado, então itens em HKLM nunca eram removidos
      // de fato quando o app não estava rodando como admin).
      script = `Remove-ItemProperty -LiteralPath '${safePath}' -Name '${safeName}' -ErrorAction Stop`;
      verifyScript = `if (Test-Path '${safePath}') { (Get-ItemProperty -LiteralPath '${safePath}' -Name '${safeName}' -ErrorAction SilentlyContinue) -ne $null } else { $false }`;
    } else if (type === 'Folder') {
      script = `Remove-Item -LiteralPath '${safePath}' -Force -ErrorAction Stop`;
      verifyScript = `Test-Path -LiteralPath '${safePath}'`;
    } else {
      return { ok: false, error: 'Invalid type' };
    }

    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script);
    if (code !== 0) return { ok: false, error: stderr };

    // Verificação pós-aplicação: relê se o item ainda existe em vez de
    // assumir sucesso apenas pelo exit code do script elevado.
    const verify = await this.runPowerShell(verifyScript);
    const stillExists = String(verify.stdout || '').trim().toLowerCase() === 'true';
    if (stillExists) {
      return { ok: true, msg: `Comando executado, mas a verificação pós-aplicação indica que o item ainda existe: ${name}`, verified: false };
    }
    return { ok: true, msg: `Disabled startup item: ${name}`, verified: true };
  }

  async getServices() {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const script = `Get-Service | Where-Object {$_.Status -eq 'Running'} | Select-Object Name, DisplayName | ConvertTo-Json -Compress`;
    const { data } = await this.runPowerShellJson(script, []);
    return { ok: true, services: Array.isArray(data) ? data : data ? [data] : [] };
  }

  async disableService(name) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const safeName = name.replace(/'/g, "''");
    // Parar/desabilitar a maioria dos serviços do Windows exige admin;
    // antes rodava via execAsync não elevado e falhava silenciosamente
    // (o exit code de erro chegava, mas sem popup UAC o usuário não tinha
    // como saber que precisava de admin).
    const script = `Stop-Service -Name '${safeName}' -Force -ErrorAction SilentlyContinue; Set-Service -Name '${safeName}' -StartupType Disabled -ErrorAction Stop`;
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script);
    if (code !== 0) return { ok: false, error: stderr };

    // Verificação pós-aplicação: relê o Start Mode via `sc qc` (leitura,
    // não precisa elevação) para confirmar que a mudança persistiu.
    const check = await execAsync(`sc qc "${name.replace(/"/g, '')}"`).catch((e) => ({ stdout: e.stdout || '' }));
    const match = String(check.stdout || '').match(/START_TYPE\s*:\s*\d+\s+([A-Z_]+)/i);
    const actual = match ? match[1].toUpperCase() : null;

# --- chunk ---

    if (actual !== 'DISABLED') {
      return { ok: true, msg: `Comando executado, mas a verificação pós-aplicação não confirmou o serviço ${name} como desabilitado (estado atual: ${actual ?? 'desconhecido'}).`, verified: false };
    }
    return { ok: true, msg: `Service ${name} stopped and disabled`, verified: true };
  }

  async getInstalledPrograms() {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const script = `
      $paths = @(
        'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',
        'HKLM:\\Software\\Wow6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',
        'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'
      )
      Get-ItemProperty $paths -ErrorAction SilentlyContinue | 
      Where-Object { $_.DisplayName -and $_.UninstallString } | 
      Select-Object DisplayName, UninstallString | 
      Sort-Object DisplayName | 
      ConvertTo-Json -Compress
    `;
    const { data } = await this.runPowerShellJson(script, []);
    const programs = Array.isArray(data) ? data : data ? [data] : [];
    
    const unique = [];
    const seen = new Set();
    for (const p of programs) {
      if (!seen.has(p.DisplayName)) {
        seen.add(p.DisplayName);
        unique.push(p);
      }
    }
    return { ok: true, programs: unique };
  }

  async uninstallProgram(uninstallString) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const command = uninstallString.replace(/'/g, "''");
    // Muitos desinstaladores (MSI/EXE) exigem elevação; antes rodava via
    // execAsync não elevado, então instaladores que precisam de admin
    // simplesmente não abriam o prompt UAC e falhavam sem aviso.
    const script = `Start-Process -FilePath 'cmd.exe' -ArgumentList @('/d', '/s', '/c', '${command}') -Wait -WindowStyle Normal`;
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script, { timeoutMs: 300000 });
    if (code !== 0) return { ok: false, error: stderr || 'Falha ao executar o desinstalador (UAC pode ter sido cancelado).' };
    return { ok: true, msg: `Uninstallation finished.` };
  }

  async listBloatware() {
    const potentialBloatware = [
      { id: "Microsoft.OneDrive", name: "OneDrive" },
      { id: "Microsoft.BingNews", name: "Bing News" },
      { id: "Microsoft.BingWeather", name: "Bing Weather" },
      { id: "Microsoft.GetHelp", name: "Get Help" },
      { id: "Microsoft.Getstarted", name: "Get Started" },
      { id: "Microsoft.MicrosoftOfficeHub", name: "Office Hub" },
      { id: "Microsoft.MicrosoftSolitaireCollection", name: "Solitaire Collection" },
      { id: "Microsoft.People", name: "People" },
      { id: "Microsoft.WindowsFeedbackHub", name: "Feedback Hub" },
      { id: "Microsoft.WindowsMaps", name: "Windows Maps" },
      { id: "Microsoft.XboxApp", name: "Xbox App" },
      { id: "Microsoft.ZuneMusic", name: "Groove Music" },
      { id: "Microsoft.ZuneVideo", name: "Movies & TV" },
      { id: "Microsoft.3DBuilder", name: "3D Builder" },
      { id: "Microsoft.SkypeApp", name: "Skype" },
      { id: "Microsoft.YourPhone", name: "Your Phone" },
      { id: "Microsoft.CoPilot", name: "Windows Copilot" }
    ];
    return { ok: true, apps: potentialBloatware };
  }

  async removeSelectedBloatware(appsToRemove) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const validIds = appsToRemove.map((id) => String(id ?? '').trim()).filter((id) => /^[A-Za-z0-9_.-]{1,120}$/.test(id));
    if (validIds.length === 0) return { ok: false, error: 'No valid apps selected' };

    const idsStr = validIds.map(id => `'${id}'`).join(',');
    const script = `
      $ErrorActionPreference = 'Continue'
      $ids = @(${idsStr})
      foreach ($id in $ids) {
        # 1. Remove UWP nativo
        Get-AppxPackage -AllUsers "*$id*" | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue
        
        # 2. Remove da imagem do sistema (Provisioned) para nao voltar
        Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like "*$id*" } | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue
      }
      
      # Tentar varrer PWAs invisiveis (Copilot PWA/Edge)
      if ($ids -contains 'Microsoft.CoPilot') {
        $paths = @('HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', 'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*')
        Get-ItemProperty $paths -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -match 'Copilot' } | ForEach-Object {
          if ($_.QuietUninstallString) {
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "$($_.QuietUninstallString)" -Wait -WindowStyle Hidden
          } elseif ($_.UninstallString) {
             $unCmd = $_.UninstallString -replace '"', ''
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "\\"$unCmd\\" --force-uninstall" -Wait -WindowStyle Hidden
          }
        }
      }
    `;
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script);
    if (code !== 0) return { ok: false, error: stderr };
    return { ok: true, msg: `Successfully removed ${validIds.length} bloatware apps` };
  }

  async getRunningProcesses() {
    try {
      const processes = await si.processes();
      const userProcesses = processes.list
        .filter(p => p.name !== 'svchost.exe' && p.state === 'running')
        .map(p => ({ pid: p.pid, name: p.name, mem: p.memRss }))
        .sort((a, b) => b.mem - a.mem)
        .slice(0, 50);
      return { ok: true, processes: userProcesses };
    } catch (err) {
      return { ok: false, error: err.message };
    }
  }

  async setProcessPriority({ pid, priority }) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const priorityMap = { 'high': 128, 'realtime': 256, 'normal': 32, 'low': 64 };
    const priorityClass = priorityMap[priority] || 128;
    const priorityName = priorityClass === 128 ? 'High' : priorityClass === 256 ? 'RealTime' : priorityClass === 64 ? 'Idle' : 'Normal';

    const safePid = Number(pid);
    if (!Number.isFinite(safePid) || safePid <= 0) return { ok: false, error: 'Invalid PID' };

    // Alterar a prioridade de processos de outros usuários/sistema exige
    // admin; tenta primeiro sem elevação (caso comum: processo do próprio
    // usuário) e só eleva se necessário, evitando popup de UAC redundante
    // para o caso mais frequente.
    const script = `(Get-Process -Id ${safePid} -ErrorAction Stop).PriorityClass = [System.Diagnostics.ProcessPriorityClass]::${priorityName}`;
    let { code, stderr } = await this.runPowerShell(script);
    if (code !== 0) {
      const elevated = await ElevationHelper.runElevatedPowerShell(script);
      code = elevated.code;
      stderr = elevated.stderr;
    }
    if (code !== 0) return { ok: false, error: stderr };

    // Verificação pós-aplicação: relê a prioridade atual do processo.
    const verifyScript = `(Get-Process -Id ${safePid} -ErrorAction SilentlyContinue).PriorityClass`;
    const verify = await this.runPowerShell(verifyScript);
    const actual = String(verify.stdout || '').trim();
    if (actual && actual !== priorityName) {
      return { ok: true, msg: `Comando executado, mas a verificação pós-aplicação encontrou prioridade "${actual}" em vez de "${priorityName}" para o processo ${pid}.`, verified: false };
    }
    return { ok: true, msg: `Process ${pid} priority set to ${priority}`, verified: true };
  }
}

export default new AppManagerEngine();


# --- chunk ---

    // simplesmente não abriam o prompt UAC e falhavam sem aviso.
    const script = `Start-Process -FilePath 'cmd.exe' -ArgumentList @('/d', '/s', '/c', '${command}') -Wait -WindowStyle Normal`;
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script, { timeoutMs: 300000 });
    if (code !== 0) return { ok: false, error: stderr || 'Falha ao executar o desinstalador (UAC pode ter sido cancelado).' };
    return { ok: true, msg: `Uninstallation finished.` };
  }

  async listBloatware() {
    const potentialBloatware = [
      { id: "Microsoft.OneDrive", name: "OneDrive" },
      { id: "Microsoft.BingNews", name: "Bing News" },
      { id: "Microsoft.BingWeather", name: "Bing Weather" },
      { id: "Microsoft.GetHelp", name: "Get Help" },
      { id: "Microsoft.Getstarted", name: "Get Started" },
      { id: "Microsoft.MicrosoftOfficeHub", name: "Office Hub" },
      { id: "Microsoft.MicrosoftSolitaireCollection", name: "Solitaire Collection" },
      { id: "Microsoft.People", name: "People" },
      { id: "Microsoft.WindowsFeedbackHub", name: "Feedback Hub" },
      { id: "Microsoft.WindowsMaps", name: "Windows Maps" },
      { id: "Microsoft.XboxApp", name: "Xbox App" },
      { id: "Microsoft.ZuneMusic", name: "Groove Music" },
      { id: "Microsoft.ZuneVideo", name: "Movies & TV" },
      { id: "Microsoft.3DBuilder", name: "3D Builder" },
      { id: "Microsoft.SkypeApp", name: "Skype" },
      { id: "Microsoft.YourPhone", name: "Your Phone" },
      { id: "Microsoft.CoPilot", name: "Windows Copilot" }
    ];
    return { ok: true, apps: potentialBloatware };
  }

  async removeSelectedBloatware(appsToRemove) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const validIds = appsToRemove.map((id) => String(id ?? '').trim()).filter((id) => /^[A-Za-z0-9_.-]{1,120}$/.test(id));
    if (validIds.length === 0) return { ok: false, error: 'No valid apps selected' };

    const idsStr = validIds.map(id => `'${id}'`).join(',');
    const script = `
      $ErrorActionPreference = 'Continue'
      $ids = @(${idsStr})
      foreach ($id in $ids) {
        # 1. Remove UWP nativo
        Get-AppxPackage -AllUsers "*$id*" | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue
        
        # 2. Remove da imagem do sistema (Provisioned) para nao voltar
        Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like "*$id*" } | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue
      }
      
      # Tentar varrer PWAs invisiveis (Copilot PWA/Edge)
      if ($ids -contains 'Microsoft.CoPilot') {
        $paths = @('HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', 'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*')
        Get-ItemProperty $paths -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -match 'Copilot' } | ForEach-Object {
          if ($_.QuietUninstallString) {
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "$($_.QuietUninstallString)" -Wait -WindowStyle Hidden
          } elseif ($_.UninstallString) {
             $unCmd = $_.UninstallString -replace '"', ''
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "\\"$unCmd\\" --force-uninstall" -Wait -WindowStyle Hidden
          }
        }
      }
    `;
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script);
    if (code !== 0) return { ok: false, error: stderr };
    return { ok: true, msg: `Successfully removed ${validIds.length} bloatware apps` };
  }

  async getRunningProcesses() {
    try {
      const processes = await si.processes();
      const userProcesses = processes.list
        .filter(p => p.name !== 'svchost.exe' && p.state === 'running')
        .map(p => ({ pid: p.pid, name: p.name, mem: p.memRss }))
        .sort((a, b) => b.mem - a.mem)
        .slice(0, 50);
      return { ok: true, processes: userProcesses };
    } catch (err) {
      return { ok: false, error: err.message };
    }
  }

  async setProcessPriority({ pid, priority }) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const priorityMap = { 'high': 128, 'realtime': 256, 'normal': 32, 'low': 64 };
    const priorityClass = priorityMap[priority] || 128;
    const priorityName = priorityClass === 128 ? 'High' : priorityClass === 256 ? 'RealTime' : priorityClass === 64 ? 'Idle' : 'Normal';

    const safePid = Number(pid);
    if (!Number.isFinite(safePid) || safePid <= 0) return { ok: false, error: 'Invalid PID' };

    // Alterar a prioridade de processos de outros usuários/sistema exige
    // admin; tenta primeiro sem elevação (caso comum: processo do próprio
    // usuário) e só eleva se necessário, evitando popup de UAC redundante

# --- chunk ---

  async removeSelectedBloatware(appsToRemove) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const validIds = appsToRemove.map((id) => String(id ?? '').trim()).filter((id) => /^[A-Za-z0-9_.-]{1,120}$/.test(id));
    if (validIds.length === 0) return { ok: false, error: 'No valid apps selected' };

    const idsStr = validIds.map(id => `'${id}'`).join(',');
    const script = `
      $ErrorActionPreference = 'Continue'
      $ids = @(${idsStr})
      foreach ($id in $ids) {
        # 1. Remove UWP nativo
        Get-AppxPackage -AllUsers "*$id*" | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue
        
        # 2. Remove da imagem do sistema (Provisioned) para nao voltar
        Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like "*$id*" } | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue
      }
      
      # Tentar varrer PWAs invisiveis (Copilot PWA/Edge)
      if ($ids -contains 'Microsoft.CoPilot') {
        $paths = @('HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', 'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*')
        Get-ItemProperty $paths -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -match 'Copilot' } | ForEach-Object {
          if ($_.QuietUninstallString) {
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "$($_.QuietUninstallString)" -Wait -WindowStyle Hidden
          } elseif ($_.UninstallString) {
             $unCmd = $_.UninstallString -replace '"', ''
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "\\"$unCmd\\" --force-uninstall" -Wait -WindowStyle Hidden
          }
        }
      }
    `;
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script);
    if (code !== 0) return { ok: false, error: stderr };
    return { ok: true, msg: `Successfully removed ${validIds.length} bloatware apps` };
  }

  async getRunningProcesses() {

# --- chunk ---

  }

  async listBloatware() {
    const potentialBloatware = [
      { id: "Microsoft.OneDrive", name: "OneDrive" },
      { id: "Microsoft.BingNews", name: "Bing News" },
      { id: "Microsoft.BingWeather", name: "Bing Weather" },
      { id: "Microsoft.GetHelp", name: "Get Help" },
      { id: "Microsoft.Getstarted", name: "Get Started" },
      { id: "Microsoft.MicrosoftOfficeHub", name: "Office Hub" },
      { id: "Microsoft.MicrosoftSolitaireCollection", name: "Solitaire Collection" },
      { id: "Microsoft.People", name: "People" },
      { id: "Microsoft.WindowsFeedbackHub", name: "Feedback Hub" },
      { id: "Microsoft.WindowsMaps", name: "Windows Maps" },
      { id: "Microsoft.XboxApp", name: "Xbox App" },
      { id: "Microsoft.ZuneMusic", name: "Groove Music" },
      { id: "Microsoft.ZuneVideo", name: "Movies & TV" },
      { id: "Microsoft.3DBuilder", name: "3D Builder" },
      { id: "Microsoft.SkypeApp", name: "Skype" },
      { id: "Microsoft.YourPhone", name: "Your Phone" },
      { id: "Microsoft.CoPilot", name: "Windows Copilot" }
    ];
    return { ok: true, apps: potentialBloatware };
  }

  async removeSelectedBloatware(appsToRemove) {
    if (process.platform !== 'win32') return { ok: false, error: 'Only Windows' };
    const validIds = appsToRemove.map((id) => String(id ?? '').trim()).filter((id) => /^[A-Za-z0-9_.-]{1,120}$/.test(id));
    if (validIds.length === 0) return { ok: false, error: 'No valid apps selected' };

    const idsStr = validIds.map(id => `'${id}'`).join(',');
    const script = `
      $ErrorActionPreference = 'Continue'
      $ids = @(${idsStr})
      foreach ($id in $ids) {
        # 1. Remove UWP nativo
        Get-AppxPackage -AllUsers "*$id*" | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue
        
        # 2. Remove da imagem do sistema (Provisioned) para nao voltar
        Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like "*$id*" } | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue
      }
      
      # Tentar varrer PWAs invisiveis (Copilot PWA/Edge)
      if ($ids -contains 'Microsoft.CoPilot') {
        $paths = @('HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', 'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*')
        Get-ItemProperty $paths -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -match 'Copilot' } | ForEach-Object {
          if ($_.QuietUninstallString) {
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "$($_.QuietUninstallString)" -Wait -WindowStyle Hidden
          } elseif ($_.UninstallString) {
             $unCmd = $_.UninstallString -replace '"', ''
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "\\"$unCmd\\" --force-uninstall" -Wait -WindowStyle Hidden
          }
        }
      }
    `;
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(script);
    if (code !== 0) return { ok: false, error: stderr };
    return { ok: true, msg: `Successfully removed ${validIds.length} bloatware apps` };
  }

  async getRunningProcesses() {

# --- chunk ---

    const idsStr = validIds.map(id => `'${id}'`).join(',');
    const script = `
      $ErrorActionPreference = 'Continue'
      $ids = @(${idsStr})
      foreach ($id in $ids) {
        # 1. Remove UWP do usuario atual e de todos os usuarios
        Get-AppxPackage "*$id*" | Remove-AppxPackage -ErrorAction SilentlyContinue
        Get-AppxPackage -AllUsers "*$id*" | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue
        
        # 2. Remove da imagem do sistema (Provisioned) para nao reinstalar em novos perfis
        Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like "*$id*" } | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue
      }
      
      # Tratamento especial para Copilot e IA
      if ($ids -contains 'Microsoft.CoPilot' -or $ids -contains 'Microsoft.MicrosoftOfficeHub') {
        # Remover pacotes adicionais de IA vinculados
        $extraAi = @('*Copilot*', '*MicrosoftWindows.Client.CoreAI*', '*Microsoft.AIFabric.CBS*')
        foreach ($pkg in $extraAi) {
          Get-AppxPackage $pkg | Remove-AppxPackage -ErrorAction SilentlyContinue
          Get-AppxPackage -AllUsers $pkg | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue
          Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -like $pkg } | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue
        }

        # Remover PWAs e desinstaladores do registro
        $paths = @(
          'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',
          'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',
          'HKLM:\\Software\\Wow6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'
        )
        Get-ItemProperty $paths -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -match 'Copilot' } | ForEach-Object {
          if ($_.QuietUninstallString) {
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "$($_.QuietUninstallString)" -Wait -WindowStyle Hidden
          } elseif ($_.UninstallString) {
             $unCmd = $_.UninstallString -replace '"', ''
             Start-Process -FilePath "cmd.exe" -ArgumentList "/c", "\\"$unCmd\\" --force-uninstall" -Wait -WindowStyle Hidden
          }
        }

        # Politicas para ocultar e desativar o Copilot da barra de tarefas e pesquisa do Windows
        reg add "HKCU\\Software\\Policies\\Microsoft\\Windows\\WindowsCopilot" /v "TurnOffWindowsCopilot" /t REG_DWORD /d 1 /f | Out-Null
        reg add "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsCopilot" /v "TurnOffWindowsCopilot" /t REG_DWORD /d 1 /f | Out-Null
        reg add "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced" /v "ShowCopilotButton" /t REG_DWORD /d 0 /f | Out-Null
        reg add "HKCU\\Software\\Policies\\Microsoft\\Windows\\WindowsAI" /v "DisableAIDataAnalysis" /t REG_DWORD /d 1 /f | Out-Null
        reg add "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsAI" /v "DisableAIDataAnalysis" /t REG_DWORD /d 1 /f | Out-Null
      }

      # Tratamento especial para OneDrive
      if ($ids -contains 'Microsoft.OneDrive') {
        Stop-Process -Name "OneDrive" -Force -ErrorAction SilentlyContinue
        $setup64 = "$env:SystemRoot\\SysWOW64\\OneDriveSetup.exe"
        $setup32 = "$env:SystemRoot\\System32\\OneDriveSetup.exe"