@echo off
setlocal
REM NextDesktop one-shot build.
REM   scripts\build.cmd            debug build -> NextDesktop.exe at the repo root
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
  echo [nextdesktop] ERROR: npm not found on PATH. Install Node.js 20+.
  popd & exit /b 127
)
REM npm must be called UNQUOTED: call "npm" resolves npm.cmd through a path
REM that breaks its own %~dp0 lookup (npm-prefix.js MODULE_NOT_FOUND).

where cargo >nul 2>&1 && set "CARGO_CMD=cargo"
if not defined CARGO_CMD if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "CARGO_CMD=%USERPROFILE%\.cargo\bin\cargo.exe"
if not defined CARGO_CMD (
  echo [nextdesktop] ERROR: cargo not found on PATH. Install Rust via rustup.
  popd & exit /b 127
)

REM Set NEXDESK_CARGO_TARGET_DIR when another cargo project locks the default
REM target dir on this machine.
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%ROOT%\src-tauri\target"

echo ==== NextDesktop build ^(profile: %PROFILE%^) ====
echo    root:   %ROOT%
echo    target: %CARGO_TARGET_DIR%
echo.

echo ---- [1/3] frontend ----
if not exist "%ROOT%\node_modules\@tauri-apps\cli" (
  echo    installing dependencies...
  call npm install --no-audit --no-fund || (echo [nextdesktop] npm install failed & popd & exit /b 1)
)
call npm run build || (echo [nextdesktop] frontend build failed & popd & exit /b 1)

echo ---- [2/3] rust ----
cd /d "%ROOT%\src-tauri"
call "%~dp0msvc-env.cmd" || (popd & exit /b 1)
"%CARGO_CMD%" build -p nextdesktop %PROFILE_FLAG% --message-format short || (echo [nextdesktop] rust build failed & popd & exit /b 1)

echo ---- [3/3] stage exe ----
set "BUILT=%CARGO_TARGET_DIR%\%PROFILE%\nextdesktop.exe"
if not exist "%BUILT%" (
  echo [nextdesktop] ERROR: expected output missing: %BUILT%
  popd & exit /b 1
)
copy /Y "%BUILT%" "%ROOT%\NextDesktop.exe" >nul || (echo [nextdesktop] ERROR: could not replace NextDesktop.exe - it is still running, exit it first. The fresh binary is at %BUILT% & popd & exit /b 1)
echo.
echo OK: %ROOT%\NextDesktop.exe
popd
exit /b 0
