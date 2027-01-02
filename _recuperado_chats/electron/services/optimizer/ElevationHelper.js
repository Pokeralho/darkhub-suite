import { exec } from 'node:child_process';
import { promisify } from 'node:util';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import Logger from '../LoggerService.js';

const execAsync = promisify(exec);

class ElevationHelper {
  /**
   * Executa um script PowerShell em modo silencioso e elevado nativamente via VBScript (ShellExecute).
   * Contorna 100% das políticas de grupo do Windows que bloqueiam a subida direta do Node.js.
   *
   * Diferente da versão anterior, este método captura o exit code real, stdout e
   * stderr do script elevado (via redirecionamento de streams para arquivos e leitura
   * de $LASTEXITCODE), em vez de assumir sucesso apenas pela existência de um flag file.
   * Também trata explicitamente o timeout/cancelamento do UAC como falha real.
   */
  async runElevatedPowerShell(script, options = {}) {
    const timeoutMs = Number.isFinite(options.timeoutMs) ? options.timeoutMs : 120000;
    const maxAttempts = Math.max(1, Math.ceil(timeoutMs / 500));

    const tmpId = `${Date.now()}_${Math.random().toString(36).slice(2)}`;
    const psFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.ps1`);
    const vbsFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.vbs`);
    const flagFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.done`);
    const outFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.out`);
    const errFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.err`);
    const exitFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.exit`);

    try {
      // Envolve o script original em um bloco que:
      // 1. Redireciona o stream de saída (1) e erro (2) — incluindo stdout/stderr de
      //    processos nativos como reg.exe/sc.exe/netsh.exe — para arquivos dedicados.
      // 2. Captura exceções terminantes (catch) e as grava no arquivo de erro, em vez
      //    de engolir silenciosamente como o comportamento anterior fazia.
      // 3. Deriva o exit code real a partir de $LASTEXITCODE (última chamada nativa)
      //    ou de uma exceção capturada.
      const fullScript = `
        $ErrorActionPreference = 'Continue'
        $ProgressPreference = 'SilentlyContinue'
        $__dhExitCode = 0
        try {
          & {
${script}
          } 1>> "${outFile}" 2>> "${errFile}"
          if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) { $__dhExitCode = $LASTEXITCODE }
        } catch {
          $_.Exception.Message | Out-File -FilePath "${errFile}" -Append -Encoding utf8
          $__dhExitCode = 1
        }
        "$__dhExitCode" | Out-File -FilePath "${exitFile}" -Encoding utf8
        "DONE" | Out-File -FilePath "${flagFile}" -Encoding utf8
      `;
      fs.writeFileSync(psFile, fullScript, 'utf8');

      // Criamos o VBScript que chama o UAC (runas) e roda o Powershell
      const vbsContent = `
        Set UAC = CreateObject("Shell.Application")
        UAC.ShellExecute "powershell.exe", "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File ""${psFile}""", "", "runas", 0
      `;
      fs.writeFileSync(vbsFile, vbsContent, 'utf8');

      // Dispara o VBScript (Nesse momento o popup azul do UAC aparecerá pro usuario)
      await execAsync(`cscript //nologo "${vbsFile}"`);

      // Aguarda a criação da flag de conclusão pelo PowerShell isolado.
      let attempts = 0;
      while (!fs.existsSync(flagFile) && attempts < maxAttempts) {
        await new Promise(r => setTimeout(r, 500));
        attempts++;
      }

      const readSafe = (file) => {
        try { return fs.readFileSync(file, 'utf8'); } catch { return ''; }
      };

      if (!fs.existsSync(flagFile)) {
        // O usuário provavelmente cancelou o prompt UAC, ou o script nunca terminou
        // dentro do timeout. Isso deve ser reportado como falha real, não sucesso.
        const result = {
          code: 1,
          stdout: readSafe(outFile).trim(),
          stderr: 'Timeout aguardando elevação (UAC pode ter sido cancelado ou o script não terminou a tempo).'
        };
        Logger.auditOptimizer({ type: 'elevated-powershell', script, ...result, ok: false });
        return result;
      }

      const exitCodeRaw = readSafe(exitFile).trim();
      const code = Number.parseInt(exitCodeRaw, 10);

      const result = {
        code: Number.isFinite(code) ? code : 1,
        stdout: readSafe(outFile).trim(),
        stderr: readSafe(errFile).trim()
      };
      Logger.auditOptimizer({ type: 'elevated-powershell', script, ...result, ok: result.code === 0 });
      return result;
    } catch (e) {
      const result = { code: e.code || 1, stdout: '', stderr: e.message };
      Logger.auditOptimizer({ type: 'elevated-powershell', script, ...result, ok: false });
      return result;
    } finally {
      for (const f of [psFile, vbsFile, flagFile, outFile, errFile, exitFile]) {
        if (fs.existsSync(f)) { try { fs.unlinkSync(f); } catch (err) {} }
      }
    }
  }

  /**
   * Executa um comando simples de CMD via UAC VBScript, capturando exit code,
   * stdout e stderr reais (via redirecionamento para arquivos dentro de um .bat
   * temporário e leitura de %ERRORLEVEL%), em vez de assumir sucesso apenas por
   * ter disparado o comando. Escreve o comando em um arquivo .bat em vez de
   * montar uma string de shell aninhada, evitando problemas de escaping.
   */
  async runElevatedCmd(cmd, options = {}) {
    const timeoutMs = Number.isFinite(options.timeoutMs) ? options.timeoutMs : 60000;
    const maxAttempts = Math.max(1, Math.ceil(timeoutMs / 500));

    const tmpId = `${Date.now()}_${Math.random().toString(36).slice(2)}`;
    const batFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.bat`);
    const vbsFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.vbs`);
    const flagFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.done`);
    const outFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.out`);
    const exitFile = path.join(os.tmpdir(), `dh_elevate_${tmpId}.exit`);

    try {
      const batContent = [
        '@echo off',
        `(${cmd}) 1>> "${outFile}" 2>>&1`,
        `echo %ERRORLEVEL% > "${exitFile}"`,
        `echo DONE > "${flagFile}"`
      ].join('\r\n');
      fs.writeFileSync(batFile, batContent, 'utf8');

      const vbsContent = `
        Set UAC = CreateObject("Shell.Application")
        UAC.ShellExecute "cmd.exe", "/c ""${batFile}""", "", "runas", 0
      `;
      fs.writeFileSync(vbsFile, vbsContent, 'utf8');
      await execAsync(`cscript //nologo "${vbsFile}"`);

      let attempts = 0;
      while (!fs.existsSync(flagFile) && attempts < maxAttempts) {
        await new Promise(r => setTimeout(r, 500));
        attempts++;
      }

      const readSafe = (file) => {
        try { return fs.readFileSync(file, 'utf8'); } catch { return ''; }
      };

      if (!fs.existsSync(flagFile)) {
        const result = {
          code: 1,
          stdout: readSafe(outFile).trim(),
          stderr: 'Timeout aguardando elevação (UAC pode ter sido cancelado ou o comando não terminou a tempo).'
        };
        Logger.auditOptimizer({ type: 'elevated-cmd', command: cmd, ...result, ok: false });
        return result;
      }

      const code = Number.parseInt(readSafe(exitFile).trim(), 10);
      const result = {
        code: Number.isFinite(code) ? code : 1,
        stdout: readSafe(outFile).trim(),
        stderr: ''
      };
      Logger.auditOptimizer({ type: 'elevated-cmd', command: cmd, ...result, ok: result.code === 0 });
      return result;
    } catch (e) {
      const result = { code: 1, stdout: '', stderr: e.message };
      Logger.auditOptimizer({ type: 'elevated-cmd', command: cmd, ...result, ok: false });
      return result;
    } finally {
      for (const f of [batFile, vbsFile, flagFile, outFile, exitFile]) {
        if (fs.existsSync(f)) { try { fs.unlinkSync(f); } catch (err) {} }
      }
    }
  }
}

export default new ElevationHelper();
