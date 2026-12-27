# Velo guvenlik guncellemesi. velobrowser klasorunde calistir.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

if (-not (Test-Path '.\src-tauri\tauri.conf.json')) {
    throw 'Yanlis klasor. ZIP icindekileri velobrowser klasorune cikar.'
}

function Kontrol($ad) { if ($LASTEXITCODE -ne 0) { throw "$ad basarisiz oldu." } }

Write-Host '1/5 Yedek aliniyor...' -ForegroundColor Cyan
$yedek = "$PSScriptRoot\yedek_" + (Get-Date -Format 'yyyyMMdd_HHmmss')
New-Item -ItemType Directory $yedek | Out-Null
foreach ($f in 'package.json','package-lock.json','src-tauri\build.rs','src-tauri\Cargo.lock','src-tauri\tauri.conf.json','src-tauri\capabilities\default.json') {
    if (Test-Path $f) {
        $hedef = Join-Path $yedek $f
        New-Item -ItemType Directory -Force (Split-Path $hedef) | Out-Null
        Copy-Item $f $hedef
    }
}

Write-Host '2/5 Yeni dosyalar kopyalaniyor...' -ForegroundColor Cyan
Copy-Item '.\yeni\build.rs' '.\src-tauri\build.rs' -Force
Copy-Item '.\yeni\default.json' '.\src-tauri\capabilities\default.json' -Force

Write-Host '3/5 Guvenlik ayarlari yapiliyor...' -ForegroundColor Cyan
$path = "$PSScriptRoot\src-tauri\tauri.conf.json"
$conf = Get-Content $path -Raw -Encoding UTF8 | ConvertFrom-Json
$csp = "default-src 'self'; img-src 'self' https: data:; style-src 'self' 'unsafe-inline'; connect-src 'self' ipc: http://ipc.localhost"
$conf.app.security.csp = $csp
$conf.app.withGlobalTauri = $false
[IO.File]::WriteAllText($path, ($conf | ConvertTo-Json -Depth 20))

Write-Host '4/5 Tauri guncelleniyor...' -ForegroundColor Cyan
npm update "@tauri-apps/api" "@tauri-apps/cli" "@tauri-apps/plugin-opener"; Kontrol 'npm update'
Push-Location .\src-tauri
try {
    cargo update; Kontrol 'cargo update'
    $satir = (cargo tree -i tauri --depth 0 | Select-Object -First 1); Kontrol 'cargo tree'
} finally { Pop-Location }

Write-Host '5/5 Derleme kontrol ediliyor...' -ForegroundColor Cyan
npm run build; Kontrol 'Arayuz derlemesi'
Push-Location .\src-tauri
try { cargo check; Kontrol 'Rust derlemesi' } finally { Pop-Location }

Write-Host ''
Write-Host "Surum: $satir" -ForegroundColor Yellow
if ($satir -match 'v(\d+\.\d+\.\d+)' -and [version]$Matches[1] -ge [version]'2.11.1') {
    Write-Host 'TAMAM. Guncelleme bitti.' -ForegroundColor Green
} else {
    Write-Host 'DIKKAT: Tauri 2.11.1 den eski gorunuyor. Ciktiyi Claude a gonder.' -ForegroundColor Red
}
Write-Host "Yedek klasoru: $yedek"
