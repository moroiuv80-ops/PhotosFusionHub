# Modelul (EmbeddingGemma 2, ONNX fp32)

**[English](MODEL.md)** · Română

Aplicația rulează **offline**, prin ONNX Runtime, trei grafuri exportate o singură dată din modelul Google EmbeddingGemma 2.
Grafurile sunt **artefacte fixe**: aplicația în sine nu conține și nu are nevoie de Python sau PyTorch.
Fie descarci fișierele gata exportate, fie le generezi singur cu scriptul opțional din `tools/export` (vezi mai jos).

## Descărcare

Fișierele nu sunt în git (peste 100 MB fiecare), ci atașate unui **Release** al depozitului (`models-v1`). Script cu verificare SHA-256:

```
powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1
pfh model verify
```

Modelul rămâne sub **termenii de utilizare Gemma** ai Google: i se aplică și grafurilor ONNX derivate din el. Citește-i pe Hugging Face
(pagina EmbeddingGemma) înainte să descarci sau să redistribui fișierele. Exportul în ONNX este o modificare a modelului original.

## Generează-le singur (alternativă)

Cere Python 3.11+, ~5 GB liberi și acceptarea termenilor Gemma pe Hugging Face (`hf auth login`):

```
powershell -ExecutionPolicy Bypass -File tools\export\export.ps1
pfh model verify
```

Scriptul descarcă `google/embeddinggemma-2`, exportă grafurile, compară vectorii cu modelul original (cosinus ≥ 0,999) și scrie
`models\onnx\models.local.sha256`. Un export PyTorch nou nu e identic bit cu bit, deci `pfh model verify` folosește acel fișier când există.
Detalii: `tools/export/README.md`.

## Fișiere necesare în `models\onnx\` (~2,4 GB)

| Fișier | Rol | SHA-256 |
|---|---|---|
| `lm.onnx` + `lm.onnx.data` | text și fuziunea imagine+text | `73e375fe…2b550` / `62d80161…105e5` |
| `vision_140.onnx` + `.data` | imagini (140 soft tokens) | `dcfd9507…8e281` / `2b25ffda…94fb6` |
| `vision_70.onnx` + `.data` | cadre de video (70 soft tokens, opțional) | `6e8cf939…17f19` / `fb0bf6fc…c841` |
| `tokenizer.json` | tokenizer (crate Rust `tokenizers`) | `4d777ef5…28be4` |

Hash-urile complete sunt în `models.sha256` (format `sha256sum`). Fiecare `.onnx` își găsește `.onnx.data` în același folder;
nu redenumi și nu muta separat fișierele.

## Alte componente necesare

* `onnxruntime.dll` (+ `onnxruntime_providers_shared.dll`): căutate în ordinea `ORT_DYLIB_PATH`, lângă `pfh.exe`, folderul curent,
  `runtime\` din proiect. O copie este în `runtime\`.
* `ffmpeg` / `ffprobe` (opțional): doar pentru videoclipuri.

## Verificare

```
pfh check --full     # încarcă modelul și măsoară viteza
```

Doar fp32 este suportat. Variantele int8 au fost eliminate: câștig de viteză ~1,3×, dar vectorii de imagine ajungeau la
similaritate ~0,86–0,88 față de fp32.

Modificarea oricărui parametru care schimbă vectorii (`IMAGE_SOFT_TOKENS`, `EMBED_DIM`) cere un index nou.

## Modele pentru persoane (opțional, ~39 MB) — `models\faces\`

Recunoașterea facială (secțiunea „Persoane”) folosește două modele mici din [OpenCV Zoo](https://github.com/opencv/opencv_zoo), fp32:

| Fișier | Rol | Mărime | Licență | SHA-256 |
|---|---|---|---|---|
| `yunet.onnx` (`face_detection_yunet_2023mar.onnx`) | detecție + 5 repere (intrare fixă 640×640) | 0,2 MB | MIT | `8f2383e4…52fa4` |
| `sface.onnx` (`face_recognition_sface_2021dec.onnx`) | vector de 128 valori per față | 37 MB | Apache-2.0 | `0ba9fbfa…34e79` |

Descarcă-le de la `https://huggingface.co/opencv/face_detection_yunet` și `https://huggingface.co/opencv/face_recognition_sface`
(fișierele `.onnx`) și redenumește-le. Fără ele aplicația merge normal, iar „Persoane” rămâne oprită (`pfh check` o raportează ca opțională).
Funcția se pornește din Panou → „Persoane (recunoaștere facială)” și e oprită implicit: sunt date biometrice, gestionate de
administrator și editor (vizitatorii pot doar vedea persoanele cu nume și arborele genealogic). Prag de grupare: cosinus ≥ 0,45 (vezi `faces::MATCH`).
