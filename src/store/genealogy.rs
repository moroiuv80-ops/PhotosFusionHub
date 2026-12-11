//! Fișa persoanei și relațiile de rudenie (arborele genealogic). Datele stau în `library.db` (`people`, `parent_of`,
//! `partnership`), deci supraviețuiesc reindexării și resetării datelor faciale.
//!
//! Se stochează doar părinte→copil și partener; frații, bunicii, unchii se deduc din ele (în interfață).

use super::{invalid, Result, Store};
use crate::db::f32_to_blob;
use chrono::NaiveDate;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

/// Persoanele care apar în relații (oricare capăt), pentru ștergere/afișare.
pub(super) const REL_IDS: &str = "SELECT parent_id FROM lib.parent_of UNION SELECT child_id FROM lib.parent_of \
                                  UNION SELECT a FROM lib.partnership UNION SELECT b FROM lib.partnership";
/// O persoană fără nimic de păstrat: fără nume, fără date în fișă, fără relații (condiția `faces` se adaugă de apelant).
pub(super) const EMPTY_PERSON: &str = "name='' AND first_name='' AND last_name='' AND birth_name='' AND sex='' AND birth='' AND death='' \
                                       AND birth_place='' AND notes='' AND id NOT IN (SELECT parent_id FROM lib.parent_of UNION SELECT child_id FROM lib.parent_of \
                                       UNION SELECT a FROM lib.partnership UNION SELECT b FROM lib.partnership)";

/// Fața folosită ca avatar: cea aleasă (dacă încă e a persoanei), altfel cea mai mare și sigură. Necesită aliasul `pe` pentru `lib.people`.
pub(super) const AVATAR_SQL: &str = "COALESCE((SELECT a.id FROM faces a WHERE a.id=pe.avatar_face AND a.person_id=pe.id), (SELECT id FROM faces WHERE person_id=pe.id ORDER BY w*h*score DESC LIMIT 1))";

const NAME_MAX: usize = 60;
const PLACE_MAX: usize = 120;
const NOTES_MAX: usize = 4000;

#[derive(Debug, Clone, Serialize)]
pub struct Person {
    pub id: i64,
    pub name: String,
    pub first_name: String,
    pub last_name: String,
    pub birth_name: String,
    pub sex: String,
    pub birth: String,
    pub death: String,
    pub birth_place: String,
    pub notes: String,
    /// fața reprezentativă (decupaj în `/api/face/{id}`); lipsește la persoanele create manual
    pub face: Option<i64>,
    pub photos: i64,
}

/// Câmpurile modificabile ale unei persoane; `None` = neschimbat.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct Profile {
    pub name: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub birth_name: Option<String>,
    pub sex: Option<String>,
    pub birth: Option<String>,
    pub death: Option<String>,
    pub birth_place: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParentEdge {
    pub parent: i64,
    pub child: i64,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Partnership {
    pub id: i64,
    pub a: i64,
    pub b: i64,
    pub kind: String,
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Graph {
    pub people: Vec<Person>,
    pub parents: Vec<ParentEdge>,
    pub partners: Vec<Partnership>,
}

fn clean(s: &str, max: usize) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// Data parțială acceptată: `YYYY`, `YYYY-MM` sau `YYYY-MM-DD` (reală, anii 1000–2999); șirul gol = necunoscută.
pub fn check_date(s: &str) -> Result<String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    let bad = || invalid("Data trebuie să fie AAAA, AAAA-LL sau AAAA-LL-ZZ (de ex. 1950, 1950-03, 1950-03-12).");
    let parts: Vec<&str> = s.split('-').collect();
    let num = |p: &str, len: usize| -> Option<u32> { (p.len() == len && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok()).flatten() };
    let y = num(parts[0], 4).filter(|y| (1000..=2999).contains(y)).ok_or_else(bad)?;
    match parts.len() {
        1 => {}
        2 => {
            num(parts[1], 2).filter(|m| (1..=12).contains(m)).ok_or_else(bad)?;
        }
        3 => {
            let (m, d) = (num(parts[1], 2).ok_or_else(bad)?, num(parts[2], 2).ok_or_else(bad)?);
            NaiveDate::from_ymd_opt(y as i32, m, d).ok_or_else(bad)?;
        }
        _ => return Err(bad()),
    }
    Ok(s.to_string())
}

fn year(d: &str) -> Option<i32> {
    d.get(..4)?.parse().ok()
}

const PERSON_COLS: &str = "pe.id, pe.name, pe.first_name, pe.last_name, pe.birth_name, pe.sex, pe.birth, pe.death, pe.birth_place, pe.notes, \
    COALESCE((SELECT a.id FROM faces a WHERE a.id=pe.avatar_face AND a.person_id=pe.id), (SELECT id FROM faces WHERE person_id=pe.id ORDER BY w*h*score DESC LIMIT 1)), \
    (SELECT COUNT(DISTINCT photo_id) FROM faces WHERE person_id=pe.id)";

fn person_row(r: &rusqlite::Row) -> rusqlite::Result<Person> {
    Ok(Person {
        id: r.get(0)?,
        name: r.get(1)?,
        first_name: r.get(2)?,
        last_name: r.get(3)?,
        birth_name: r.get(4)?,
        sex: r.get(5)?,
        birth: r.get(6)?,
        death: r.get(7)?,
        birth_place: r.get(8)?,
        notes: r.get(9)?,
        face: r.get(10)?,
        photos: r.get(11)?,
    })
}

fn load(con: &Connection, id: i64) -> Result<Person> {
    con.query_row(&format!("SELECT {PERSON_COLS} FROM lib.people pe WHERE pe.id=?1"), [id], person_row).map_err(|_| invalid("Persoană inexistentă."))
}

/// `a` e strămoș (sau egal) al lui `b`?
fn is_ancestor_or_self(con: &Connection, a: i64, b: i64) -> Result<bool> {
    let hit: Option<i64> = con
        .query_row(
            "WITH RECURSIVE d(id) AS (SELECT ?1 UNION SELECT p.child_id FROM lib.parent_of p JOIN d ON p.parent_id=d.id) SELECT 1 FROM d WHERE id=?2",
            params![a, b],
            |r| r.get(0),
        )
        .ok();
    Ok(hit.is_some())
}

impl Store {
    /// Toate persoanele de arătat (cu nume, cu cel puțin `MIN_FACES_SHOWN` fețe sau în relații) și relațiile lor.
    pub fn graph(&self) -> Result<Graph> {
        let con = self.con()?;
        let people = {
            let mut st = con.prepare(&format!(
                "SELECT {PERSON_COLS} FROM lib.people pe WHERE pe.name<>'' OR pe.id IN ({REL_IDS}) \
                 OR (SELECT COUNT(DISTINCT photo_id) FROM faces WHERE person_id=pe.id)>={} ORDER BY pe.id",
                super::faces::MIN_FACES_SHOWN
            ))?;
            let rows = st.query_map([], person_row)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let parents = {
            let mut st = con.prepare("SELECT parent_id, child_id, kind FROM lib.parent_of ORDER BY child_id, parent_id")?;
            let rows = st.query_map([], |r| Ok(ParentEdge { parent: r.get(0)?, child: r.get(1)?, kind: r.get(2)? }))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let partners = {
            let mut st = con.prepare("SELECT id, a, b, kind, start, ended FROM lib.partnership ORDER BY id")?;
            let rows = st.query_map([], |r| Ok(Partnership { id: r.get(0)?, a: r.get(1)?, b: r.get(2)?, kind: r.get(3)?, start: r.get(4)?, end: r.get(5)? }))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        Ok(Graph { people, parents, partners })
    }

    /// Persoană nouă, fără fețe (de ex. un strămoș fără fotografii). Cere cel puțin un nume.
    pub fn create_person(&self, p: &Profile) -> Result<(i64, Vec<String>)> {
        let con = self.con()?;
        con.execute("INSERT INTO lib.people(name, sum) VALUES('', ?1)", [f32_to_blob(&[0.0; 128])])?;
        let id = con.last_insert_rowid();
        match self.apply_profile(&con, id, p, true) {
            Ok(w) => Ok((id, w)),
            Err(e) => {
                con.execute("DELETE FROM lib.people WHERE id=?1", [id])?;
                Err(e)
            }
        }
    }

    pub fn update_person(&self, id: i64, p: &Profile) -> Result<Vec<String>> {
        let con = self.con()?;
        self.apply_profile(&con, id, p, false)
    }

    /// Aplică modificările peste valorile curente, validează și scrie. Întoarce avertismentele (date contradictorii).
    fn apply_profile(&self, con: &Connection, id: i64, p: &Profile, creating: bool) -> Result<Vec<String>> {
        let mut cur = load(con, id)?;
        let set = |dst: &mut String, src: &Option<String>, max: usize| {
            if let Some(v) = src {
                *dst = clean(v, max);
            }
        };
        set(&mut cur.first_name, &p.first_name, NAME_MAX);
        set(&mut cur.last_name, &p.last_name, NAME_MAX);
        set(&mut cur.birth_name, &p.birth_name, NAME_MAX);
        set(&mut cur.birth_place, &p.birth_place, PLACE_MAX);
        if let Some(n) = &p.notes {
            cur.notes = n.trim().chars().take(NOTES_MAX).collect();
        }
        if let Some(s) = &p.sex {
            if !matches!(s.as_str(), "" | "m" | "f") {
                return Err(invalid("Sexul trebuie să fie „m”, „f” sau gol."));
            }
            cur.sex = s.clone();
        }
        if let Some(d) = &p.birth {
            cur.birth = check_date(d)?;
        }
        if let Some(d) = &p.death {
            cur.death = check_date(d)?;
        }
        // numele afișat: din prenume + nume când s-au dat; altfel numele dat direct (redenumirea rapidă)
        if p.first_name.is_some() || p.last_name.is_some() {
            let full = clean(&format!("{} {}", cur.first_name, cur.last_name), NAME_MAX);
            if !full.is_empty() {
                cur.name = full; // prenume și nume goale nu șterg numele existent
            }
        }
        if let Some(n) = &p.name {
            cur.name = clean(n, NAME_MAX);
        }
        if creating && cur.name.is_empty() {
            return Err(invalid("Persoana are nevoie de un nume."));
        }
        con.execute(
            "UPDATE lib.people SET name=?1, first_name=?2, last_name=?3, birth_name=?4, sex=?5, birth=?6, death=?7, birth_place=?8, notes=?9 WHERE id=?10",
            params![cur.name, cur.first_name, cur.last_name, cur.birth_name, cur.sex, cur.birth, cur.death, cur.birth_place, cur.notes, id],
        )?;
        let mut warnings = vec![];
        if let (Some(b), Some(d)) = (year(&cur.birth), year(&cur.death)) {
            if d < b {
                warnings.push("Decesul e înainte de naștere.".to_string());
            }
        }
        Ok(warnings)
    }

    /// Șterge persoana și relațiile ei; fețele ei rămân fără persoană (nu mai apar în listă).
    pub fn delete_person(&self, id: i64) -> Result<()> {
        let mut con = self.con()?;
        let tx = con.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        load(&tx, id)?;
        tx.execute("DELETE FROM lib.parent_of WHERE parent_id=?1 OR child_id=?1", [id])?;
        tx.execute("DELETE FROM lib.partnership WHERE a=?1 OR b=?1", [id])?;
        tx.execute("UPDATE faces SET person_id=NULL WHERE person_id=?1", [id])?;
        tx.execute("DELETE FROM lib.people WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// `parent` devine părintele lui `child`. Întoarce avertismentele (de ex. părinte mai tânăr decât copilul).
    pub fn add_parent(&self, parent: i64, child: i64, kind: &str) -> Result<Vec<String>> {
        if !matches!(kind, "bio" | "adoptive") {
            return Err(invalid("Tipul trebuie să fie „bio” sau „adoptive”."));
        }
        if parent == child {
            return Err(invalid("O persoană nu poate fi propriul părinte."));
        }
        let con = self.con()?;
        let (p, c) = (load(&con, parent)?, load(&con, child)?);
        if is_ancestor_or_self(&con, child, parent)? {
            return Err(invalid("Relația ar face din cineva propriul strămoș."));
        }
        if kind == "bio" {
            let n: i64 = con.query_row("SELECT COUNT(*) FROM lib.parent_of WHERE child_id=?1 AND kind='bio' AND parent_id<>?2", [child, parent], |r| r.get(0))?;
            if n >= 2 {
                return Err(invalid("O persoană are cel mult doi părinți biologici."));
            }
        }
        con.execute("INSERT INTO lib.parent_of(parent_id, child_id, kind) VALUES(?1, ?2, ?3) ON CONFLICT(parent_id, child_id) DO UPDATE SET kind=excluded.kind", params![parent, child, kind])?;
        let mut w = vec![];
        if let (Some(py), Some(cy)) = (year(&p.birth), year(&c.birth)) {
            if py >= cy {
                w.push(format!("{} e născut(ă) în {py}, nu înaintea copilului ({cy}).", p.name));
            }
        }
        Ok(w)
    }

    pub fn remove_parent(&self, parent: i64, child: i64) -> Result<()> {
        let n = self.con()?.execute("DELETE FROM lib.parent_of WHERE parent_id=?1 AND child_id=?2", [parent, child])?;
        if n == 0 {
            return Err(invalid("Relația nu există."));
        }
        Ok(())
    }

    /// Partener (soț/soție sau partener) cu date opționale; o a doua adăugare pentru aceeași pereche o actualizează.
    pub fn set_partner(&self, x: i64, y: i64, kind: &str, start: &str, end: &str) -> Result<()> {
        if !matches!(kind, "married" | "partner") {
            return Err(invalid("Tipul trebuie să fie „married” sau „partner”."));
        }
        if x == y {
            return Err(invalid("O persoană nu poate fi propriul partener."));
        }
        let (start, end) = (check_date(start)?, check_date(end)?);
        let con = self.con()?;
        load(&con, x)?;
        load(&con, y)?;
        let (a, b) = (x.min(y), x.max(y));
        con.execute(
            "INSERT INTO lib.partnership(a, b, kind, start, ended) VALUES(?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(a, b) DO UPDATE SET kind=excluded.kind, start=excluded.start, ended=excluded.ended",
            params![a, b, kind, start, end],
        )?;
        Ok(())
    }

    pub fn remove_partner(&self, x: i64, y: i64) -> Result<()> {
        let n = self.con()?.execute("DELETE FROM lib.partnership WHERE a=?1 AND b=?2", [x.min(y), x.max(y)])?;
        if n == 0 {
            return Err(invalid("Relația nu există."));
        }
        Ok(())
    }

    /// Mută fața la altă persoană (sau, cu `None`, la o persoană nouă fără nume) și ține la zi sumele vectorilor.
    pub fn assign_face(&self, face_id: i64, to: Option<i64>) -> Result<i64> {
        let mut con = self.con()?;
        let tx = con.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (vec, from): (Vec<u8>, Option<i64>) =
            tx.query_row("SELECT vec, person_id FROM faces WHERE id=?1", [face_id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|_| invalid("Față inexistentă."))?;
        let v = super::blob_to_f32(&vec);
        let target = match to {
            Some(p) => {
                load(&tx, p)?;
                p
            }
            None => {
                tx.execute("INSERT INTO lib.people(name, sum) VALUES('', ?1)", [f32_to_blob(&[0.0; 128])])?;
                tx.last_insert_rowid()
            }
        };
        if from == Some(target) {
            return Ok(target);
        }
        let adjust = |id: i64, sign: f32| -> Result<()> {
            let blob: Vec<u8> = tx.query_row("SELECT sum FROM lib.people WHERE id=?1", [id], |r| r.get(0))?;
            let mut s = super::blob_to_f32(&blob);
            if s.len() != v.len() {
                s = vec![0.0; v.len()];
            }
            s.iter_mut().zip(&v).for_each(|(a, b)| *a += sign * b);
            tx.execute("UPDATE lib.people SET sum=?1 WHERE id=?2", params![f32_to_blob(&s), id])?;
            Ok(())
        };
        if let Some(f) = from {
            adjust(f, -1.0)?;
        }
        adjust(target, 1.0)?;
        tx.execute("UPDATE faces SET person_id=?1 WHERE id=?2", params![target, face_id])?;
        tx.commit()?;
        self.prune_people()?;
        Ok(target)
    }

    /// La unire: relațiile și câmpurile lui `from` trec la `into`. Refuză dacă cele două sunt strămoș/descendent una a celeilalte.
    pub(super) fn merge_genealogy(&self, tx: &Connection, from: i64, into: i64) -> Result<()> {
        if is_ancestor_or_self(tx, from, into)? || is_ancestor_or_self(tx, into, from)? {
            return Err(invalid("Nu poți uni o persoană cu strămoșul sau cu descendentul ei."));
        }
        tx.execute("UPDATE OR IGNORE lib.parent_of SET parent_id=?2 WHERE parent_id=?1", [from, into])?;
        tx.execute("UPDATE OR IGNORE lib.parent_of SET child_id=?2 WHERE child_id=?1", [from, into])?;
        tx.execute("DELETE FROM lib.parent_of WHERE parent_id=?1 OR child_id=?1 OR parent_id=child_id", [from])?;
        let rows: Vec<(i64, i64, String, String, String)> = {
            let mut st = tx.prepare("SELECT a, b, kind, start, ended FROM lib.partnership WHERE a=?1 OR b=?1")?;
            let it = st.query_map([from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        tx.execute("DELETE FROM lib.partnership WHERE a=?1 OR b=?1", [from])?;
        for (a, b, kind, start, end) in rows {
            let other = if a == from { b } else { a };
            if other == into {
                continue; // devin una singură persoană
            }
            tx.execute(
                "INSERT OR IGNORE INTO lib.partnership(a, b, kind, start, ended) VALUES(?1, ?2, ?3, ?4, ?5)",
                params![other.min(into), other.max(into), kind, start, end],
            )?;
        }
        let (f, i) = (load(tx, from)?, load(tx, into)?);
        let pick = |keep: &str, other: &str| if keep.is_empty() { other.to_string() } else { keep.to_string() };
        let notes = match (i.notes.is_empty(), f.notes.is_empty() || f.notes == i.notes) {
            (true, _) => f.notes.clone(),
            (false, true) => i.notes.clone(),
            _ => format!("{}\n{}", i.notes, f.notes).chars().take(NOTES_MAX).collect(),
        };
        tx.execute(
            "UPDATE lib.people SET first_name=?1, last_name=?2, birth_name=?3, sex=?4, birth=?5, death=?6, birth_place=?7, notes=?8 WHERE id=?9",
            params![pick(&i.first_name, &f.first_name), pick(&i.last_name, &f.last_name), pick(&i.birth_name, &f.birth_name), pick(&i.sex, &f.sex), pick(&i.birth, &f.birth), pick(&i.death, &f.death), pick(&i.birth_place, &f.birth_place), notes, into],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::sync::Arc;

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        (tmp, Store::open(Arc::new(cfg)).unwrap())
    }

    fn person(s: &Store, name: &str, birth: &str) -> i64 {
        s.create_person(&Profile { name: Some(name.into()), birth: Some(birth.into()), ..Default::default() }).unwrap().0
    }

    #[test]
    fn dates_are_partial_but_real() {
        for ok in ["", "1950", "1950-03", "1950-03-12", " 1950 "] {
            assert!(check_date(ok).is_ok(), "{ok}");
        }
        for bad in ["50", "1950-13", "1950-02-30", "1950-3-1", "abcd", "1950-03-12-1", "0999", "3000"] {
            assert!(check_date(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn profile_validation_and_derived_name() {
        let (_t, s) = store();
        assert!(s.create_person(&Profile::default()).is_err(), "fără nume nu se creează");
        assert_eq!(s.graph().unwrap().people.len(), 0, "o creare eșuată nu lasă urme");
        let (id, _) = s.create_person(&Profile { first_name: Some("  Ion ".into()), last_name: Some("Popescu".into()), sex: Some("m".into()), ..Default::default() }).unwrap();
        let p = &s.graph().unwrap().people[0];
        assert_eq!((p.id, p.name.as_str(), p.face, p.photos), (id, "Ion Popescu", None, 0));
        assert!(s.update_person(id, &Profile { sex: Some("x".into()), ..Default::default() }).is_err());
        assert!(s.update_person(id, &Profile { birth: Some("1950-02-30".into()), ..Default::default() }).is_err());
        let w = s.update_person(id, &Profile { birth: Some("1950".into()), death: Some("1940".into()), ..Default::default() }).unwrap();
        assert_eq!(w.len(), 1, "deces înainte de naștere: doar avertisment");
        // redenumirea rapidă (doar `name`) nu atinge prenumele/numele
        s.update_person(id, &Profile { name: Some("Nenea Ion".into()), ..Default::default() }).unwrap();
        let p = &s.graph().unwrap().people[0];
        assert_eq!((p.name.as_str(), p.first_name.as_str()), ("Nenea Ion", "Ion"));
        // golirea prenumelui și a numelui nu lasă persoana fără nume
        s.update_person(id, &Profile { first_name: Some("".into()), last_name: Some("".into()), ..Default::default() }).unwrap();
        assert_eq!(s.graph().unwrap().people[0].name, "Nenea Ion");
    }

    #[test]
    fn parent_rules_cycles_and_two_bio_parents() {
        let (_t, s) = store();
        let (bunic, tata, mama, eu, altul) = (person(&s, "Bunic", "1920"), person(&s, "Tata", "1950"), person(&s, "Mama", "1952"), person(&s, "Eu", "1980"), person(&s, "Alt", "1960"));
        s.add_parent(bunic, tata, "bio").unwrap();
        s.add_parent(tata, eu, "bio").unwrap();
        s.add_parent(mama, eu, "bio").unwrap();
        assert!(s.add_parent(eu, bunic, "bio").is_err(), "ciclu");
        assert!(s.add_parent(eu, eu, "bio").is_err());
        assert!(s.add_parent(altul, eu, "bio").is_err(), "al treilea părinte biologic");
        s.add_parent(altul, eu, "adoptive").unwrap();
        assert!(s.add_parent(tata, bunic, "weird").is_err());
        let w = s.add_parent(eu, altul, "bio").unwrap_err();
        assert!(w.to_string().contains("strămoș"), "{w}");
        // părinte mai tânăr decât copilul: se acceptă, cu avertisment
        let copil = person(&s, "Copil", "1930");
        assert_eq!(s.add_parent(tata, copil, "bio").unwrap().len(), 1);
        s.remove_parent(tata, copil).unwrap();
        assert!(s.remove_parent(tata, copil).is_err());
    }

    #[test]
    fn partners_are_unordered_and_updatable() {
        let (_t, s) = store();
        let (a, b) = (person(&s, "A", "1950"), person(&s, "B", "1952"));
        s.set_partner(b, a, "partner", "", "").unwrap();
        s.set_partner(a, b, "married", "1975-06", "").unwrap();
        let g = s.graph().unwrap();
        assert_eq!(g.partners.len(), 1);
        assert_eq!((g.partners[0].a, g.partners[0].b, g.partners[0].kind.as_str(), g.partners[0].start.as_str()), (a, b, "married", "1975-06"));
        assert!(s.set_partner(a, a, "married", "", "").is_err() && s.set_partner(a, b, "married", "1975-13", "").is_err());
        s.remove_partner(b, a).unwrap();
        assert!(s.graph().unwrap().partners.is_empty());
    }

    #[test]
    fn delete_removes_relations_and_unassigns_faces() {
        let (_t, s) = store();
        let (a, b, c) = (person(&s, "A", "1950"), person(&s, "B", "1980"), person(&s, "C", "1981"));
        s.add_parent(a, b, "bio").unwrap();
        s.set_partner(b, c, "married", "", "").unwrap();
        s.delete_person(b).unwrap();
        let g = s.graph().unwrap();
        assert_eq!((g.people.len(), g.parents.len(), g.partners.len()), (2, 0, 0));
        assert!(s.delete_person(b).is_err());
    }
}
