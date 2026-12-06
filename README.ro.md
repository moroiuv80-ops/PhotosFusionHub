# PhotoFusionHub

**[English](README.md)** · Română

**Galerie foto locală cu căutare semantică, 100% offline.** Scrii „câine pe plajă”, „vara 2023 munte” sau „iarna 2021” și găsești pozele și videoclipurile potrivite, fără cloud, fără cont și fără ca vreun fișier să iasă din calculatorul tău.

> **English:** PhotoFusionHub is a self-hosted, fully offline photo and video gallery written in Rust, designed to travel with your memories: one folder you can copy to an external drive, a USB stick or a NAS. It indexes your library with the EmbeddingGemma model (ONNX Runtime, CPU) so you can search it in natural language. One executable with the web UI embedded, two SQLite files, no Python, no cloud. Currently built and tested on Windows; Linux/Docker support is planned (see [`cross-platform.md`](cross-platform.md)). The interface and documentation are in Romanian, with an English UI option.

```mermaid
flowchart LR
    B[Browser] -->|HTTP| S[Server axum<br/>pfh.exe + interfața încorporată]
    S --> D[(index.db<br/>poze + vectori)]
    S --> L[(library.db<br/>albume, etichete, conturi)]
    S --> M[Model EmbeddingGemma<br/>ONNX Runtime, CPU]
    I[Indexer<br/>scanare incrementală] --> M
    I --> D
    W[Urmărirea folderelor] --> I
    P[(Folderele tale<br/>cu poze)] --> I
```

## De ce

* **Privat.** Nimic nu se trimite în afara calculatorului: modelul rulează local, harta și numele de orașe sunt încorporate în aplicație.
* **Se găsește ce cauți.** Căutare după sens (text → poze/video), „poze similare”, perioade în limbaj natural și etichete manuale.
* **Portabilă.** Un singur folder (aplicația, datele și, dacă vrei, pozele) pe care îl copiezi pe un disc extern, un stick sau un NAS: vezi [Varianta portabilă](#varianta-portabilă). Interfața web e în `pfh.exe`, iar datele sunt două fișiere SQLite pe care le poți copia sau salva oricând.
* **Siguranța pozelor tale.** Ștergerile trec printr-un coș cu golire programată, iar pozele originale nu se modifică (rotirile sunt non-destructive).

## Varianta portabilă

Aplicația a fost gândită pornind de la o idee simplă: **amintirile tale stau pe un mediu pe care îl controlezi**, iar uneltele de a le răsfoi și prezenta vin împreună cu ele. Fără cloud, fără cont, fără instalare.

1. **Construiești pachetul:** `powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -IncludeModels -Zip` creează `dist\PhotoFusionHub\` (și `.zip`), cu `pfh.exe`, ONNX Runtime, `run.bat`, documentația, `SHA256SUMS.txt` și, cu `-IncludeModels`, modelul (~2,4 GB).
2. **Îl copiezi** pe discul extern, stick sau NAS unde îți ții pozele (de preferat cu pozele în `photos\` sau în alt folder pe același mediu).
3. **Rulezi `run.bat`** pe orice calculator Windows: verifică instalarea, pornește serverul și deschide galeria în browser.
4. **Răsfoiești și prezinți:** căutare după sens, cronologie, hartă offline, „În această zi”, albume exportabile, slideshow.

**La mutare** pozele se recunosc după conținut: se păstrează vectorii de căutare, miniaturile, etichetele, albumele și favoritele (acoperit de un test automat); prima scanare după mutare citește o dată fiecare fișier. **Limite:** doar Windows deocamdată; un folder adăugat din interfață se salvează cu cale completă, deci dacă discul primește altă literă îl adaugi din nou (pozele nu se pierd); videoclipurile cer `ffmpeg` separat. Detalii: [`docs/FUNCTIONALITATI.md`](docs/FUNCTIONALITATI.md).

## Ce poate

**Căutare și răsfoire**
* căutare semantică (text → poze/video), „poze similare”, perioade în limbaj natural („iarna 2021”)
* galerie cu filtre: etichete (manuale și automate), albume, favorite, foldere, cronologie, tipuri de fișier
* evenimente grupate după timp și loc (nume de orașe din GeoNames, offline) și raport de spațiu
* banda „În această zi” cu pozele din aceeași zi din anii trecuți
* hartă offline: pozele cu GPS ca puncte grupate pe contururi de țări; clic pe un grup deschide galeria filtrată pe loc

**Organizare**
* albume, căutări salvate, rotiri non-destructive, export de album (folder sau `.zip`)
* arhivă: poze ascunse din galerie, dar păstrate (apar în albume)
* stive: rafalele și pozele aproape identice se strâng sub o copertă
* duplicate identice și asemănătoare, cu rezolvare prin coș
* import structurat `An\An-Lună [Eveniment]`, cu copiere sau mutare verificată prin hash
* data și locația pot fi scrise în EXIF

**Formate**
* JPEG, PNG, WebP, GIF, BMP, TIFF, HEIC/HEIF și RAW (prin JPEG-ul încorporat)
* videoclipuri: metadate, miniaturi, redare cu `Range` (cer `ffmpeg`/`ffprobe` în `PATH`)

**Familie** (opțional, oprit implicit)
* persoane: detecție și recunoaștere facială offline cu modele mici (YuNet + SFace), grupare automată, nume, unire
* fișa persoanei și arbore genealogic interactiv; import/export GEDCOM 5.5.1
* date private: vizibile doar pentru administrator și editor

**Pentru mai mulți utilizatori**
* conturi cu roluri (administrator / editor / vizitator) și acces din rețea cu sesiuni
* interfață în română și engleză, temă luminoasă/întunecată, aplicație instalabilă (PWA)

## Pornire rapidă (Windows)

1. Compilează (Rust stabil, [rustup](https://rustup.rs)):
   ```
   cargo build --release
   ```
2. Descarcă modelul (~2,4 GB, cu verificare SHA-256) și ONNX Runtime:
   ```
   powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1
   ```
   `onnxruntime.dll` (Microsoft, MIT) îl pui lângă `pfh.exe` sau în `runtime\` (vezi [`MODEL.md`](MODEL.md)).
3. Verifică instalarea și pornește:
   ```
   target\release\pfh check
   run.bat
   ```
4. Se deschide `http://127.0.0.1:8000`. Adaugă un folder cu poze și apasă **Scanează**.

Prima indexare e cea mai lungă (vezi [Performanță](#performanță)); după aceea se procesează doar pozele noi.

## Configurare

Variabilele se pun în `.env` (copiază `.env.example`) sau în mediu. Precedența: variabile de mediu > `.env` > `data/settings.json` (setările din interfață) > valori implicite.

| Variabilă | Implicit | Rol |
|---|---|---|
| `PHOTOS_DIR` | `photos` (lângă aplicație) | folderul de pornire (apoi se gestionează din interfață) |
| `DATA_DIR` | `.\data` | index, bibliotecă, miniaturi, backup-uri |
| `ONNX_DIR` | `models\onnx` | grafurile ONNX + `tokenizer.json` |
| `HOST` / `PORT` | `127.0.0.1` / `8000` | adresa serverului |
| `LAN_ACCESS` | `0` | `1` = acces din rețea (cere `ACCESS_PASSWORD` sau conturi) |
| `ACCESS_PASSWORD`, `LAN_READONLY`, `LAN_SESSION_HOURS` | — / `1` / `12` | acces din rețea |
| `SESSION_IDLE_MINUTES` | `30` | sesiunea din rețea se închide după inactivitate (`0` = oprit) |
| `TLS_CERT`, `TLS_KEY` | — | HTTPS: certificat și cheie privată PEM (ambele sau niciuna) |
| `EMBED_DIM`, `IMAGE_SOFT_TOKENS` | `768`, `140` | **nu le schimba** după ce ai un index: vectorii vechi devin incomparabili |
| `BATCH_SIZE`, `PREP_WORKERS`, `ORT_THREADS` | `8`, min(4, CPU), `0` (toate) | viteza de indexare și încărcarea procesorului |
| `VIDEO`, `FFMPEG_PATH`, `FFPROBE_PATH` | `1`, din `PATH` | videoclipuri |
| `ORT_DYLIB_PATH` | lângă executabil | calea către ONNX Runtime |
| `MAX_UPLOAD_MB`, `WATCH_QUIET`, `WATCH_TICK` | `2048`, `20`, `2` | încărcări și urmărirea folderelor |

Lista completă, cu explicații: [`.env.example`](.env.example).

## Linia de comandă

```
pfh serve                       # serverul web (implicit)
pfh scan                        # scanare incrementală, fără interfață
pfh search "vara 2023 plajă"    # căutare din terminal (-k 10, --sort date-desc, --no-nl)
pfh check [--full]              # verifică instalarea; --full încarcă modelul și măsoară viteza
pfh model verify                # verifică hash-urile fișierelor modelului
```

## Securitate

* Implicit ascultă doar pe `127.0.0.1`. Sunt verificate `Host` (DNS rebinding), `Origin`, `Sec-Fetch-Site` și antetul `X-PFH` (CSRF), plus CSP și antete anti-clickjacking.
* Accesul din rețea (`LAN_ACCESS=1`) cere parolă sau conturi, are sesiuni `HttpOnly`/`SameSite=Strict`, blocare după 5 încercări greșite și, implicit, doar citire. Fiecare cont are cel mult o sesiune activă; loginurile se scriu în `data/access.log`.
* HTTPS e opțional (`TLS_CERT`/`TLS_KEY`). Fără el, în modul rețea parola circulă necriptat: pentru acces din afara rețelei locale folosește HTTPS, un VPN sau un proxy HTTPS.
* Parolele sunt păstrate cu scrypt. Căile locale sunt ascunse utilizatorilor fără drepturi de administrator.
* Ștergerile din interfață mută fișierul într-un coș din folderul scanat (implicit 30 de zile). În modul „library” fișierul nu se atinge, doar iese din bibliotecă.

## Performanță

Indexarea rulează modelul pe **CPU**, în fp32; la 140 de „soft tokens” s-a măsurat ~5,7 s/poză pe 4 thread-uri de CPU, deci o bibliotecă mare se indexează în ore sau zile. Pornește prima scanare peste noapte; după aceea doar pozele noi se procesează, iar urmărirea folderelor le preia singură. Pe calculatorul tău: `pfh check --full` măsoară viteza și estimează timpul pentru 1.000 / 10.000 / 50.000 de poze.

Căutarea e rapidă după indexare: măsurat pe 65.000 de poze sintetice, o căutare cu filtrele implicite ia ~10–20 ms, iar o pagină de galerie ~20 ms (vectorii stau în RAM, ~3 KB/poză).

## Teste

```
cargo clippy --all-targets -- -D warnings
cargo test --lib --test api --test api_library --test api_media --test api_ops --test index_e2e --test jobs --test places --test cli
```

Sau tot, plus `cargo audit`/`cargo deny`: `powershell -File scripts\ci.ps1` (`-Slow` adaugă testele pe modelul real și un test de interfață în Chrome headless). Acoperirea măsurată a testelor rapide: ~87% din linii.

## Structura codului

```
src/
  main.rs, check.rs            CLI: serve | scan | search | check | model verify
  config.rs, db.rs, hash.rs    configurare, SQLite (migrații pe PRAGMA user_version), blake2b
  embed/                       ONNX Runtime: model, preprocesare imagini, tokenizer
  indexer.rs, importer.rs      scanare incrementală, import structurat
  store/                       index în RAM, filtre, căutare, bibliotecă, persoane/genealogie
  trash.rs, duplicates.rs, stacks.rs, exporter.rs, watcher.rs, faces.rs, gedcom.rs, raw.rs
  video.rs, media.rs, exif_*.rs, geo.rs, events.rs, nlquery.rs
  server/                      axum: rute, securitate (security.rs), biblioteca, operații
web/                           interfața (HTML/CSS/JS fără build step), încorporată în executabil
scripts/                       ci, ui-smoke, ambalare, descărcarea modelului
tests/                         teste de integrare
```

## Limitări cunoscute

* Doar CPU și doar fp32 (varianta int8 a fost eliminată: ~1,3× mai rapidă, dar vectori mult mai puțin fideli). GPU nu e încercat.
* Testat pe **Windows**. Suportul pentru Linux și Docker (inclusiv NAS) e planificat: [`cross-platform.md`](cross-platform.md).
* HEIC e testat pe un fișier generat, nu pe fotografii reale de iPhone; decodorul (`heic`) e tânăr.
* Căutarea de aproape-duplicate e brute-force (fără BLAS): rapidă la mii de poze, mai lentă la zeci de mii.

## Documentație

* [`MODEL.md`](MODEL.md): modelul, fișierele, hash-urile, descărcarea
* [`THIRD_PARTY.md`](THIRD_PARTY.md): componente terțe, licențe, brevete
* [`cross-platform.md`](cross-platform.md): planul pentru Linux, Docker și sisteme slabe
* [`docs/FUNCTIONALITATI.md`](docs/FUNCTIONALITATI.md): prezentarea completă a funcționalităților, inclusiv varianta portabilă

## Licență

Codul este sub **GNU AGPL-3.0-only** ([`LICENSE`](LICENSE)). Motivul: decodorul HEIC (`heic`) este AGPL-3.0 (sau licență comercială); dacă oferi aplicația altora, inclusiv prin rețea, le datorezi sursa completă.

**Modelul nu face parte din licența codului.** EmbeddingGemma este un model Google, sub termenii de utilizare Gemma; fișierele ONNX derivate din el rămân sub acești termeni. Detalii și celelalte componente: [`THIRD_PARTY.md`](THIRD_PARTY.md).
