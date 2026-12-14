@echo off
REM DLSS 5 Autopilot - build script
REM Requires Python 3.10+ and pyinstaller
cd /d "%~dp0"

echo [1/2] Checking PyInstaller...
python -m PyInstaller --version >nul 2>&1
if errorlevel 1 (
    echo     not installed, installing...
    python -m pip install --quiet pyinstaller certifi || goto :failed
)

echo [2/3] Building dlss5-autopilot.exe...
REM Everything the code reads from sys._MEIPASS: translations, the highlight
REM shader, and - when they were built here - the mirror helper and the
REM probe add-ons. Absolute paths: the spec file is written to %TEMP%.
set DATA=--add-data "%~dp0lang;lang" --add-data "%~dp0shaders\DLSS5_HighlightProtect.fx;shaders"
if exist "%~dp0mirror\out\dlss5-mirror.exe" set DATA=%DATA% --add-data "%~dp0mirror\out\dlss5-mirror.exe;mirror"
if not exist "%~dp0mirror\out\dlss5-mirror.exe" echo     no mirror\out\dlss5-mirror.exe - run mirror\build.bat first, or the mirror is left out
if exist "%~dp0probe\out\dlss5-probe.addon64" set DATA=%DATA% --add-data "%~dp0probe\out\dlss5-probe.addon64;probe"
if not exist "%~dp0probe\out\dlss5-probe.addon64" echo     no probe\out\dlss5-probe.addon64 - run probe\build.bat first, or the probe is left out
if exist "%~dp0probe\out\dlss5-probe.addon32" set DATA=%DATA% --add-data "%~dp0probe\out\dlss5-probe.addon32;probe"
python -m PyInstaller ^
    --onefile ^
    --windowed ^
    --name dlss5-autopilot ^
    --version-file "%~dp0version_info.txt" ^
    --icon "%~dp0dlss5-autopilot.ico" ^
    --distpath "%~dp0." ^
    --workpath "%TEMP%\dlss5-autopilot-build" ^
    --specpath "%TEMP%\dlss5-autopilot-build" ^
    %DATA% ^
    --noconfirm ^
    dlss5_autopilot.py || goto :failed

echo [3/3] Checking what the exe carries...
start "" /wait "%~dp0dlss5-autopilot.exe" --self-check
if errorlevel 1 echo     WARNING: the exe is missing a translation or a bundled file (dlss5-autopilot.exe --self-check)

echo.
echo Done: "%~dp0dlss5-autopilot.exe"
pause
exit /b 0

:failed
echo.
echo BUILD FAILED.
pause
exit /b 1
