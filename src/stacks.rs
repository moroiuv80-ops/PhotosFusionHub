//! Sugestii de stive (vezi `Store::create_stack`): perechi după nume (HEIC+JPG, RAW+JPG, `IMG_E1234` = varianta editată a lui `IMG_1234`)
//! și rafale (poze la câteva secunde distanță, în același folder, cu vectori foarte asemănători). Doar PROPUNE: nu grupează nimic singură.
//!
//! Rafala se compară cu PRIMA poză a grupului (ancora), nu cu vecina: altfel A≈B, B≈C, C≈D lipește poze care nu seamănă (lanțul de la duplicate).
//! shortcut: „aceeași secundă” = aceeași dată EXIF (fără subsecunde), deci ordinea din rafală e cea din nume; de rafinat cu `SubSecTimeOriginal`.

use crate::util::{dot};
use crate::store::ops::group_key;
use std::collections::HashMap;

/// Cadre consecutive la cel mult atât (secunde) fac parte din aceeași rafală.
pub const BURST_GAP_S: f64 = 3.0;
/// Pragul implicit de similaritate (cosine) față de ancoră; de calibrat pe poze reale.
pub const DEFAULT_THRESHOLD: f64 = 0.99;
const MAX_GROUP: usize = 60;

/// O poză care poate intra într-o stivă (nu e deja în una).
#[derive(Debug, Clone)]
pub struct Cand {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub taken: f64,
    pub chash: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    /// cheie stabilă (pentru „Ignoră”): `stk:` + amprenta setului de poze
    pub key: String,
    /// `pair` sau `burst`
    pub kind: &'static str,
    /// id-urile pozelor; prima = coperta propusă
    pub ids: Vec<i64>,
}

fn folder_of(path: &str) -> String {
    let p = path.replace('\\', "/").to_lowercase();
    p.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default()
}

fn stem_of(c: &Cand) -> String {
    let f = c.path.replace('\\', "/");
    let file = f.rsplit('/').next().unwrap_or("");
    let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file).to_lowercase();
    // iPhone: IMG_E1234 e varianta editată a lui IMG_1234
    match stem.strip_prefix("img_e") {
        Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => format!("img_{n}"),
        _ => stem,
    }
}

/// Formatele care nu se afișează direct în browser trec după cele care se afișează: coperta propusă e JPEG-ul, nu RAW-ul.
fn cover_rank(path: &str) -> u8 {
    let p = std::path::Path::new(path);
    if crate::raw::is_raw(p) {
        2
    } else if crate::media::is_heic(p) {
        1
    } else {
        0
    }
}

fn suggestion(kind: &'static str, ids: Vec<i64>, cands: &HashMap<i64, &Cand>) -> Suggestion {
    let key = format!("stk:{}", group_key(ids.iter().filter_map(|i| cands.get(i).map(|c| c.chash.as_str()))));
    Suggestion { key, kind, ids }
}

/// Aceeași poză în mai multe formate sau varianta ei editată: același folder, același nume (fără extensie), conținut diferit.
pub fn pairs(cands: &[Cand]) -> Vec<Suggestion> {
    let by_id: HashMap<i64, &Cand> = cands.iter().map(|c| (c.id, c)).collect();
    let mut groups: HashMap<(String, String), Vec<&Cand>> = HashMap::new();
    for c in cands {
        groups.entry((folder_of(&c.path), stem_of(c))).or_default().push(c);
    }
    let mut out: Vec<Suggestion> = groups
        .into_values()
        .filter_map(|mut g| {
            g.sort_by_key(|c| (cover_rank(&c.path), c.id));
            let mut seen = std::collections::HashSet::new();
            g.retain(|c| seen.insert(c.chash.clone())); // aceeași poză copiată: nu e o pereche
            (g.len() >= 2 && g.len() <= 6).then(|| suggestion("pair", g.iter().map(|c| c.id).collect(), &by_id))
        })
        .collect();
    out.sort_by_key(|s| s.ids[0]);
    out
}

/// Poze făcute una după alta (≤ `BURST_GAP_S` între cadre consecutive, același folder) și asemănătoare cu prima din grup (≥ `thr`).
/// `vectors` dă vectorul unitar al fiecărei poze din lista cerută; pozele fără vector nu intră.
pub fn bursts(cands: &[Cand], vectors: &HashMap<i64, Vec<f32>>, thr: f64) -> Vec<Suggestion> {
    let by_id: HashMap<i64, &Cand> = cands.iter().map(|c| (c.id, c)).collect();
    let mut sorted: Vec<&Cand> = cands.iter().filter(|c| vectors.contains_key(&c.id)).collect();
    sorted.sort_by(|a, b| folder_of(&a.path).cmp(&folder_of(&b.path)).then(a.taken.total_cmp(&b.taken)).then(a.name.cmp(&b.name)).then(a.id.cmp(&b.id)));
    let mut out = vec![];
    let mut cur: Vec<&Cand> = vec![];
    let flush = |cur: &mut Vec<&Cand>, out: &mut Vec<Suggestion>| {
        let mut distinct: Vec<&Cand> = vec![];
        for c in cur.drain(..) {
            if !distinct.iter().any(|d| d.chash == c.chash) {
                distinct.push(c);
            }
        }
        if distinct.len() >= 2 {
            out.push(suggestion("burst", distinct.iter().map(|c| c.id).collect(), &by_id));
        }
    };
    for c in sorted {
        let joins = cur.last().zip(cur.first()).is_some_and(|(last, anchor)| {
            folder_of(&last.path) == folder_of(&c.path)
                && c.taken - last.taken <= BURST_GAP_S
                && cur.len() < MAX_GROUP
                && dot(&vectors[&anchor.id], &vectors[&c.id]) as f64 >= thr
        });
        if !joins {
            flush(&mut cur, &mut out);
        }
        cur.push(c);
    }
    flush(&mut cur, &mut out);
    out
}

/// Ids care au un „vecin” la cel mult `BURST_GAP_S` în același folder: doar pentru ele merită încărcați vectorii.
pub fn burst_candidates(cands: &[Cand]) -> Vec<i64> {
    let mut sorted: Vec<&Cand> = cands.iter().collect();
    sorted.sort_by(|a, b| folder_of(&a.path).cmp(&folder_of(&b.path)).then(a.taken.total_cmp(&b.taken)));
    let near = |a: &Cand, b: &Cand| folder_of(&a.path) == folder_of(&b.path) && b.taken - a.taken <= BURST_GAP_S;
    let mut out = vec![];
    for (i, c) in sorted.iter().enumerate() {
        if (i > 0 && near(sorted[i - 1], c)) || sorted.get(i + 1).is_some_and(|n| near(c, n)) {
            out.push(c.id);
        }
    }
    out
}

/// Toate sugestiile: întâi perechile după nume, apoi rafalele din pozele rămase; fără cele ignorate de utilizator.
/// Vectorii se încarcă doar pentru pozele care au un vecin în timp (nu tot indexul).
pub fn suggest(store: &crate::store::Store, thr: f64) -> crate::store::Result<Vec<Suggestion>> {
    let cands = store.stack_candidates()?;
    let ignored = store.ignored_keys()?;
    let mut out = pairs(&cands);
    let in_pair: std::collections::HashSet<i64> = out.iter().flat_map(|s| s.ids.iter().copied()).collect();
    let rest: Vec<Cand> = cands.into_iter().filter(|c| !in_pair.contains(&c.id)).collect();
    let vecs = store.vectors_of(&burst_candidates(&rest))?;
    out.extend(bursts(&rest, &vecs, thr));
    out.retain(|s| !ignored.contains(&s.key));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: i64, path: &str, taken: f64, chash: &str) -> Cand {
        Cand { id, path: path.into(), name: path.rsplit(['/', '\\']).next().unwrap().into(), taken, chash: chash.into() }
    }
    fn unit(x: f32, y: f32) -> Vec<f32> {
        let n = (x * x + y * y).sqrt();
        vec![x / n, y / n]
    }

    #[test]
    fn pairs_match_by_folder_and_name_and_put_the_jpeg_first() {
        let c = vec![
            cand(1, r"C:\P\IMG_1234.HEIC", 1.0, "h1"),
            cand(2, r"C:\P\IMG_1234.JPG", 1.0, "h2"),
            cand(3, r"C:\P\IMG_E1234.JPG", 2.0, "h3"), // varianta editată
            cand(4, r"C:\P\DSC_9.NEF", 5.0, "h4"),
            cand(5, r"C:\P\DSC_9.JPG", 5.0, "h5"),
            cand(6, r"C:\Altul\IMG_1234.JPG", 9.0, "h6"), // alt folder: nu intră
            cand(7, r"C:\P\singur.jpg", 9.0, "h7"),
        ];
        let p = pairs(&c);
        assert_eq!(p.iter().map(|s| (s.kind, s.ids.clone())).collect::<Vec<_>>(), vec![("pair", vec![2, 3, 1]), ("pair", vec![5, 4])]);
        assert!(p[0].key.starts_with("stk:"));
    }

    #[test]
    fn identical_copies_are_not_a_pair() {
        let c = vec![cand(1, r"C:\P\a.jpg", 1.0, "same"), cand(2, r"C:\P\a.png", 1.0, "same")];
        assert!(pairs(&c).is_empty());
    }

    #[test]
    fn burst_needs_time_folder_and_similarity_to_the_anchor() {
        let c = vec![
            cand(1, "C:/P/a1.jpg", 100.0, "h1"),
            cand(2, "C:/P/a2.jpg", 101.0, "h2"),
            cand(3, "C:/P/a3.jpg", 102.5, "h3"),
            cand(4, "C:/P/a4.jpg", 120.0, "h4"), // prea târziu
            cand(5, "C:/Q/b1.jpg", 100.5, "h5"), // alt folder
            cand(6, "C:/P/c1.jpg", 200.0, "h6"),
            cand(7, "C:/P/c2.jpg", 201.0, "h7"), // în timp, dar altă scenă
        ];
        let v: HashMap<i64, Vec<f32>> =
            [(1, unit(1.0, 0.0)), (2, unit(1.0, 0.05)), (3, unit(1.0, 0.1)), (4, unit(1.0, 0.0)), (5, unit(1.0, 0.0)), (6, unit(1.0, 0.0)), (7, unit(0.0, 1.0))].into();
        let b = bursts(&c, &v, 0.95);
        assert_eq!(b.iter().map(|s| s.ids.clone()).collect::<Vec<_>>(), vec![vec![1, 2, 3]]);
        assert_eq!(b[0].kind, "burst");
    }

    #[test]
    fn burst_is_compared_with_the_anchor_so_chains_do_not_form() {
        // fiecare cadru seamănă cu vecinul (cos≈0,98), dar ultimul nu seamănă cu primul (cos≈0,87)
        let step = 0.1_f32;
        let c: Vec<Cand> = (0..5).map(|i| cand(i + 1, &format!("C:/P/f{i}.jpg"), 100.0 + i as f64, &format!("h{i}"))).collect();
        let v: HashMap<i64, Vec<f32>> = (0..5).map(|i| (i + 1, unit((i as f32 * step).cos(), (i as f32 * step).sin()))).collect();
        let b = bursts(&c, &v, 0.95);
        assert!(b.iter().all(|s| s.ids.len() < 5), "lanțul nu trebuie lipit într-o singură stivă: {b:?}");
        assert!(!b.is_empty());
    }

    #[test]
    fn exact_copies_inside_a_burst_count_once_and_photos_without_vectors_are_skipped() {
        let c = vec![cand(1, "C:/P/a.jpg", 1.0, "x"), cand(2, "C:/P/b.jpg", 1.5, "x"), cand(3, "C:/P/c.jpg", 2.0, "y")];
        let v: HashMap<i64, Vec<f32>> = [(1, unit(1.0, 0.0)), (2, unit(1.0, 0.0))].into();
        assert!(bursts(&c, &v, 0.9).is_empty(), "două copii identice nu fac o stivă");
        let v: HashMap<i64, Vec<f32>> = [(1, unit(1.0, 0.0)), (2, unit(1.0, 0.0)), (3, unit(1.0, 0.01))].into();
        assert_eq!(bursts(&c, &v, 0.9)[0].ids, vec![1, 3]);
    }

    #[test]
    fn only_photos_with_a_close_neighbour_need_vectors() {
        let c = vec![cand(1, "C:/P/a.jpg", 10.0, "a"), cand(2, "C:/P/b.jpg", 11.0, "b"), cand(3, "C:/P/c.jpg", 500.0, "c"), cand(4, "C:/Q/d.jpg", 10.5, "d")];
        let mut ids = burst_candidates(&c);
        ids.sort();
        assert_eq!(ids, vec![1, 2]);
    }
}
