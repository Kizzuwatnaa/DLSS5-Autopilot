@echo off
rem Builds out\dlss5-mirror.exe (MSVC, x64, /O2, static CRT /MT), the helper of core/mirror.py.
setlocal
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
set "VS="
for /f "usebackq delims=" %%i in (`call "%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS=%%i"
if not defined VS (echo vswhere found no MSVC & exit /b 1)
call "%VS%\VC\Auxiliary\Build\vcvarsall.bat" x64 >nul || exit /b 1
cd /d "%~dp0"
if not exist out mkdir out
cl /nologo /O2 /MT /EHsc /std:c++17 /W4 /GS /DUNICODE /D_UNICODE /D_CRT_SECURE_NO_WARNINGS mirror.cpp /Foout\mirror.obj /Feout\dlss5-mirror.exe /link d3d11.lib dxgi.lib user32.lib /SUBSYSTEM:CONSOLE /OPT:REF /OPT:ICF || exit /b 1
del /q out\*.obj 2>nul
echo built out\dlss5-mirror.exe
exit /b 0
