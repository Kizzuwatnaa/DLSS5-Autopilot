@echo off
rem Builds out\dlss5-probe.addon64 and out\dlss5-probe.addon32 (MSVC, /O2, static CRT /MT).
setlocal
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
set "VS="
for /f "usebackq delims=" %%i in (`call "%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS=%%i"
if not defined VS (echo vswhere found no MSVC & exit /b 1)
cd /d "%~dp0"
if not exist out mkdir out
call :one x64 64 || exit /b 1
call :one x86 32 || exit /b 1
del /q out\*.obj out\*.exp out\*.lib out\*.res 2>nul
echo built out\dlss5-probe.addon64 and out\dlss5-probe.addon32
exit /b 0

:one
setlocal
call "%VS%\VC\Auxiliary\Build\vcvarsall.bat" %1 >nul || exit /b 1
cd /d "%~dp0"
rc /nologo /fo out\probe%2.res probe.rc || exit /b 1
cl /nologo /O2 /MT /EHsc /std:c++17 /W4 /GS /DUNICODE /D_UNICODE /I third_party\reshade\include /I third_party\imgui /I third_party\stb probe.cpp out\probe%2.res /Foout\probe%2.obj /Feout\dlss5-probe.addon%2 /link /DLL /OPT:REF /OPT:ICF || exit /b 1
endlocal
exit /b 0
