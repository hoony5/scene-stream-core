@echo off
setlocal
if not defined WindowsSdkDir (
  echo Run from x64 Visual Studio Developer Command Prompt.
  exit /b 1
)
set "AUDIO=target\native-eval\audio"
powershell -NoProfile -Command "$p='target\native-eval\audio.zip'; if (!(Test-Path -LiteralPath $p) -or (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash -ne 'C840D7EC02983597BE12F9362AF2D3552F7353795788D3B5504F2059496E7FE8') { exit 1 }; Expand-Archive -LiteralPath $p -DestinationPath 'target\native-eval\audio' -Force -ErrorAction Stop"
if errorlevel 1 exit /b 1
if not exist "%AUDIO%\include\audiocpp.h" exit /b 1
if not exist "%AUDIO%\libs\audiocpp.lib" exit /b 1
cl /nologo /utf-8 /O2 /std:c++20 /EHsc /W4 /DAUDIOCPP_USE_DLL /I"%AUDIO%\include" native\windows\Audio.cpp /Fo:target\native-eval\audio.obj /Fe:"%AUDIO%\libs\scene-audio-win.exe" /link /LIBPATH:"%AUDIO%\libs" audiocpp.lib
if errorlevel 1 exit /b 1
if not exist "target\release\audio\libs" mkdir "target\release\audio\libs"
if errorlevel 1 exit /b 1
copy /Y "%AUDIO%\libs\*.dll" "target\release\audio\libs\" >nul
if errorlevel 1 exit /b 1
copy /Y "%AUDIO%\libs\scene-audio-win.exe" "target\release\audio\libs\" >nul
if errorlevel 1 exit /b 1
copy /Y "%AUDIO%\LICENSE" "target\release\audio\LICENSE" >nul
if errorlevel 1 exit /b 1
