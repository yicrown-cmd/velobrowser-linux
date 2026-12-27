# Her yeni surumde: .\yayinla.ps1 0.2.0 "Neler degisti"
param([Parameter(Mandatory)][string]$Surum, [string]$Notlar = 'Yenilikler')
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if ($Surum -notmatch '^\d+\.\d+\.\d+$') { throw 'Surum 0.2.0 gibi olmali.' }

$path = "$PSScriptRoot\src-tauri\tauri.conf.json"
$conf = Get-Content $path -Raw -Encoding UTF8 | ConvertFrom-Json
if (-not $conf.plugins.updater) { throw 'Once .\guncelleme-kur.ps1 calistir.' }
$repo = ([uri]$conf.plugins.updater.endpoints[0]).Segments[1..2] -join ''
$repo = $repo.TrimEnd('/')
$conf.version = $Surum
[IO.File]::WriteAllText($path, ($conf | ConvertTo-Json -Depth 20))

$secure = Read-Host 'Anahtar sifresi' -AsSecureString
$env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content "$HOME\.tauri\velo.key" -Raw).Trim()
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [Net.NetworkCredential]::new('', $secure).Password
try {
    npm run tauri build
    if ($LASTEXITCODE -ne 0) { throw 'Derleme basarisiz.' }
} finally {
    Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY, Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
}

$exe = "$($conf.productName)_${Surum}_x64-setup.exe"
$nsis = "$PSScriptRoot\src-tauri\target\release\bundle\nsis"
$out = "$PSScriptRoot\yayin\v$Surum"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item "$nsis\$exe" $out -Force
$json = @{
    version   = $Surum
    notes     = $Notlar
    pub_date  = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    platforms = @{
        'windows-x86_64' = @{
            signature = (Get-Content "$nsis\$exe.sig" -Raw).Trim()
            url       = "https://github.com/$repo/releases/download/v$Surum/$exe"
        }
    }
}
[IO.File]::WriteAllText("$out\latest.json", ($json | ConvertTo-Json -Depth 10))
Write-Host "`nGitHub'da v$Surum etiketiyle release ac, bu klasordeki 2 dosyayi ekle." -ForegroundColor Green
explorer $out
Start-Process "https://github.com/$repo/releases/new?tag=v$Surum"
