@echo off
setlocal
REM Fast pre-commit validation: IPC contract audit, types, frontend bundle, Rust compile + clippy.
REM   scripts\check.cmd            cargo check
REM   scripts\check.cmd --clippy   cargo clippy instead of check
REM   scripts\check.cmd --test     run the Rust unit tests (backend only)
REM   scripts\check.cmd --backend  skip the frontend build (Rust only)
REM The IPC audit runs in every mode: a few hundred ms of source parsing that
REM catches one side referencing a name the other side never defines.

set "RUST_CMD=check"
if /i "%~1"=="--clippy" set "RUST_CMD=clippy"
if /i "%~1"=="--test" set "RUST_CMD=test"
if /i "%~1"=="--test" set "RUST_ARGS=test -p nextdesktop --lib -- --test-threads=1"
if not defined RUST_ARGS set "RUST_ARGS=%RUST_CMD% -p nextdesktop --message-format short"

pushd "%~dp0.."
set "ROOT=%CD%"

where cargo >nul 2>&1 && set "CARGO_CMD=cargo"
if not defined CARGO_CMD if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "CARGO_CMD=%USERPROFILE%\.cargo\bin\cargo.exe"
if not defined CARGO_CMD (
  echo [nextdesktop] ERROR: cargo not found on PATH.
  popd & exit /b 127
)
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%ROOT%\src-tauri\target"

set "FAIL="

if /i "%~1"=="--backend" set "SKIP_FE=1"
if /i "%~1"=="--test" set "SKIP_FE=1"

where node >nul 2>&1 && set "NODE_CMD=node"

if not defined FAIL if defined NODE_CMD (
  echo ==== ipc contract audit ====
  call %NODE_CMD% "%~dp0audit-ipc.mjs" || set "FAIL=ipc audit"
)
if defined FAIL goto :done
if not defined NODE_CMD echo [nextdesktop] NOTE: node not on PATH, ipc audit skipped

if not defined FAIL if not defined SKIP_FE (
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
    "%CARGO_CMD%" %RUST_ARGS% || set "FAIL=rust %RUST_CMD%"
  )
)

:done
popd
if defined FAIL (
  echo.
  echo FAILED: %FAIL%
  exit /b 1
)
echo.
echo All checks passed.
exit /b 0
