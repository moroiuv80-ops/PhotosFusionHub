# PhotosFusionHub features

**English** · **[Română](FEATURES.ro.md)**

PhotosFusionHub is a **local** photo and video gallery: it reads your photo folders, makes them searchable by meaning, and shows them in a web interface you open in your browser. Nothing leaves your computer.

This document describes what the app can do, in the order you would use it. For installation and configuration see [`README.md`](../README.md); for the model, [`MODEL.md`](../MODEL.md).

## Portable edition: your memories, anywhere

The idea the app starts from: **your memories live on a medium you control** (an external drive, a USB stick, a NAS) and come with the tools to browse and present them. No cloud, no account, no installation.

**What it looks like.** A single folder, `PhotosFusionHub`, with the application (`pfh.exe` and ONNX Runtime), its data (`data\`: index, albums, tags, thumbnails, settings) and, by default, the photos (`photos\`). You copy it to a drive or stick, open it on any Windows computer, run `run.bat`, and the gallery opens in the browser. `run.bat` first checks the installation (`pfh check`) and tells you what is missing.

**How to create it.**
```
powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -IncludeModels -Zip
```
The result is in `dist\PhotosFusionHub\` (and a `.zip`), with `SHA256SUMS.txt` for verifying after copying. Without `-IncludeModels` the package is small and you place the model (~2.4 GB) separately in `models\onnx\` (see [`MODEL.md`](../MODEL.md)); without the model, semantic search does not work.

**What happens when you move the folder.** Photos are recognised by **content**, not by path. At the first scan after the move the app finds them at the new location and keeps the search vectors, thumbnails, tags, albums and favourites. The cost: it reads each file once, which takes a while on a slow external drive. The behaviour is covered by an automated test (`library_survives_relocation_to_a_new_root`).

**Limits, stated openly:**
* Windows only for now. Linux, Docker and NAS: [`cross-platform.md`](../cross-platform.md).
* A folder added from the interface is stored with its **full path** (`D:\Memories`). If on another computer the drive gets a different letter, the old folder shows as unavailable (the photos stay in the index, nothing is lost); you add the new folder from the interface, and moves are recognised by content. With the default `photos\` folder next to the app the problem does not appear.
* Videos need `ffmpeg` and `ffprobe`, which are not in the package.
* The package with the model is big (~2.4 GB).

## What sets it apart

Three things that photo galleries rarely do together, and that this app was built around:

**1. A family tree inside the gallery.** Most photo apps stop at "this face is Anna". Here a person is a full profile (name, partial birth/death dates, place, notes, profile photo) with parent/child and partner relationships, validated as you type (no cycles, at most two biological parents, warnings on contradictory dates). You see the family as an hourglass, extended or timeline tree, and clicking a person opens their photos and the places they appear in. Everything imports and exports as **GEDCOM 5.5.1**, so it is not locked in. It is optional, off by default, and the data is visible only to administrators and editors.

**2. Suggested events, so albums almost make themselves.** The app groups your photos by time and place into events (a weekend, a trip, a birthday) using the photo dates and GPS, with place names resolved offline. You open the suggestions, click an event, and **Create album** turns it into an album in one step (optionally including its videos). You review and trim instead of starting from an empty album. Where photos have no GPS, a group borrows the place of the nearest photo that has one.

**3. Fixing the date and location that messaging apps strip.** Photos that went through WhatsApp or similar apps usually arrive with their EXIF removed, so they land in the wrong year or on no map. Select one or many photos in the gallery and set the date, the location (latitude/longitude) or both. The values are written **into the file's EXIF** (JPEG, WebP and TIFF), atomically (a temporary file, then a rename, keeping the file's modification time), so they survive re-indexing and travel with the file. Formats that cannot be written (PNG, HEIC, GIF, BMP, video) are reported per file instead of failing silently. Administrators only; each change is logged.

All three work offline, on your own files, with no account. Individually, other tools do parts of this (digiKam edits metadata in bulk; PhotoPrism builds albums automatically from date and place); I did not find another self-hosted photo gallery that combines them with a built-in family tree, but I could not check every product, so treat that as "uncommon", not "unique".

## Search

* **By meaning:** type "dog on the beach" and get the matching photos and videos, ordered by similarity. The model (EmbeddingGemma, on the CPU) runs locally.
* **Natural-language periods:** "summer 2023", "winter 2021" are understood and narrow the search to that period.
* **Manual tags first:** photos with a tag matching the searched word come first, followed by the semantic results.
* **People:** searching by name finds the photos with that person (if you turned on face recognition).
* **Similar photos:** from a photo's details, "Find similar photos".
* **Saved searches:** keep a search with its filters and reopen it in one click.

## Gallery and filters

* Filters by tag, album, favourites, folder, file type (photo/video), person, place and period; they can be combined.
* Sorting by date (descending/ascending), title or similarity.
* **Vertical timeline:** a bar with years and months, proportional to the number of photos; clicking or dragging jumps straight to the chosen period without loading everything in between.
* **Events:** photos grouped automatically by time and place, with an event exportable as an album.
* **Space report:** how much the photos take by year and by format, plus the largest files.
* Multi-select (mouse or keyboard) with bulk actions: tags, favourites, archive, delete.

## Places and "On this day"

* **Place names, offline:** the country and locality are derived from the photos' GPS coordinates (the GeoNames database, built into the app). You filter the gallery by country or city.
* **Offline map:** photos with GPS appear as clustered points over country outlines, with rivers and cities; clicking a cluster opens the gallery filtered to that place. No internet, no external maps.
* **On this day:** a strip with photos taken on the same day in earlier years.
* **Setting location and date:** for photos with no GPS or no date you can set the values (one or several at once). They are written **into the file** (JPEG, WebP, TIFF), so they survive re-indexing. Administrators only.

## Organising

* **Albums:** your own collections, exportable as a folder or `.zip`.
* **Tags:** manual and automatic (from the folder name), with filtering by them.
* **Favourites.**
* **Archive:** photos hidden from the gallery, search and timeline but kept; they appear in albums and in the Archive view.
* **Stacks:** bursts and near-identical photos (including RAW + JPEG pairs) are grouped under one cover; the app suggests stacks, you apply or ignore them.
* **Duplicates:** exact (by content) and similar (by vector, with a calibratable threshold), resolved through the trash.
* **Non-destructive rotation:** the original file is not modified.

## Presenting

* **Viewer:** zoom and pan, by keyboard and on touch screens, a details panel (date, place, EXIF, tags), `I` shows/hides the details, `F` goes full screen.
* **Slideshow:** `Space` starts/stops the presentation, and the cog sets the time per photo (1–10 seconds).
* **Map, timeline and "On this day"** as ways to retell the story of a period.
* **Exportable albums:** an album becomes a folder or a `.zip` you can pass on.

## Import

* **Structured import:** new photos (from a folder or uploaded from the browser) are arranged into `Year\Year-Month [Event]`, with a hash-verified copy or move and a plan you see beforehand.
* **Folder watching:** photos added directly to the folder appear by themselves, with no manual scan.

## Formats

* **Images:** JPEG, PNG, WebP, GIF, BMP, TIFF, HEIC/HEIF.
* **RAW:** (CR2, CR3, NEF, ARW, DNG, RAF, ORF, RW2, PEF, SRW, etc.) via the JPEG embedded in the file; the RAW file stays untouched.
* **Video:** metadata, thumbnail and playback (with seeking), with `ffmpeg`/`ffprobe` in `PATH`.

## People and family tree (optional)

Off by default: this is biometric and personal data. Administrators and editors manage it; viewers can browse the people (named ones only) and the family tree, read-only, with no GEDCOM export, face boxes in photos or editing.
* **Offline face recognition** (small YuNet and SFace models): face detection, automatic grouping, names, merging groups and moving a face to another person. "Delete face data" removes them completely.
* **Person profile:** name, birth and death dates (partial too: year only), place, notes, a chosen profile photo, and the places they appear in photos.
* **Relationships:** parent/child and partner, with validation (no cycles, at most two biological parents, warnings on contradictory dates).
* **Tree:** hourglass, extended (by generation) and timeline; the timeline shows each person's profile photo and a band of historical landmarks (Wikidata, optional toggle); clicking a node re-centres it.
* **GEDCOM 5.5.1:** export and import (import creates new people).

## Indexing

* **In two phases:** a photo appears in the gallery right after being read (hash, EXIF, place, thumbnail); the search vector is computed afterwards, so the gallery does not wait for the model.
* **Separate jobs:** scan, faces and vectors start independently from the Panel.
* **Night window:** vectors can be computed only between chosen hours (e.g. 01:00–07:00) and stop by themselves at the end.
* **Incremental and resumable:** a new scan processes only what changed; after a stop it continues where it left off. Moved or renamed photos are recognised by content. An unavailable folder (disconnected drive) does not delete its photos from the index.
* **Files that could not be indexed:** an unreadable or corrupt file is listed in the Panel with the reason, and **Retry** tries it again on the next scan.
* **Index snapshot:** after a vectors job finishes (and before "Reset index") a copy of `index.db` is kept in `data\backups\` (the last two; not made when the disk is short on space). To restore one, close the app and copy it over `data\index.db`; thumbnails are regenerated on demand.
* **Scheduled scan** at a chosen time.
* **Speed test** on your computer (Panel, or `pfh check --full`).
* **Log file:** the activity log is also written to `data\pfh.log` (with `pfh.log.1`, 5 MB each), so it survives restarts and night runs can be read the next morning.
* **Memory:** browsing and searching keeps about 0.7 GB in RAM. The image model (another ~1.1 GB) loads when a scan has photos to analyse and is released after 5 minutes of rest.

## Users and access

* **Roles:** administrator (everything), editor (organises, cannot delete photos) and viewer (read only).
* **Network access** (off by default): a shared password or accounts; sessions, lock-out after 5 failed attempts; an account has a single active session, closed after inactivity; the administrator sees and can revoke them. Logins are recorded in `data\access.log`.
* **Profile:** name, password change, language (Romanian/English) and theme, saved per account.
* **HTTPS** automatic with network access: a self-signed certificate is generated in `data\tls` (or use your own with `TLS_CERT`, `TLS_KEY`). The last active administrator cannot be deleted or disabled.

## Data safety

* **Trash:** deleting moves the file into a trash inside the scanned folder and empties it after a number of days (30 by default) or on request. In "library" mode the file is not touched; it just leaves the library.
* **Library backups** (albums, tags, accounts) in `data\backups`, created automatically (at most one per 12 hours, the last 7). Manual library export and import.
* **Protections:** local paths are hidden from users without administrator rights; bulk operations and `.zip` exports have limits; the server checks `Host`, `Origin` and an anti-CSRF header.

## Interface

* Romanian and English; light, dark or system theme.
* Installable app (PWA), suitable for phones too (large touch targets).
* Full keyboard navigation and attributes for screen readers; contrast checked automatically.

## Command line

```
pfh serve          # the web server (default)
pfh scan           # scan without the UI
pfh search "..."   # search from the terminal
pfh check [--full] # check the installation (and the speed)
pfh model verify   # the model files' hashes
```

## What it does not do (yet)

* It runs on **Windows**; Linux, Docker and NAS are planned.
* It runs the model on the CPU only, in fp32; indexing a large library takes hours or days.
* It does not search by an uploaded photo (only "similar photos" from a photo in the library).
* HEIC is tested on a generated file, not on real iPhone photos.
* It has no link sharing and does not edit photos (apart from rotation and the date/location in EXIF).
