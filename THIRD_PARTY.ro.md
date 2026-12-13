# Componente terțe și note

**[English](THIRD_PARTY.md)** · Română

* **EmbeddingGemma 2** (Google) — modelul de embeddings. Licența și termenii de utilizare ai modelului se aplică și
  grafurilor ONNX derivate din el; acceptă-i pe Hugging Face înainte de a-l descărca. Grafurile ONNX nu sunt în istoricul git:
  se generează local din modelul original (vezi `MODEL.ro.md`), cu aceiași termeni. Exportul în ONNX e o modificare a modelului.
* **ONNX Runtime** (Microsoft, MIT) — `onnxruntime.dll`, încărcat la rulare.
* **GeoNames** `cities1000` (CC BY 4.0, https://www.geonames.org) — nume de orașe/țări pentru GPS, încorporate în
  binar din `resources/geo/` (vezi `resources/geo/LICENSE.txt`).
* **Natural Earth** 50m `admin_0_countries` (domeniu public, https://www.naturalearthdata.com) — contururile de țări de pe hartă, simplificate în `web/geo/world.json`.
* **Natural Earth** 50m `rivers_lake_centerlines` (domeniu public) — râurile de pe hartă, simplificate în `web/geo/rivers.json`.
* **Wikidata** (CC0, https://www.wikidata.org) â reperele istorice de pe cronologia familiei, extrase o singurÄ datÄ cu `tools/events/fetch_events.py` Ã®n `web/data/events.json` (data extragerii e Ã®n fiÈier).
* **FFmpeg** (LGPL/GPL, în funcție de build) — folosit ca proces extern (`ffmpeg`, `ffprobe`) pentru videoclipuri;
  nu este inclus în pachet.
* **heic** (decodor HEIC/HEIF, Rust pur) — licență `AGPL-3.0-only OR LicenseRef-Imazen-Commercial`; se folosește sub AGPL-3.0, deci `pfh` este AGPL-3.0-only:
  aplicația e de uz familial; dacă o oferi altora (inclusiv prin rețea), le datorezi sursa completă sub aceeași licență.
* **Brevete:** HEVC/H.265 (HEIC/HEIF) și H.264 pot fi acoperite de brevete terțe. Decodorul HEIC (`heic`) acordă doar
  drepturi de autor, nu licențe de brevet. Folosește aceste formate conform legislației și licențelor din jurisdicția ta.
* **Biblioteci Rust** (axum, tokio, rusqlite/SQLite, image, tokenizers, ort, notify, zip, scrypt, rayon, chrono, rustls, rcgen etc.) —
  licențe permisive (MIT / Apache-2.0 / BSD); lista completă: `cargo tree`.
* **Interfața web** (`web/`) provine din aplicația Python PhotosFusionHub și nu are dependențe externe (fără CDN).

## Modele de fețe (opțional)

* **YuNet** (`face_detection_yunet_2023mar.onnx`, MIT) și **SFace** (`face_recognition_sface_2021dec.onnx`, Apache-2.0), din OpenCV Zoo.
  Rulate local cu ONNX Runtime; nu se trimite nimic în afara calculatorului. Licența SFace e cea declarată de OpenCV Zoo; verific-o în
  fișierul `LICENSE` din directorul modelului înainte de redistribuire comercială.
