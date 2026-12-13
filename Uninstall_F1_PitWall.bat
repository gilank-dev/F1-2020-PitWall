@echo off
setlocal enableextensions

set "SILENT=0"
if /i "%~1"=="--silent" set "SILENT=1"

taskkill /im F1-PitWall.exe /f >nul 2>&1

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$desk = [Environment]::GetFolderPath('Desktop'); " ^
  "$startMenu = [Environment]::GetFolderPath('Programs'); " ^
  "foreach ($base in @($desk, $startMenu)) { " ^
  "  $p = Join-Path $base 'F1 2020 Pit-Wall.lnk'; " ^
  "  if (Test-Path $p) { Remove-Item -Force $p }; " ^
  "}"

if exist "%LOCALAPPDATA%\F1-PitWall\F1-PitWall.exe" (
  del /q "%LOCALAPPDATA%\F1-PitWall\F1-PitWall.exe" >nul 2>&1
  del /q "%LOCALAPPDATA%\F1-PitWall\README.md" >nul 2>&1
)

echo.
echo [OK] Shortcuts and %LOCALAPPDATA%\F1-PitWall executable removed.
echo [INFO] Saved configs/history in data\ were preserved unless deleted manually.
echo.
if "%SILENT%"=="0" pause
exit /b 0
