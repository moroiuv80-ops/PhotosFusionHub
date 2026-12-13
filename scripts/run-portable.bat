@echo off
rem PhotosFusionHub - instalare portabilă: pornește serverul și deschide browserul.
rem Setările se pun în .env (copiază .env.example) sau în variabile de mediu.
cd /d "%~dp0"

if not exist "models\onnx\lm.onnx" (
  echo Lipsesc grafurile ONNX din "%~dp0models\onnx".
  echo Copiaza folderul models\onnx ^(lm.onnx, vision_140.onnx, vision_70.onnx, tokenizer.json^) sau vezi README.md.
  pause
  exit /b 1
)

pfh.exe check >nul 2>&1
if errorlevel 1 (
  echo Verificarea instalarii a gasit probleme:
  pfh.exe check
  pause
  exit /b 1
)

rem adresa reală (http sau https, portul din PORT/.env)
set "PFHURL=http://127.0.0.1:8000"
for /f "delims=" %%u in ('pfh.exe url 2^>nul') do set "PFHURL=%%u"
start "" cmd /c "timeout /t 3 >nul & start %PFHURL%"
pfh.exe serve
pause
