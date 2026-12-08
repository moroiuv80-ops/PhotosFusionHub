# Generarea modelelor (opțional)

Alternativa la `scripts\get-models.ps1`: exporți singur grafurile ONNX din modelul original. Rust nu depinde de acest folder.

1. Python 3.11+ în PATH; ~5 GB liberi (descărcare ~1,5 GB, rezultat ~2,4 GB).
2. Modelul `google/embeddinggemma-2` e gated: acceptă termenii Gemma pe pagina lui de pe Hugging Face, apoi `hf auth login`.
3. `powershell -ExecutionPolicy Bypass -File tools\export\export.ps1`

Rezultă `models\onnx\*` (+ `models.local.sha256`) și `models\faces\*`. Scriptul compară vectorii ONNX cu modelul original și se oprește
dacă cosinusul scade sub 0,999. Hash-urile din `models.sha256` nu se potrivesc cu un export nou (exportul PyTorch nu e reproductibil bit cu
bit), de aceea `pfh model verify` folosește `models\onnx\models.local.sha256` când există.
Schimbarea versiunilor din `requirements.txt` poate schimba vectorii: refă indexul dacă o faci.
