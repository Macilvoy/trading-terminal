# Run the Windows build against synthetic prices in a new, isolated profile.
param([string]$Binary = ".\target\debug\trading-terminal.exe")
$ErrorActionPreference = 'Stop'
$previous = $env:TRADING_TERMINAL_DATA_DIR
$profilePath = Join-Path ([IO.Path]::GetTempPath()) ("terminal-" + [guid]::NewGuid())
$env:TRADING_TERMINAL_DATA_DIR = $profilePath
try {
    $app = Start-Process -PassThru -FilePath $Binary -ArgumentList '--demo'
    for ($i=0; $i -lt 100; $i++) {
        $app.Refresh()
        if ($app.HasExited) { throw 'Desktop exited on startup' }
        if ($app.MainWindowTitle -like 'Trading Terminal*Paper trading*') {
            $snapshot = Invoke-RestMethod -Uri 'http://127.0.0.1:8765/api/state' -TimeoutSec 2
            if ($snapshot.fresh -and $snapshot.market.selection.source -eq 'demo') { break }
        }
        Start-Sleep -Milliseconds 200
    }
    if ($i -eq 100) { throw 'No desktop window with an isolated demo engine' }
    Start-Sleep -Seconds 2
    if (-not $app.CloseMainWindow()) { throw 'Could not close the desktop window' }
    if (-not $app.WaitForExit(15000)) { throw 'Desktop did not shut down the local engine' }
    if ($app.ExitCode -ne 0) { throw "Desktop returned $($app.ExitCode)" }
    Write-Host 'Desktop open, demo feed and shutdown passed.'
} finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id }
    $env:TRADING_TERMINAL_DATA_DIR = $previous
    if (Test-Path $profilePath) { Remove-Item -LiteralPath $profilePath -Recurse -Force -ErrorAction SilentlyContinue }
}
