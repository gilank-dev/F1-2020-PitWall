@echo off
setlocal enableextensions

set "SRC_DIR=%~dp0"
if "%SRC_DIR:~-1%"=="\" set "SRC_DIR=%SRC_DIR:~0,-1%"

set "MODE=install"
set "SILENT=0"
for %%A in (%*) do (
  if /i "%%~A"=="--here" set "MODE=here"
  if /i "%%~A"=="--silent" set "SILENT=1"
)

if not exist "%SRC_DIR%\F1-PitWall.exe" (
  echo [ERROR] F1-PitWall.exe not found in "%SRC_DIR%".
  if "%SILENT%"=="0" pause
  exit /b 1
)

if /i "%MODE%"=="here" (
  set "TARGET_DIR=%SRC_DIR%"
) else (
  set "TARGET_DIR=%LOCALAPPDATA%\F1-PitWall"
  if not exist "%TARGET_DIR%" mkdir "%TARGET_DIR%"
  if not exist "%TARGET_DIR%\data" mkdir "%TARGET_DIR%\data"
  copy /y "%SRC_DIR%\F1-PitWall.exe" "%TARGET_DIR%\F1-PitWall.exe" >nul
  if exist "%SRC_DIR%\README.md" copy /y "%SRC_DIR%\README.md" "%TARGET_DIR%\README.md" >nul
  if exist "%SRC_DIR%\Uninstall_F1_PitWall.bat" copy /y "%SRC_DIR%\Uninstall_F1_PitWall.bat" "%TARGET_DIR%\Uninstall_F1_PitWall.bat" >nul
)

set "EXE_PATH=%TARGET_DIR%\F1-PitWall.exe"

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$sh = New-Object -ComObject WScript.Shell; " ^
  "$desk = [Environment]::GetFolderPath('Desktop'); " ^
  "$startMenu = [Environment]::GetFolderPath('Programs'); " ^
  "foreach ($base in @($desk, $startMenu)) { " ^
  "  $lnk = $sh.CreateShortcut((Join-Path $base 'F1 2020 Pit-Wall.lnk')); " ^
  "  $lnk.TargetPath = '%EXE_PATH%'; " ^
  "  $lnk.WorkingDirectory = '%TARGET_DIR%'; " ^
  "  $lnk.IconLocation = '%EXE_PATH%,0'; " ^
  "  $lnk.Description = 'F1 2020 Pit-Wall Telemetry & AI Race Engineer'; " ^
  "  $lnk.Save(); " ^
  "}"

netsh advfirewall firewall show rule name="F1-2020-PitWall-UDP" >nul 2>&1
if errorlevel 1 (
  netsh advfirewall firewall add rule name="F1-2020-PitWall-UDP" dir=in action=allow protocol=UDP localport=20777 >nul 2>&1
  netsh advfirewall firewall add rule name="F1-2020-PitWall-HUD" dir=in action=allow protocol=TCP localport=8765 >nul 2>&1
)

echo.
echo [OK] F1 2020 Pit-Wall ready at: "%EXE_PATH%"
echo [OK] Desktop and Start Menu shortcuts created: "F1 2020 Pit-Wall.lnk"
echo [OK] Portable data folder: "%TARGET_DIR%\data"
echo.
if "%SILENT%"=="0" pause
exit /b 0
