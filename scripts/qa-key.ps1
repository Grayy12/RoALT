param([string]$Path = "$env:APPDATA\RoALT-QA\qa-update-key.dpapi")

$ErrorActionPreference = 'Stop'
if (Test-Path $Path) {
    Write-Host "qa-key: $Path already exists; delete it first only if you really mean to replace the QA key" -ForegroundColor Red
    exit 1
}

$made = & node -e 'const c=require(''crypto'');const k=c.generateKeyPairSync(''ec'',{namedCurve:''prime256v1''});const j=k.publicKey.export({format:''jwk''});process.stdout.write(JSON.stringify({pem:k.privateKey.export({type:''pkcs8'',format:''pem''}),hex:Buffer.concat([Buffer.from(j.x,''base64url''),Buffer.from(j.y,''base64url'')]).toString(''hex'')}))'
if ($LASTEXITCODE -ne 0) { Write-Host 'qa-key: node failed to make a key' -ForegroundColor Red; exit 1 }
$key = $made | ConvertFrom-Json

Add-Type -AssemblyName System.Security
$sealed = [Security.Cryptography.ProtectedData]::Protect([Text.Encoding]::UTF8.GetBytes($key.pem), $null, 'CurrentUser')
New-Item -ItemType Directory -Force (Split-Path -Parent $Path) | Out-Null
[IO.File]::WriteAllBytes($Path, $sealed)
[IO.File]::WriteAllText("$Path.pub", $key.hex)

Write-Host "QA key saved (encrypted for $env:USERNAME): $Path" -ForegroundColor Green
Write-Host "QA_PUBLIC_KEY: $($key.hex)"
