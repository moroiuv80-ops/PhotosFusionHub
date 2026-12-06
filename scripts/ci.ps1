# Verificări înainte de livrare: clippy, teste, vulnerabilități și licențe.
#   powershell -ExecutionPolicy Bypass -File scripts\ci.ps1 [-Slow]
# -Slow : rulează și testele pe modelul real (tests\model.rs, ~40 s) și scripts\ui-smoke.ps1 (Chrome headless)
# cargo-audit / cargo-deny sunt opționale: lipsa lor dă avertisment, nu eroare
#   (instalare: cargo install cargo-audit cargo-deny --locked)
param([switch]$Slow)
$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)
$env:Path += ";$env:USERPROFILE\.cargo\bin"

function Step($name, [scriptblock]$cmd) {
    Write-Host "== $name"
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$name a eșuat" }
}

Step "clippy" { cargo clippy --all-targets -- -D warnings }
Step "teste" { cargo test --lib --test api --test api_library --test api_media --test api_ops --test index_e2e --test jobs --test places --test cli }
if ($Slow) {
    Step "teste pe model real" { cargo test --test model }
    Step "UI smoke (Chrome headless)" { powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\ui-smoke.ps1" }
}

foreach ($t in @(@{ n = "audit"; a = @("audit") }, @{ n = "deny"; a = @("deny", "check") })) {
    if (Get-Command "cargo-$($t.n)" -ErrorAction SilentlyContinue) {
        Step "cargo $($t.n)" { cargo @($t.a) }
    } else {
        Write-Warning "cargo-$($t.n) nu e instalat: pasul e sărit"
    }
}
Write-Host "== CI OK"
