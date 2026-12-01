<#
.SYNOPSIS
  Stop the services started by start-all.ps1.
#>
$pidFile = Join-Path $PSScriptRoot ".pids"
if (-not (Test-Path $pidFile)) {
    Write-Host "No .pids file - trying by process name." -ForegroundColor Yellow
    foreach ($n in "fe-agent", "realtime", "api-core", "ai-core-server") {
        Get-Process -Name $n -ErrorAction SilentlyContinue | Stop-Process -Force -Confirm:$false
    }
    exit 0
}
foreach ($line in Get-Content $pidFile) {
    $name, $id = $line -split "="
    try {
        Stop-Process -Id ([int]$id) -Force -Confirm:$false -ErrorAction Stop
        Write-Host "[stop] $name (pid $id)"
    } catch {
        Write-Host "[skip] $name (pid $id) not running"
    }
}
Remove-Item $pidFile -Force -Confirm:$false
