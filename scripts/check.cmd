@echo off
setlocal
REM Fast pre-commit validation: types, frontend bundle, Rust compile + clippy.
REM   scripts\check.cmd            cargo check
REM   scripts\check.cmd --clippy   cargo clippy instead of check
REM   scripts\check.cmd --backend  skip the frontend build (Rust only)

set "RUST_CMD=check"
if /i "%~1"=="--clippy" set "RUST_CMD=clippy"

pushd "%~dp0.."
set "ROOT=%CD%"

where cargo >nul 2>&1 && set "CARGO_CMD=cargo"
if not defined CARGO_CMD if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "CARGO_CMD=%USERPROFILE%\.cargo\bin\cargo.exe"
if not defined CARGO_CMD (
  echo [nexdesk] ERROR: cargo not found on PATH.
  popd & exit /b 127
)
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%ROOT%\src-tauri\target"

set "FAIL="

if /i not "%~1"=="--backend" (
  echo ==== typecheck ====
  call npm run typecheck || set "FAIL=typecheck"
  if not defined FAIL (
    echo ==== frontend build ====
    call npm run build || set "FAIL=frontend build"
  )
)

if not defined FAIL (
  echo ==== rust %RUST_CMD% ====
  cd /d "%ROOT%\src-tauri"
  call "%~dp0msvc-env.cmd" || set "FAIL=msvc env"
  if not defined FAIL (
    "%CARGO_CMD%" %RUST_CMD% -p nexdesk --message-format short || set "FAIL=rust %RUST_CMD%"
  )
)

popd
if defined FAIL (
  echo.
  echo FAILED: %FAIL%
  exit /b 1
)
echo.
echo All checks passed.
exit /b 0
