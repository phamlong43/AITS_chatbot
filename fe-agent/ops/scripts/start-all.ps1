<#
.SYNOPSIS
  Build (optional) and start the 4 AITS AI Platform services on Windows.

.DESCRIPTION
  Order: ai-core (gRPC :50051, HTTP :8081) -> api-core (:8082) -> realtime (:8083) -> fe-agent (:3000).
  Config: each repo has its own .env (copied from <repo>\.env.example on first run).
  Each service runs detached; logs go to <repo>\logs\, PIDs to fe-agent\ops\scripts\.pids.
  Open http://localhost:3000 when done.

.EXAMPLE
  .\fe-agent\ops\scripts\start-all.ps1            # start (builds release binaries if missing)
  .\fe-agent\ops\scripts\start-all.ps1 -Build     # force `cargo build --release` first
  .\fe-agent\ops\scripts\start-all.ps1 -SeedKb    # also ingest ai-core\samples\kb into tenant "general"
#>
param(
    [switch]$Build,
    [switch]$SeedKb
)

$ErrorActionPreference = "Stop"
# ops\scripts -> ops -> fe-agent -> workspace root (folder holding the 4 repos)
$root = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
$pidFile = Join-Path $PSScriptRoot ".pids"

# Rust GNU toolchain + WinLibs mingw (dlltool/as) on PATH
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
$mingw = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin"
$env:PATH = "$cargoBin;$mingw;$env:PATH"

$services = @(
    @{ Name = "ai-core";  Dir = "ai-core";  Exe = "target\release\ai-core-server.exe"; Port = 8081; Health = "http://127.0.0.1:8081/health" },
    @{ Name = "api-core"; Dir = "api-core"; Exe = "target\release\api-core.exe";       Port = 8082; Health = "http://127.0.0.1:8082/health" },
    @{ Name = "realtime"; Dir = "realtime"; Exe = "target\release\realtime.exe";       Port = 8083; Health = "http://127.0.0.1:8083/health" },
    @{ Name = "fe-agent"; Dir = "fe-agent"; Exe = "target\release\fe-agent.exe";       Port = 3000; Health = "http://127.0.0.1:3000/healthz" }
)

if (Test-Path $pidFile) {
    Write-Host "Services seem to be running already (.pids exists). Run fe-agent\ops\scripts\stop-all.ps1 first." -ForegroundColor Yellow
    exit 1
}

foreach ($s in $services) {
    $dir = Join-Path $root $s.Dir
    $exe = Join-Path $dir $s.Exe
    if ($Build -or -not (Test-Path $exe)) {
        Write-Host "[build] $($s.Name) (cargo build --release)..." -ForegroundColor Cyan
        Push-Location $dir
        # cargo writes progress to stderr; PS 5.1 + ErrorActionPreference=Stop would treat that as fatal
        $prevEap = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        try { & cargo build --release 2>&1 | ForEach-Object { "$_" }; if ($LASTEXITCODE -ne 0) { throw "build failed: $($s.Name)" } }
        finally { $ErrorActionPreference = $prevEap; Pop-Location }
    }
    # each service reads its own <repo>\.env (keys for that service only)
    if (-not (Test-Path (Join-Path $dir ".env")) -and (Test-Path (Join-Path $dir ".env.example"))) {
        Copy-Item (Join-Path $dir ".env.example") (Join-Path $dir ".env")
        Write-Host "[config] created $($s.Dir)\.env from .env.example" -ForegroundColor Yellow
    }
}

if ($SeedKb) {
    Write-Host "[seed] ingesting ai-core\samples\kb into tenant 'general'..." -ForegroundColor Cyan
    Push-Location (Join-Path $root "ai-core")
    try { & ".\target\release\aic.exe" ingest samples\kb --tenant general } finally { Pop-Location }
}

$pids = @()
foreach ($s in $services) {
    $dir = Join-Path $root $s.Dir
    $logs = Join-Path $dir "logs"
    New-Item -ItemType Directory -Force $logs | Out-Null
    $p = Start-Process -FilePath (Join-Path $dir $s.Exe) -WorkingDirectory $dir -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput (Join-Path $logs "out.log") -RedirectStandardError (Join-Path $logs "err.log")
    $pids += "$($s.Name)=$($p.Id)"
    Write-Host ("[start] {0,-9} pid {1,-6} port {2}" -f $s.Name, $p.Id, $s.Port)

    $ok = $false
    for ($i = 0; $i -lt 40; $i++) {
        Start-Sleep -Milliseconds 500
        try { Invoke-RestMethod -Uri $s.Health -TimeoutSec 2 | Out-Null; $ok = $true; break } catch { }
    }
    if (-not $ok) { Write-Host "  ! $($s.Name) did not become healthy - see $logs\err.log" -ForegroundColor Red }
}
$pids | Set-Content $pidFile

Write-Host ""
Write-Host "AITS AI Platform is up ->  http://localhost:3000" -ForegroundColor Green
Write-Host "Login: admin / Admin@123  (or Email OTP - dev code is shown on screen)"
Write-Host "Stop:  .\fe-agent\ops\scripts\stop-all.ps1"
