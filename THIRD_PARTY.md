# Third-party components and notes

**English** · **[Română](THIRD_PARTY.ro.md)**

* **EmbeddingGemma 2** (Google): the embeddings model. Its licence and terms of use also apply to the ONNX graphs derived from it;
  accept them on Hugging Face before downloading it. The ONNX graphs are not in the git history: they are generated locally from the original model
  (see `MODEL.md`), under the same terms. Exporting to ONNX is a modification of the model.
* **ONNX Runtime** (Microsoft, MIT): `onnxruntime.dll`, loaded at run time.
* **GeoNames** `cities1000` (CC BY 4.0, https://www.geonames.org): city/country names for GPS, embedded in the
  binary from `resources/geo/` (see `resources/geo/LICENSE.txt`).
* **Natural Earth** 50m `admin_0_countries` (public domain, https://www.naturalearthdata.com): the country outlines on the map, simplified in `web/geo/world.json`.
* **Natural Earth** 50m `rivers_lake_centerlines` (public domain): the rivers on the map, simplified in `web/geo/rivers.json`.
* **Wikidata** (CC0, https://www.wikidata.org): the historical landmarks on the family timeline, extracted once with `tools/events/fetch_events.py` into `web/data/events.json` (the extraction date is in the file).
* **FFmpeg** (LGPL/GPL, depending on the build): used as an external process (`ffmpeg`, `ffprobe`) for videos;
  it is not included in the package.
* **heic** (HEIC/HEIF decoder, pure Rust): licence `AGPL-3.0-only OR LicenseRef-Imazen-Commercial`; used under AGPL-3.0, so `pfh` is AGPL-3.0-only:
  if you offer the application to others (including over a network), you owe them the complete source under the same licence.
* **Patents:** HEVC/H.265 (HEIC/HEIF) and H.264 may be covered by third-party patents. The HEIC decoder (`heic`) grants copyright
  rights only, not patent licences. Use these formats in accordance with the law and licences of your jurisdiction.
* **Rust libraries** (axum, tokio, rusqlite/SQLite, image, tokenizers, ort, notify, zip, scrypt, rayon, chrono, rustls, rcgen, etc.):
  permissive licences (MIT / Apache-2.0 / BSD); the full list: `cargo tree`.
* **Web interface** (`web/`): it comes from the Python PhotosFusionHub application and has no external dependencies (no CDN).

## Face models (optional)

* **YuNet** (`face_detection_yunet_2023mar.onnx`, MIT) and **SFace** (`face_recognition_sface_2021dec.onnx`, Apache-2.0), from OpenCV Zoo.
  Run locally with ONNX Runtime; nothing is sent outside the computer. The SFace licence is the one declared by OpenCV Zoo; check it in the
  model directory's `LICENSE` file before any commercial redistribution.
