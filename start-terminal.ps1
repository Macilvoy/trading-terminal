# Build and launch the loopback terminal in the current console. Windows PowerShell 5.1+
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path (Join-Path $cargoBin 'cargo.exe'))) {
    $env:Path = "$cargoBin;$env:Path"
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'Rust Cargo is missing. Install the Rust MSVC toolchain first: https://rustup.rs/'
}
& cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'Rust build failed.' }
$exe = Join-Path $PSScriptRoot 'target\release\trading-terminal.exe'
$proc = Start-Process -FilePath $exe -NoNewWindow -PassThru
try {
    $ready = $false
    for ($i=0; $i -lt 40; $i++) {
        if ($proc.HasExited) { throw "Terminal exited ($($proc.ExitCode)). Check port 8765." }
        try {
            $response = Invoke-WebRequest -Uri 'http://127.0.0.1:8765/api/state' -UseBasicParsing -TimeoutSec 1
            $data = $response.Content | ConvertFrom-Json
            if ($response.StatusCode -eq 200 -and $null -ne $data.market -and -not $proc.HasExited) { $ready = $true; break }
        } catch { }
        Start-Sleep -Milliseconds 250
    }
    if (-not $ready) { throw 'Terminal did not become ready.' }
    Start-Process 'http://127.0.0.1:8765'
    Write-Host 'Paper trading only. Press Ctrl+C here to stop the terminal.'
    Wait-Process -Id $proc.Id
} finally {
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -ErrorAction SilentlyContinue }
}
