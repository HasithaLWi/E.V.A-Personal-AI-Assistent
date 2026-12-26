@echo off
setlocal
set "PORT=%~1"
if "%PORT%"=="" set "PORT=18080"

set "LORA_ARG="
set "ADAPTER_PTR=D:\PersonalAI\Models\Adapters\active-adapter.txt"
if not exist "%ADAPTER_PTR%" goto :no_lora
set "ADAPTER_PATH="
set /p "ADAPTER_PATH="<"%ADAPTER_PTR%"
if "%ADAPTER_PATH%"=="" goto :no_lora
if exist "%ADAPTER_PATH%" set "LORA_ARG=--lora "%ADAPTER_PATH%""
:no_lora

if /I "%~2"=="cpu" (
    pushd "D:\PersonalAI\Runtime\llama.cpp"
    .\llama-server.exe -m "D:\PersonalAI\Models\Qwen3\Qwen3-1.7B-Q4_K_M.gguf" %LORA_ARG% -c 4096 -np 1 -t 3 -tb 4 -fa on --jinja --host 127.0.0.1 --port %PORT%
) else (
    pushd "D:\PersonalAI\Runtime\llama.cpp-vulkan"
    .\llama-server.exe -m "D:\PersonalAI\Models\Qwen3\Qwen3-1.7B-Q4_K_M.gguf" %LORA_ARG% -c 4096 -ctk q8_0 -ctv q8_0 -np 1 -ngl 99 -t 3 -tb 4 -fa on --jinja --poll 100 --prio 2 --host 127.0.0.1 --port %PORT%
)
set "EXIT_CODE=%ERRORLEVEL%"
popd
exit /b %EXIT_CODE%
