@echo off
REM Load the MSVC developer environment (PATH / INCLUDE / LIB) so cargo can link.
REM Safe to call repeatedly — a no-op inside an already-loaded developer prompt.
if defined VSCMD_VER goto :eof
where cl.exe >nul 2>&1 && goto :eof

set "VCVARS="
call :try_root "%ProgramFiles(x86)%"
call :try_root "%ProgramFiles%"
call :try_root "C:\Program Files"
call :try_root "C:\Program Files (x86)"
call :try_root "D:\Program Files"
call :try_root "E:\Program Files"

if defined VCVARS goto :load
echo [nextdesktop] ERROR: vcvars64.bat not found.
echo [nextdesktop]        Install Visual Studio Build Tools with the "Desktop C++"
echo [nextdesktop]        workload, or run this from a Developer Command Prompt.
exit /b 1

:load
call "%VCVARS%" >nul 2>&1
if errorlevel 1 (
  echo [nextdesktop] ERROR: loading "%VCVARS%" failed.
  exit /b 1
)
exit /b 0

:try_root
if defined VCVARS exit /b 0
for /d %%V in ("%~1\Microsoft Visual Studio\*") do (
  if exist "%%V\VC\Auxiliary\Build\vcvars64.bat" set "VCVARS=%%V\VC\Auxiliary\Build\vcvars64.bat"
  for /d %%E in ("%%V\*") do (
    if exist "%%E\VC\Auxiliary\Build\vcvars64.bat" set "VCVARS=%%E\VC\Auxiliary\Build\vcvars64.bat"
  )
)
exit /b 0
