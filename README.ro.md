# PhotosFusionHub

**[English](README.md)** · Română

**Demo live: [photosfusionhub.com](https://photosfusionhub.com)** (rulează în browser, pe date simulate, fără instalare)

[![Demo live PhotosFusionHub](https://photosfusionhub.com/preview.png)](https://photosfusionhub.com)

**Galerie foto locală cu căutare semantică, 100% offline.** Scrii „câine pe plajă”, „vara 2023 munte” sau „iarna 2021” și găsești pozele și videoclipurile potrivite, fără cloud, fără cont și fără ca vreun fișier să iasă din calculatorul tău.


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
* **Siguranța pozelor tale.** Ștergerile trec printr-un coș cu golire programată, iar pozele originale se modifică doar când ceri tu explicit scrierea datei sau a locației în fișiere (rotirile sunt non-destructive).

## Varianta portabilă

Aplicația a fost gândită pornind de la o idee simplă: **amintirile tale stau pe un mediu pe care îl controlezi**, iar uneltele de a le răsfoi și prezenta vin împreună cu ele. Fără cloud, fără cont, fără instalare.

1. **Construiești pachetul:** `powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -IncludeModels -Zip` creează `dist\PhotosFusionHub\` (și `.zip`), cu `pfh.exe`, ONNX Runtime, `run.bat`, documentația, `SHA256SUMS.txt` și, cu `-IncludeModels`, modelul (~2,4 GB).
2. **Îl copiezi** pe discul extern, stick sau NAS unde îți ții pozele (de preferat cu pozele în `photos\` sau în alt folder pe același mediu).
3. **Rulezi `run.bat`** pe orice calculator Windows: verifică instalarea, pornește serverul și deschide galeria în browser.
4. **Răsfoiești și prezinți:** căutare după sens, cronologie, hartă offline, „În această zi”, albume exportabile, slideshow.

**La mutare** pozele se recunosc după conținut: se păstrează vectorii de căutare, miniaturile, etichetele, albumele și favoritele (acoperit de un test automat); prima scanare după mutare citește o dată fiecare fișier. **Limite:** doar Windows deocamdată; un folder adăugat din interfață se salvează cu cale completă, deci dacă discul primește altă literă îl adaugi din nou (pozele nu se pierd); videoclipurile cer `ffmpeg` separat. Detalii: [`docs/FEATURES.ro.md`](docs/FEATURES.ro.md).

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
* date personale: le gestionează administratorul și editorul; vizitatorii pot doar să vadă persoanele și arborele genealogic (doar citire)

**Pentru mai mulți utilizatori**
* conturi cu roluri (administrator / editor / vizitator) și acces din rețea cu sesiuni
* interfață în română și engleză, temă luminoasă/întunecată, aplicație instalabilă (PWA)

## Pornire rapidă (Windows)

1. Compilează (Rust stabil, [rustup](https://rustup.rs)):
   ```
   cargo build --release
   ```
2. Generează modelul (o singură dată: ~1,5 GB descărcare, ~2,4 GB rezultat, cere Python 3.11+; vezi [`MODEL.ro.md`](MODEL.ro.md)):
   ```
   powershell -ExecutionPolicy Bypass -File tools\export\export.ps1
   ```
   ONNX Runtime:
   `onnxruntime.dll` (Microsoft, MIT) îl pui lângă `pfh.exe` sau în `runtime\` (vezi [`MODEL.ro.md`](MODEL.ro.md)).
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
| `LOCAL_AUTO_ADMIN` | `1` | `0` = și conexiunile de pe această mașină trebuie să se autentifice (**obligatoriu în spatele unui proxy invers de pe aceeași mașină**) |
| `SESSION_IDLE_MINUTES` | `30` | sesiunea din rețea se închide după inactivitate (`0` = oprit) |
| `TLS_CERT`, `TLS_KEY` | — | certificatul tău HTTPS: certificat și cheie privată PEM (ambele sau niciuna) |
| `TLS_AUTO` | `1` | cu `LAN_ACCESS=1` și fără `TLS_CERT`/`TLS_KEY`, aplicația își generează un certificat auto-semnat (`0` = HTTP simplu) |
| `EMBED_DIM`, `IMAGE_SOFT_TOKENS` | `768`, `140` | **nu le schimba** după ce ai un index: vectorii vechi devin incomparabili |
| `BATCH_SIZE`, `PREP_WORKERS`, `ORT_THREADS` | `8`, min(4, CPU), `0` (toate) | viteza de indexare și încărcarea procesorului |
| `VIDEO`, `FFMPEG_PATH`, `FFPROBE_PATH` | `1`, din `PATH` | videoclipuri |
| `ORT_DYLIB_PATH` | lângă executabil | calea către ONNX Runtime |
| `MAX_UPLOAD_MB`, `WATCH_QUIET`, `WATCH_TICK` | `2048`, `20`, `2` | încărcări și urmărirea folderelor |

Lista completă, cu explicații: [`.env.example.ro`](.env.example.ro).

## Linia de comandă

```
pfh serve                       # serverul web (implicit)
pfh scan                        # scanare incrementală, fără interfață
pfh search "vara 2023 plajă"    # căutare din terminal (-k 10, --sort date-desc, --no-nl)
pfh check [--full]              # verifică instalarea; --full încarcă modelul și măsoară viteza
pfh check --full --save-vectors ref.bin   # apoi, după o modificare: --compare ref.bin (vectorii rămân identici?)
pfh model verify                # verifică hash-urile fișierelor modelului
```

## Securitate

* Implicit ascultă doar pe `127.0.0.1`. Sunt verificate `Host` (DNS rebinding), `Origin`, `Sec-Fetch-Site` și antetul `X-PFH` (CSRF), plus un CSP (scripturile rulează doar dacă vin dintr-un fișier servit de aplicație sau au un hash cunoscut: fără `unsafe-inline`) și antete anti-clickjacking.
* Accesul din rețea (`LAN_ACCESS=1`) cere parolă sau conturi, are sesiuni `HttpOnly`/`SameSite=Strict`, blocare după 5 încercări greșite și, implicit, doar citire. Fiecare cont are cel mult o sesiune activă; loginurile se scriu în `data/access.log`.
* **HTTPS:** cu `LAN_ACCESS=1` aplicația servește singură HTTPS. La prima pornire generează un certificat auto-semnat în `data/tls/` (valabil pentru `localhost`, numele și adresa din rețea ale calculatorului și `ALLOWED_HOSTS`); browserul cere o singură dată o excepție. Se reînnoiește cu 30 de zile înainte să expire și se regenerează când se schimbă aceste nume. Pentru un certificat propriu folosește `TLS_CERT`/`TLS_KEY`; `TLS_AUTO=0` dă HTTP simplu (doar în spatele unui VPN sau al unui proxy HTTPS). Cu HTTPS pornit, cererile `http://` simple pe același port nu primesc răspuns: deschide adresa `https://` (o afișează `pfh url`, o folosește `run.bat`). HSTS nu se trimite intenționat, fiindcă la un certificat auto-semnat ar face imposibilă excepția din browser.
* **Proxy invers pe aceeași mașină** (nginx, Caddy...): setează `LOCAL_AUTO_ADMIN=0`. Conexiunile de pe această mașină sunt administrator fără login, iar clienții unui proxy local vin toți de la `127.0.0.1` (configurația implicită nginx nu adaugă antete `X-Forwarded-*`), deci fără setare oricine din spatele proxy-ului ar fi administrator. Trece numele public și în `ALLOWED_HOSTS`.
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
* Testat pe **Windows**. Suportul pentru Linux și Docker (inclusiv NAS) e planificat: [`cross-platform.ro.md`](cross-platform.ro.md).
* HEIC e testat pe un fișier generat, nu pe fotografii reale de iPhone; decodorul (`heic`) e tânăr.
* Căutarea de aproape-duplicate e brute-force (fără BLAS): rapidă la mii de poze, mai lentă la zeci de mii.

## Documentație

* [`MODEL.ro.md`](MODEL.ro.md): modelul, fișierele, hash-urile, descărcarea
* [`THIRD_PARTY.ro.md`](THIRD_PARTY.ro.md): componente terțe, licențe, brevete
* [`cross-platform.ro.md`](cross-platform.ro.md): planul pentru Linux, Docker și sisteme slabe
* [`docs/FEATURES.ro.md`](docs/FEATURES.ro.md): prezentarea completă a funcționalităților, inclusiv varianta portabilă
* [`docs/GLOSAR.md`](docs/GLOSAR.md): glosarul termenilor din interfață (română → engleză, un singur fișier); citește-l înainte de a adăuga texte în UI

## Licență

Codul este sub **GNU AGPL-3.0-only** ([`LICENSE`](LICENSE)). Motivul: decodorul HEIC (`heic`) este AGPL-3.0 (sau licență comercială); dacă oferi aplicația altora, inclusiv prin rețea, le datorezi sursa completă.

**Modelul nu face parte din licența codului.** EmbeddingGemma este un model Google, sub termenii de utilizare Gemma; fișierele ONNX derivate din el rămân sub acești termeni. Detalii și celelalte componente: [`THIRD_PARTY.ro.md`](THIRD_PARTY.ro.md).
