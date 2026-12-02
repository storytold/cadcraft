param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$AppArgs
)

$ErrorActionPreference = "Stop"

$rootDir = Split-Path -Parent $PSScriptRoot
$builtExe = Join-Path $rootDir "target\release-fast\cadcraft.exe"
$targetExe = Join-Path $rootDir "cadcraft.exe"

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path $cargoBin) -and ($env:PATH -notlike "*$cargoBin*")) {
    $env:PATH = "$cargoBin;$env:PATH"
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host "[CADCraft] ERROR: 'cargo' not found in PATH or $cargoBin" -ForegroundColor Red
    Read-Host "Press Enter to exit"
    exit 1
}

function ConvertTo-WindowsArgument([string]$Argument) {
    if ($Argument -notmatch '[\s"]') {
        return $Argument
    }
    $escaped = $Argument -replace '(\\*)"', '$1$1\"'
    $escaped = $escaped -replace '(\\+)$', '$1$1'
    return '"' + $escaped + '"'
}

Push-Location $rootDir
try {
    Write-Host "[CADCraft] Building (release-fast)..." -ForegroundColor Cyan
    & cargo build --profile release-fast -p cadcraft
    if ($LASTEXITCODE -ne 0) {
        Write-Host ""
        Write-Host "[CADCraft] Build failed (exit code $LASTEXITCODE)." -ForegroundColor Red
        Read-Host "Press Enter to exit"
        exit $LASTEXITCODE
    }

    if (-not (Test-Path $builtExe)) {
        Write-Host "[CADCraft] ERROR: Built binary not found at $builtExe" -ForegroundColor Red
        Read-Host "Press Enter to exit"
        exit 1
    }

    $running = Get-Process -Name "cadcraft" -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $targetExe }
    if ($running) {
        Write-Host "[CADCraft] Closing previous cadcraft.exe instance..." -ForegroundColor Yellow
        $running | Stop-Process -Force
        Start-Sleep -Milliseconds 300
    }

    Copy-Item -Path $builtExe -Destination $targetExe -Force
    Write-Host "[CADCraft] Launching $targetExe" -ForegroundColor Green

    if ($AppArgs -and $AppArgs.Count -gt 0) {
        $argumentLine = ($AppArgs | ForEach-Object { ConvertTo-WindowsArgument $_ }) -join " "
        Start-Process -FilePath $targetExe -ArgumentList $argumentLine -WorkingDirectory $rootDir
    } else {
        Start-Process -FilePath $targetExe -WorkingDirectory $rootDir
    }
}
finally {
    Pop-Location
}
