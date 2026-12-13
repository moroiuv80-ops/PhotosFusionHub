@echo off
rem PhotosFusionHub (Rust) - pornește serverul și deschide browserul.
rem Setările se pot schimba din .env (vezi .env.example) sau din variabilele de mai jos.
cd /d "%~dp0"

rem Folderul de poze implicit este .\photos (se creează gol); schimbă-l cu PHOTOS_DIR sau din interfață.
rem Datele (index, miniaturi, setări) stau în .\data; schimbă-le cu DATA_DIR.

rem executabil: cel de lângă script (instalare portabilă) sau cel compilat; altfel se compilează acum
set PFH=pfh.exe
if not exist "%PFH%" set PFH=target\release\pfh.exe
if not exist "%PFH%" (
  echo Compilez aplicatia ^(o singura data, cateva minute^)...
  cargo build --release || (echo Compilarea a esuat. & pause & exit /b 1)
)

rem verificare rapidă; dacă găsește probleme le afișează și oprește
"%PFH%" check >nul 2>&1
if errorlevel 1 (
  echo Verificarea instalarii a gasit probleme:
  "%PFH%" check
  pause
  exit /b 1
)

rem deschide browserul după ce serverul a apucat să pornească
rem adresa reală (http sau https, portul din PORT/.env)
set "PFHURL=http://127.0.0.1:8000"
for /f "delims=" %%u in ('"%PFH%" url 2^>nul') do set "PFHURL=%%u"
start "" cmd /c "timeout /t 3 >nul & start %PFHURL%"
"%PFH%" serve
pause
