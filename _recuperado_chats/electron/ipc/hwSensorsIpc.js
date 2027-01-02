    const { default: ElevationHelper } = await import('../services/optimizer/ElevationHelper.js')
    const r = await ElevationHelper.runMarked(`$w = Get-Command winget.exe -ErrorAction SilentlyContinue
if (-not $w) { throw 'winget nao encontrado. Use "Reparar o winget" em Otimizador > Recursos e Reparos.' }
& $w.Source install --id namazso.PawnIO -e --silent --accept-package-agreements --accept-source-agreements | Out-Null
$code = $LASTEXITCODE
# winget can return before the setup registers the driver service: wait for it
for ($i = 0; $i -lt 30 -and -not (Test-Path 'HKLM:\SYSTEM\CurrentControlSet\Services\PawnIO'); $i++) { Start-Sleep -Seconds 1 }
if (-not (Test-Path 'HKLM:\SYSTEM\CurrentControlSet\Services\PawnIO')) { throw "A instalacao do PawnIO nao terminou (winget $code)." }`, 600000)
    if (!r.ok) return { ok: false, error: r.error }