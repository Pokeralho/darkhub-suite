const { execFile } = require('child_process');
const paths = ['C:\\Windows\\System32\\kernel32.dll', 'C:\\Windows\\System32\\user32.dll'];
const script = `
  $paths = $args
  $out = @{}
  foreach ($p in $paths) {
    if (Test-Path -LiteralPath $p -PathType Leaf) {
      $v = (Get-Item -LiteralPath $p).VersionInfo
      $out[$p] = [PSCustomObject]@{
        originalFilename = [string]$v.OriginalFilename
        fileVersion = [string]$v.FileVersion
        productVersion = [string]$v.ProductVersion
        productName = [string]$v.ProductName
        companyName = [string]$v.CompanyName
      }
    }
  }
  $out | ConvertTo-Json -Compress
`;
const encoded = Buffer.from(script, 'utf16le').toString('base64');
const args = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', encoded, ...paths];
const start = Date.now();
execFile('powershell.exe', args, (err, stdout) => {
  console.log('Elapsed ms:', Date.now() - start);
  console.log('Result:', JSON.parse(stdout));
});
