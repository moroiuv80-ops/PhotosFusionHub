# pfh portable: Windows + Linux + Docker, and good on weak systems

**English** · **[Română](cross-platform.ro.md)**

> Status: **plan, not implemented.** Written on 2026-12-06.

## Context
The 5-stage audit is finished. The new requirement: the app must run on **any server** (the QNAP TS-253D is only the example: Celeron J4125, 4 cores, no AVX, 4–8 GB RAM), in **Docker**, on Linux or Windows, with the **initial indexing done right there** (the current number of photos does not matter). So: (A) the code must work on Linux, (B) a Docker image, (C) a low-resource mode that keeps RAM and CPU under control.

## What I found (verified in the code)
- **Linux blocker #1, paths:** `config::normpath` (`config.rs:310`) replaces `/` with `\` and compares prefixes with `\\` and lower case (`store/library.rs:420,885`, `store/view.rs:31,176`, `store/mod.rs:614`, `indexer.rs:172,1203`, `server/routes.rs:235,321,337`, `importer.rs:430`, `stacks.rs:38,43`, `server/ops.rs:442`). On Linux every path would be wrong. The tests use `C:\Photos`.
- **Linux blocker #2, ONNX Runtime:** `embed::find_ort_dll` (`embed/mod.rs:13-30`) only looks for `onnxruntime.dll`. `ort` is `load-dynamic`, so on Linux it needs `libonnxruntime.so` (same version as the DLL: 1.32.0).
- **Memory:** `Embedder::load` (`embed/mod.rs:271`) always loads the LM (1.08 GB of data) + vision_140 (0.67 GB) + vision_70 (0.67 GB), even if the server only searches. Searching needs only the LM.
- **Network inside a container:** clients through the Docker bridge are "remote" (not loopback) → they need `LAN_ACCESS=1` + `ACCESS_PASSWORD` (with `LAN_READONLY=0` the password grants the admin role, from which you create accounts). The mechanism exists; it only needs documenting. `HOST` becomes `0.0.0.0` automatically with `LAN_ACCESS=1`.
- **No `target-cpu=native`** (there is no `.cargo/config`), so the binary does not require exotic instructions. `matrixmultiply` detects the CPU at run time.
- **Tools:** Docker Desktop and WSL Ubuntu are installed but stopped; no Rust Linux targets (build inside a container, no cross-compiling).
- The data is already portable: thumbnails are keyed by content hash (`key = chash`), the library (tags, albums) too; only `photos.path` is absolute. No data migration from Windows is planned (the index is built at the destination).

## Stage A: runs natively on Linux (prerequisite)
1. **Platform-independent path model:** `normpath` uses `std::path::MAIN_SEPARATOR`; case-insensitive comparison only on Windows; "root + separator" prefixes through a shared helper (replaces the ~10 `format!("{}\\", …)`). Goal: same code, unchanged behaviour on Windows.
2. **ORT library by platform:** `onnxruntime.dll` / `libonnxruntime.so` / `.dylib` in `find_ort_dll` and the messages in `check.rs`.
3. **Platform-neutral tests:** a helper (e.g. in `tests/common`) for test paths; remove the hard-coded `C:\Photos` / `Z:\nu\exista`.
4. **Linux validation:** `scripts/ci.ps1 -Linux` runs `cargo clippy` + the fast suite in a `rust:1-bookworm` container (Docker Desktop). Without this we cannot say it works on Linux.

## Stage B: Docker image
- Two-stage `Dockerfile`: build `rust:1-bookworm` (dependency cache) → runtime `debian:bookworm-slim` with `ffmpeg` (build argument, optional), `curl` (healthcheck), `libonnxruntime.so` 1.32.0 downloaded at build time with a verified SHA-256, a non-root user (configurable UID/GID for QNAP share permissions).
- Volumes: `/data`, `/photos`, `/models` (the model is **not** baked into the image: 2.4 GB and the Gemma licence; it is mounted as described in `MODEL.md`). Default variables: `HOST=0.0.0.0`, `LAN_ACCESS=1`, `DATA_DIR=/data`, `PHOTOS_DIR=/photos`, `ONNX_DIR=/models/onnx`. `ACCESS_PASSWORD` is mandatory: without it the container refuses to start with a clear message (otherwise the interface would be locked).
- `HEALTHCHECK` on `/api/whoami`; **clean shutdown on SIGTERM** (`docker stop`): I will check `server::run` (tokio's `signal` is enabled, but I have not confirmed it handles SIGTERM and stops indexing) and add it if missing; log to stdout for `docker logs`.
- Example `docker-compose.yml` + `DOCKER.md`: steps for QNAP Container Station (Create Application, `/share/...` paths, CPU/RAM limits, `TZ`, first login with the shared password and creating accounts), rebuilding/updating.
- `scripts/docker-build.ps1`: builds and produces `pfh-image.tar.gz` (`docker save`) for import into Container Station. **arm64** (`buildx`, ORT aarch64) is provided as an argument, **unverified** (no hardware).
- HTTPS stays through `TLS_CERT/TLS_KEY` or a reverse proxy (documented), not in the image.

## Stage C: low-resource mode (all platforms)
1. **Image model loaded only when needed:** the `vision_*` sessions become lazy (loaded at the first indexing) and are released when the scan ends; the LM stays (search). The `MODEL_IDLE_MINUTES` option (default 0 = off) unloads the LM too after inactivity and reloads it on the first search. Target, measured: idle RSS far below the current one (measured before/after with `docker stats`/Task Manager; no figures promised in advance).
2. **Defaults from detected resources:** core count and memory from the cgroup (container limits) / system; a `LOW_RESOURCE=1` preset (or automatic under a RAM threshold) sets `BATCH_SIZE`, `PREP_WORKERS`, `ORT_THREADS` (cores−1 while serving), `MAX_ZIPS`, a smaller SQLite cache. Explicit variables keep priority.
3. **Indexing that does not clog the server:** a configurable pause between batches (`INDEX_PAUSE_MS`, `std` only, no new dependencies) + the existing night window (`schedule`); Docker CPU limiting (`cpus:`) is documented. Test: forced stop in the middle of a scan and resume without losses (extend `tests/index_e2e.rs`).
4. **Diagnostics:** `pfh check` shows the CPU model, AVX/AVX2 presence, RAM and cgroup limits, and warns clearly if ORT does not start; `pfh check --full` (exists, `bench.rs`) gives the time estimate on that machine, so you get the J4125 figures by running it on the NAS.
5. RAM for vectors: ~3 KB/photo (768×4 B). The formula goes into `DOCKER.md`; f16 storage stays unimplemented (a `shortcut:` comment), to revisit past ~500,000 photos.

## Order, commits, reversibility
A (one commit) → B (one commit) → C1, C2–C4 (one each). A git repo exists; after each: clippy `-D warnings` + the fast suite on Windows + the suite in a Linux container. Stage C1 touches `embed/` (the most sensitive): test with the fake embedder + manual check with the real model.

## End-to-end verification
- Windows: clippy + fast tests + `scripts\ui-smoke.ps1` with unchanged results.
- Linux: `scripts/ci.ps1 -Linux` green.
- Docker (Docker Desktop, with the real model mounted and a small folder of photos): `docker run` → `/api/whoami`, `/api/status`, scan, text search, `docker stop` (exit code 0, no corruption in `index.db`), health `healthy`, `docker stats` before/after C1.
- Not verifiable by me: **ORT on a CPU without AVX (J4125)**, the real speed on the QNAP, and Container Station. Your step: load the image into Container Station and run `docker exec <container> pfh check --full`; if ORT does not start without AVX, plan B = ORT built without AVX or an older version.

## Not doing now
Native cross-compilation for QNAP without Docker, a QPKG app, publishing on Docker Hub, an int8 model (low fidelity), GPU, Kubernetes, migrating an existing index between platforms (absolute paths differ; re-index at the destination).
