# Funcționalități PhotosFusionHub

**[English](FEATURES.md)** · Română

PhotosFusionHub este o galerie foto și video **locală**: își citește folderele cu poze, le face căutabile după sens și le arată într-o interfață web pe care o deschizi în browser. Nimic nu pleacă de pe calculatorul tău.

Documentul descrie ce poate aplicația, în ordinea în care o folosești. Pentru instalare și configurare vezi [`README.md`](../README.ro.md); pentru model, [`MODEL.ro.md`](../MODEL.ro.md).

## Varianta portabilă: amintirile tale, oriunde

Ideea de la care pornește aplicația: **amintirile tale stau pe un mediu pe care îl controlezi** (un disc extern, un stick, un NAS) și vin împreună cu uneltele de a le răsfoi și prezenta. Fără cloud, fără cont, fără instalare.

**Cum arată.** Un singur folder, `PhotosFusionHub`, cu aplicația (`pfh.exe` și ONNX Runtime), datele ei (`data\`: index, albume, etichete, miniaturi, setări) și, implicit, pozele (`photos\`). Îl copiezi pe disc sau pe stick, îl deschizi pe orice calculator Windows, rulezi `run.bat` și se deschide galeria în browser. `run.bat` verifică întâi instalarea (`pfh check`) și te anunță ce lipsește.

**Cum îl creezi.**
```
powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -IncludeModels -Zip
```
Rezultatul e în `dist\PhotosFusionHub\` (și `.zip`), cu `SHA256SUMS.txt` pentru verificarea după copiere. Fără `-IncludeModels` pachetul e mic, iar modelul (~2,4 GB) îl pui separat în `models\onnx\` (vezi [`MODEL.ro.md`](../MODEL.ro.md)); fără model nu merge căutarea după sens.

**Ce se întâmplă când muți folderul.** Pozele se recunosc după **conținut**, nu după cale. La prima scanare după mutare aplicația le găsește la noua locație și păstrează vectorii de căutare, miniaturile, etichetele, albumele și favoritele. Costul: citește o dată fiecare fișier, ceea ce pe un disc extern lent durează. Comportamentul e acoperit de un test automat (`library_survives_relocation_to_a_new_root`).

**Limite, spuse deschis:**
* Doar pentru Windows acum. Linux, Docker și NAS: [`cross-platform.md`](../cross-platform.ro.md).
* Un folder adăugat din interfață se salvează cu **cale completă** (`D:\Amintiri`). Dacă pe alt calculator discul primește altă literă, folderul vechi apare indisponibil (pozele rămân în index, nu se pierd); adaugi folderul nou din interfață, iar mutările se recunosc după conținut. Cu folderul implicit `photos\` de lângă aplicație nu apare problema.
* Videoclipurile cer `ffmpeg` și `ffprobe`, care nu intră în pachet.
* Pachetul cu model e mare (~2,4 GB).

## Ce o face diferită

Trei lucruri pe care galeriile foto le fac rar împreună și în jurul cărora a fost construită aplicația:

**1. Arbore genealogic în galerie.** Majoritatea aplicațiilor foto se opresc la „fața asta e Ana”. Aici o persoană are un profil complet (nume, date de naștere/deces chiar parțiale, loc, note, poză de profil) și relații părinte/copil și partener, validate pe loc (fără cicluri, cel mult doi părinți biologici, avertismente la date contradictorii). Familia apare ca arbore clepsidră, extins sau cronologic, iar un click pe o persoană deschide pozele ei și locurile în care apare. Totul se importă și se exportă în **GEDCOM 5.5.1**, deci nu ești blocat în aplicație. Funcția e opțională, oprită implicit, iar datele sunt vizibile doar pentru administratori și editori.

**2. Evenimente sugerate, ca albumele să se facă aproape singure.** Aplicația grupează pozele pe timp și loc în evenimente (un weekend, o excursie, o aniversare), după data pozelor și GPS, cu nume de locuri rezolvate offline. Deschizi sugestiile, dai click pe un eveniment, iar **„Creează album”** îl transformă într-un album dintr-un pas (opțional cu videoclipurile lui). Verifici și ajustezi, în loc să pornești de la un album gol. Unde pozele nu au GPS, un grup preia locul celei mai apropiate poze care are.

**3. Repararea datei și a locației pe care aplicațiile de mesagerie le șterg.** Pozele trecute prin WhatsApp sau aplicații similare ajung de obicei fără EXIF, deci apar în anul greșit sau pe nicio hartă. Selectezi una sau mai multe poze și setezi data, locația (latitudine/longitudine) sau ambele. Valorile se scriu **în EXIF-ul fișierului** (JPEG, WebP și TIFF), atomic (fișier temporar, apoi redenumire, păstrând data de modificare), deci rămân la reindexare și călătoresc cu fișierul. Formatele în care nu se poate scrie (PNG, HEIC, GIF, BMP, video) sunt raportate pe fiecare fișier, nu ratate în tăcere. Doar pentru administratori; fiecare modificare e înregistrată în jurnal.

Toate trei funcționează offline, pe fișierele tale, fără cont. Separat, alte unelte fac părți din asta (digiKam editează metadatele în masă; PhotoPrism face albume automate după dată și loc); nu am găsit altă galerie foto self-hosted care să le combine cu un arbore genealogic integrat, dar nu am putut verifica toate produsele, deci consideră asta „rar”, nu „unic”.

## Căutare

* **După sens:** scrii „câine pe plajă” și primești pozele și videoclipurile potrivite, ordonate după asemănare. Modelul (EmbeddingGemma, pe CPU) rulează local.
* **Perioade în limbaj natural:** „vara 2023”, „iarna 2021” se înțeleg și restrâng căutarea la perioada respectivă.
* **Etichete manuale prioritare:** pozele cu o etichetă care se potrivește cuvântului căutat apar primele, urmate de rezultatele după sens.
* **Persoane:** căutarea după nume găsește pozele cu persoana respectivă (dacă ai pornit recunoașterea facială).
* **Poze similare:** din detaliile unei poze, „Găsește poze similare”.
* **Căutări salvate:** reții o căutare cu filtrele ei și o redeschizi dintr-un clic.

## Galerie și filtre

* Filtre după etichetă, album, favorite, folder, tip de fișier (poză/video), persoană, loc și perioadă; se pot combina.
* Sortare după dată (descrescător/crescător), titlu sau asemănare.
* **Cronologie verticală:** o bară cu anii și lunile, proporțională cu numărul de poze; clic sau tragere sare direct la perioada dorită, fără să încarce tot ce e între.
* **Evenimente:** pozele grupate automat după timp și loc, cu export al unui eveniment ca album.
* **Raport de spațiu:** cât ocupă pozele pe ani și pe formate, plus cele mai mari fișiere.
* Selecție multiplă (mouse sau tastatură) cu acțiuni în masă: etichete, favorite, arhivă, ștergere.

## Locuri și „În această zi”

* **Nume de locuri, offline:** din coordonatele GPS ale pozelor se deduc țara și localitatea (baza GeoNames, încorporată în aplicație). Filtrezi galeria după țară sau oraș.
* **Hartă offline:** pozele cu GPS apar ca puncte grupate pe contururi de țări, cu râuri și orașe; clic pe un grup deschide galeria filtrată pe acel loc. Fără internet, fără hărți externe.
* **În această zi:** o bandă cu pozele făcute în aceeași zi în anii trecuți.
* **Setarea locației și a datei:** pentru pozele fără GPS sau fără dată poți seta valorile (una sau mai multe odată). Ele se scriu **în fișier** (JPEG, WebP, TIFF), deci rămân și după reindexare. Doar administratorul.

## Organizare

* **Albume:** colecții proprii, cu export ca folder sau `.zip`.
* **Etichete:** manuale și automate (din numele folderului), cu filtrare după ele.
* **Favorite.**
* **Arhivă:** pozele ascunse din galerie, căutare și cronologie, dar păstrate; apar în albume și în vizualizarea Arhivă.
* **Stive:** rafalele și pozele aproape identice (inclusiv perechile RAW + JPEG) se strâng sub o copertă; aplicația propune stivele, tu le aplici sau le ignori.
* **Duplicate:** identice (după conținut) și asemănătoare (după vector, cu prag calibrabil), cu rezolvare prin coș.
* **Rotiri non-destructive:** fișierul original nu se modifică.

## Prezentare

* **Vizualizator:** zoom și panoramare, pe tastatură și pe ecran tactil, panou cu detalii (dată, loc, EXIF, etichete), `I` arată/ascunde detaliile, `F` ecran complet.
* **Slideshow:** `Spațiu` pornește/oprește prezentarea, iar roata dințată alege durata unei poze (1–10 secunde).
* **Hartă, cronologie și „În această zi”** ca moduri de a reface povestea unei perioade.
* **Albume exportabile:** un album devine un folder sau un `.zip` pe care îl dai mai departe.

## Import

* **Import structurat:** pozele noi (dintr-un folder sau încărcate din browser) se rânduiesc în `An\An-Lună [Eveniment]`, cu copiere sau mutare verificată prin hash și un plan pe care îl vezi înainte.
* **Urmărirea folderelor:** pozele adăugate direct în folder apar singure, fără scanare manuală.

## Formate

* **Imagini:** JPEG, PNG, WebP, GIF, BMP, TIFF, HEIC/HEIF.
* **RAW:** (CR2, CR3, NEF, ARW, DNG, RAF, ORF, RW2, PEF, SRW ș.a.) prin JPEG-ul încorporat în fișier; fișierul RAW rămâne neatins.
* **Video:** metadate, miniatură și redare (cu derulare), cu `ffmpeg`/`ffprobe` în `PATH`.

## Persoane și arbore genealogic (opțional)

Oprite implicit: sunt date biometrice și personale. Administratorul și editorul le gestionează; vizitatorii pot vedea persoanele (doar cele cu nume) și arborele genealogic, doar pentru citire, fără export GEDCOM, chenarele fețelor din poze sau editare.
* **Recunoaștere facială offline** (modele mici YuNet și SFace): detecția fețelor, gruparea lor automată, nume, unirea grupurilor și mutarea unei fețe la altă persoană. „Șterge datele faciale” le scoate complet.
* **Fișa persoanei:** nume, date de naștere și deces (și parțiale: doar anul), loc, notițe, fotografie de profil aleasă, locurile în care apare în poze.
* **Relații:** părinte/copil și partener, cu validări (fără cicluri, cel mult doi părinți biologici, avertismente la date contradictorii).
* **Arbore:** clepsidră, extins (pe generații) și cronologie; cronologia aratÄ poza de profil a fiecÄrei persoane Èi o bandÄ de repere istorice (Wikidata, se poate ascunde); clic pe un nod îl recentrează.
* **GEDCOM 5.5.1:** export și import (importul creează persoane noi).

## Indexare

* **În două faze:** poza apare în galerie imediat după citire (hash, EXIF, loc, miniatură); vectorul pentru căutare se calculează după, deci galeria nu așteaptă modelul.
* **Joburi separate:** scanare, fețe și vectori pornesc independent din Panou.
* **Fereastra de noapte:** vectorii se pot calcula doar între orele alese (de ex. 01:00–07:00) și se opresc singuri la sfârșit.
* **Incremental și reluabil:** o scanare nouă procesează doar ce s-a schimbat; după o oprire se continuă de unde a rămas. Pozele mutate sau redenumite se recunosc după conținut. Un folder indisponibil (disc scos) nu șterge pozele lui din index.
* **Fișiere care nu s-au putut indexa:** un fișier ilizibil sau corupt apare în Panou cu motivul, iar **Reîncearcă** îl încearcă din nou la scanarea următoare.
* **Copie a indexului:** după ce se termină un job de vectori (și înainte de „Resetează indexul”) se păstrează o copie a `index.db` în `data\backups\` (ultimele două; nu se face dacă discul are prea puțin loc). O restaurezi închizând aplicația și copiind-o peste `data\index.db`; miniaturile se regenerează la cerere.
* **Scanare programată** la o oră aleasă.
* **Fișier de jurnal:** jurnalul de activitate se scrie și în `data\pfh.log` (plus `pfh.log.1`, câte 5 MB), deci rămâne după repornire, iar rulările de noapte se pot citi dimineața.
* **Memorie:** cât doar răsfoiești și cauți, aplicația ține în RAM cam 0,7 GB. Modelul de imagini (încă ~1,1 GB) se încarcă când o scanare are poze de analizat și se eliberează după 5 minute de repaus.

## Utilizatori și acces

* **Roluri:** administrator (tot), editor (organizează, nu șterge poze) și vizitator (doar citește).
* **Acces din rețea** (oprit implicit): parolă comună sau conturi; sesiuni, blocare după 5 încercări greșite; un cont are o singură sesiune activă, închisă după inactivitate; administratorul le vede și le poate revoca. Loginurile se înregistrează în `data\access.log`.
* **Profil:** nume, schimbarea parolei, limba (română/engleză) și tema, salvate pe cont.
* **HTTPS** automat la accesul din rețea: se generează un certificat auto-semnat în `data\tls` (sau folosești al tău cu `TLS_CERT`, `TLS_KEY`). Ultimul administrator activ nu poate fi șters sau dezactivat.

## Siguranța datelor

* **Coș:** ștergerea mută fișierul într-un coș din folderul scanat și îl golește după un număr de zile (implicit 30) sau la cerere. În modul „library” fișierul nu se atinge, doar iese din bibliotecă.
* **Copii de siguranță ale bibliotecii** (albume, etichete, conturi) în `data\backups`, create automat (cel mult una la 12 ore, ultimele 7). Export și import manual al bibliotecii.
* **Protecții:** căile locale sunt ascunse utilizatorilor fără drepturi de administrator; operațiile în masă și exporturile `.zip` au limite; serverul verifică `Host`, `Origin` și un antet anti-CSRF.

## Interfață

* Română și engleză; temă luminoasă, întunecată sau a sistemului.
* Aplicație instalabilă (PWA), potrivită și pentru telefon (ținte tactile mari).
* Navigare completă din tastatură și atribute pentru cititoare de ecran; contrast verificat automat.

## Linia de comandă

```
pfh serve          # serverul web (implicit)
pfh scan           # scanare fără interfață
pfh search "..."   # căutare din terminal
pfh check [--full] # verificarea instalării (și a vitezei)
pfh model verify   # hash-urile fișierelor modelului
```

## Ce nu face (încă)

* Funcționează pe **Windows**; Linux, Docker și NAS sunt planificate.
* Rulează modelul doar pe CPU, în fp32; indexarea unei biblioteci mari ia ore sau zile.
* Nu caută după o poză încărcată (doar „poze similare” dintr-o poză din bibliotecă).
* HEIC e testat pe un fișier generat, nu pe fotografii reale de iPhone.
* Nu are partajare prin link și nu editează pozele (în afară de rotire și de data/locația din EXIF).
