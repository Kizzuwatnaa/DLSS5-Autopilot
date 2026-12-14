@echo off
rem Builds fakehost64/32 next to this file and runs each against the built add-on.
setlocal
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
for /f "usebackq delims=" %%i in (`call "%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS=%%i"
cd /d "%~dp0"
call :one x64 64 || exit /b 1
call :one x86 32 || exit /b 1
exit /b 0
:one
setlocal
call "%VS%\VC\Auxiliary\Build\vcvarsall.bat" %1 >nul 2>nul
cd /d "%~dp0"
cl /nologo /O2 /MT /EHsc /std:c++17 /I ..\third_party\reshade\include /I ..\third_party\imgui fakehost.cpp /Fofakehost%2.obj /Fefakehost%2.exe || exit /b 1
del /q fakehost%2.obj fakehost%2.exp fakehost%2.lib 2>nul
del /q dlss5-probe.json dlss5-clip-request.json dlss5-bench.json dlss5-bench-request.json 2>nul
if exist Pictures rmdir /s /q Pictures
echo == fakehost%2
"%~dp0fakehost%2.exe" "%~dp0..\out\dlss5-probe.addon%2" || exit /b 1
type dlss5-probe.json
dir /b Pictures\DLSS5-Autopilot
if exist dlss5-probe.json.tmp echo LEFTOVER TMP
if exist dlss5-clip-request.json.tmp echo LEFTOVER CLIP TMP
if exist dlss5-bench.json.tmp echo LEFTOVER BENCH TMP
if exist Pictures\DLSS5-Autopilot\*.tmp echo LEFTOVER PNG TMP
endlocal
exit /b 0
