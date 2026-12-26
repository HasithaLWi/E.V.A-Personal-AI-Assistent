@echo off
setlocal
set "CARGO_HOME=D:\PersonalAI\Cache\cargo"
set "RUSTUP_HOME=%USERPROFILE%\.rustup"
set "TEMP=D:\PersonalAI\Cache\temp"
set "TMP=D:\PersonalAI\Cache\temp"

if not exist "%CARGO_HOME%" mkdir "%CARGO_HOME%"
if not exist "%TEMP%" mkdir "%TEMP%"

pushd "%~dp0"
if "%~1"=="" (
    cargo run --bin eva -- status
) else (
    cargo %*
)
set "EXIT_CODE=%ERRORLEVEL%"
popd
exit /b %EXIT_CODE%
