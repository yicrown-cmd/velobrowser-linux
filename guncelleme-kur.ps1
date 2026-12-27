# Tek seferlik: imza anahtari uretir ve guncelleme adresini ayarlar.
param([Parameter(Mandatory)][string]$Repo)   # ornek: kullaniciadi/velo-releases
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if ($Repo -notmatch '^[\w.-]+/[\w.-]+$') { throw 'Repo "kullanici/repo" seklinde olmali.' }

$key = "$HOME\.tauri\velo.key"
if (-not (Test-Path $key)) {
    New-Item -ItemType Directory -Force "$HOME\.tauri" | Out-Null
    Write-Host 'Anahtar icin bir sifre belirle ve unutma.' -ForegroundColor Yellow
    npm run tauri signer generate -- -w $key
    if ($LASTEXITCODE -ne 0) { throw 'Anahtar uretilemedi.' }
}

$path = "$PSScriptRoot\src-tauri\tauri.conf.json"
$conf = Get-Content $path -Raw -Encoding UTF8 | ConvertFrom-Json
$updater = @{
    pubkey    = (Get-Content "$key.pub" -Raw).Trim()
    endpoints = @("https://github.com/$Repo/releases/latest/download/latest.json")
    windows   = @{ installMode = 'passive' }
}
$conf | Add-Member -Force -NotePropertyName plugins -NotePropertyValue @{ updater = $updater }
$conf.bundle | Add-Member -Force -NotePropertyName createUpdaterArtifacts -NotePropertyValue $true
[IO.File]::WriteAllText($path, ($conf | ConvertTo-Json -Depth 20))
Write-Host "Tamam. Anahtarin: $key  (yedekle, kimseye verme)" -ForegroundColor Green
