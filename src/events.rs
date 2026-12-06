//! Gruparea pozelor în evenimente după TIMP și LOC (GPS).
//!
//! Pași (pe poze ordonate după dată):
//!  1. pauză de timp: între două poze consecutive mai mult de `gap_s` -> eveniment nou;
//!  2. salt de loc: între două poze consecutive CU GPS, în aceeași grupă de timp, la mai mult de `km` -> eveniment nou
//!     (pozele fără GPS dintre ele se împart la mijlocul intervalului de timp);
//!  3. excursii: grupe vecine (pauză până la `trip_s`) din aceeași zonă (centre la cel mult `km`) se unesc într-un
//!     eveniment, cel mult `MAX_SPAN_S` în total. O grupă fără GPS împrumută locul celei mai apropiate poze cu GPS,
//!     dacă e la cel mult `INHERIT_S` distanță în timp.

use crate::geo::km_between;

const INHERIT_S: f64 = 3.0 * 3600.0;
pub const MAX_SPAN_S: f64 = 14.0 * 86400.0;

/// (id, taken, lat, lon)
pub type Row = (i64, f64, Option<f64>, Option<f64>);

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub t0: f64,
    pub t1: f64,
    pub n: usize,
    pub cover: i64,
    pub n_gps: usize,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

fn unit(lat: f64, lon: f64) -> (f64, f64, f64) {
    let (la, lo) = (lat.to_radians(), lon.to_radians());
    (la.cos() * lo.cos(), la.cos() * lo.sin(), la.sin())
}

fn latlon(x: f64, y: f64, z: f64) -> (f64, f64) {
    (z.atan2(x.hypot(y)).to_degrees(), y.atan2(x).to_degrees())
}

#[derive(Clone)]
struct G {
    i0: usize,
    i1: usize,
    sx: f64,
    sy: f64,
    sz: f64,
    ng: usize,
}

/// `rows` ordonate după (taken, id).
pub fn group_events(rows: &[Row], gap_s: f64, km: f64, trip_s: f64, max_span_s: f64) -> Vec<Group> {
    let n = rows.len();
    if n == 0 {
        return vec![];
    }
    let mut brk: Vec<bool> = (0..n).map(|i| i == 0 || rows[i].1 - rows[i - 1].1 > gap_s).collect();

    // 2. salturi de loc între pozele consecutive cu GPS din aceeași grupă de timp
    if km > 0.0 {
        let mut last_tb = vec![0usize; n];
        let mut tb = 0usize;
        for i in 0..n {
            if brk[i] {
                tb = i;
            }
            last_tb[i] = tb;
        }
        let mut prev: Option<usize> = None;
        for i in 0..n {
            let (Some(la), Some(lo)) = (rows[i].2, rows[i].3) else { continue };
            if let Some(p) = prev {
                let (pla, plo) = (rows[p].2.unwrap(), rows[p].3.unwrap());
                if last_tb[i] <= p && km_between(pla, plo, la, lo) > km {
                    let mid = (rows[p].1 + rows[i].1) / 2.0;
                    let mut k = p + 1;
                    while k < i && rows[k].1 < mid {
                        k += 1;
                    }
                    brk[k] = true;
                }
            }
            prev = Some(i);
        }
    }

    // grupe [i0, i1)
    let starts: Vec<usize> = (0..n).filter(|&i| brk[i]).collect();
    let mut groups: Vec<G> = vec![];
    for (gi, &s) in starts.iter().enumerate() {
        let e = starts.get(gi + 1).copied().unwrap_or(n);
        let (mut sx, mut sy, mut sz, mut ng) = (0.0, 0.0, 0.0, 0usize);
        for r in &rows[s..e] {
            if let (Some(la), Some(lo)) = (r.2, r.3) {
                let (x, y, z) = unit(la, lo);
                sx += x;
                sy += y;
                sz += z;
                ng += 1;
            }
        }
        groups.push(G { i0: s, i1: e, sx, sy, sz, ng });
    }

    // 3. excursii (zile consecutive în aceeași zonă)
    if km > 0.0 && trip_s > 0.0 && groups.len() > 1 {
        let gps: Vec<(f64, (f64, f64, f64))> = rows.iter().filter_map(|r| Some((r.1, unit(r.2?, r.3?)))).collect();
        let place = |g: &G| -> Option<(f64, f64)> {
            if g.ng > 0 {
                return Some(latlon(g.sx, g.sy, g.sz));
            }
            let t = (rows[g.i0].1 + rows[g.i1 - 1].1) / 2.0; // fără GPS: cea mai apropiată poză cu GPS în timp
            let j = gps.partition_point(|(gt, _)| *gt < t);
            let best = [j.wrapping_sub(1), j]
                .into_iter()
                .filter(|&c| c < gps.len())
                .min_by(|&a, &b| (gps[a].0 - t).abs().partial_cmp(&(gps[b].0 - t).abs()).unwrap_or(std::cmp::Ordering::Equal))?;
            if (gps[best].0 - t).abs() > INHERIT_S {
                return None;
            }
            let (x, y, z) = gps[best].1;
            Some(latlon(x, y, z))
        };
        let mut merged: Vec<G> = vec![groups[0].clone()];
        for g in groups.iter().skip(1) {
            let p = merged.last().unwrap().clone();
            let gap = rows[g.i0].1 - rows[p.i1 - 1].1;
            let (pa, pb) = (place(&p), place(g));
            let join = gap <= trip_s
                && rows[g.i1 - 1].1 - rows[p.i0].1 <= max_span_s
                && matches!((pa, pb), (Some(a), Some(b)) if km_between(a.0, a.1, b.0, b.1) <= km);
            if join {
                let m = merged.last_mut().unwrap();
                m.i1 = g.i1;
                m.sx += g.sx;
                m.sy += g.sy;
                m.sz += g.sz;
                m.ng += g.ng;
            } else {
                merged.push(g.clone());
            }
        }
        groups = merged;
    }

    groups
        .iter()
        .map(|g| {
            let chunk = &rows[g.i0..g.i1];
            let (lat, lon) = if g.ng > 0 { let (a, b) = latlon(g.sx, g.sy, g.sz); (Some(a), Some(b)) } else { (None, None) };
            let r5 = |x: f64| (x * 1e5).round() / 1e5;
            Group {
                t0: chunk[0].1,
                t1: chunk[chunk.len() - 1].1,
                n: chunk.len(),
                cover: chunk.iter().map(|r| r.0).min().unwrap(),
                n_gps: g.ng,
                lat: lat.map(r5),
                lon: lon.map(r5),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f64 = 3600.0;

    #[test]
    fn splits_on_time_gap() {
        let rows: Vec<Row> = vec![(1, 0.0, None, None), (2, H, None, None), (3, 2.0 * H, None, None), (4, 30.0 * H, None, None), (5, 31.0 * H, None, None)];
        let g = group_events(&rows, 12.0 * H, 50.0, 0.0, MAX_SPAN_S);
        assert_eq!(g.iter().map(|x| (x.n, x.cover)).collect::<Vec<_>>(), vec![(3, 1), (2, 4)]);
        assert!(g.iter().all(|x| x.lat.is_none() && x.n_gps == 0));
        assert!(group_events(&[], 1.0, 1.0, 0.0, 1.0).is_empty());
    }

    #[test]
    fn splits_on_place_jump_even_within_time_window() {
        // București -> Paris în aceeași zi: două evenimente; poza fără GPS dintre ele merge la cel mai apropiat capăt
        let rows: Vec<Row> = vec![
            (1, 0.0, Some(44.43), Some(26.10)),
            (2, 1.0 * H, Some(44.43), Some(26.10)),
            (3, 2.0 * H, None, None),
            (4, 5.0 * H, Some(48.86), Some(2.35)),
            (5, 6.0 * H, Some(48.86), Some(2.35)),
        ];
        let g = group_events(&rows, 12.0 * H, 50.0, 0.0, MAX_SPAN_S);
        assert_eq!(g.iter().map(|x| x.n).collect::<Vec<_>>(), vec![3, 2]);
        assert!((g[0].lat.unwrap() - 44.43).abs() < 0.01 && (g[1].lat.unwrap() - 48.86).abs() < 0.01);
        // km = 0 ignoră locul
        assert_eq!(group_events(&rows, 12.0 * H, 0.0, 0.0, MAX_SPAN_S).len(), 1);
    }

    #[test]
    fn trips_merge_neighbouring_days_in_same_area() {
        let day = 86400.0;
        let rows: Vec<Row> = vec![
            (1, 0.0, Some(45.0), Some(25.0)),
            (2, 1.0 * H, Some(45.0), Some(25.0)),
            (3, day + 2.0 * H, Some(45.1), Some(25.1)), // ziua următoare, aceeași zonă
            (4, day + 3.0 * H, None, None),             // fără GPS, aproape în timp de o poză cu GPS
            (5, 10.0 * day, Some(45.0), Some(25.0)),    // la 9 zile distanță
        ];
        let separate = group_events(&rows, 12.0 * H, 50.0, 0.0, MAX_SPAN_S);
        assert_eq!(separate.len(), 3);
        let trip = group_events(&rows, 12.0 * H, 50.0, 2.0 * day, MAX_SPAN_S);
        assert_eq!(trip.iter().map(|x| x.n).collect::<Vec<_>>(), vec![4, 1]);
        // limita de durată totală a excursiei
        let short = group_events(&rows, 12.0 * H, 50.0, 2.0 * day, 0.5 * day);
        assert_eq!(short.len(), 3);
    }
}
