# Genereaza modelele in models\onnx și models\faces (vezi tools\export\README.md).
#   powershell -ExecutionPolicy Bypass -File tools\export\export.ps1 [argumente pentru export_onnx.py, ex. --skip-faces]
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$venv = Join-Path $root "tools\venv"
if (-not (Test-Path "$venv\Scripts\python.exe")) { python -m venv $venv; if ($LASTEXITCODE) { throw "python -m venv a esuat (e nevoie de Python 3.11+)" } }
& "$venv\Scripts\python.exe" -m pip install -r (Join-Path $PSScriptRoot "requirements.txt")
if ($LASTEXITCODE) { throw "pip install a esuat" }
Set-Location $root
& "$venv\Scripts\python.exe" tools\export\export_onnx.py @args
if ($LASTEXITCODE) { throw "exportul a esuat" }
Write-Host "== Gata. Verifica: pfh model verify"
