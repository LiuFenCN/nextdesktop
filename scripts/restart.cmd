@echo off
setlocal
REM Restart the locally built NexDesk.exe (run scripts\build.cmd first).
pushd "%~dp0.."
if not exist "NexDesk.exe" (
  echo [nexdesk] NexDesk.exe not found. Run: scripts\build.cmd
  popd & exit /b 1
)
taskkill /F /IM NexDesk.exe >nul 2>&1
timeout /t 2 /nobreak >nul
start "" "%CD%\NexDesk.exe"
popd
exit /b 0
