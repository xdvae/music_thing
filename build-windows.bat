@echo off
REM Builds TuneBox and makes a portable "dist" folder you can double-click.
REM Needs Rust (https://rustup.rs) installed once.
setlocal
cd /d "%~dp0"

where cargo >nul 2>nul || (
  echo Rust is not installed. Get it from https://rustup.rs then run this again.
  pause & exit /b 1
)

cargo build --release || (pause & exit /b 1)

if not exist dist mkdir dist
copy /y target\release\tunebox.exe dist\ >nul

if not exist dist\yt-dlp.exe (
  echo Downloading yt-dlp.exe ...
  powershell -NoProfile -Command "Invoke-WebRequest https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe -OutFile dist\yt-dlp.exe"
)
if not exist dist\deno.exe (
  echo Downloading deno.exe ...
  powershell -NoProfile -Command "Invoke-WebRequest https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip -OutFile deno.zip; Expand-Archive -Force deno.zip dist; Remove-Item deno.zip"
)

echo.
echo Done. Open dist\tunebox.exe
start "" dist
pause
