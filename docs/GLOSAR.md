# Glosar de termeni din interfață (română → engleză)

Un singur nume pentru fiecare lucru; textele noi folosesc doar formele din coloana întâi. Româna e textul-sursă (HTML/JS/Rust); engleza vine din `web/js/i18n-en.js`.

| Română | Engleză | Note |
|---|---|---|
| poză / poze | photo / photos | nu „fotografie”, „imagine” (excepție: „Vizualizare imagine”, „Imagine inexistentă”) |
| fișier / fișiere | file / files | coș, import, ștergere definitivă |
| Panou | Dashboard | un singur nume (nu „Panou Local AI”, „Panou control Local AI”) |
| prezentare | slideshow | nu „slideshow” în română |
| Potrivește | Fit | buton în vizualizare |
| Detalii | Details | nu „Info” |
| Mărire sincronizată | Synced zoom | nu „Zoom sincronizat” |
| Arhivă, Coș, Stivă, Eveniment | Archive, Trash, Stack, Event | |

**Plural în română:** nu se scrie `${n} poze` de mână. `poze(n)` / `fisiere(n)` / `nr(n, 'eveniment', 'evenimente')` (în `core.js`) dau „1 poză”, „5 poze”, „20 de poze”, „101 poze”. Cifra și substantivul rămân împreună, iar substantivul trebuie să fie în cheia din dicționar (`'Alese: {} fișiere'`), fiindcă fragmentele `{}` nu se traduc. Evită acordul participiului cu numărul („1 poză adăugată” / „5 poze adăugate”): scrie „Adăugate în album: 5 poze”. `tr()` (în `i18n.js`) aduce „20 de poze” / „1 poză” la forma din dicționar și scrie „1 photo” la ieșire.
