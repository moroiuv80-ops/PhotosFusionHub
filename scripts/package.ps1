# Creează o distribuție portabilă în dist\PhotosFusionHub\
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1 [-IncludeModels] [-Zip] [-Out dist]
# -IncludeModels : copiază și models\onnx (~2,4 GB) în pachet
# -Zip           : creează și dist\PhotosFusionHub.zip
param(
    [switch]$IncludeModels,
    [switch]$Zip,
    [string]$Out = "dist"
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:Path += ";$env:USERPROFILE\.cargo\bin"

Write-Host "== Compilez (release)…"
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "compilarea a eșuat" }

$dest = Join-Path $Out "PhotosFusionHub"
if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
New-Item -ItemType Directory -Force $dest | Out-Null

Copy-Item target\release\pfh.exe $dest
$ort = @(
    "runtime\onnxruntime.dll",
    "runtime\onnxruntime_providers_shared.dll"
)
foreach ($f in $ort) {
    if (Test-Path $f) { Copy-Item $f $dest } elseif ($f -like "*onnxruntime.dll") { throw "lipsește $f (necesar)" }
}
Copy-Item scripts\run-portable.bat (Join-Path $dest "run.bat")
Copy-Item .env.example, .env.example.ro, README.md, README.ro.md, MODEL.md, MODEL.ro.md, models.sha256, THIRD_PARTY.md, THIRD_PARTY.ro.md $dest
New-Item -ItemType Directory -Force (Join-Path $dest "docs") | Out-Null
Copy-Item docs\FEATURES.md, docs\FEATURES.ro.md (Join-Path $dest "docs")   # README trimite la ele
New-Item -ItemType Directory -Force (Join-Path $dest "models\onnx") | Out-Null
if (Test-Path models\faces) {   # modelele de fețe (~39 MB, opționale): se copiază mereu, sunt mici
    New-Item -ItemType Directory -Force (Join-Path $dest "models\faces") | Out-Null
    Copy-Item models\faces\* (Join-Path $dest "models\faces") -Force
}

if ($IncludeModels) {
    Write-Host "== Copiez modelele (poate dura)…"
    Copy-Item models\onnx\* (Join-Path $dest "models\onnx") -Recurse -Force
} else {
    "Copiază aici lm.onnx(+.data), vision_140.onnx(+.data), vision_70.onnx(+.data) și tokenizer.json (vezi MODEL.md)." |
        Set-Content -Encoding utf8 (Join-Path $dest "models\onnx\CITESTE-MA.txt")
}

# SHA-256 pentru fiecare fișier (verificare după copiere/descărcare: Get-FileHash sau `certutil -hashfile`)
$destFull = (Resolve-Path $dest).Path   # $dest e relativ, iar FullName absolut: tăierea prefixului trebuie făcută pe calea completă
$sums = Get-ChildItem $dest -Recurse -File | Where-Object { $_.Name -ne "SHA256SUMS.txt" } | ForEach-Object {
    "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.FullName.Substring($destFull.Length + 1).Replace("\", "/")
}
[IO.File]::WriteAllText((Join-Path (Resolve-Path $dest) "SHA256SUMS.txt"), (($sums -join "`n") + "`n")) # fără BOM: `sha256sum -c` îl acceptă

$mb = [math]::Round((Get-ChildItem $dest -Recurse -File | Measure-Object Length -Sum).Sum / 1MB)
Write-Host "== Gata: $dest ($mb MB)"
if ($Zip) {
    $zipPath = Join-Path $Out "PhotosFusionHub.zip"
    if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
    tar -a -c -f $zipPath -C (Split-Path (Resolve-Path $dest)) (Split-Path $dest -Leaf) # Compress-Archive nu poate scrie arhive > 2 GB (modelele)
    if ($LASTEXITCODE -ne 0) { throw "tar a eșuat" }
    Write-Host "== Arhivă: $zipPath"
    "{0}  {1}" -f (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower(), (Split-Path $zipPath -Leaf) | ForEach-Object { [IO.File]::WriteAllText("$((Resolve-Path $zipPath)).sha256", "$_`n") }
}
