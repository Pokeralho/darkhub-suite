# Takes pictures of pages of DarkHub, of its installer and of the drawn desktop on a machine of GitHub, with a made-up library: no game, no art of
# anybody and nothing of a person. It writes in the data folder of DarkHub, so it refuses to run anywhere else.
#   powershell -File scripts\screens.ps1 <folder with DarkHub.exe, DarkHubDesk.exe and DarkHub-Setup.exe> <folder for the pictures>
param([Parameter(Mandatory)][string]$Bin, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'only for the machines of GitHub: it replaces the library of DarkHub' }
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$Bin = (Resolve-Path $Bin).Path
Copy-Item "$PSScriptRoot\..\rust\angle\*.dll" $Bin -Force
$data = Join-Path $env:APPDATA 'DarkHub Native'
$games = 'C:\DarkHubSamples'
$null = New-Item -ItemType Directory -Force $data, $games

Add-Type -AssemblyName System.Drawing
function Save-Cover([string]$name, [int]$hue, [string]$file) {
  $b = New-Object Drawing.Bitmap 300, 450
  $g = [Drawing.Graphics]::FromImage($b)
  $g.SmoothingMode = 'AntiAlias'
  $colours = @(@(170, 40, 60), @(40, 90, 170), @(30, 130, 100), @(130, 70, 170))[$hue]
  $r = New-Object Drawing.Rectangle 0, 0, 300, 450
  $g.FillRectangle((New-Object Drawing.Drawing2D.LinearGradientBrush $r, ([Drawing.Color]::FromArgb($colours[0], $colours[1], $colours[2])), ([Drawing.Color]::FromArgb(18, 14, 16)), 90), $r)
  $g.DrawEllipse((New-Object Drawing.Pen ([Drawing.Color]::FromArgb(150, 240, 232, 212)), 5), 70, 90, 160, 160)
  $centre = New-Object Drawing.StringFormat
  $centre.Alignment = 'Center'
  $g.DrawString($name, (New-Object Drawing.Font 'Segoe UI', 24, ([Drawing.FontStyle]::Bold)), [Drawing.Brushes]::White, (New-Object Drawing.RectangleF 10, 320, 280, 110), $centre)
  $g.Dispose(); $b.Save($file, [Drawing.Imaging.ImageFormat]::Png); $b.Dispose()
}
# half with art of their own; the other half only has the icon of its program
$now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$n = 0
$list = foreach ($x in @(
    @('Exemplo Um', 'notepad.exe', 'Ubisoft', $true), @('Exemplo Dois', 'mspaint.exe', 'EA', $false), @('Exemplo Nove', 'write.exe', 'Battle.net', $true), @('Exemplo Quatro', 'regedit.exe', 'Riot', $false),
    @('Exemplo Cinco', 'charmap.exe', 'GOG', $true), @('Exemplo Seis', 'Taskmgr.exe', '', $false), @('Exemplo Sete', 'mstsc.exe', 'Epic', $true), @('Exemplo Oito', 'dxdiag.exe', 'Xbox', $false))) {
  $from = @("$env:WINDIR\System32\$($x[1])", "$env:WINDIR\$($x[1])") | Where-Object { Test-Path $_ } | Select-Object -First 1
  if (-not $from) { $from = "$env:WINDIR\explorer.exe" }
  $dir = (New-Item -ItemType Directory -Force "$games\g$n").FullName
  Copy-Item $from "$dir\g$n.exe" -Force
  $cover = ''
  if ($x[3]) { $cover = "$dir\cover.png"; Save-Cover $x[0] (($n / 2) % 4) $cover }
  [ordered]@{ id = "g$n"; name = $x[0]; exePath = "$dir\g$n.exe"; workingDir = $dir; coverPath = $cover; store = $x[2]; storeId = "$n"; installDir = $dir; lastPlayedAt = $now - $n * 86400000; playtimeSeconds = 3600 * (9 - $n); playCount = 3 }
  $n++
}
$json = ConvertTo-Json -Depth 6 @{ games = @($list); imported = $true; scanned = $true; sessions = @(@{ game = 'g0'; start = $now - 90000000; seconds = 6300 }) }
[IO.File]::WriteAllText("$data\library.json", $json) # without the mark at the beginning

$failed = @()
function Take([string]$exe, [string[]]$arguments, [string]$file, [string]$size, [string]$english) {
  $env:DARKHUB_SIZE = $size
  # unset when not wanted: any value means English
  if ($english) { $env:DARKHUB_EN = '1' } else { Remove-Item Env:DARKHUB_EN -ErrorAction SilentlyContinue }
  [IO.File]::WriteAllText("$data\settings.json", $(if ($english) { '{"language":"en-US"}' } else { '{"language":"pt-BR"}' }))
  $p = Start-Process "$Bin\$exe" $arguments -PassThru
  if (-not $p.WaitForExit(90000)) { $p.Kill() }
  if (Test-Path $file) { "ok      $file" } else { "FAILED  $file ($($p.ExitCode))"; $script:failed += $file }
}
# the pages get no more than the screen has
Set-DisplayResolution -Width 1920 -Height 1080 -Force
Start-Sleep 2
# Direct3D by software: these machines have no graphics card
$env:DARKHUB_EGL = '1'
foreach ($s in @(
    @('boas-vindas', 'welcome', '5', ''), @('convite', 'home', '6', 'invite'), @('biblioteca', 'library', '8', ''), @('programas', 'setuphub', '14', ''), @('area-de-trabalho', 'desk', '6', 'bars'), @('sensores', 'monitor', '12', 'temps'), @('ventoinhas', 'fans', '10', ''))) {
  foreach ($en in '', '1') {
    $file = "$Out\$($s[0])$(if ($en) { '-en' }).png"
    Take 'DarkHub.exe' (@('--shot', $s[1], "`"$file`"", $s[2]) + @($s[3] | Where-Object { $_ })) $file '1366x900' $en
  }
}
# the installer, a development build of it: it paints one scene and installs nothing
foreach ($s in @(@('language', '1366x820'), @('functions', '1366x820'), @('functions-end', '1366x820'), @('ask', '1366x820'), @('functions', '960x540'))) {
  foreach ($en in '', '1') {
    $file = "$Out\instalador-$($s[0])$(if ($s[1] -ne '1366x820') { '-' + $s[1] })$(if ($en) { '-en' }).png"
    Take 'DarkHub-Setup.exe' @('--shot', $s[0], "`"$file`"") $file $s[1] $en
  }
}
# the same games on the desktop: as it comes, and with the choices of the page
foreach ($s in @(@('medio', '{}'), @('pequeno', '{"size":"small","count":8}'), @('grande', '{"size":"large","count":6,"pinned":["g5","g2"],"hidden":["g0"]}'))) {
  [IO.File]::WriteAllText("$data\desk.json", '{"custom":{"games":' + $s[1] + '}}')
  $file = "$Out\widget-$($s[0]).png"
  Take 'DarkHubDesk.exe' @('picture', "`"$file`"", '1920', '1080', 'play', 'theme', '100', 'shelf', '--data', "`"$data`"") $file '' ''
}
# the editor of the desktop, what it makes and a dock at the side
[IO.File]::WriteAllText("$data\desk.json", '{}')
foreach ($s in @(
    @('edit', '1920', '1080', '100', ''), @('edit', '1920', '1080', '100', '1'), @('gallery', '1920', '1080', '100', ''), @('gallery', '1920', '1080', '100', '1'),
    @('sections', '1920', '1080', '100', ''), @('bar-edit', '1920', '1080', '100', ''), @('dock-edit', '1920', '1080', '100', ''), @('side-dock', '1920', '1080', '100', ''),
    @('own', '1920', '1080', '100', ''), @('edit', '1366', '768', '125', ''))) {
  $file = "$Out\area-$($s[0])$(if ($s[1] -ne '1920') { '-' + $s[1] })$(if ($s[4]) { '-en' }).png"
  Take 'DarkHubDesk.exe' @('picture', "`"$file`"", $s[1], $s[2], 'code', 'theme', $s[3], $s[0], '--data', "`"$data`"") $file '' $s[4]
}
# the block of the page that makes those choices
foreach ($en in '', '1') {
  $file = "$Out\jogos-do-widget$(if ($en) { '-en' }).png"
  Take 'DarkHub.exe' @('--shot', 'desk', "`"$file`"", '8', 'games') $file '1366x900' $en
}
# the block of the page that opens the editor
foreach ($en in '', '1') {
  $file = "$Out\editar-area-de-trabalho$(if ($en) { '-en' }).png"
  Take 'DarkHub.exe' @('--shot', 'desk', "`"$file`"", '8', 'widgets') $file '1366x900' $en
}
if ($failed) { Write-Output "::warning::$($failed.Count) pictures were not taken" }
