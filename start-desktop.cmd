@echo off
setlocal
cd /d "%~dp0"
where cargo >nul 2>nul
if errorlevel 1 if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul
if errorlevel 1 (
  echo Install Rust MSVC from https://rustup.rs/ and the Visual Studio C++ build tools.
  pause
  exit /b 1
)
echo Building the Windows terminal. The first build can take several minutes.
cargo build --release --features desktop --target-dir target\desktop
if errorlevel 1 (
  pause
  exit /b 1
)
start "" "target\desktop\release\trading-terminal.exe"
