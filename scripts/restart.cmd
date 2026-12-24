@echo off
setlocal
REM Restart the locally built NextDesktop.exe (run scripts\build.cmd first).
pushd "%~dp0.."
if not exist "NextDesktop.exe" (
  echo [nextdesktop] NextDesktop.exe not found. Run: scripts\build.cmd
  popd & exit /b 1
)
taskkill /F /IM NextDesktop.exe >nul 2>&1
timeout /t 2 /nobreak >nul
start "" "%CD%\NextDesktop.exe"
popd
exit /b 0
