@echo off
setlocal
if not "%~2"=="" exit /b 1
if /I "%~1"=="contract" (
  powershell -NoProfile -Command "$p='target\native-eval\ftlc-x64-windows.exe'; if (!(Test-Path -LiteralPath $p) -or (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash -ne '2C666F9048ABDE8BE4886BDF8DDB9A7E3F00D90681A8DB58F6032FCF817B3B47') { exit 1 }"
  if errorlevel 1 exit /b 1
  target\native-eval\ftlc-x64-windows.exe -std=c++23 -O3 native\capture_contract.cpp -o target\native-eval\capture-contract-ftlc.exe
  if errorlevel 1 exit /b 1
  target\native-eval\capture-contract-ftlc.exe
  if errorlevel 1 exit /b 1
  exit /b 0
)
rem FTLC's standalone linker cannot consume the Windows SDK/WinRT import
rem libraries or MSVC objects. Never silently compile the WGC adapter with it.
if not "%~1"=="" if /I not "%~1"=="wgc" if /I not "%~1"=="fixture" (
  echo Usage: build-capture.cmd [wgc^|contract^|fixture]
  exit /b 1
)
if not defined WindowsSdkDir (
  echo Run from x64 Visual Studio Developer Command Prompt.
  exit /b 1
)
if not exist target mkdir target
if /I "%~1"=="fixture" (
  cl /nologo /O2 /std:c++20 /EHsc /W4 native\windows\CaptureFixture.cpp /Fo:target\scene-capture-fixture-win.obj /Fe:target\scene-capture-fixture-win.exe /link d3d11.lib dxgi.lib dwmapi.lib user32.lib
  if errorlevel 1 exit /b 1
  exit /b 0
)
cl /nologo /O2 /std:c++20 /EHsc /W4 /I"%WindowsSdkDir%Include\%WindowsSDKVersion%cppwinrt" native\windows\Capture.cpp /Fo:target\scene-capture-win.obj /Fe:target\scene-capture-win.exe /link d3d11.lib dxgi.lib windowsapp.lib user32.lib
