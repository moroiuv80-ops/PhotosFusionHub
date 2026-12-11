//! Persoane: fețele găsite (în `index.db`) și persoanele lor (în `library.db`, ca numele să supraviețuiască unui index nou).

use super::{blob_to_f32, invalid, Result, Store};
use crate::db::f32_to_blob;
use crate::faces::PeopleIndex;
use super::genealogy::{AVATAR_SQL, EMPTY_PERSON, REL_IDS};
use chrono::Local;
use rusqlite::params;
use serde::Serialize;
use std::path::PathBuf;

/// O față de salvat; poziția e în fracții din imagine (0–1), deci nu depinde de dimensiunea la care s-a analizat.
pub struct NewFace {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
    pub vec: Vec<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PersonCard {
    pub id: i64,
    pub name: String,
    pub count: i64,
    /// fața reprezentativă (cea mai mare și mai sigură), pentru decupajul din `/api/face/{id}`
    pub face: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FaceBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub person_id: Option<i64>,
    pub name: String,
    /// id-ul feței (pentru „Cine e?” din vizualizare)
    pub id: i64,
}

/// Persoanele cu mai puține fețe (și fără nume) sunt de obicei trecători din fundal: nu se arată.
pub const MIN_FACES_SHOWN: i64 = 3;

impl Store {
    pub fn face_file(&self, id: i64) -> PathBuf {
        self.cfg.data_dir.join("faces").join(format!("{id}.jpg"))
    }

    /// Pozele (nu videoclipurile) încă neanalizate pentru fețe: (id, cale).
    pub fn faces_pending(&self) -> Result<Vec<(i64, String)>> {
        let con = self.con()?;
        let mut st = con.prepare(
            "SELECT p.id, p.path FROM photos p WHERE p.kind='image' AND NOT EXISTS (SELECT 1 FROM face_scan s WHERE s.photo_id=p.id) ORDER BY p.taken DESC, p.id DESC",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn load_people(&self) -> Result<PeopleIndex> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT id, sum FROM lib.people")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        let mut idx = PeopleIndex::default();
        for r in rows {
            let (id, b) = r?;
            idx.push(id, &blob_to_f32(&b));
        }
        Ok(idx)
    }

    /// Salvează fețele unei poze, le dă persoane (cea mai apropiată sau una nouă) și marchează poza ca analizată.
    /// Întoarce id-urile fețelor, în ordinea primite.
    pub fn add_faces(&self, photo_id: i64, faces: &[NewFace], idx: &mut PeopleIndex) -> Result<Vec<i64>> {
        let mut con = self.con()?;
        let tx = con.transaction()?;
        let mut ids = Vec::with_capacity(faces.len());
        for f in faces {
            let pid = match idx.best(&f.vec) {
                Some((i, _)) => {
                    idx.add_to(i, &f.vec);
                    tx.execute("UPDATE lib.people SET sum=?1 WHERE id=?2", params![f32_to_blob(&idx.sums[i]), idx.ids[i]])?;
                    idx.ids[i]
                }
                None => {
                    tx.execute("INSERT INTO lib.people(name,sum) VALUES('',?1)", params![f32_to_blob(&f.vec)])?;
                    let id = tx.last_insert_rowid();
                    idx.push(id, &f.vec);
                    id
                }
            };
            tx.execute(
                "INSERT INTO faces(photo_id,x,y,w,h,score,vec,person_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![photo_id, f.x, f.y, f.w, f.h, f.score, f32_to_blob(&f.vec), pid],
            )?;
            ids.push(tx.last_insert_rowid());
        }
        tx.execute("INSERT OR REPLACE INTO face_scan(photo_id,n) VALUES(?1,?2)", params![photo_id, faces.len() as i64])?;
        tx.commit()?;
        Ok(ids)
    }

    /// Persoanele de arătat: cu nume sau cu cel puțin `MIN_FACES_SHOWN` fețe; întâi cele cu nume, apoi după număr de poze.
    pub fn people(&self) -> Result<Vec<PersonCard>> {
        let con = self.con()?;
        let mut st = con.prepare(&format!(
            "SELECT pe.id, pe.name, COUNT(DISTINCT f.photo_id) AS c, \
             COALESCE((SELECT a.id FROM faces a WHERE a.id=pe.avatar_face AND a.person_id=pe.id), (SELECT id FROM faces WHERE person_id=pe.id ORDER BY w*h*score DESC LIMIT 1)) \
             FROM lib.people pe LEFT JOIN faces f ON f.person_id=pe.id GROUP BY pe.id \
             HAVING c>=?1 OR pe.name<>'' OR pe.id IN ({REL_IDS}) ORDER BY (pe.name<>'') DESC, c DESC, pe.id"
        ))?;
        let rows = st.query_map([MIN_FACES_SHOWN], |r| Ok(PersonCard { id: r.get(0)?, name: r.get(1)?, count: r.get(2)?, face: r.get(3)? }))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Fețele unei persoane (cele mai bune întâi), ca să alegi din ele fotografia de profil; `current` = fața folosită acum.
    pub fn person_faces(&self, person_id: i64) -> Result<serde_json::Value> {
        let con = self.con()?;
        let current: Option<i64> = con
            .query_row(&format!("SELECT {AVATAR_SQL} FROM lib.people pe WHERE pe.id=?1"), [person_id], |r| r.get(0))
            .map_err(|_| invalid("Persoană inexistentă."))?;
        let mut st = con.prepare(
            "SELECT f.id, f.photo_id, COALESCE(p.name, ''), p.taken FROM faces f LEFT JOIN photos p ON p.id=f.photo_id WHERE f.person_id=?1 ORDER BY f.w*f.h*f.score DESC, f.id LIMIT 200",
        )?;
        let rows = st.query_map([person_id], |r| Ok(serde_json::json!({"id": r.get::<_, i64>(0)?, "photo": r.get::<_, i64>(1)?, "name": r.get::<_, String>(2)?, "taken": r.get::<_, Option<f64>>(3)?})))?;
        Ok(serde_json::json!({"current": current, "faces": rows.collect::<std::result::Result<Vec<_>, _>>()?}))
    }

    /// Alege fața folosită ca fotografie de profil (trebuie să fie a persoanei); `None` = înapoi la alegerea automată.
    pub fn set_avatar(&self, person_id: i64, face: Option<i64>) -> Result<()> {
        let con = self.con()?;
        if let Some(f) = face {
            let ok: Option<i64> = con.query_row("SELECT 1 FROM faces WHERE id=?1 AND person_id=?2", [f, person_id], |r| r.get(0)).ok();
            if ok.is_none() {
                return Err(invalid("Fața nu aparține acestei persoane."));
            }
        }
        let n = con.execute("UPDATE lib.people SET avatar_face=?1 WHERE id=?2", params![face, person_id])?;
        if n == 0 {
            return Err(invalid("Persoană inexistentă."));
        }
        Ok(())
    }

    /// Fețele unei poze (poziții în fracții din imagine) cu numele persoanei, pentru chenarele din vizualizare.
    pub fn faces_of(&self, photo_id: i64) -> Result<Vec<FaceBox>> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT f.x, f.y, f.w, f.h, f.person_id, COALESCE(pe.name, ''), f.id FROM faces f LEFT JOIN lib.people pe ON pe.id=f.person_id WHERE f.photo_id=?1 ORDER BY f.id")?;
        let rows = st.query_map([photo_id], |r| Ok(FaceBox { x: r.get(0)?, y: r.get(1)?, w: r.get(2)?, h: r.get(3)?, person_id: r.get(4)?, name: r.get(5)?, id: r.get(6)? }))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Locurile în care apare o persoană (după localitatea pozelor ei): țări -> localități cu numărul de poze și intervalul de timp.
    /// O poză cu mai multe fețe ale aceleiași persoane se numără o dată; pozele fără localitate (fără GPS) se raportează separat în `no_place`.
    pub fn person_places(&self, person_id: i64) -> Result<serde_json::Value> {
        let con = self.con()?;
        let (total, no_place): (i64, i64) = con.query_row(
            "SELECT COUNT(DISTINCT p.id), COUNT(DISTINCT CASE WHEN p.place IS NULL THEN p.id END) FROM faces f JOIN photos p ON p.id=f.photo_id WHERE f.person_id=?1",
            [person_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut st = con.prepare(
            "SELECT p.place, COUNT(DISTINCT p.id), MIN(CASE WHEN p.taken >= 631152000 THEN p.taken END), MAX(CASE WHEN p.taken >= 631152000 THEN p.taken END) \
             FROM faces f JOIN photos p ON p.id=f.photo_id WHERE f.person_id=?1 AND p.place IS NOT NULL GROUP BY p.place",
        )?;
        type Row = (String, i64, Option<f64>, Option<f64>);
        let rows: Vec<Row> = st.query_map([person_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<std::result::Result<_, _>>()?;
        let year = |t: Option<f64>| t.and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0)).map(|d| d.with_timezone(&Local).format("%Y-%m").to_string());
        type City = (String, String, i64, Option<f64>, Option<f64>);
        let mut by_cc: std::collections::BTreeMap<String, Vec<City>> = Default::default();
        for (key, n, lo, hi) in rows {
            if let Some((cc, city)) = key.split_once('|') {
                by_cc.entry(cc.to_string()).or_default().push((city.to_string(), key.clone(), n, lo, hi));
            }
        }
        let mut countries: Vec<serde_json::Value> = by_cc
            .into_iter()
            .map(|(cc, mut cities)| {
                cities.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
                let n: i64 = cities.iter().map(|c| c.2).sum();
                let lo = cities.iter().filter_map(|c| c.3).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))));
                let hi = cities.iter().filter_map(|c| c.4).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))));
                serde_json::json!({"cc": cc, "country": self.geo.country_name(&cc), "n": n, "first": year(lo), "last": year(hi),
                    "cities": cities.into_iter().map(|(city, key, n, lo, hi)| serde_json::json!({"city": city, "key": key, "n": n, "first": year(lo), "last": year(hi)})).collect::<Vec<_>>()})
            })
            .collect();
        countries.sort_by(|a, b| b["n"].as_i64().cmp(&a["n"].as_i64()).then_with(|| a["country"].as_str().cmp(&b["country"].as_str())));
        Ok(serde_json::json!({"total": total, "no_place": no_place, "countries": countries}))
    }

    /// (fețe, poze analizate, poze în așteptare)
    pub fn face_stats(&self) -> Result<(i64, i64, i64)> {
        let con = self.con()?;
        let q = |sql: &str| -> Result<i64> { Ok(con.query_row(sql, [], |r| r.get(0))?) };
        Ok((
            q("SELECT COUNT(*) FROM faces")?,
            q("SELECT COUNT(*) FROM face_scan")?,
            q("SELECT COUNT(*) FROM photos p WHERE p.kind='image' AND NOT EXISTS (SELECT 1 FROM face_scan s WHERE s.photo_id=p.id)")?,
        ))
    }

    pub fn rename_person(&self, id: i64, name: &str) -> Result<()> {
        let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
        let n = self.con()?.execute("UPDATE lib.people SET name=?1 WHERE id=?2", params![name, id])?;
        if n == 0 {
            return Err(invalid("Persoană inexistentă."));
        }
        Ok(())
    }

    /// Unește `from` în `into`: fețele, suma vectorilor și, dacă `into` n-are nume, numele lui `from`.
    pub fn merge_people(&self, from: i64, into: i64) -> Result<()> {
        if from == into {
            return Err(invalid("Alege două persoane diferite."));
        }
        let mut con = self.con()?;
        let tx = con.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let get = |id: i64| -> Result<(String, Vec<f32>)> {
            tx.query_row("SELECT name, sum FROM lib.people WHERE id=?1", [id], |r| Ok((r.get::<_, String>(0)?, blob_to_f32(&r.get::<_, Vec<u8>>(1)?))))
                .map_err(|_| invalid("Persoană inexistentă."))
        };
        let ((fname, fsum), (iname, mut isum)) = (get(from)?, get(into)?);
        self.merge_genealogy(&tx, from, into)?;
        tx.execute("UPDATE lib.people SET avatar_face=(SELECT avatar_face FROM lib.people WHERE id=?1) WHERE id=?2 AND avatar_face IS NULL", [from, into])?;
        isum.iter_mut().zip(&fsum).for_each(|(a, b)| *a += b);
        let name = if iname.is_empty() { fname } else { iname };
        tx.execute("UPDATE faces SET person_id=?1 WHERE person_id=?2", [into, from])?;
        tx.execute("UPDATE lib.people SET name=?1, sum=?2 WHERE id=?3", params![name, f32_to_blob(&isum), into])?;
        tx.execute("DELETE FROM lib.people WHERE id=?1", [from])?;
        tx.commit()?;
        Ok(())
    }

    /// Scoate persoanele fără nume rămase fără nicio față (după ștergeri sau reanalizări).
    pub fn prune_people(&self) -> Result<()> {
        self.con()?.execute(&format!("DELETE FROM lib.people WHERE {EMPTY_PERSON} AND id NOT IN (SELECT person_id FROM faces WHERE person_id IS NOT NULL)"), [])?;
        Ok(())
    }

    /// Șterge datele faciale (biometrice): fețe, vectori, decupaje. Persoanele cu nume, cu date în fișă sau în relații rămân (fișa și
    /// arborele nu sunt date faciale), dar fără vectori; restul dispar.
    pub fn clear_faces(&self) -> Result<()> {
        let con = self.con()?;
        con.execute_batch("DELETE FROM faces; DELETE FROM face_scan;")?;
        con.execute("UPDATE lib.people SET sum=?1, avatar_face=NULL", [f32_to_blob(&[0.0; 128])])?;
        con.execute(&format!("DELETE FROM lib.people WHERE {EMPTY_PERSON}"), [])?;
        let _ = std::fs::remove_dir_all(self.cfg.data_dir.join("faces"));
        Ok(())
    }

    /// Ștergerea pozelor șterge și fețele lor (apelat din `remove_inner`).
    pub(super) fn remove_faces_of(&self, con: &rusqlite::Connection, ids: &[i64]) -> Result<()> {
        let q = super::qmarks(ids.len());
        let fids: Vec<i64> = {
            let mut st = con.prepare(&format!("SELECT id FROM faces WHERE photo_id IN ({q})"))?;
            let rows = st.query_map(rusqlite::params_from_iter(ids.iter()), |r| r.get(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        con.execute(&format!("DELETE FROM faces WHERE photo_id IN ({q})"), rusqlite::params_from_iter(ids.iter()))?;
        con.execute(&format!("DELETE FROM face_scan WHERE photo_id IN ({q})"), rusqlite::params_from_iter(ids.iter()))?;
        for f in fids {
            let _ = std::fs::remove_file(self.face_file(f));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::faces::unit;
    use std::sync::Arc;

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        let s = Store::open(Arc::new(cfg)).unwrap();
        (tmp, s)
    }

    fn face(v: Vec<f32>) -> NewFace {
        NewFace { x: 0.1, y: 0.1, w: 0.2, h: 0.2, score: 0.9, vec: unit(v) }
    }

    fn vecs() -> (Vec<f32>, Vec<f32>) {
        let (mut a, mut b) = (vec![0.0; 128], vec![0.0; 128]);
        a[0] = 1.0;
        b[1] = 1.0;
        (a, b)
    }

    #[test]
    fn person_hits_match_names_and_faces_version_resets_unnamed_people() {
        let (_t, s) = store();
        let (a, b) = vecs();
        let mut idx = s.load_people().unwrap();
        s.add_faces(1, &[face(a.clone())], &mut idx).unwrap();
        s.add_faces(2, &[face(b.clone())], &mut idx).unwrap();
        let f = crate::store::Filters::default();
        assert!(s.person_hits("ana", &f, 10).unwrap().0.is_empty(), "fără nume nu se potrivește nimic");
        s.rename_person(idx.ids[0], "Ana Maria").unwrap();
        s.rename_person(idx.ids[1], "Ana Popescu").unwrap();
        // un cuvânt comun: ambele persoane; cu numele întreg: doar cea mai bună potrivire
        assert_eq!(s.person_hits("Ană", &f, 10).unwrap().0.len(), 0, "poze inexistente în `photos`: doar fețele nu ajung");
        let (_, only) = s.person_hits("popescu ana", &f, 10).unwrap();
        assert!(only);
        let (_, only) = s.person_hits("ana pe plajă", &f, 10).unwrap();
        assert!(!only, "text în plus: căutarea vectorială rămâne");

        // schimbarea versiunii detecției: fețele pleacă, persoana fără nume pleacă, cea cu nume rămâne
        let lone = idx.ids.len();
        s.add_faces(3, &[face(vec![1.0; 128])], &mut idx).unwrap();
        assert_eq!(idx.ids.len(), lone + 1);
        s.con().unwrap().execute("UPDATE meta SET v='vechi' WHERE k='faces_version'", []).unwrap();
        s.refresh_faces().unwrap();
        assert_eq!(s.face_stats().unwrap().0, 0);
        assert_eq!(s.load_people().unwrap().ids.len(), 2, "rămân cele două cu nume");
    }

    #[test]
    fn faces_group_by_person_and_survive_rename_merge_and_clear() {
        let (_t, s) = store();
        let (a, b) = vecs();
        let mut idx = s.load_people().unwrap();
        for (photo, v) in [(1, &a), (2, &a), (3, &a), (4, &b)] {
            s.add_faces(photo, &[face(v.clone())], &mut idx).unwrap();
        }
        assert_eq!(idx.ids.len(), 2, "două persoane: a (3 fețe) și b (1)");
        let (faces, scanned, _) = s.face_stats().unwrap();
        assert_eq!((faces, scanned), (4, 4));
        let people = s.people().unwrap();
        assert_eq!(people.len(), 1, "persoana cu o singură față și fără nume nu se arată");
        assert_eq!(people[0].count, 3);

        // numele face vizibilă și persoana cu o singură față; un index nou (reîncărcat) o regăsește
        let lone = idx.ids[1];
        s.rename_person(lone, "  Ana   Maria ").unwrap();
        assert_eq!(s.people().unwrap().len(), 2);
        let mut again = s.load_people().unwrap();
        s.add_faces(5, &[face(b.clone())], &mut again).unwrap();
        assert_eq!(again.ids.len(), 2, "fața nouă merge la persoana existentă, nu face una nouă");
        assert_eq!(s.people().unwrap().iter().find(|p| p.id == lone).unwrap().name, "Ana Maria");

        s.merge_people(lone, idx.ids[0]).unwrap();
        let p = s.people().unwrap();
        assert_eq!((p.len(), p[0].count, p[0].name.as_str()), (1, 5, "Ana Maria"), "unirea păstrează numele");
        assert!(s.merge_people(1, 1).is_err() && s.rename_person(9999, "x").is_err());

        s.remove(&[1]).unwrap();
        assert_eq!(s.face_stats().unwrap().0, 4, "ștergerea pozei șterge și fața ei");
        s.clear_faces().unwrap();
        // datele faciale dispar; persoana cu nume rămâne (fișa nu e dată facială), fără decupaj și fără poze
        let left = s.people().unwrap();
        assert_eq!((s.face_stats().unwrap().0, left.len(), left[0].name.as_str(), left[0].count, left[0].face), (0, 1, "Ana Maria", 0, None));
    }

    fn mk(s: &Store, n: &str) -> i64 {
        use crate::store::genealogy::Profile;
        s.create_person(&Profile { name: Some(n.into()), ..Default::default() }).unwrap().0
    }

    #[test]
    fn people_in_relations_survive_prune_reset_and_clear_but_empty_ones_do_not() {
        let (_t, s) = store();
        let (a, b) = vecs();
        let mut idx = s.load_people().unwrap();
        s.add_faces(1, &[face(a)], &mut idx).unwrap();
        s.add_faces(2, &[face(b)], &mut idx).unwrap();
        let (lonely, linked) = (idx.ids[0], idx.ids[1]);
        let parent = mk(&s, "Părinte");
        s.add_parent(parent, linked, "bio").unwrap(); // `linked` n-are nume, dar e în arbore

        s.remove(&[1, 2]).unwrap(); // pozele pleacă, persoanele rămân fără fețe
        s.prune_people().unwrap();
        let ids = |s: &Store| s.graph().unwrap().people.iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(ids(&s), vec![linked, parent], "fără nume, fără fețe, fără relații = dispare; în relații = rămâne");
        assert!(s.con().unwrap().query_row("SELECT 1 FROM lib.people WHERE id=?1", [lonely], |_| Ok(())).is_err());

        s.con().unwrap().execute("UPDATE meta SET v='vechi' WHERE k='faces_version'", []).unwrap();
        s.refresh_faces().unwrap();
        s.clear_faces().unwrap();
        assert_eq!(ids(&s), vec![linked, parent]);
        assert_eq!(s.graph().unwrap().parents.len(), 1);
    }

    #[test]
    fn merge_moves_and_dedupes_relations_and_refuses_ancestors() {
        let (_t, s) = store();
        let (parent, partner, copil, nepot, y, dup) = (mk(&s, "Părinte"), mk(&s, "Partener"), mk(&s, "Copil"), mk(&s, "Nepot"), mk(&s, "Y"), mk(&s, "Duplicat"));
        for x in [y, dup] {
            s.add_parent(parent, x, "bio").unwrap();
            s.set_partner(x, partner, "married", "", "").unwrap();
        }
        s.add_parent(y, copil, "bio").unwrap();
        s.add_parent(dup, nepot, "bio").unwrap();
        s.update_person(dup, &crate::store::genealogy::Profile { birth: Some("1950".into()), notes: Some("din dublură".into()), ..Default::default() }).unwrap();

        assert!(s.merge_people(parent, y).is_err(), "strămoșul nu se unește cu descendentul");
        s.merge_people(dup, y).unwrap();
        let g = s.graph().unwrap();
        let mut par: Vec<(i64, i64)> = g.parents.iter().map(|e| (e.parent, e.child)).collect();
        par.sort();
        let mut want = vec![(parent, y), (y, copil), (y, nepot)];
        want.sort();
        assert_eq!(par, want, "părintele comun nu se dublează, copiii dublurii trec la Y");
        assert_eq!(g.partners.len(), 1);
        let me = g.people.iter().find(|p| p.id == y).unwrap();
        assert_eq!((me.birth.as_str(), me.notes.as_str()), ("1950", "din dublură"), "câmpurile goale se completează din dublură");
        assert!(g.people.iter().all(|p| p.id != dup));
    }

    #[test]
    fn assigning_a_face_moves_it_and_keeps_the_sums() {
        let (_t, s) = store();
        let (a, b) = vecs();
        let mut idx = s.load_people().unwrap();
        let f1 = s.add_faces(1, &[face(a.clone())], &mut idx).unwrap()[0];
        let f2 = s.add_faces(2, &[face(a.clone())], &mut idx).unwrap()[0];
        let person = idx.ids[0];
        let owner = |f: i64| s.con().unwrap().query_row("SELECT person_id FROM faces WHERE id=?1", [f], |r| r.get::<_, Option<i64>>(0)).unwrap();
        assert_eq!((owner(f1), owner(f2)), (Some(person), Some(person)));

        // separare într-o persoană nouă: ambele sume rămân coerente
        let fresh = s.assign_face(f2, None).unwrap();
        assert_ne!(fresh, person);
        assert_eq!((owner(f1), owner(f2)), (Some(person), Some(fresh)));
        let sums = s.load_people().unwrap();
        let sum_of = |id: i64| sums.sums[sums.ids.iter().position(|x| *x == id).unwrap()].clone();
        assert!(sum_of(person).iter().zip(&unit(a.clone())).all(|(x, y)| (x - y).abs() < 1e-5), "rămâne cu o singură față");

        // către o persoană creată manual (suma ei era zero): de acum fețele asemănătoare i se alipesc
        let manual = mk(&s, "Manual");
        s.assign_face(f2, Some(manual)).unwrap();
        assert_eq!(owner(f2), Some(manual));
        assert!(s.con().unwrap().query_row("SELECT 1 FROM lib.people WHERE id=?1", [fresh], |_| Ok(())).is_err(), "persoana rămasă goală dispare");
        let mut again = s.load_people().unwrap();
        s.add_faces(3, &[face(a)], &mut again).unwrap();
        assert_eq!(s.people().unwrap().iter().find(|p| p.id == manual).unwrap().count, 2);
        assert!(s.assign_face(9999, None).is_err() && s.assign_face(f1, Some(9999)).is_err());
        let _ = b;
    }

    #[test]
    fn avatar_is_chosen_among_own_faces_and_falls_back_when_it_moves_or_resets() {
        let (_t, s) = store();
        let (a, _b) = vecs();
        let mut idx = s.load_people().unwrap();
        // trei fețe ale aceleiași persoane; a doua e cea mai mare și sigură (alegerea automată)
        let mut big = face(a.clone());
        (big.w, big.h, big.score) = (0.5, 0.5, 0.99);
        let f1 = s.add_faces(1, &[face(a.clone())], &mut idx).unwrap()[0];
        let f2 = s.add_faces(2, &[big], &mut idx).unwrap()[0];
        let f3 = s.add_faces(3, &[face(a.clone())], &mut idx).unwrap()[0];
        let person = idx.ids[0];
        let cur = |s: &Store| s.person_faces(person).unwrap()["current"].as_i64();
        assert_eq!(cur(&s), Some(f2), "automat: cea mai mare");
        assert_eq!(s.people().unwrap()[0].face, Some(f2));

        s.set_avatar(person, Some(f3)).unwrap();
        assert_eq!((cur(&s), s.people().unwrap()[0].face, s.graph().unwrap().people[0].face), (Some(f3), Some(f3), Some(f3)));
        let listed: Vec<i64> = s.person_faces(person).unwrap()["faces"].as_array().unwrap().iter().map(|x| x["id"].as_i64().unwrap()).collect();
        assert_eq!(listed[0], f2, "lista: cele mai bune întâi");
        assert!(listed.contains(&f1) && listed.contains(&f3));

        // o față străină sau inexistentă nu se poate alege
        let other = mk(&s, "Altcineva");
        assert!(s.set_avatar(other, Some(f1)).is_err() && s.set_avatar(person, Some(99999)).is_err() && s.set_avatar(99999, None).is_err());
        assert_eq!(cur(&s), Some(f3), "o alegere respinsă nu schimbă nimic");

        // fața aleasă trece la altă persoană -> revine alegerea automată
        s.assign_face(f3, Some(other)).unwrap();
        assert_eq!(cur(&s), Some(f2));
        // alegere + revenire la automat
        s.set_avatar(person, Some(f1)).unwrap();
        assert_eq!(cur(&s), Some(f1));
        s.set_avatar(person, None).unwrap();
        assert_eq!(cur(&s), Some(f2));
        // persoană fără fețe: fără avatar
        assert_eq!(s.person_faces(mk(&s, "Fără poze")).unwrap()["current"], serde_json::Value::Null);
        // clear_faces: alegerea (care arăta spre fețe șterse) se resetează
        s.set_avatar(person, Some(f1)).unwrap();
        s.clear_faces().unwrap();
        assert!(s.set_avatar(person, Some(f1)).is_err());
    }

    #[test]
    fn merging_keeps_the_choice_of_the_target_or_inherits_the_sources() {
        let (_t, s) = store();
        let (a, b) = vecs();
        let mut idx = s.load_people().unwrap();
        let fa = s.add_faces(1, &[face(a)], &mut idx).unwrap()[0];
        let fb = s.add_faces(2, &[face(b)], &mut idx).unwrap()[0];
        let (pa, pb) = (idx.ids[0], idx.ids[1]);
        s.rename_person(pa, "A").unwrap();
        s.rename_person(pb, "B").unwrap();
        s.set_avatar(pb, Some(fb)).unwrap();
        s.merge_people(pb, pa).unwrap(); // A nu avea alegere: o moștenește pe a lui B
        assert_eq!(s.person_faces(pa).unwrap()["current"].as_i64(), Some(fb));
        assert_ne!(Some(fa), s.person_faces(pa).unwrap()["current"].as_i64());
    }
}
