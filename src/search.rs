//! Căutarea semantică de nivel înalt (echivalentul rutei `/api/search`): perioadă în limbaj natural + vector text + filtre.

use anyhow::Result;
use serde::Serialize;

use crate::embed::Embed;
use crate::nlquery;
use crate::store::{Card, Filters, Store};

#[derive(Debug, Serialize)]
pub struct ParsedInfo {
    pub label: String,
    pub clean: String,
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub query: String,
    pub ms: u128,
    pub results: Vec<Card>,
    pub parsed: Option<ParsedInfo>,
}

/// `nl`: perioada din text („vara 2023”) devine filtru de dată. Dacă nu rămâne text, rezultatul e o listă după dată (fără model).
pub fn search_text(store: &Store, embedder: &dyn Embed, q: &str, k: usize, sort: &str, nl: bool, mut f: Filters) -> Result<SearchResult> {
    let t0 = std::time::Instant::now();
    let parsed = if nl { nlquery::parse(q) } else { None };
    let text = parsed.as_ref().map(|p| p.clean.clone()).unwrap_or_else(|| q.trim().to_string());
    if let Some(p) = &parsed {
        // intersecție cu filtrele explicite
        f.df = Some(f.df.take().filter(|d| d.as_str() > p.df.as_str()).unwrap_or_else(|| p.df.clone()));
        f.dt = Some(f.dt.take().filter(|d| d.as_str() < p.dt.as_str()).unwrap_or_else(|| p.dt.clone()));
    }
    store.check_filters(&f)?;
    let info = parsed.as_ref().map(|p| ParsedInfo { label: p.label.clone(), clean: p.clean.clone() });

    let results = if parsed.is_some() && text.is_empty() {
        let order = if sort == "date-asc" { "date-asc" } else { "date-desc" };
        store.list_photos(0, k, order, &f)?.1
    } else {
        // persoanele și etichetele manuale potrivite primele; apoi căutarea vectorială
        let (people, only_name) = if f.by_name { store.person_hits(&text, &f, k)? } else { (vec![], false) };
        let mut hits = store.tag_hits(&text, &f, k)?;
        hits.retain(|c| !people.iter().any(|p| p.id == c.id));
        hits.splice(0..0, people);
        let vector = if only_name && !hits.is_empty() {
            vec![] // doar un nume de persoană: restul ar fi zgomot
        } else {
            match embedder.embed_text(&text) {
                Ok(vec) => store.search(&vec, k, sort, &f, None)?,
                Err(_) if !hits.is_empty() => vec![], // modelul lipsește, dar etichetele tot răspund
                Err(e) => return Err(e.into()),
            }
        };
        merge(hits, vector, k, sort)
    };
    Ok(SearchResult { query: q.to_string(), ms: t0.elapsed().as_millis(), results, parsed: info })
}

/// Poze cu etichetă potrivită întâi, apoi rezultatele vectoriale fără duplicate, cel mult `k`; la sortări după dată / titlu se ordonează uniunea.
fn merge(hits: Vec<Card>, vector: Vec<Card>, k: usize, sort: &str) -> Vec<Card> {
    let seen: std::collections::HashSet<i64> = hits.iter().map(|c| c.id).collect();
    let mut out = hits;
    out.extend(vector.into_iter().filter(|c| !seen.contains(&c.id)));
    out.truncate(k);
    match sort {
        "date-desc" => out.sort_by(|a, b| b.taken.unwrap_or(0.0).total_cmp(&a.taken.unwrap_or(0.0))),
        "date-asc" => out.sort_by(|a, b| a.taken.unwrap_or(0.0).total_cmp(&b.taken.unwrap_or(0.0))),
        "title" => out.sort_by_key(|c| c.name.to_lowercase()),
        _ => {}
    }
    out
}

/// Poze similare cu o poză (vectorul ei stocat, fără model). Cu `q`: similar cu poza ȘI cu textul.
pub fn similar(store: &Store, embedder: &dyn Embed, id: i64, q: Option<&str>, k: usize, sort: &str, f: &Filters) -> Result<Vec<Card>> {
    let Some(mut v) = store.emb_of_id(id)? else { return Ok(vec![]) };
    if let Some(q) = q.filter(|q| !q.trim().is_empty()) {
        let t = embedder.embed_text(q.trim())?;
        let mut s: Vec<f32> = v.iter().zip(&t).map(|(a, b)| a + b).collect();
        let n = s.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        s.iter_mut().for_each(|x| *x /= n);
        v = s;
    }
    Ok(store.search(&v, k, sort, f, Some(id))?)
}
