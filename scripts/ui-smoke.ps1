# Încarcă interfața într-un Chrome/Edge headless și afișează erorile din consolă (ex. funcție folosită înainte de a fi definită).
#   powershell -ExecutionPolicy Bypass -File scripts\ui-smoke.ps1 [-Port 8123]
# Pornește un server de test cu date temporare (nu atinge data\ și photos\); în debug, web\ se citește de pe disc.
param([int]$Port = 8123)
$ErrorActionPreference = "Continue"
Set-Location (Split-Path -Parent $PSScriptRoot)
$env:Path += ";$env:USERPROFILE\.cargo\bin"
cargo build -q
if ($LASTEXITCODE -ne 0) { throw "cargo build a eșuat" }
$browser = @("$env:ProgramFiles\Google\Chrome\Application\chrome.exe", "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $browser) { throw "nu găsesc Chrome sau Edge" }
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("pfh-smoke-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory "$tmp\data", "$tmp\photos", "$tmp\profile" | Out-Null
$env:DATA_DIR = "$tmp\data"; $env:PHOTOS_DIR = "$tmp\photos"; $env:PORT = $Port; $env:LAN_ACCESS = "0"; $env:TLS_AUTO = "0"   # independent de .env-ul local (altfel LAN_ACCESS=1 ar porni HTTPS)
$srv = Start-Process target\debug\pfh.exe -PassThru -WindowStyle Hidden
try {
    for ($i = 0; $i -lt 40; $i++) { try { Invoke-WebRequest "http://127.0.0.1:$Port/api/status" -UseBasicParsing | Out-Null; break } catch { Start-Sleep -Milliseconds 500 } }
    $log = Join-Path $tmp "chrome.log"
    foreach ($lang in "ro", "en") {
        $dom = & $browser --headless=new --disable-gpu --user-data-dir="$tmp\profile-$lang" --lang=$lang --enable-logging=stderr --v=0 --virtual-time-budget=8000 --dump-dom "http://127.0.0.1:$Port/" 2> $log | Out-String
        $errs = Select-String -Path $log -Pattern "CONSOLE" | Where-Object { $_.Line -notmatch "autocomplete" }
        Write-Host "== $lang : $(@($errs).Count) erori în consolă"
        $errs | ForEach-Object { Write-Host $_.Line }
        if ($errs) { $script:bad = $true }
        # dicționarul en se încarcă doar în engleză: textul trebuie tradus (en) / rămas în română (ro)
        $want = if ($lang -eq "en") { "Skip to content" } else { "Sari la con" }
        if ($dom -notmatch [regex]::Escape($want) -or $dom -notmatch "<html lang=.$lang.") { Write-Host "== $lang : lipsește `"$want`" sau lang=$lang"; $script:bad = $true }
    }
} finally {
    Stop-Process -Id $srv.Id -Force
    Start-Sleep -Milliseconds 500
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
# accesibilitate: axe-core (WCAG 2.x A/AA) pe stările principale, ambele teme; pornește singur serverele de test (vezi scripts/axe-audit.mjs)
node scripts\axe-audit.mjs
if ($LASTEXITCODE -ne 0) { Write-Host "== axe: încălcări de accesibilitate"; $script:bad = $true }
if ($script:bad) { throw "UI smoke: erori în consolă sau încălcări axe" }
Write-Host "== UI smoke OK"
