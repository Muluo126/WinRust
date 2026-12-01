@echo off
setlocal
cd /d "%~dp0"
if defined WINRUST_MSVC_ENV call "%WINRUST_MSVC_ENV%"
where cl >nul 2>nul
if errorlevel 1 call "..\..\..\..\msvc-toolchain\msvc\setup_x64.bat"
where cl >nul 2>nul
if errorlevel 1 exit /b 1
pushd vendor\Detours\src
nmake /nologo
if errorlevel 1 (popd & exit /b 1)
popd
if not exist build mkdir build
cl /nologo /std:c++17 /EHsc /O2 /MT /utf-8 /W4 /LD /I"vendor\Detours\include" hook.cpp /Fobuild\hook.obj /Febuild\winrust-dialog-hook-v0.4.dll /link /EXPORT:DetourFinishHelperProcessExport,@1 /INCREMENTAL:NO /LIBPATH:"vendor\Detours\lib.X64" detours.lib ole32.lib shell32.lib uuid.lib user32.lib comdlg32.lib bcrypt.lib
if errorlevel 1 exit /b 1
cl /nologo /std:c++17 /EHsc /O2 /MT /utf-8 /W4 controller.cpp /Fobuild\controller.obj /Febuild\winrust-dialog-native.exe /link /SUBSYSTEM:WINDOWS /INCREMENTAL:NO ole32.lib shell32.lib uuid.lib user32.lib
if errorlevel 1 exit /b 1
cl /nologo /std:c++17 /EHsc /O2 /MT /utf-8 /W4 test.cpp /Fobuild\test.obj /Febuild\dialog-native-test-client.exe /link /INCREMENTAL:NO ole32.lib oleaut32.lib shell32.lib uuid.lib user32.lib comdlg32.lib
if errorlevel 1 exit /b 1
exit /b 0
