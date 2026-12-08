# The model (EmbeddingGemma 2, ONNX fp32)

**English** · **[Română](MODEL.ro.md)**

The app runs **offline**, through ONNX Runtime, on three graphs exported once from Google's EmbeddingGemma 2 model.
The graphs are **fixed artefacts**: the app itself neither contains nor needs Python or PyTorch.
You either download the ready-made files or generate them yourself with the optional script in `tools/export` (see below).

## Download

The files are not in git (each is over 100 MB); they are attached to a **Release** of the repository (`models-v1`). A script downloads them and verifies SHA-256:

```
powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1
pfh model verify
```

The model stays under Google's **Gemma terms of use**, which also apply to the ONNX graphs derived from it. Read them on Hugging Face
(the EmbeddingGemma page) before downloading or redistributing the files. Exporting to ONNX is a modification of the original model.

## Generate it yourself (alternative)

Needs Python 3.11+, ~5 GB of disk and acceptance of the Gemma terms on Hugging Face (`hf auth login`):

```
powershell -ExecutionPolicy Bypass -File tools\export\export.ps1
pfh model verify
```

The script downloads `google/embeddinggemma-2`, exports the graphs, checks the vectors against the original model (cosine ≥ 0.999) and writes
`models\onnx\models.local.sha256`. A fresh PyTorch export is not bit-identical, so `pfh model verify` uses that file when it exists.
Details: `tools/export/README.md`.

## Files required in `models\onnx\` (~2.4 GB)

| File | Role | SHA-256 |
|---|---|---|
| `lm.onnx` + `lm.onnx.data` | text, and image+text fusion | `73e375fe…2b550` / `62d80161…105e5` |
| `vision_140.onnx` + `.data` | images (140 soft tokens) | `dcfd9507…8e281` / `2b25ffda…94fb6` |
| `vision_70.onnx` + `.data` | video frames (70 soft tokens, optional) | `6e8cf939…17f19` / `fb0bf6fc…c841` |
| `tokenizer.json` | tokenizer (Rust crate `tokenizers`) | `4d777ef5…28be4` |

The full hashes are in `models.sha256` (`sha256sum` format). Each `.onnx` finds its `.onnx.data` in the same folder;
do not rename the files or move them separately.

## Other required components

* `onnxruntime.dll` (+ `onnxruntime_providers_shared.dll`): searched in the order `ORT_DYLIB_PATH`, next to `pfh.exe`, the current folder,
  `runtime\` in the project. A copy is in `runtime\`.
* `ffmpeg` / `ffprobe` (optional): for videos only.

## Verification

```
pfh check --full     # loads the model and measures speed
```

Only fp32 is supported. The int8 variants were dropped: about 1.3× faster, but image vectors only reached
~0.86–0.88 similarity to fp32.

Changing any parameter that changes the vectors (`IMAGE_SOFT_TOKENS`, `EMBED_DIM`) requires a new index.

## Models for people (optional, ~39 MB) — `models\faces\`

Face recognition (the "People" section) uses two small fp32 models from [OpenCV Zoo](https://github.com/opencv/opencv_zoo):

| File | Role | Size | Licence | SHA-256 |
|---|---|---|---|---|
| `yunet.onnx` (`face_detection_yunet_2023mar.onnx`) | detection + 5 landmarks (fixed 640×640 input) | 0.2 MB | MIT | `8f2383e4…52fa4` |
| `sface.onnx` (`face_recognition_sface_2021dec.onnx`) | 128-value vector per face | 37 MB | Apache-2.0 | `0ba9fbfa…34e79` |

Download them from `https://huggingface.co/opencv/face_detection_yunet` and `https://huggingface.co/opencv/face_recognition_sface`
(the `.onnx` files) and rename them. Without them the app works normally and "People" stays off (`pfh check` reports it as optional).
The feature is switched on from the Panel → "People (face recognition)" and is off by default: it is biometric data, managed by
administrators and editors (viewers can only browse named people and the family tree). Grouping threshold: cosine ≥ 0.45 (see `faces::MATCH`).
