//! SQLite: `index.db` (date derivate, reconstruibile) + `library.db` (datele utilizatorului, atașat ca `lib`).
//!
//! Schema e versionată cu `PRAGMA user_version`: fiecare bază are o listă de migrări numerotate (`*_MIGRATIONS`), aplicate în
//! ordine, fiecare într-o tranzacție. Pentru a schimba schema se ADAUGĂ o migrare la sfârșitul listei; nu se editează cele vechi.
//!
//! `index.db` dintr-o versiune mai veche (vectorul în `photos.emb`, fără `user_version`) nu se migrează: e doar date derivate,
//! deci se copiază în `data/backups/` și se reconstruiește printr-o scanare.

use anyhow::{Context, Result};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Coloanele de metadate comune pozei din index și copiei ei din coșul aplicației (`trash_stash`): definite o singură dată.
macro_rules! photo_meta_cols {
    () => {
        "key TEXT NOT NULL, name TEXT NOT NULL, mtime REAL, size INTEGER, w INTEGER, h INTEGER, taken REAL, fmt TEXT, \
         chash TEXT, lat REAL, lon REAL, gps INTEGER, kind TEXT NOT NULL DEFAULT 'image', duration REAL"
    };
}

const LIBRARY_V1: &str = "
CREATE TABLE IF NOT EXISTS user_tags(chash TEXT NOT NULL, tag TEXT NOT NULL, PRIMARY KEY(chash, tag));
CREATE INDEX IF NOT EXISTS ix_utag ON user_tags(tag);
CREATE TABLE IF NOT EXISTS suppressed_tags(chash TEXT NOT NULL, tag TEXT NOT NULL, PRIMARY KEY(chash, tag));
CREATE TABLE IF NOT EXISTS excluded(path TEXT PRIMARY KEY, chash TEXT);
CREATE INDEX IF NOT EXISTS ix_exh ON excluded(chash);
CREATE TABLE IF NOT EXISTS favorites(chash TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS albums(id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE, created REAL);
CREATE TABLE IF NOT EXISTS album_items(album_id INTEGER NOT NULL, chash TEXT NOT NULL, added REAL,
    PRIMARY KEY(album_id, chash));
CREATE INDEX IF NOT EXISTS ix_ai_chash ON album_items(chash);
CREATE TABLE IF NOT EXISTS dup_ignored(key TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS saved_searches(id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE, spec TEXT NOT NULL, created REAL);
CREATE TABLE IF NOT EXISTS trash(id INTEGER PRIMARY KEY AUTOINCREMENT, orig_path TEXT NOT NULL,
    trash_path TEXT NOT NULL UNIQUE, chash TEXT, name TEXT NOT NULL, size INTEGER,
    deleted REAL NOT NULL, reason TEXT);
CREATE INDEX IF NOT EXISTS ix_trash_del ON trash(deleted);
CREATE TABLE IF NOT EXISTS users(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    pw_hash TEXT NOT NULL,
    role TEXT NOT NULL,
    disabled INTEGER NOT NULL DEFAULT 0,
    created REAL NOT NULL,
    last_login REAL
);
CREATE TABLE IF NOT EXISTS rotations(
    chash TEXT PRIMARY KEY,
    degrees INTEGER NOT NULL,
    created REAL NOT NULL,
    updated REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_rot_hash ON rotations(chash);
";

/// `library.db` conține datele utilizatorului (albume, favorite, conturi, coș) și NU se resetează niciodată: legătura cu poze
/// se face prin amprenta conținutului (`chash`), deci supraviețuiește reindexării. V1 = schema existentă, idempotentă.
/// V2 = nume și prenume în profil.
const LIBRARY_V2: &str = "ALTER TABLE users ADD COLUMN first_name TEXT NOT NULL DEFAULT ''; ALTER TABLE users ADD COLUMN last_name TEXT NOT NULL DEFAULT '';";
/// V3 = preferințe per cont (JSON: limba, tema).
const LIBRARY_V3: &str = "ALTER TABLE users ADD COLUMN prefs TEXT NOT NULL DEFAULT '{}';";
/// V4 = persoane: numele și suma vectorilor fețelor lor (supraviețuiesc reconstruirii indexului; fețele noi se potrivesc cu ele).
const LIBRARY_V4: &str = "CREATE TABLE IF NOT EXISTS people(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL DEFAULT '', sum BLOB NOT NULL);";
/// V5 = fișa persoanei și relațiile de rudenie (arborele genealogic). Datele stau lângă `people`, deci supraviețuiesc reindexării.
const LIBRARY_V5: &str = "
ALTER TABLE people ADD COLUMN first_name TEXT NOT NULL DEFAULT '';
ALTER TABLE people ADD COLUMN last_name TEXT NOT NULL DEFAULT '';
ALTER TABLE people ADD COLUMN birth_name TEXT NOT NULL DEFAULT '';
ALTER TABLE people ADD COLUMN sex TEXT NOT NULL DEFAULT '';
ALTER TABLE people ADD COLUMN birth TEXT NOT NULL DEFAULT '';
ALTER TABLE people ADD COLUMN death TEXT NOT NULL DEFAULT '';
ALTER TABLE people ADD COLUMN birth_place TEXT NOT NULL DEFAULT '';
ALTER TABLE people ADD COLUMN notes TEXT NOT NULL DEFAULT '';
CREATE TABLE parent_of(
    parent_id INTEGER NOT NULL, child_id INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'bio',
    PRIMARY KEY(parent_id, child_id));
CREATE INDEX ix_parent_child ON parent_of(child_id);
CREATE TABLE partnership(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    a INTEGER NOT NULL, b INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'married',
    start TEXT NOT NULL DEFAULT '', ended TEXT NOT NULL DEFAULT '',
    UNIQUE(a, b));
";
/// V6 = fotografia de profil aleasă: id-ul feței (din `index.db`) folosită ca avatar; NULL = cea mai mare și sigură față.
const LIBRARY_V6: &str = "ALTER TABLE people ADD COLUMN avatar_face INTEGER;";
/// V7 = arhivă: poze ascunse din galeria principală (după `chash`, ca favoritele), dar nepierdute.
const LIBRARY_V7: &str = "CREATE TABLE IF NOT EXISTS archived(chash TEXT PRIMARY KEY);";
/// V8 = stive: poze aproape identice strânse sub o copertă (după `chash`, ca arhiva, deci supraviețuiesc reindexării). Un `chash` e într-o singură stivă.
const LIBRARY_V8: &str = "
CREATE TABLE IF NOT EXISTS stacks(id INTEGER PRIMARY KEY AUTOINCREMENT, cover TEXT NOT NULL, kind TEXT NOT NULL, created REAL NOT NULL);
CREATE TABLE IF NOT EXISTS stack_items(chash TEXT PRIMARY KEY, stack_id INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS ix_stack_items ON stack_items(stack_id);
";
const LIBRARY_MIGRATIONS: &[&str] = &[LIBRARY_V1, LIBRARY_V2, LIBRARY_V3, LIBRARY_V4, LIBRARY_V5, LIBRARY_V6, LIBRARY_V7, LIBRARY_V8];

/// Vectorii stau într-un tabel separat: interogările pe `photos` (liste, filtre, statistici) nu mai trag blob-uri prin cache.
const INDEX_V1: &str = concat!(
    "
CREATE TABLE photos(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT UNIQUE NOT NULL, ",
    photo_meta_cols!(),
    ");
CREATE TABLE embeddings(
    photo_id INTEGER PRIMARY KEY,
    dim INTEGER NOT NULL,
    vec BLOB NOT NULL);
CREATE TABLE tags(
    photo_id INTEGER NOT NULL, tag TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'auto',
    PRIMARY KEY(photo_id, tag));
CREATE TABLE skipped(path TEXT PRIMARY KEY, mtime REAL, size INTEGER);
CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT);
-- Datele derivate ale pozelor aflate în coș (vector, metadate, etichete automate): la restaurare poza revine în index fără
-- reindexare. Lipsa unui rând înseamnă doar că poza se reindexează la scanare.
CREATE TABLE trash_stash(
    trash_path TEXT PRIMARY KEY,
    path TEXT NOT NULL, ",
    photo_meta_cols!(),
    ",
    dim INTEGER NOT NULL, vec BLOB NOT NULL,
    tags TEXT NOT NULL DEFAULT '[]');
CREATE INDEX ix_tag ON tags(tag);
CREATE INDEX ix_chash ON photos(chash);
CREATE INDEX ix_taken ON photos(taken);
"
);

/// V2: localitatea fiecărei poze cu GPS (`RO|Bucharest`), calculată la indexare din coordonate (vezi `geo.rs`); coordonatele rămân în `lat`/`lon`.
const INDEX_V2: &str = "
ALTER TABLE photos ADD COLUMN place TEXT;
CREATE INDEX ix_place ON photos(place);
";

/// V3: fețele găsite (pozițiile sunt fracții din imagine) și pozele deja analizate; persoanele stau în library.db.
const INDEX_V3: &str = "
CREATE TABLE faces(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    photo_id INTEGER NOT NULL,
    x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL,
    score REAL NOT NULL,
    vec BLOB NOT NULL,
    person_id INTEGER);
CREATE INDEX ix_faces_photo ON faces(photo_id);
CREATE INDEX ix_faces_person ON faces(person_id);
CREATE TABLE face_scan(photo_id INTEGER PRIMARY KEY, n INTEGER NOT NULL);
";

/// V4: `key` (numele miniaturii) se caută la fiecare ștergere ca să nu rămână miniaturi folosite de altă poză; fără index era o scanare completă per cheie.
const INDEX_V4: &str = "
CREATE INDEX IF NOT EXISTS ix_photos_key ON photos(key);
CREATE INDEX IF NOT EXISTS ix_stash_key ON trash_stash(key);
";

/// V5: motivul pentru care un fișier a fost sărit la indexare (se arată în Panou); rândurile vechi rămân fără motiv.
const INDEX_V5: &str = "ALTER TABLE skipped ADD COLUMN reason TEXT;";

const INDEX_MIGRATIONS: &[&str] = &[INDEX_V1, INDEX_V2, INDEX_V3, INDEX_V4, INDEX_V5];

/// Versiunea schemei curente a `index.db` (= numărul de migrări).
pub const INDEX_SCHEMA_VERSION: i64 = INDEX_MIGRATIONS.len() as i64;

/// Aplică migrările lipsă, în ordine; fiecare într-o tranzacție care avansează și `user_version`.
fn migrate(con: &mut Connection, migrations: &[&str]) -> Result<()> {
    let current: i64 = con.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > migrations.len() as i64 {
        anyhow::bail!(
            "baza de date are versiunea de schemă {current}, mai nouă decât cea cunoscută de această aplicație ({}); actualizează aplicația",
            migrations.len()
        );
    }
    for (i, sql) in migrations.iter().enumerate().skip(current as usize) {
        let tx = con.transaction()?;
        tx.execute_batch(sql).with_context(|| format!("migrarea {} a eșuat", i + 1))?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
        tx.commit()?;
    }
    Ok(())
}

/// `index.db` creat de o versiune veche (înainte de `user_version`): are tabelul `photos` cu coloana `emb`.
fn is_legacy_index(con: &Connection) -> Result<bool> {
    let version: i64 = con.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version != 0 {
        return Ok(false);
    }
    let has_emb: i64 = con.query_row("SELECT COUNT(*) FROM pragma_table_info('photos') WHERE name='emb'", [], |r| r.get(0))?;
    Ok(has_emb > 0)
}

/// Copiază un index vechi în `backups/` și îl șterge, ca să se creeze unul nou. Întoarce calea copiei.
fn retire_legacy_index(data_dir: &Path, index_path: &Path) -> Result<PathBuf> {
    {
        // conținutul din WAL trebuie să ajungă în fișierul principal înainte de copiere
        let con = Connection::open(index_path)?;
        con.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    let dir = data_dir.join("backups");
    std::fs::create_dir_all(&dir)?;
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let backup = dir.join(format!("index-legacy-{secs}.db"));
    std::fs::copy(index_path, &backup).with_context(|| format!("copiere {}", backup.display()))?;
    for ext in ["", "-wal", "-shm"] {
        let mut p = index_path.as_os_str().to_owned();
        p.push(ext);
        let _ = std::fs::remove_file(p);
    }
    Ok(backup)
}

#[derive(Debug, Clone)]
pub struct Db {
    pub index_path: PathBuf,
    pub lib_path: PathBuf,
}

impl Db {
    /// Creează/migrează schema ambelor baze. Apelat o dată la pornire.
    pub fn init(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir).with_context(|| format!("nu pot crea {}", data_dir.display()))?;
        let db = Db { index_path: data_dir.join("index.db"), lib_path: data_dir.join("library.db") };

        let mut lib = Connection::open(&db.lib_path)?;
        lib.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        migrate(&mut lib, LIBRARY_MIGRATIONS)?;
        drop(lib);

        if db.index_path.is_file() {
            let legacy = is_legacy_index(&Connection::open(&db.index_path)?)?;
            if legacy {
                let backup = retire_legacy_index(data_dir, &db.index_path)?;
                crate::logbus::log(format!(
                    "Indexul vechi are o schemă depășită: l-am copiat în {} și creez unul nou (pozele se reindexează la scanare).",
                    backup.display()
                ));
            }
        }
        let mut con = Connection::open(&db.index_path)?;
        con.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        migrate(&mut con, INDEX_MIGRATIONS)?;
        Ok(db)
    }

    /// Conexiune nouă (una per cerere/thread), cu `library.db` atașat ca `lib`.
    pub fn open(&self) -> Result<Connection> {
        let con = Connection::open(&self.index_path)?;
        // Tranzacțiile care CITESC apoi SCRIU (create_stack, delete_person, merge_people…) pornesc cu `TransactionBehavior::Immediate`: o
        // tranzacție obișnuită care ia întâi citirea și apoi cere scrierea primește SQLITE_BUSY pe loc dacă altcineva a scris între timp,
        // fără să aștepte `busy_timeout`. Cu Immediate, blocarea de scriere se ia de la început și așteptarea de mai jos se aplică.
        con.busy_timeout(Duration::from_secs(60))?;
        con.execute("ATTACH DATABASE ?1 AS lib", [self.lib_path.to_string_lossy().as_ref()])?;
        // WAL + NORMAL: fără fsync la fiecare commit (scanări mult mai rapide); baza rămâne consistentă la cădere de curent,
        // cel mult ultimele commit-uri se pot pierde. `synchronous` e per bază atașată, deci o setăm pe ambele.
        con.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA lib.synchronous=NORMAL;")?;
        // distanța în km între două puncte (haversine), pentru filtrul geografic; NULL dacă o coordonată lipsește
        con.create_scalar_function(
            "pfh_km",
            4,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8 | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                let c: Vec<Option<f64>> = (0..4).map(|i| ctx.get::<Option<f64>>(i)).collect::<rusqlite::Result<_>>()?;
                Ok(match (c[0], c[1], c[2], c[3]) {
                    (Some(a), Some(b), Some(x), Some(y)) => Some(crate::geo::km_between(a, b, x, y)),
                    _ => None,
                })
            },
        )?;
        Ok(con)
    }

    /// Adevărat dacă semnătura de indexare coincide (sau indexul e gol și o înregistrează).
    pub fn signature_ok(&self, signature: &str) -> Result<bool> {
        let con = self.open()?;
        let stored: Option<String> =
            con.query_row("SELECT v FROM meta WHERE k='signature'", [], |r| r.get(0)).ok();
        let n: i64 = con.query_row("SELECT COUNT(*) FROM photos", [], |r| r.get(0))?;
        match stored {
            Some(s) if n > 0 => Ok(s == signature),
            _ => {
                con.execute("INSERT OR REPLACE INTO meta VALUES('signature', ?1)", [signature])?;
                Ok(true)
            }
        }
    }

    /// Toți vectorii (id, embedding) în ordinea id-ului; BLOB = f32 little-endian.
    pub fn load_vectors(&self) -> Result<(Vec<i64>, Vec<f32>, usize)> {
        let con = self.open()?;
        let mut stmt = con.prepare("SELECT photo_id, vec FROM embeddings ORDER BY photo_id")?;
        let mut rows = stmt.query([])?;
        let (mut ids, mut data, mut dim) = (Vec::new(), Vec::new(), 0usize);
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let blob: Vec<u8> = r.get(1)?;
            if !blob.len().is_multiple_of(4) {
                continue;
            }
            let v = blob.len() / 4;
            if dim == 0 {
                dim = v;
            }
            if v != dim {
                continue; // vector de altă dimensiune: indexul se va reconstrui la semnătură nepotrivită
            }
            ids.push(id);
            data.extend(blob.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        }
        Ok((ids, data, dim))
    }
}

pub fn f32_to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert_photo(con: &Connection, path: &str, v: &[f32]) -> i64 {
        con.execute("INSERT INTO photos(path,key,name) VALUES(?1,?1,?1)", [path]).unwrap();
        let id = con.last_insert_rowid();
        con.execute("INSERT INTO embeddings(photo_id,dim,vec) VALUES(?1,?2,?3)", rusqlite::params![id, v.len() as i64, f32_to_blob(v)])
            .unwrap();
        id
    }

    #[test]
    fn init_is_idempotent_and_attaches_library() {
        let tmp = tempfile::tempdir().unwrap();
        Db::init(tmp.path()).unwrap();
        let db = Db::init(tmp.path()).unwrap();
        let con = db.open().unwrap();
        con.execute("INSERT INTO lib.favorites(chash) VALUES('abc')", []).unwrap();
        let n: i64 = con.query_row("SELECT COUNT(*) FROM lib.favorites", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn user_version_is_set_for_both_databases() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::init(tmp.path()).unwrap();
        let con = db.open().unwrap();
        let main: i64 = con.query_row("PRAGMA main.user_version", [], |r| r.get(0)).unwrap();
        let lib: i64 = con.query_row("PRAGMA lib.user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(main, INDEX_SCHEMA_VERSION);
        assert_eq!(lib, LIBRARY_MIGRATIONS.len() as i64);
    }

    #[test]
    fn key_lookups_use_an_index() {
        let tmp = tempfile::tempdir().unwrap();
        let con = Db::init(tmp.path()).unwrap().open().unwrap();
        for table in ["photos", "trash_stash"] {
            let plan: String = con.query_row(&format!("EXPLAIN QUERY PLAN SELECT 1 FROM {table} WHERE key=?1 LIMIT 1"), ["k"], |r| r.get(3)).unwrap();
            assert!(plan.contains("USING"), "{table}: {plan}"); // „SCAN” = scanare completă la fiecare ștergere
        }
    }

    #[test]
    fn migrations_run_in_order_and_only_once() {
        let mut con = Connection::open_in_memory().unwrap();
        let steps = ["CREATE TABLE a(x INTEGER);", "INSERT INTO a VALUES(1);", "ALTER TABLE a ADD COLUMN y INTEGER;"];
        migrate(&mut con, &steps[..2]).unwrap();
        migrate(&mut con, &steps[..2]).unwrap(); // a doua oară nu reaplică (altfel ar insera a doua linie)
        let n: i64 = con.query_row("SELECT COUNT(*) FROM a", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        migrate(&mut con, &steps).unwrap();
        con.query_row("SELECT y FROM a", [], |_| Ok(())).unwrap();
        let v: i64 = con.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 3);
    }

    #[test]
    fn failed_migration_rolls_back_and_keeps_version() {
        let mut con = Connection::open_in_memory().unwrap();
        let steps = ["CREATE TABLE a(x INTEGER);", "CREATE TABLE b(y INTEGER); THIS IS NOT SQL;"];
        assert!(migrate(&mut con, &steps).is_err());
        let v: i64 = con.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 1);
        assert!(con.execute("SELECT * FROM b", []).is_err(), "tabelul b trebuie anulat odată cu migrarea");
    }

    #[test]
    fn refuses_database_from_a_newer_app() {
        let mut con = Connection::open_in_memory().unwrap();
        con.execute_batch("PRAGMA user_version = 99").unwrap();
        assert!(migrate(&mut con, LIBRARY_MIGRATIONS).is_err());
    }

    #[test]
    fn vectors_roundtrip_and_signature() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::init(tmp.path()).unwrap();
        assert!(db.signature_ok("dim=3;tokens=140").unwrap()); // gol: înregistrează
        let con = db.open().unwrap();
        insert_photo(&con, "p0.jpg", &[1.0, 0.0, 0.0]);
        insert_photo(&con, "p1.jpg", &[0.0, 1.0, 0.0]);
        let (ids, data, dim) = db.load_vectors().unwrap();
        assert_eq!((ids.len(), dim, data.len()), (2, 3, 6));
        assert_eq!(&data[3..], &[0.0, 1.0, 0.0]);
        assert!(db.signature_ok("dim=3;tokens=140").unwrap());
        assert!(!db.signature_ok("dim=256;tokens=140").unwrap());
    }

    #[test]
    fn legacy_index_is_backed_up_and_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let con = Connection::open(tmp.path().join("index.db")).unwrap();
        con.execute_batch(
            "CREATE TABLE photos(id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT UNIQUE NOT NULL, key TEXT NOT NULL,
             name TEXT NOT NULL, emb BLOB NOT NULL);
             INSERT INTO photos(path,key,name,emb) VALUES('a.jpg','k','a',x'00000000');",
        )
        .unwrap();
        drop(con);
        let db = Db::init(tmp.path()).unwrap();
        // indexul nou e gol și are schema nouă
        let n: i64 = db.open().unwrap().query_row("SELECT COUNT(*) FROM photos", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        db.open().unwrap().prepare("SELECT photo_id, dim, vec FROM embeddings").unwrap(); // eșuează dacă tabelul lipsește
        // iar cel vechi s-a păstrat, cu datele lui
        let backups: Vec<_> = std::fs::read_dir(tmp.path().join("backups")).unwrap().flatten().collect();
        assert_eq!(backups.len(), 1);
        let old = Connection::open(backups[0].path()).unwrap();
        let n: i64 = old.query_row("SELECT COUNT(*) FROM photos", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn current_index_is_not_treated_as_legacy() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::init(tmp.path()).unwrap();
        insert_photo(&db.open().unwrap(), "keep.jpg", &[1.0, 2.0]);
        let db = Db::init(tmp.path()).unwrap();
        let n: i64 = db.open().unwrap().query_row("SELECT COUNT(*) FROM photos", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        assert!(!tmp.path().join("backups").exists());
    }
}
