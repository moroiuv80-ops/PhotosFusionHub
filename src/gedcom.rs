//! Export și import GEDCOM 5.5.1 (UTF-8) pentru arborele genealogic.
//!
//! Se mapează doar ce are aplicația: nume (prenume, nume, nume la naștere), sex, naștere/deces (dată + loc), notițe, părinți
//! (naștere/adopție) și parteneri (căsătorie/partener, cu început și sfârșit). Importul creează întotdeauna persoane NOI.
//!
//! shortcut: din date se păstrează doar formele exacte sau parțiale (ABT/BEF/AFT/BET își pierd calificativul, intervalul ia prima dată);
//! numele fără `/Nume/` se împarte la ultimul spațiu; notele-referință (`NOTE @N1@`) și alte etichete se ignoră. Se poate rafina când apar fișiere reale.

use crate::store::genealogy::{Graph, Person, Profile};
use crate::store::{Result, Store, StoreError};
use std::collections::{BTreeMap, HashMap};

pub const MAX_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_PEOPLE: usize = 20_000;
const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

fn invalid(m: impl Into<String>) -> StoreError {
    StoreError::Invalid(m.into())
}

// ------------------------------------------------------------------------------------------------ date
/// `1950-03-12` → `12 MAR 1950`, `1950-03` → `MAR 1950`, `1950` → `1950`.
fn date_out(d: &str) -> String {
    let p: Vec<&str> = d.split('-').collect();
    let month = |m: &str| m.parse::<usize>().ok().and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or("");
    match p.as_slice() {
        [y] => y.to_string(),
        [y, m] => format!("{} {y}", month(m)),
        [y, m, day] => format!("{} {} {y}", day.trim_start_matches('0'), month(m)),
        _ => String::new(),
    }
}

/// Inversul lui `date_out`, tolerant: ignoră calificativele (ABT, BEF…) și ia prima dată dintr-un interval; o dată neutilizabilă dă șirul gol.
fn date_in(s: &str) -> String {
    crate::store::genealogy::check_date(&date_raw(s)).unwrap_or_default()
}

fn date_raw(s: &str) -> String {
    let mut day = None;
    let mut month = None;
    for tok in s.split_whitespace() {
        let up = tok.to_ascii_uppercase();
        if up == "AND" {
            break; // „BET 1900 AND 1910”: prima dată
        }
        if let Some(m) = MONTHS.iter().position(|m| *m == up.trim_end_matches('.')) {
            month = Some(m + 1);
        } else if let Ok(n) = tok.parse::<u32>() {
            if tok.len() >= 3 {
                let y = format!("{n:04}");
                return match (month, day) {
                    (Some(m), Some(d)) => crate::store::genealogy::check_date(&format!("{y}-{m:02}-{d:02}")).unwrap_or_else(|_| format!("{y}-{m:02}")),
                    (Some(m), None) => format!("{y}-{m:02}"),
                    _ => y,
                };
            }
            day = Some(n);
        }
    }
    String::new()
}

// ------------------------------------------------------------------------------------------------ export
fn push_note(out: &mut String, note: &str) {
    for (i, line) in note.lines().enumerate() {
        out.push_str(&format!("{} {}\n", if i == 0 { "1 NOTE" } else { "2 CONT" }, line));
    }
}

/// Familiile GEDCOM: câte una pentru fiecare pereche de parteneri și pentru fiecare set de părinți ai unui copil.
struct Fam {
    parents: Vec<i64>,
    children: Vec<(i64, bool)>, // (copil, adoptiv?)
    partnership: Option<(String, String, String)>,
}

pub fn export(g: &Graph) -> String {
    let named: HashMap<i64, &Person> = g.people.iter().filter(|p| !p.name.is_empty() || g.parents.iter().any(|e| e.parent == p.id || e.child == p.id) || g.partners.iter().any(|x| x.a == p.id || x.b == p.id)).map(|p| (p.id, p)).collect();
    let mut fams: BTreeMap<(Vec<i64>, bool), Fam> = BTreeMap::new();
    for x in g.partners.iter().filter(|x| named.contains_key(&x.a) && named.contains_key(&x.b)) {
        fams.insert((vec![x.a, x.b], false), Fam { parents: vec![x.a, x.b], children: vec![], partnership: Some((x.kind.clone(), x.start.clone(), x.end.clone())) });
    }
    let mut kids: BTreeMap<i64, Vec<(i64, bool)>> = BTreeMap::new();
    for e in g.parents.iter().filter(|e| named.contains_key(&e.parent) && named.contains_key(&e.child)) {
        kids.entry(e.child).or_default().push((e.parent, e.kind == "adoptive"));
    }
    for (child, parents) in kids {
        for adoptive in [false, true] {
            let mut ps: Vec<i64> = parents.iter().filter(|(_, a)| *a == adoptive).map(|(p, _)| *p).collect();
            if ps.is_empty() {
                continue;
            }
            ps.sort();
            fams.entry((ps.clone(), adoptive)).or_insert(Fam { parents: ps, children: vec![], partnership: None }).children.push((child, adoptive));
        }
    }
    // un copil cu doi părinți parteneri intră în familia partenerilor (aceeași cheie, cu `adoptive == false`)
    let (mut out, ix): (String, HashMap<&(Vec<i64>, bool), usize>) = (String::new(), fams.keys().enumerate().map(|(i, k)| (k, i + 1)).collect());
    out.push_str("0 HEAD\n1 SOUR PhotosFusionHub\n1 GEDC\n2 VERS 5.5.1\n2 FORM LINEAGE-LINKED\n1 CHAR UTF-8\n");
    let mut ids: Vec<&&Person> = named.values().collect();
    ids.sort_by_key(|p| p.id);
    for p in ids {
        out.push_str(&format!("0 @I{}@ INDI\n", p.id));
        if p.first_name.is_empty() && p.last_name.is_empty() {
            let (given, sur) = p.name.rsplit_once(' ').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((p.name.clone(), String::new()));
            out.push_str(&format!("1 NAME {given} /{sur}/\n"));
        } else {
            out.push_str(&format!("1 NAME {} /{}/\n2 GIVN {}\n2 SURN {}\n", p.first_name, p.last_name, p.first_name, p.last_name));
        }
        if !p.birth_name.is_empty() {
            out.push_str(&format!("1 NAME {} /{}/\n2 TYPE birth\n", p.first_name, p.birth_name));
        }
        match p.sex.as_str() {
            "m" => out.push_str("1 SEX M\n"),
            "f" => out.push_str("1 SEX F\n"),
            _ => {}
        }
        if !p.birth.is_empty() || !p.birth_place.is_empty() {
            out.push_str("1 BIRT\n");
            if !p.birth.is_empty() {
                out.push_str(&format!("2 DATE {}\n", date_out(&p.birth)));
            }
            if !p.birth_place.is_empty() {
                out.push_str(&format!("2 PLAC {}\n", p.birth_place));
            }
        }
        if !p.death.is_empty() {
            out.push_str(&format!("1 DEAT\n2 DATE {}\n", date_out(&p.death)));
        }
        push_note(&mut out, &p.notes);
        for (k, f) in &fams {
            let i = ix[k];
            if f.parents.contains(&p.id) {
                out.push_str(&format!("1 FAMS @F{i}@\n"));
            }
            if let Some((_, adopted)) = f.children.iter().find(|(c, _)| *c == p.id) {
                out.push_str(&format!("1 FAMC @F{i}@\n{}", if *adopted { "2 PEDI adopted\n" } else { "" }));
            }
        }
    }
    for (k, f) in &fams {
        out.push_str(&format!("0 @F{}@ FAM\n", ix[k]));
        let sex = |id: i64| named[&id].sex.as_str();
        // HUSB/WIFE după sex; la sex necunoscut sau identic, primul = HUSB
        let (h, w): (Option<i64>, Option<i64>) = match f.parents.as_slice() {
            [a] => if sex(*a) == "f" { (None, Some(*a)) } else { (Some(*a), None) },
            [a, b] => if sex(*a) == "f" && sex(*b) != "f" { (Some(*b), Some(*a)) } else { (Some(*a), Some(*b)) },
            more => (more.first().copied(), more.get(1).copied()),
        };
        if let Some(h) = h {
            out.push_str(&format!("1 HUSB @I{h}@\n"));
        }
        if let Some(w) = w {
            out.push_str(&format!("1 WIFE @I{w}@\n"));
        }
        for (c, _) in &f.children {
            out.push_str(&format!("1 CHIL @I{c}@\n"));
        }
        if let Some((kind, start, end)) = &f.partnership {
            if kind == "married" {
                out.push_str("1 MARR\n");
            } else {
                out.push_str("1 EVEN\n2 TYPE partner\n");
            }
            if !start.is_empty() {
                out.push_str(&format!("2 DATE {}\n", date_out(start)));
            }
            if !end.is_empty() {
                out.push_str(&format!("1 DIV\n2 DATE {}\n", date_out(end)));
            }
        }
    }
    out.push_str("0 TRLR\n");
    out
}

// ------------------------------------------------------------------------------------------------ import
#[derive(Default)]
struct Rec {
    xref: String,
    tag: String,
    /// (nivel, etichetă, valoare), în ordine, fără linia de nivel 0
    lines: Vec<(u32, String, String)>,
}

fn records(text: &str) -> Vec<Rec> {
    let mut out: Vec<Rec> = vec![];
    for raw in text.lines() {
        let line = raw.trim_start_matches('\u{feff}').trim_end();
        let mut it = line.splitn(2, ' ');
        let (Some(level), Some(rest)) = (it.next().and_then(|l| l.trim().parse::<u32>().ok()), it.next()) else { continue };
        if level == 0 {
            let mut p = rest.splitn(2, ' ');
            let (a, b) = (p.next().unwrap_or(""), p.next().unwrap_or(""));
            if a.starts_with('@') {
                out.push(Rec { xref: a.trim_matches('@').to_string(), tag: b.to_string(), lines: vec![] });
            } else {
                out.push(Rec { xref: String::new(), tag: a.to_string(), lines: vec![] });
            }
        } else if let Some(r) = out.last_mut() {
            let mut p = rest.splitn(2, ' ');
            r.lines.push((level, p.next().unwrap_or("").to_ascii_uppercase(), p.next().unwrap_or("").to_string()));
        }
    }
    out
}

/// Valoarea etichetei `path` (ex. `["BIRT", "DATE"]`) dintr-o înregistrare.
fn sub<'a>(r: &'a Rec, path: &[&str]) -> Option<&'a str> {
    let mut depth = 1u32;
    let mut i = 0;
    let mut cur = 0;
    while i < r.lines.len() {
        let (lvl, tag, val) = &r.lines[i];
        if *lvl == depth && *tag == path[cur] {
            if cur + 1 == path.len() {
                return Some(val.as_str());
            }
            cur += 1;
            depth += 1;
        } else if *lvl < depth {
            return None; // ieșit din ramura căutată
        }
        i += 1;
    }
    None
}

fn note_of(r: &Rec) -> String {
    let mut note = String::new();
    let mut inside = false;
    for (lvl, tag, val) in &r.lines {
        match (*lvl, tag.as_str()) {
            (1, "NOTE") if !val.starts_with('@') => {
                inside = true;
                note = val.clone();
            }
            (1, _) => inside = false,
            (2, "CONT") if inside => note.push_str(&format!("\n{val}")),
            (2, "CONC") if inside => note.push_str(val),
            _ => {}
        }
    }
    note
}

fn names_of(r: &Rec) -> (String, String, String) {
    let (mut first, mut last, mut birth) = (String::new(), String::new(), String::new());
    let mut seen_primary = false;
    let mut i = 0;
    while i < r.lines.len() {
        let (lvl, tag, val) = &r.lines[i];
        if *lvl == 1 && tag == "NAME" {
            let end = r.lines[i + 1..].iter().position(|l| l.0 <= 1).map_or(r.lines.len(), |p| i + 1 + p);
            let block = &r.lines[i + 1..end];
            let get = |t: &str| block.iter().find(|l| l.0 == 2 && l.1 == t).map(|l| l.2.clone());
            let (mut given, mut sur) = match (val.find('/'), val.rfind('/')) {
                (Some(a), Some(b)) if b > a => (val[..a].trim().to_string(), val[a + 1..b].trim().to_string()),
                _ => val.trim().rsplit_once(' ').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((val.trim().to_string(), String::new())),
            };
            given = get("GIVN").unwrap_or(given);
            sur = get("SURN").unwrap_or(sur);
            let kind = get("TYPE").unwrap_or_default().to_ascii_lowercase();
            if matches!(kind.as_str(), "birth" | "maiden") {
                birth = sur;
            } else if !seen_primary {
                (first, last, seen_primary) = (given, sur, true);
            }
        }
        i += 1;
    }
    (first, last, birth)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub people: usize,
    pub relations: usize,
    /// relații sau date care nu s-au putut prelua, cu motivul
    pub skipped: Vec<String>,
}

pub fn import(store: &Store, data: &[u8]) -> Result<Report> {
    if data.len() > MAX_BYTES {
        return Err(invalid("Fișierul GEDCOM depășește 5 MB."));
    }
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    let text = std::str::from_utf8(data).map_err(|_| invalid("Fișierul nu e UTF-8 (probabil ANSEL sau ANSI). Salvează-l ca UTF-8 din programul de genealogie."))?;
    let recs = records(text);
    if !recs.iter().any(|r| r.tag == "HEAD") && !recs.iter().any(|r| r.tag == "INDI") {
        return Err(invalid("Nu pare un fișier GEDCOM."));
    }
    if recs.iter().filter(|r| r.tag == "INDI").count() > MAX_PEOPLE {
        return Err(invalid("Prea multe persoane (cel mult 20.000 per import)."));
    }
    let mut report = Report::default();
    let mut ids: HashMap<String, i64> = HashMap::new();
    // PEDI per (copil, familie): adoptiv/crescut
    let mut adopted: HashMap<(String, String), bool> = HashMap::new();
    for r in recs.iter().filter(|r| r.tag == "INDI") {
        let (first, last, birth_name) = names_of(r);
        let mut p = Profile {
            first_name: Some(first),
            last_name: Some(last),
            birth_name: Some(birth_name),
            sex: Some(match sub(r, &["SEX"]).map(|s| s.trim().to_ascii_uppercase()).as_deref() {
                Some("M") => "m".into(),
                Some("F") => "f".into(),
                _ => String::new(),
            }),
            birth: Some(date_in(sub(r, &["BIRT", "DATE"]).unwrap_or(""))),
            death: Some(date_in(sub(r, &["DEAT", "DATE"]).unwrap_or(""))),
            birth_place: Some(sub(r, &["BIRT", "PLAC"]).unwrap_or("").to_string()),
            notes: Some(note_of(r)),
            ..Default::default()
        };
        if p.first_name.as_deref() == Some("") && p.last_name.as_deref() == Some("") {
            p.name = Some(format!("Persoană {}", r.xref));
        }
        let id = match store.create_person(&p) {
            Ok((id, _)) => id,
            Err(e) => {
                // importul e totul-sau-nimic pentru erorile fatale: persoanele deja create nu rămân pe jumătate (relațiile vin abia după)
                for made in ids.values() {
                    let _ = store.delete_person(*made);
                }
                return Err(e);
            }
        };
        ids.insert(r.xref.clone(), id);
        report.people += 1;
        let mut famc = None;
        for (lvl, tag, val) in &r.lines {
            match (*lvl, tag.as_str()) {
                (1, "FAMC") => famc = Some(val.trim_matches('@').to_string()),
                (2, "PEDI") => {
                    if let Some(f) = &famc {
                        adopted.insert((r.xref.clone(), f.clone()), matches!(val.trim().to_ascii_lowercase().as_str(), "adopted" | "foster"));
                    }
                }
                (1, _) => famc = None,
                _ => {}
            }
        }
    }
    for r in recs.iter().filter(|r| r.tag == "FAM") {
        let pick = |tag: &str| r.lines.iter().find(|l| l.0 == 1 && l.1 == tag).and_then(|l| ids.get(l.2.trim_matches('@')).copied());
        let (husb, wife) = (pick("HUSB"), pick("WIFE"));
        if let (Some(h), Some(w)) = (husb, wife) {
            let married = r.lines.iter().any(|l| l.0 == 1 && l.1 == "MARR");
            let start = date_in(sub(r, &["MARR", "DATE"]).or_else(|| sub(r, &["EVEN", "DATE"])).unwrap_or(""));
            let end = date_in(sub(r, &["DIV", "DATE"]).unwrap_or(""));
            match store.set_partner(h, w, if married { "married" } else { "partner" }, &start, &end) {
                Ok(()) => report.relations += 1,
                Err(e) => report.skipped.push(format!("Familia {}: {e}", r.xref)),
            }
        }
        for (_, _, val) in r.lines.iter().filter(|l| l.0 == 1 && l.1 == "CHIL") {
            let cx = val.trim_matches('@').to_string();
            let Some(&child) = ids.get(&cx) else {
                report.skipped.push(format!("Familia {}: copilul {cx} nu există în fișier.", r.xref));
                continue;
            };
            let kind = if adopted.get(&(cx.clone(), r.xref.clone())).copied().unwrap_or(false) { "adoptive" } else { "bio" };
            for parent in [husb, wife].into_iter().flatten() {
                match store.add_parent(parent, child, kind) {
                    Ok(_) => report.relations += 1,
                    Err(e) => report.skipped.push(format!("Familia {}: {e}", r.xref)),
                }
            }
        }
    }
    Ok(report)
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

    #[test]
    fn dates_round_trip_and_qualifiers_are_dropped() {
        for d in ["1950", "1950-03", "1950-03-12", "1950-03-02"] {
            assert_eq!(date_in(&date_out(d)), d, "{d}");
        }
        assert_eq!(date_in("ABT 1900"), "1900");
        assert_eq!(date_in("BET 1900 AND 1910"), "1900");
        assert_eq!(date_in("5 MAY 1999"), "1999-05-05");
        assert_eq!(date_in("31 FEB 1999"), "1999-02", "zi imposibilă: rămâne luna");
        assert_eq!(date_in("UNKNOWN"), "");
    }

    #[test]
    fn export_then_import_keeps_people_fields_and_relations() {
        let (_a, s) = store();
        let mk = |p: Profile| s.create_person(&p).unwrap().0;
        let bunic = mk(Profile { first_name: Some("Ion".into()), last_name: Some("Popescu".into()), sex: Some("m".into()), birth: Some("1920-03-12".into()), death: Some("1990".into()), birth_place: Some("Iași".into()), ..Default::default() });
        let bunica = mk(Profile { first_name: Some("Ana".into()), last_name: Some("Popescu".into()), birth_name: Some("Ionescu".into()), sex: Some("f".into()), notes: Some("Prima linie\nA doua linie".into()), ..Default::default() });
        let tata = mk(Profile { name: Some("Vasile Popescu".into()), sex: Some("m".into()), birth: Some("1950-06".into()), ..Default::default() });
        let adoptat = mk(Profile { name: Some("Mihai".into()), ..Default::default() });
        s.set_partner(bunic, bunica, "married", "1945-05-01", "").unwrap();
        s.add_parent(bunic, tata, "bio").unwrap();
        s.add_parent(bunica, tata, "bio").unwrap();
        s.add_parent(tata, adoptat, "adoptive").unwrap();

        let text = export(&s.graph().unwrap());
        assert!(text.starts_with("0 HEAD") && text.trim_end().ends_with("0 TRLR"));

        let (_b, t) = store();
        let r = import(&t, text.as_bytes()).unwrap();
        assert_eq!((r.people, r.relations, r.skipped.len()), (4, 4, 0), "{r:?}");
        let g = t.graph().unwrap();
        let by = |n: &str| g.people.iter().find(|p| p.name == n).unwrap_or_else(|| panic!("{n} lipsește"));
        let (ion, ana, vasile, mihai) = (by("Ion Popescu"), by("Ana Popescu"), by("Vasile Popescu"), by("Mihai"));
        assert_eq!((ion.birth.as_str(), ion.death.as_str(), ion.birth_place.as_str(), ion.sex.as_str()), ("1920-03-12", "1990", "Iași", "m"));
        assert_eq!((ana.birth_name.as_str(), ana.notes.as_str()), ("Ionescu", "Prima linie\nA doua linie"));
        assert_eq!((vasile.first_name.as_str(), vasile.last_name.as_str(), vasile.birth.as_str()), ("Vasile", "Popescu", "1950-06"), "numele fără / / se împarte la ultimul spațiu");
        assert_eq!(g.partners.len(), 1);
        assert_eq!((g.partners[0].kind.as_str(), g.partners[0].start.as_str()), ("married", "1945-05-01"));
        let mut edges: Vec<(i64, i64, String)> = g.parents.iter().map(|e| (e.parent, e.child, e.kind.clone())).collect();
        edges.sort();
        let mut want = vec![(ion.id, vasile.id, "bio".to_string()), (ana.id, vasile.id, "bio".into()), (vasile.id, mihai.id, "adoptive".into())];
        want.sort();
        assert_eq!(edges, want);
    }

    #[test]
    fn a_fatal_error_midway_leaves_no_half_imported_people() {
        let (t, s) = store();
        // a doua inserare în `people` eșuează (simulează un disc plin / bază blocată la mijlocul importului)
        rusqlite::Connection::open(t.path().join("library.db"))
            .unwrap()
            .execute_batch("CREATE TRIGGER stop_second BEFORE INSERT ON people WHEN (SELECT COUNT(*) FROM people) >= 1 BEGIN SELECT RAISE(ABORT, 'simulat'); END;")
            .unwrap();
        let ged = "0 HEAD
0 @I1@ INDI
1 NAME Ana /Ionescu/
0 @I2@ INDI
1 NAME Dan /Ionescu/
0 @I3@ INDI
1 NAME Eva /Ionescu/
0 TRLR
";
        assert!(import(&s, ged.as_bytes()).is_err());
        assert!(s.graph().unwrap().people.is_empty(), "prima persoană, deja creată, a fost scoasă la loc");
    }

    #[test]
    fn import_rejects_bad_files_and_reports_unusable_relations() {
        let (_t, s) = store();
        assert!(import(&s, b"nu e gedcom").is_err());
        assert!(import(&s, &[0x30, 0x20, 0x48, 0x45, 0x41, 0x44, 0x0a, 0xe9, 0x0a]).is_err(), "nu e UTF-8");
        let big = vec![b'x'; MAX_BYTES + 1];
        assert!(import(&s, &big).is_err());
        // BOM acceptat; copil lipsă și ciclu raportate, nu fatale
        let ged = "\u{feff}0 HEAD\n1 CHAR UTF-8\n0 @I1@ INDI\n1 NAME Ana /Ionescu/\n0 @I2@ INDI\n1 NAME Dan /Ionescu/\n0 @F1@ FAM\n1 HUSB @I1@\n1 CHIL @I2@\n1 CHIL @I9@\n0 @F2@ FAM\n1 HUSB @I2@\n1 CHIL @I1@\n0 TRLR\n";
        let r = import(&s, ged.as_bytes()).unwrap();
        assert_eq!((r.people, r.relations, r.skipped.len()), (2, 1, 2), "{r:?}");
    }
}
