@echo off
setlocal
REM NexDesk one-shot build.
REM   scripts\build.cmd            debug build -> NexDesk.exe at the repo root
REM   scripts\build.cmd --release  release build
REM Every path is derived from this script's location — no machine-specific
REM absolutes, so it works on a fresh clone and for another developer.

set "PROFILE=debug"
set "PROFILE_FLAG="
if /i "%~1"=="--release" (
  set "PROFILE=release"
  set "PROFILE_FLAG=--release"
)

pushd "%~dp0.."
set "ROOT=%CD%"

where npm >nul 2>&1 || (
  echo [nexdesk] ERROR: npm not found on PATH. Install Node.js 20+.
  popd & exit /b 127
)
set "NPM_CMD=npm"

where cargo >nul 2>&1 && set "CARGO_CMD=cargo"
if not defined CARGO_CMD if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "CARGO_CMD=%USERPROFILE%\.cargo\bin\cargo.exe"
if not defined CARGO_CMD (
  echo [nexdesk] ERROR: cargo not found on PATH. Install Rust via rustup.
  popd & exit /b 127
)

REM Set NEXDESK_CARGO_TARGET_DIR when another cargo project locks the default
REM target dir on this machine.
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%ROOT%\src-tauri\target"

echo ==== NexDesk build ^(profile: %PROFILE%^) ====
echo    root:   %ROOT%
echo    target: %CARGO_TARGET_DIR%
echo.

echo ---- [1/3] frontend ----
if not exist "%ROOT%\node_modules\@tauri-apps\cli" (
  echo    installing dependencies...
  call "%NPM_CMD%" install --no-audit --no-fund || (echo [nexdesk] npm install failed & popd & exit /b 1)
)
call "%NPM_CMD%" run build || (echo [nexdesk] frontend build failed & popd & exit /b 1)

echo ---- [2/3] rust ----
cd /d "%ROOT%\src-tauri"
call "%~dp0msvc-env.cmd" || (popd & exit /b 1)
"%CARGO_CMD%" build -p nexdesk %PROFILE_FLAG% --message-format short || (echo [nexdesk] rust build failed & popd & exit /b 1)

echo ---- [3/3] stage exe ----
set "BUILT=%CARGO_TARGET_DIR%\%PROFILE%\nexdesk.exe"
if not exist "%BUILT%" (
  echo [nexdesk] ERROR: expected output missing: %BUILT%
  popd & exit /b 1
)
copy /Y "%BUILT%" "%ROOT%\NexDesk.exe" >nul
echo.
echo OK: %ROOT%\NexDesk.exe
popd
exit /b 0
