# PhotosFusionHub

**English** · **[Română](README.ro.md)**

**Live demo: [photosfusionhub.com](https://photosfusionhub.com)** (runs in your browser on simulated data, nothing to install)

[![PhotosFusionHub live demo](https://photosfusionhub.com/preview.png)](https://photosfusionhub.com)

**A local photo and video gallery with semantic search, 100% offline.** Type "dog on the beach", "summer 2023 mountains" or "winter 2021" and find the matching photos and videos: no cloud, no account, and no file ever leaves your computer.

It is a single Rust executable with the web interface embedded, two SQLite files for data, and an on-device AI model (EmbeddingGemma, via ONNX Runtime) that runs on the CPU. No Python, no external services.

```mermaid
flowchart LR
    B[Browser] -->|HTTP| S[axum server<br/>pfh.exe + embedded UI]
    S --> D[(index.db<br/>photos + vectors)]
    S --> L[(library.db<br/>albums, tags, accounts)]
    S --> M[EmbeddingGemma model<br/>ONNX Runtime, CPU]
    I[Indexer<br/>incremental scan] --> M
    I --> D
    W[Folder watcher] --> I
    P[(Your photo folders)] --> I
```

## Why

* **Private.** Nothing is sent anywhere: the model runs locally, and the map and place names are built in.
* **Find what you mean.** Search by meaning (text → photos/videos), "similar photos", natural-language periods and manual tags.
* **Portable.** One folder (the app, its data and, if you like, your photos) that you can copy to an external drive, a USB stick or a NAS: see [Portable edition](#portable-edition). The data is two SQLite files you can copy or back up at any time.
* **More than a gallery.** A built-in family tree (GEDCOM import/export), suggested events that turn into albums in one click, and bulk editing of date and location written into the file's EXIF, to repair photos whose metadata WhatsApp-style apps stripped. See [`docs/FEATURES.md`](docs/FEATURES.md#what-sets-it-apart).
* **Your photos stay safe.** Deletions go through a trash with scheduled emptying, and originals are only modified when you explicitly write a date or location into the files (rotations are non-destructive).

## Portable edition

The app is built around a simple idea: **your memories live on a medium you control**, and the tools to browse and present them travel with them. No cloud, no account, no installation.

1. **Build the package:** `powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -IncludeModels -Zip` creates `dist\PhotosFusionHub\` (and a `.zip`) containing `pfh.exe`, ONNX Runtime, `run.bat`, the documentation, `SHA256SUMS.txt` and, with `-IncludeModels`, the model (~2.4 GB).
2. **Copy it** to the external drive, USB stick or NAS where you keep your photos (ideally with the photos in `photos\` or in another folder on the same medium).
3. **Run `run.bat`** on any Windows computer: it checks the installation, starts the server and opens the gallery in your browser.
4. **Browse and present:** semantic search, timeline, offline map, "On this day", exportable albums, slideshow.

**When you move the folder,** photos are recognised by content: search vectors, thumbnails, tags, albums and favourites are kept (covered by an automated test). The first scan after a move reads each file once. **Limits:** Windows only for now; a folder added from the interface is stored with its full path, so if the drive gets a different letter you add it again (no photos are lost); videos need `ffmpeg` installed separately. Details: [`docs/FEATURES.md`](docs/FEATURES.md).

## Features

**Search and browse**
* semantic search (text → photos/video), "similar photos", natural-language periods ("winter 2021")
* gallery with filters: tags (manual and automatic), albums, favourites, folders, timeline, file types
* events grouped by time and place (offline city names from GeoNames) and a disk-space report
* an "On this day" strip with photos from the same day in earlier years
* offline map: GPS photos as clustered points over country outlines; clicking a cluster opens the gallery filtered by place

**Organise**
* albums, saved searches, non-destructive rotation, album export (folder or `.zip`)
* archive: photos hidden from the gallery but kept (they still appear in albums)
* stacks: bursts and near-identical photos grouped under one cover
* exact and near-duplicate detection, resolved through the trash
* structured import `Year\Year-Month [Event]` with hash-verified copy or move
* date and location can be written into the file's EXIF

**Formats**
* JPEG, PNG, WebP, GIF, BMP, TIFF, HEIC/HEIF and RAW (via the embedded JPEG)
* video: metadata, thumbnails, seekable playback (needs `ffmpeg`/`ffprobe` on `PATH`)

**Family** (optional, off by default)
* people: offline face detection and recognition with small models (YuNet + SFace), automatic grouping, naming, merging
* person profiles and an interactive family tree; GEDCOM 5.5.1 import/export
* personal data: administrators and editors manage it; viewers can only browse people and the family tree (read-only)

**Multi-user**
* accounts with roles (administrator / editor / viewer) and network access with sessions
* Romanian and English interface, light/dark theme, installable app (PWA)

## Quick start (Windows)

1. Build (stable Rust, [rustup](https://rustup.rs)):
   ```
   cargo build --release
   ```
2. Generate the model (one-off: ~1.5 GB download, ~2.4 GB result, needs Python 3.11+; see [`MODEL.md`](MODEL.md)):
   ```
   powershell -ExecutionPolicy Bypass -File tools\export\export.ps1
   ```
   Put `onnxruntime.dll` (Microsoft, MIT) next to `pfh.exe` or in `runtime\` (see [`MODEL.md`](MODEL.md)).
3. Check the installation and start:
   ```
   target\release\pfh check
   run.bat
   ```
4. Open `http://127.0.0.1:8000`, add a folder with photos and press **Scan** ("Scanează").

The first indexing is the longest (see [Performance](#performance)); afterwards only new photos are processed.

## Configuration

Set variables in `.env` (copy `.env.example`) or in the environment. Precedence: environment > `.env` > `data/settings.json` (settings made in the UI) > defaults.

| Variable | Default | Purpose |
|---|---|---|
| `PHOTOS_DIR` | `photos` (next to the app) | starting folder (managed from the UI afterwards) |
| `DATA_DIR` | `.\data` | index, library, thumbnails, backups |
| `ONNX_DIR` | `models\onnx` | the ONNX graphs + `tokenizer.json` |
| `HOST` / `PORT` | `127.0.0.1` / `8000` | server address |
| `LAN_ACCESS` | `0` | `1` = network access (needs `ACCESS_PASSWORD` or accounts) |
| `ACCESS_PASSWORD`, `LAN_READONLY`, `LAN_SESSION_HOURS` | — / `1` / `12` | network access |
| `LOCAL_AUTO_ADMIN` | `1` | `0` = connections from this machine also need to log in (**required behind a reverse proxy on the same machine**) |
| `SESSION_IDLE_MINUTES` | `30` | network sessions close after this much inactivity (`0` = off) |
| `TLS_CERT`, `TLS_KEY` | — | your own HTTPS certificate: PEM certificate and private key (both or neither) |
| `TLS_AUTO` | `1` | with `LAN_ACCESS=1` and no `TLS_CERT`/`TLS_KEY`, the app generates its own self-signed certificate (`0` = plain HTTP) |
| `EMBED_DIM`, `IMAGE_SOFT_TOKENS` | `768`, `140` | **do not change** once you have an index: old vectors become incomparable |
| `BATCH_SIZE`, `PREP_WORKERS`, `ORT_THREADS` | `8`, min(4, CPU), `0` (all) | indexing speed and CPU load |
| `VIDEO`, `FFMPEG_PATH`, `FFPROBE_PATH` | `1`, from `PATH` | video support |
| `ORT_DYLIB_PATH` | next to the executable | path to ONNX Runtime |
| `MAX_UPLOAD_MB`, `WATCH_QUIET`, `WATCH_TICK` | `2048`, `20`, `2` | uploads and folder watching |

The full list, with explanations, is in [`.env.example`](.env.example).

## Command line

```
pfh serve                       # the web server (default)
pfh scan                        # incremental scan, no UI
pfh search "summer 2023 beach"  # search from the terminal (-k 10, --sort date-desc, --no-nl)
pfh check [--full]              # check the installation; --full loads the model and measures speed
pfh check --full --save-vectors ref.bin   # then, after a change: --compare ref.bin (are the vectors identical?)
pfh model verify                # verify the model files' hashes
```

## Security

* Listens on `127.0.0.1` only by default. `Host` (DNS rebinding), `Origin`, `Sec-Fetch-Site` and an `X-PFH` header (CSRF) are checked, plus a CSP (scripts run only if they are in a file served by the app or match a known hash: no `unsafe-inline`) and anti-clickjacking headers.
* Network access (`LAN_ACCESS=1`) requires a password or accounts, uses `HttpOnly`/`SameSite=Strict` sessions, locks out after 5 failed attempts and is read-only by default. Each account has at most one active session; logins are logged to `data/access.log`.
* **HTTPS:** with `LAN_ACCESS=1` the app serves HTTPS by itself. On first start it generates a self-signed certificate in `data/tls/` (valid for `localhost`, this computer's name and network address, and `ALLOWED_HOSTS`); the browser asks for an exception once. It is renewed 30 days before expiring, and regenerated when those names change. Use `TLS_CERT`/`TLS_KEY` for your own certificate, or `TLS_AUTO=0` for plain HTTP (only behind a VPN or an HTTPS proxy). With HTTPS on, plain `http://` requests to the same port are not answered: open the `https://` address (`pfh url` prints it; `run.bat` uses it). HSTS is deliberately not sent, because with a self-signed certificate it would make the browser exception impossible.
* **Reverse proxy on the same machine** (nginx, Caddy...): set `LOCAL_AUTO_ADMIN=0`. Connections from this machine are administrator without logging in, and a local proxy's clients all arrive from `127.0.0.1` (nginx's default config adds no `X-Forwarded-*` headers), so without it everyone behind the proxy would be an administrator. Also list the public name in `ALLOWED_HOSTS`.
* Passwords are stored with scrypt. Local paths are hidden from users without administrator rights.
* Deletions in the UI move the file into a trash inside the scanned folder (30 days by default). In "library" mode the file is not touched; it just leaves the library.

## Performance

Indexing runs the model on the **CPU**, in fp32; at 140 soft tokens about 5.7 s per photo was measured on 4 CPU threads, so a large library takes hours or days to index. Start the first scan overnight; afterwards only new photos are processed and the folder watcher picks them up by itself. On your own machine, `pfh check --full` measures the speed and estimates the time for 1,000 / 10,000 / 50,000 photos.

Searching is fast once indexed: on 65,000 synthetic photos, a search with default filters took ~10–20 ms and a gallery page ~20 ms (vectors live in RAM, ~3 KB per photo).

## Tests

```
cargo clippy --all-targets -- -D warnings
cargo test --lib --test api --test api_library --test api_media --test api_ops --test index_e2e --test jobs --test places --test cli
```

Or everything, plus `cargo audit`/`cargo deny`: `powershell -File scripts\ci.ps1` (`-Slow` adds tests on the real model and a headless-Chrome UI test). Measured coverage of the fast tests: ~87% of lines.

## Code layout

```
src/
  main.rs, check.rs            CLI: serve | scan | search | check | model verify
  config.rs, db.rs, hash.rs    configuration, SQLite (migrations via PRAGMA user_version), blake2b
  embed/                       ONNX Runtime: model, image preprocessing, tokenizer
  indexer.rs, importer.rs      incremental scan, structured import
  store/                       in-RAM index, filters, search, library, people/genealogy
  trash.rs, duplicates.rs, stacks.rs, exporter.rs, watcher.rs, faces.rs, gedcom.rs, raw.rs
  video.rs, media.rs, exif_*.rs, geo.rs, events.rs, nlquery.rs
  server/                      axum: routes, security (security.rs), library, operations
web/                           the interface (HTML/CSS/JS, no build step), embedded in the executable
scripts/                       ci, ui-smoke, packaging, model download
tests/                         integration tests
```

## Known limitations

* CPU only and fp32 only (an int8 variant was dropped: ~1.3× faster but much less faithful vectors). GPU is untried.
* Tested on **Windows**. Linux and Docker support (including NAS) is planned: [`cross-platform.md`](cross-platform.md).
* HEIC is tested on a generated file, not on real iPhone photos; the decoder (`heic`) is young.
* Near-duplicate search is brute force (no BLAS): fast for thousands of photos, slower for tens of thousands.
* Source-code comments and some script messages are in Romanian; the documentation is bilingual (`*.md` English, `*.ro.md` Romanian).

## Documentation

Every document has an English version and a Romanian one (`*.ro.md`).

* [`MODEL.md`](MODEL.md): the model, files, hashes, download
* [`THIRD_PARTY.md`](THIRD_PARTY.md): third-party components, licences, patents
* [`cross-platform.md`](cross-platform.md): the plan for Linux, Docker and low-resource systems
* [`docs/FEATURES.md`](docs/FEATURES.md): the full feature overview, including the portable edition
* [`docs/GLOSAR.md`](docs/GLOSAR.md): glossary of interface terms (Romanian → English, single file); read it before adding UI text
* [`.env.example`](.env.example): every setting, with comments

## License

The code is licensed under the **GNU AGPL-3.0-only** ([`LICENSE`](LICENSE)). The reason: the HEIC decoder (`heic`) is AGPL-3.0 (or commercial); if you offer the application to others, including over a network, you owe them the complete source.

**The model is not covered by the code licence.** EmbeddingGemma is a Google model under the Gemma terms of use; the ONNX files derived from it remain under those terms. Details and the other components: [`THIRD_PARTY.md`](THIRD_PARTY.md).
