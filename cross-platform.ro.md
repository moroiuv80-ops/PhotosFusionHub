# pfh portabil: Windows + Linux + Docker, și bun pe sisteme slabe

**[English](cross-platform.md)** · Română

## Context
Auditul în 5 etape e încheiat (commit-uri până la `6e03723`). Cerința nouă: aplicația trebuie să ruleze pe un **server oarecare** (QNAP TS-253D e doar exemplul: Celeron J4125, 4 nuclee, fără AVX, 4–8 GB RAM), în **Docker**, pe Linux sau Windows, cu **indexarea inițială făcută chiar acolo** (numărul actual de poze nu contează). Deci: (A) codul trebuie să meargă pe Linux, (B) o imagine Docker, (C) un mod economic care ține RAM-ul și CPU-ul sub control.

## Ce am găsit (verificat în cod)
- **Blocaj Linux #1 — căi:** `config::normpath` (`config.rs:310`) înlocuiește `/` cu `\` și compară prefixe cu `\\` și litere mici (`store/library.rs:420,885`, `store/view.rs:31,176`, `store/mod.rs:614`, `indexer.rs:172,1203`, `server/routes.rs:235,321,337`, `importer.rs:430`, `stacks.rs:38,43`, `server/ops.rs:442`). Pe Linux orice cale ar fi greșită. Testele folosesc `C:\Photos`.
- **Blocaj Linux #2 — ONNX Runtime:** `embed::find_ort_dll` (`embed/mod.rs:13-30`) caută doar `onnxruntime.dll`. `ort` e `load-dynamic`, deci pe Linux trebuie `libonnxruntime.so` (aceeași versiune ca DLL-ul: 1.32.0).
- **Memorie:** `Embedder::load` (`embed/mod.rs:271`) încarcă mereu LM (1,08 GB date) + vision_140 (0,67 GB) + vision_70 (0,67 GB), chiar dacă serverul doar caută. Pentru căutare e nevoie doar de LM.
- **Rețea în container:** clienții prin bridge Docker sunt „la distanță" (nu loopback) → cer `LAN_ACCESS=1` + `ACCESS_PASSWORD` (cu `LAN_READONLY=0` parola dă rol admin, de unde creezi conturi). Mecanismul există; trebuie doar documentat. `HOST` devine `0.0.0.0` automat cu `LAN_ACCESS=1`.
- **Fără `target-cpu=native`** (nu există `.cargo/config`), deci binarul nu cere instrucțiuni exotice. `matrixmultiply` detectează CPU la rulare.
- **Unelte:** Docker Desktop și WSL Ubuntu sunt instalate, dar oprite; nu există ținte Rust Linux (se construiește în container, nu cross-compile).
- Datele sunt deja portabile: miniaturile sunt după hash de conținut (`key = chash`), biblioteca (etichete, albume) tot după `chash`; doar `photos.path` e absolut. Nu planific migrare de date de pe Windows (indexul se face la destinație).

## Etapa A — Rulează nativ pe Linux (prerechizit)
1. **Model de căi independent de platformă:** `normpath` folosește `std::path::MAIN_SEPARATOR`; compararea fără diferență de majuscule doar pe Windows; prefixele „rădăcină + separator" prin helper comun (înlocuiește cele ~10 `format!("{}\\", …)`). Ținta: același cod, comportament neschimbat pe Windows.
2. **Biblioteca ORT după platformă:** `onnxruntime.dll` / `libonnxruntime.so` / `.dylib` în `find_ort_dll` și mesajele din `check.rs`.
3. **Teste neutre față de platformă:** un helper (ex. `tests/common`) pentru căi de test; scoate `C:\Photos`/`Z:\nu\exista` hardcodate.
4. **Validare Linux:** `scripts/ci.ps1 -Linux` rulează `cargo clippy` + suita rapidă într-un container `rust:1-bookworm` (Docker Desktop). Fără asta nu putem spune că merge pe Linux.

## Etapa B — Imagine Docker
- `Dockerfile` în două trepte: build `rust:1-bookworm` (cache pentru dependențe) → runtime `debian:bookworm-slim` cu `ffmpeg` (argument de build, opțional), `curl` (healthcheck), `libonnxruntime.so` 1.32.0 descărcat la build cu SHA-256 verificat, utilizator non-root (UID/GID configurabile pentru permisiunile share-urilor QNAP).
- Volume: `/data`, `/photos`, `/models` (modelul **nu** se pune în imagine: 2,4 GB și licența Gemma; se montează conform `MODEL.ro.md`). Variabile implicite: `HOST=0.0.0.0`, `LAN_ACCESS=1`, `DATA_DIR=/data`, `PHOTOS_DIR=/photos`, `ONNX_DIR=/models/onnx`. `ACCESS_PASSWORD` obligatorie: fără ea containerul refuză să pornească cu mesaj clar (altfel interfața ar fi blocată).
- `HEALTHCHECK` pe `/api/whoami`; **oprire curată la SIGTERM** (`docker stop`): verific `server::run` (acum `signal` e activ în tokio, dar nu am confirmat că tratează SIGTERM și oprește indexarea) și adaug dacă lipsește; jurnal pe stdout pentru `docker logs`.
- `docker-compose.yml` exemplu + `DOCKER.md` (în română): pași pentru QNAP Container Station (Create Application, căi `/share/...`, limite CPU/RAM, `TZ`, primul login cu parola comună și crearea conturilor), reconstruire/actualizare.
- `scripts/docker-build.ps1`: construiește și produce `pfh-image.tar.gz` (`docker save`) pentru import în Container Station. **arm64** (`buildx`, ORT aarch64) prevăzut ca argument, **neverificat** (nu am hardware).
- HTTPS rămâne prin `TLS_CERT/TLS_KEY` sau reverse proxy (documentat), nu în imagine.

## Etapa C — Mod economic (toate platformele)
1. **Modelul de imagini încărcat doar la nevoie:** sesiunile `vision_*` devin leneșe (la prima indexare) și se eliberează la sfârșitul scanării; LM rămâne (căutarea). Opțiunea `MODEL_IDLE_MINUTES` (implicit 0 = oprit) descarcă și LM după inactivitate și îl reîncarcă la prima căutare. Țintă măsurată: RSS la repaus mult mai mic decât acum (măsur înainte/după cu `docker stats`/Task Manager; nu promit cifre dinainte).
2. **Valori implicite din resursele detectate:** număr de nuclee și memorie din cgroup (limitele containerului) / sistem; preset `LOW_RESOURCE=1` (sau automat sub un prag de RAM) setează `BATCH_SIZE`, `PREP_WORKERS`, `ORT_THREADS` (nuclee−1 cât timp servește), `MAX_ZIPS`, cache SQLite mai mic. Variabilele explicite rămân prioritare.
3. **Indexare care nu înfundă serverul:** pauză configurabilă între loturi (`INDEX_PAUSE_MS`, doar `std`, fără dependențe noi) + fereastra de noapte existentă (`schedule`); documentat și limitarea CPU din Docker (`cpus:`). Test: oprire forțată în mijlocul scanării și reluare fără pierderi (extind `tests/index_e2e.rs`).
4. **Diagnostic:** `pfh check` afișează modelul CPU, prezența AVX/AVX2, RAM și limitele cgroup, și avertizează clar dacă ORT nu pornește; `pfh check --full` (există, `bench.rs`) dă estimarea de timp pe mașina respectivă, deci cifrele pentru J4125 le obții tu rulând-o pe NAS.
5. RAM pentru vectori: ~3 KB/poză (768×4 B). Formula intră în `DOCKER.md`; stocarea în f16 rămâne neimplementată (`shortcut:` comentat), de reluat peste ~500.000 de poze.

## Ordine, comit-uri, reversibilitate
A (un commit) → B (un commit) → C1, C2–C4 (câte un commit). Repo git există; după fiecare: clippy `-D warnings` + suita rapidă pe Windows + suita în container Linux. Etapa C1 atinge `embed/` (cel mai sensibil): test cu embedder fals + verificare manuală cu modelul real.

## Verificare end-to-end
- Windows: clippy + testele rapide + `scripts\ui-smoke.ps1` neschimbate ca rezultat.
- Linux: `scripts/ci.ps1 -Linux` verde.
- Docker (Docker Desktop, cu modelul real montat și un folder mic de poze): `docker run` → `/api/whoami`, `/api/status`, scanare, căutare text, `docker stop` (cod de ieșire 0, fără corupere în `index.db`), health `healthy`, `docker stats` înainte/după C1.
- Neverificabil de mine: **ORT pe CPU fără AVX (J4125)**, viteza reală pe QNAP și Container Station. Pasul tău: încarci imaginea în Container Station și rulezi `docker exec <container> pfh check --full`; dacă ORT nu pornește fără AVX, plan B = ORT construit fără AVX sau o versiune mai veche.

## Nu fac acum
Cross-compilare nativă pentru QNAP fără Docker, aplicație QPKG, publicare pe Docker Hub, model int8 (fidelitate scăzută), GPU, Kubernetes, migrarea indexului existent între platforme (căile absolute diferă; la destinație se reindexează).
