@echo off
setlocal
set "CARGO_HOME=D:\PersonalAI\Cache\cargo"
set "RUSTUP_HOME=%USERPROFILE%\.rustup"
set "TEMP=D:\PersonalAI\Cache\temp"
set "TMP=D:\PersonalAI\Cache\temp"

set "APP_EXE=D:\PersonalAI\App\E.V.A.exe"
if exist "%APP_EXE%" (
    start "" "%APP_EXE%"
    exit /b 0
)

set "REL_EXE=D:\PersonalAI\Cache\eva-desktop-target\release\eva-desktop.exe"
if exist "%REL_EXE%" (
    start "" "%REL_EXE%"
    exit /b 0
)

set "DBG_EXE=D:\PersonalAI\Cache\eva-desktop-target\debug\eva-desktop.exe"
if exist "%DBG_EXE%" (
    start "" "%DBG_EXE%"
    exit /b 0
)

pushd "%~dp0desktop-shell\src-tauri"
cargo run
set "EC=%ERRORLEVEL%"
popd
exit /b %EC%
