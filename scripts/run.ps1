<#
.SYNOPSIS
  Run ai-core alone in the foreground: gRPC :50051, HTTP :8081 (Swagger /swagger).
  Reads ai-core\.env (created from .env.example on first run). Ctrl+C to stop.
  To run the whole platform use fe-agent\ops\scripts\start-all.ps1.
.EXAMPLE
  .\scripts\run.ps1            # cargo run --release
  .\scripts\run.ps1 -Debug     # cargo run (debug build)
#>
param([switch]$Debug)

$repo = Split-Path -Parent $PSScriptRoot
# Rust GNU toolchain + WinLibs mingw (dlltool/as) on PATH
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin;$env:PATH"

Push-Location $repo
try {
    if (-not (Test-Path ".env") -and (Test-Path ".env.example")) {
        Copy-Item ".env.example" ".env"
        Write-Host "[config] created .env from .env.example" -ForegroundColor Yellow
    }
    if ($Debug) { cargo run --bin ai-core-server } else { cargo run --release --bin ai-core-server }
} finally {
    Pop-Location
}
