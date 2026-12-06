//! Nume de locuri (localitate, țară) din coordonate GPS, 100% OFFLINE.
//! Datele GeoNames `cities1000` (localități cu peste 1000 de locuitori; CC-BY 4.0) sunt încorporate în binar din `resources/geo/`.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;

const EARTH_KM: f64 = 6371.0088;
const CITIES: &str = include_str!("../resources/geo/cities.tsv");
const COUNTRIES: &str = include_str!("../resources/geo/countries.tsv");
/// Se schimbă când se schimbă datele sau regula de alegere: la pornire, locurile pozelor se recalculează.
pub const GEO_VERSION: &str = "cities1000-v1";

/// Distanța pe suprafața Pământului (haversine), în km.
pub fn km_between(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let a = ((p2 - p1) / 2.0).sin().powi(2) + p1.cos() * p2.cos() * ((lon2 - lon1).to_radians() / 2.0).sin().powi(2);
    2.0 * EARTH_KM * a.min(1.0).sqrt().asin()
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Place {
    pub city: String,
    pub cc: String,
    pub country: String,
    pub km: f64,
}

impl Place {
    /// Cheia stocată în index și folosită la filtrare: `RO|Bucharest`.
    pub fn key(&self) -> String {
        format!("{}|{}", self.cc, self.city)
    }
}

pub struct Geo {
    names: Vec<String>,
    cc: Vec<String>,
    lat: Vec<f64>,
    lon: Vec<f64>,
    pop: Vec<i64>,
    countries: HashMap<String, String>,
    /// celule de 1° × 1° -> indicii localităților din ele (căutarea nu mai parcurge toate cele ~170.000)
    grid: HashMap<(i16, i16), Vec<u32>>,
    cache: Mutex<HashMap<(i64, i64), Option<Place>>>,
    /// indicii localităților în ordinea descrescătoare a populației (etichetele hărții)
    by_pop: Vec<u32>,
}

/// Raza în care o localitate „înglobează” pozele din jur: crește cu populația (1.000 loc. ≈ 2 km, 100.000 ≈ 8 km, 10 mil. ≈ 14 km).
fn city_radius_km(pop: i64) -> f64 {
    2.0 + 3.0 * (pop.max(1000) as f64 / 1000.0).log10()
}

fn cell(lat: f64, lon: f64) -> (i16, i16) {
    (lat.floor() as i16, lon.floor().clamp(-180.0, 179.0) as i16)
}

impl Geo {
    /// Din datele încorporate în binar.
    pub fn embedded() -> Self {
        Self::from_tsv(CITIES, COUNTRIES)
    }

    /// O singură instanță pentru tot procesul (parsarea localităților se face o dată).
    pub fn shared() -> std::sync::Arc<Geo> {
        static G: std::sync::OnceLock<std::sync::Arc<Geo>> = std::sync::OnceLock::new();
        G.get_or_init(|| std::sync::Arc::new(Geo::embedded())).clone()
    }

    pub fn from_tsv(cities: &str, countries: &str) -> Self {
        let mut g = Geo { names: vec![], cc: vec![], lat: vec![], lon: vec![], pop: vec![], countries: HashMap::new(), grid: HashMap::new(), cache: Mutex::new(HashMap::new()), by_pop: vec![] };
        for line in cities.lines() {
            let row: Vec<&str> = line.split('\t').collect();
            if row.len() < 4 {
                continue;
            }
            let (Ok(la), Ok(lo)) = (row[2].parse::<f64>(), row[3].parse::<f64>()) else { continue };
            g.grid.entry(cell(la, lo)).or_default().push(g.names.len() as u32);
            g.names.push(row[0].to_string());
            g.cc.push(row[1].to_string());
            g.lat.push(la);
            g.lon.push(lo);
            g.pop.push(row.get(4).and_then(|p| p.parse().ok()).unwrap_or(0));
        }
        g.by_pop = (0..g.names.len() as u32).collect();
        g.by_pop.sort_by_key(|&i| std::cmp::Reverse(g.pop[i as usize]));
        for line in countries.lines() {
            let row: Vec<&str> = line.split('\t').collect();
            if row.len() >= 2 {
                g.countries.insert(row[0].to_string(), row[1].to_string());
            }
        }
        g
    }

    /// Cele mai populate localități din dreptunghi (sud, vest, nord, est), până la `limit`: `(nume, cod țară, lat, lon, populație)`.
    /// shortcut: parcurge lista ordonată după populație (~170.000 de comparații); fără traversarea meridianului 180°.
    pub fn top_in(&self, s: f64, w: f64, n: f64, e: f64, limit: usize) -> Vec<(&str, &str, f64, f64, i64)> {
        self.by_pop
            .iter()
            .map(|&i| i as usize)
            .filter(|&i| (s..=n).contains(&self.lat[i]) && (w..=e).contains(&self.lon[i]))
            .take(limit)
            .map(|i| (self.names[i].as_str(), self.cc[i].as_str(), self.lat[i], self.lon[i], self.pop[i]))
            .collect()
    }

    pub fn available(&self) -> bool {
        !self.names.is_empty()
    }

    /// Numele țării pentru un cod de două litere (codul însuși dacă nu e cunoscut).
    pub fn country_name(&self, cc: &str) -> String {
        self.countries.get(cc).cloned().unwrap_or_else(|| cc.to_string())
    }

    /// Localitățile din celulele care acoperă `max_km` în jurul punctului, cu distanța până la ele.
    fn candidates(&self, lat: f64, lon: f64, max_km: f64) -> Vec<(usize, f64)> {
        let dlat = max_km / 111.0;
        let dlon = (max_km / (111.32 * lat.to_radians().cos().max(0.01))).min(180.0);
        let (la0, la1) = ((lat - dlat).floor().max(-90.0) as i16, (lat + dlat).floor().min(90.0) as i16);
        let lon_cells: Vec<i16> = if dlon >= 179.0 {
            (-180..180).collect()
        } else {
            ((lon - dlon).floor() as i32..=(lon + dlon).floor() as i32).map(|k| ((k + 180).rem_euclid(360) - 180) as i16).collect()
        };
        let mut out = vec![];
        for la in la0..=la1 {
            for lo in &lon_cells {
                for &i in self.grid.get(&(la, *lo)).into_iter().flatten() {
                    let d = km_between(lat, lon, self.lat[i as usize], self.lon[i as usize]);
                    if d <= max_km {
                        out.push((i as usize, d));
                    }
                }
            }
        }
        out
    }

    /// Locul pozei sau None (set lipsă / nicio localitate în raza `MAX_KM`). Dintre localitățile care „înglobează” punctul
    /// (distanță ≤ raza lor, după populație) se alege cea mai populată (centrul Romei e „Rome”, nu „Vatican City”);
    /// dacă niciuna, cea mai apropiată (un sat la 1 km bate un oraș la 14 km).
    pub fn nearest(&self, lat: f64, lon: f64) -> Option<Place> {
        const MAX_KM: f64 = 80.0;
        if !self.available() || !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return None;
        }
        let key = ((lat * 100.0).round() as i64, (lon * 100.0).round() as i64);
        if let Some(c) = self.cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return c;
        }
        let cand = self.candidates(lat, lon, MAX_KM);
        let nearest = cand.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1));
        let covering = cand.iter().copied().filter(|&(i, d)| d <= city_radius_km(self.pop[i])).max_by(|a, b| self.pop[a.0].cmp(&self.pop[b.0]).then(b.1.total_cmp(&a.1)));
        let out = covering.or(nearest).map(|(i, d)| Place { city: self.names[i].clone(), cc: self.cc[i].clone(), country: self.country_name(&self.cc[i]), km: (d * 10.0).round() / 10.0 });
        if let Ok(mut c) = self.cache.lock() {
            if c.len() < 5000 {
                c.insert(key, out.clone());
            }
        }
        out
    }

    /// „Rome, Italy” sau None.
    pub fn label(&self, lat: f64, lon: f64) -> Option<String> {
        self.nearest(lat, lon).map(|p| format!("{}, {}", p.city, p.country))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_in_returns_biggest_first_inside_the_box() {
        let g = Geo::from_tsv("Mic	RO	45.0	25.0	2000
Mare	RO	45.5	25.5	900000
Afara	FR	48.0	2.0	5000000", "");
        let names: Vec<_> = g.top_in(44.0, 24.0, 46.0, 26.0, 10).iter().map(|c| c.0).collect();
        assert_eq!(names, ["Mare", "Mic"]);
        assert_eq!(g.top_in(44.0, 24.0, 46.0, 26.0, 1).len(), 1);
    }

    #[test]
    fn city_labels() {
        let g = Geo::embedded();
        assert!(g.available());
        assert_eq!(g.label(44.4268, 26.1025).as_deref(), Some("Bucharest, Romania"));
        assert_eq!(g.label(41.9028, 12.4964).as_deref(), Some("Rome, Italy"));
        assert_eq!(g.label(48.8566, 2.3522).as_deref(), Some("Paris, France"));
        assert_eq!(g.label(46.77, 23.59).as_deref(), Some("Cluj-Napoca, Romania"));
        assert_eq!(g.label(41.9029, 12.4534).as_deref(), Some("Rome, Italy")); // lângă Vatican: se preferă orașul mai populat
        assert_eq!(g.label(51.5074, -0.1278).as_deref(), Some("London, United Kingdom"));
        assert_eq!(g.label(44.1598, 28.6348).as_deref(), Some("Constanţa, Romania"));
        assert!(g.label(45.0, -30.0).is_none()); // în mijlocul oceanului
        let p = g.nearest(44.4268, 26.1025).unwrap();
        assert_eq!((p.cc.as_str(), p.key().as_str()), ("RO", "RO|Bucharest"));
        assert!(p.km < 3.0);
    }

    #[test]
    fn small_town_beats_distant_big_city() {
        let g = Geo::embedded();
        // Constantin Daicoviciu (2.854 loc.) din Caraș-Severin: la 1 km de sat, nu un oraș mare din apropiere
        assert_eq!(g.nearest(45.55, 22.15).unwrap().city, "Constantin Daicoviciu");
        // la ~5 km de centrul Bucureștiului: orașul mare înglobează și localitățile mici din jur
        assert_eq!(g.nearest(44.4784, 26.1063).unwrap().city, "Bucharest");
    }

    #[test]
    fn grid_lookup_handles_antimeridian_and_poles() {
        let g = Geo::from_tsv("Taveuni\tFJ\t-16.85\t-179.98\t3000\nLevuka\tFJ\t-17.68\t179.84\t2000\nLongyearbyen\tNO\t78.22\t15.65\t2000", "FJ\tFiji\nNO\tNorway");
        assert_eq!(g.nearest(-16.85, 179.99).unwrap().city, "Taveuni"); // peste linia datei
        assert_eq!(g.nearest(-17.6, -179.99).unwrap().city, "Levuka");
        assert_eq!(g.label(78.2, 15.6).as_deref(), Some("Longyearbyen, Norway"));
        assert!(g.nearest(95.0, 0.0).is_none() && g.nearest(0.0, 190.0).is_none()); // coordonate invalide
    }

    #[test]
    fn haversine_sanity() {
        let d = km_between(44.4268, 26.1025, 48.8566, 2.3522); // București – Paris ≈ 1870 km
        assert!((1850.0..1900.0).contains(&d), "{d}");
        assert!(km_between(10.0, 10.0, 10.0, 10.0).abs() < 1e-9);
    }

    #[test]
    fn missing_data_is_graceful() {
        let g = Geo::from_tsv("", "");
        assert!(!g.available() && g.label(1.0, 1.0).is_none());
    }
}
