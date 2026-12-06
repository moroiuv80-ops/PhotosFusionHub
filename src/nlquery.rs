//! Perioade în limbaj natural în textul căutării: „vara 2023”, „iulie 2022 plajă”, „2019”, „iarna 2021”.
//! Reguli prudente: trebuie să existe un AN explicit; „mai” (luna) doar în contexte clare.

use chrono::{Datelike, NaiveDate};
use fancy_regex::Regex;
use serde::Serialize;

const MONTHS: &[(&str, u32)] = &[
    ("ianuarie", 1), ("februarie", 2), ("martie", 3), ("aprilie", 4), ("iunie", 6), ("iulie", 7), ("august", 8),
    ("septembrie", 9), ("octombrie", 10), ("noiembrie", 11), ("decembrie", 12),
    ("january", 1), ("february", 2), ("march", 3), ("april", 4), ("june", 6), ("july", 7),
    ("september", 9), ("october", 10), ("november", 11), ("december", 12),
];
const SEASONS: &[(&str, &str)] = &[
    ("primavara", "spring"), ("spring", "spring"), ("vara", "summer"), ("summer", "summer"),
    ("toamna", "autumn"), ("autumn", "autumn"), ("fall", "autumn"), ("iarna", "winter"), ("winter", "winter"),
];
const MONTH_RO: [&str; 12] = [
    "ianuarie", "februarie", "martie", "aprilie", "mai", "iunie", "iulie", "august", "septembrie", "octombrie",
    "noiembrie", "decembrie",
];
const CONNECT: &str = r"(?:(?:in|din|la|anul|an|luna|sezonul|of|in the|from|during)\s+)*";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Parsed {
    pub label: String,
    /// AAAA-LL-ZZ (inclusiv)
    pub df: String,
    pub dt: String,
    /// textul rămas pentru model
    pub clean: String,
}

/// Cuvintele textului: litere mici, fără diacritice, separate prin spațiu (pentru comparații).
pub(crate) fn normalize(q: &str) -> String {
    q.to_lowercase().chars().map(fold).collect::<String>().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

pub(crate) fn fold(c: char) -> char {
    match c {
        'ă' | 'â' => 'a',
        'î' => 'i',
        'ș' | 'ş' => 's',
        'ț' | 'ţ' => 't',
        'é' => 'e',
        o => o,
    }
}

fn span(rx: &str, s: &str) -> Option<(usize, usize, String)> {
    let re = Regex::new(rx).ok()?;
    let m = re.find(s).ok()??;
    Some((m.start(), m.end(), m.as_str().to_string()))
}

fn last_day(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).and_then(|d| d.pred_opt()).map(|d| d.day()).unwrap_or(28)
}

/// Scoate din text intervalele `spans` (octeți ai lui `s`, forma normalizată a lui `q`) și conectorii dinaintea lor.
fn strip(q: &str, s: &str, spans: &[(usize, usize)]) -> Option<String> {
    let connect_end = Regex::new(&format!(r"{CONNECT}$")).ok()?;
    let mut cut: Vec<(usize, usize)> = spans
        .iter()
        .map(|&(a, b)| {
            let start = connect_end.find(&s[..a]).ok().flatten().map(|m| m.start()).unwrap_or(a);
            (start, b)
        })
        .collect();
    cut.sort();

    // `s` are aceleași caractere ca `q` (potrivire 1:1), dar lungimi în octeți diferite -> convertim la indici de caractere
    let char_idx = |byte: usize| s[..byte].chars().count();
    let qc: Vec<char> = q.chars().collect();
    let mut out = String::new();
    let mut last = 0usize;
    for (a, b) in cut {
        let (a, b) = (char_idx(a), char_idx(b));
        if a >= last {
            out.extend(&qc[last..a.min(qc.len())]);
            last = b;
        }
    }
    out.extend(&qc[last.min(qc.len())..]);
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(collapsed.trim_matches(|c: char| " ,.;:-".contains(c)).to_string())
}

/// Perioada din text față de ziua de azi: perioadă cu an explicit („vara 2023”) sau relativă („ieri”, „săptămâna trecută”).
pub fn parse(q: &str) -> Option<Parsed> {
    parse_at(q, chrono::Local::now().date_naive())
}

pub fn parse_at(q: &str, today: NaiveDate) -> Option<Parsed> {
    parse_absolute(q).or_else(|| parse_relative(q, today))
}

/// Perioade relative: ieri, azi, săptămâna/luna/anul trecut(ă) sau acesta/aceasta, „ultimele N zile/săptămâni/luni/ani”
/// (și echivalentele englezești). Săptămâna începe luni.
fn parse_relative(q: &str, today: NaiveDate) -> Option<Parsed> {
    use chrono::{Duration, Months};
    if q.trim().is_empty() {
        return None;
    }
    let s: String = q.to_lowercase().chars().map(fold).collect();
    let first_of = |y: i32, m: u32| NaiveDate::from_ymd_opt(y, m, 1);
    let monday = |d: NaiveDate| d - Duration::days(d.weekday().num_days_from_monday() as i64);
    let this_month = first_of(today.year(), today.month())?;
    let prev_month = this_month.checked_sub_months(Months::new(1))?;
    let this_year = first_of(today.year(), 1)?;
    let one = |d: NaiveDate| (d, d);

    // (regex, perioada)
    let fixed: Vec<(&str, &str, (NaiveDate, NaiveDate))> = vec![
        (r"\bieri\b|\byesterday\b", "ieri", one(today - Duration::days(1))),
        (r"\bazi\b|\bastazi\b|\btoday\b", "azi", one(today)),
        (r"\bsaptamana trecuta\b|\blast week\b", "săptămâna trecută", (monday(today) - Duration::days(7), monday(today) - Duration::days(1))),
        (r"\bsaptamana aceasta\b|\bsaptamana asta\b|\bthis week\b", "săptămâna aceasta", (monday(today), today)),
        (r"\bluna trecuta\b|\blast month\b", "luna trecută", (prev_month, this_month - Duration::days(1))),
        (r"\bluna aceasta\b|\bluna asta\b|\bthis month\b", "luna aceasta", (this_month, today)),
        (r"\banul trecut\b|\blast year\b", "anul trecut", (first_of(today.year() - 1, 1)?, this_year - Duration::days(1))),
        (r"\banul acesta\b|\banul asta\b|\bthis year\b", "anul acesta", (this_year, today)),
    ];
    for (rx, label, (df, dt)) in fixed {
        if let Some((a, b, _)) = span(rx, &s) {
            let clean = strip(q, &s, &[(a, b)])?;
            return Some(Parsed { label: label.into(), df: df.to_string(), dt: dt.to_string(), clean });
        }
    }
    // „ultimele 7 zile”, „last 3 months”
    let (a, b, txt) = span(r"\b(?:ultimele|ultimii|ultimul|ultima|last|past)\s+\d{1,3}\s+(?:de\s+)?(?:zile|zi|saptamani|saptamana|luni|luna|ani|an|days?|weeks?|months?|years?)\b", &s)?;
    // „ultimele 30 de zile”: ignorăm cuvântul „de” dintre număr și unitate
    let toks: Vec<&str> = txt.split_whitespace().filter(|t| *t != "de").collect();
    let n: u32 = toks.get(1)?.parse().ok().filter(|n| *n > 0)?;
    let unit = *toks.get(2)?;
    let df = match unit {
        "zi" | "zile" | "day" | "days" => today.checked_sub_signed(Duration::days(n as i64 - 1))?,
        "saptamana" | "saptamani" | "week" | "weeks" => today.checked_sub_signed(Duration::days(n as i64 * 7 - 1))?,
        "luna" | "luni" | "month" | "months" => today.checked_sub_months(Months::new(n))? + Duration::days(1),
        _ => today.checked_sub_months(Months::new(n * 12))? + Duration::days(1),
    };
    let clean = strip(q, &s, &[(a, b)])?;
    Some(Parsed { label: format!("ultimele {n} {}", match unit {
        "zi" | "zile" | "day" | "days" => "zile",
        "saptamana" | "saptamani" | "week" | "weeks" => "săptămâni",
        "luna" | "luni" | "month" | "months" => "luni",
        _ => "ani",
    }), df: df.to_string(), dt: today.to_string(), clean })
}

fn parse_absolute(q: &str) -> Option<Parsed> {
    if q.trim().is_empty() {
        return None;
    }
    let s: String = q.to_lowercase().chars().map(fold).collect();
    let (ys, ye, ytxt) = span(r"(?<!\d)(19[89]\d|20\d\d)(?!\d)", &s)?;
    let year: i32 = ytxt.parse().ok()?;
    let mut spans = vec![(ys, ye)];

    let (mut month, mut season, mut mspan) = (None::<u32>, None::<&str>, (0usize, 0usize));
    for (name, num) in MONTHS {
        if let Some((a, b, _)) = span(&format!(r"\b{name}\b"), &s) {
            month = Some(*num);
            mspan = (a, b);
            break;
        }
    }
    if month.is_none() {
        if let Some((a, b, txt)) =
            span(r"\bmai\s+(?:19[89]\d|20\d\d)\b|\b(?:luna|in)\s+mai\b|\bmay\s+(?:19[89]\d|20\d\d)\b|\bin\s+may\b", &s)
        {
            month = Some(5);
            mspan = (a, b);
            if txt.chars().filter(|c| c.is_ascii_digit()).count() >= 4 {
                spans.clear(); // fraza include deja anul
            }
        }
    }
    if month.is_none() {
        for (name, key) in SEASONS {
            if let Some((a, b, _)) = span(&format!(r"\b{name}\b"), &s) {
                season = Some(*key);
                mspan = (a, b);
                break;
            }
        }
    }

    let d = |y: i32, m: u32, day: u32| NaiveDate::from_ymd_opt(y, m, day);
    let (df, dt, label) = if let Some(m) = month {
        (d(year, m, 1)?, d(year, m, last_day(year, m))?, format!("{} {}", MONTH_RO[m as usize - 1], year))
    } else if let Some(se) = season {
        let (a, b, name) = match se {
            "spring" => ((year, 3), (year, 5), "primăvara"),
            "summer" => ((year, 6), (year, 8), "vara"),
            "autumn" => ((year, 9), (year, 11), "toamna"),
            _ => ((year, 12), (year + 1, 2), "iarna"),
        };
        let extra = if se == "winter" { format!("–{}", year + 1) } else { String::new() };
        (d(a.0, a.1, 1)?, d(b.0, b.1, last_day(b.0, b.1))?, format!("{name} {year}{extra}"))
    } else {
        (d(year, 1, 1)?, d(year, 12, 31)?, year.to_string())
    };

    if month.is_some() || season.is_some() {
        spans.push(mspan);
    }

    let clean = strip(q, &s, &spans)?;
    Some(Parsed { label, df: df.to_string(), dt: dt.to_string(), clean })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(q: &str) -> Parsed {
        parse(q).unwrap_or_else(|| panic!("fără rezultat pentru {q:?}"))
    }

    #[test]
    fn relative_periods() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(); // joi
        let r = |q: &str| parse_at(q, today).unwrap_or_else(|| panic!("fără rezultat pentru {q:?}"));
        let span = |q: &str| {
            let x = r(q);
            (x.df, x.dt, x.clean)
        };
        assert_eq!(span("câini ieri"), ("2026-11-25".into(), "2026-11-25".into(), "câini".into()));
        assert_eq!(span("azi"), ("2026-11-26".into(), "2026-11-26".into(), "".into()));
        assert_eq!(span("poze din săptămâna trecută"), ("2026-11-16".into(), "2026-11-22".into(), "poze".into()));
        assert_eq!(span("this week"), ("2026-11-23".into(), "2026-11-26".into(), "".into()));
        assert_eq!(span("plajă luna trecută"), ("2026-10-01".into(), "2026-10-31".into(), "plajă".into()));
        assert_eq!(span("anul trecut munte"), ("2025-01-01".into(), "2025-12-31".into(), "munte".into()));
        assert_eq!(span("last year"), ("2025-01-01".into(), "2025-12-31".into(), "".into()));
        assert_eq!(span("ultimele 7 zile"), ("2026-11-20".into(), "2026-11-26".into(), "".into()));
        assert_eq!(span("ultimele 30 de zile"), ("2026-10-28".into(), "2026-11-26".into(), "".into()));
        assert_eq!(span("flori last 2 months"), ("2026-09-27".into(), "2026-11-26".into(), "flori".into()));
        assert_eq!(r("ultimele 3 săptămâni").label, "ultimele 3 săptămâni");
        // început de an: „luna trecută” trece în anul precedent
        let jan = NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
        let x = parse_at("luna trecută", jan).unwrap();
        assert_eq!((x.df.as_str(), x.dt.as_str()), ("2025-12-01", "2025-12-31"));
        // fără perioadă: nimic; cu an explicit: calea veche (are prioritate)
        assert!(parse_at("câine pe plajă", today).is_none());
        assert!(parse_at("ultimele zile", today).is_none());
        assert_eq!(parse_at("ieri 2023", today).unwrap().label, "2023");
    }

    #[test]
    fn year_month_season() {
        let r = p("plajă iulie 2022");
        assert_eq!((r.df.as_str(), r.dt.as_str(), r.label.as_str()), ("2022-07-01", "2022-07-31", "iulie 2022"));
        assert_eq!(r.clean, "plajă");

        let r = p("vara 2023");
        assert_eq!((r.df.as_str(), r.dt.as_str(), r.label.as_str()), ("2023-06-01", "2023-08-31", "vara 2023"));
        assert_eq!(r.clean, "");

        let r = p("iarna 2021 zăpadă");
        assert_eq!((r.df.as_str(), r.dt.as_str(), r.label.as_str()), ("2021-12-01", "2022-02-28", "iarna 2021–2022"));
        assert_eq!(r.clean, "zăpadă");

        let r = p("2019");
        assert_eq!((r.df.as_str(), r.dt.as_str()), ("2019-01-01", "2019-12-31"));
    }

    #[test]
    fn needs_explicit_year_and_careful_may() {
        assert!(parse("vara").is_none());
        assert!(parse("mai mult soare").is_none());
        assert!(parse("").is_none());
        let r = p("mai 2020 munte");
        assert_eq!((r.df.as_str(), r.dt.as_str()), ("2020-05-01", "2020-05-31"));
        assert_eq!(r.clean, "munte");
        let r = p("in mai 2020");
        assert_eq!(r.label, "mai 2020");
    }

    #[test]
    fn matches_python_reference_outputs() {
        // valori de referință (inclusiv comportamente neobișnuite, păstrate intenționat)
        let cases = [
            ("câine în vara 2023", "vara 2023", "2023-06-01", "2023-08-31", "câine"),
            ("Ședință în Septembrie 2021, la munte", "septembrie 2021", "2021-09-01", "2021-09-30", "Ședință , la munte"),
            ("toamna anului 2020 pădure", "toamna 2020", "2020-09-01", "2020-11-30", "anului pădure"),
            ("poze din 2018 cu mama", "2018", "2018-01-01", "2018-12-31", "poze cu mama"),
            ("in mai 2020", "mai 2020", "2020-05-01", "2020-05-31", ""),
        ];
        for (q, label, df, dt, clean) in cases {
            let r = p(q);
            assert_eq!((r.label.as_str(), r.df.as_str(), r.dt.as_str(), r.clean.as_str()), (label, df, dt, clean), "{q}");
        }
    }

    #[test]
    fn leap_year_february() {
        let r = p("februarie 2024");
        assert_eq!(r.dt, "2024-02-29");
    }
}

#[cfg(test)]
mod normalize_tests {
    #[test]
    fn normalize_folds_case_and_diacritics() {
        assert_eq!(super::normalize("  Pisică, PE   Canapea! "), "pisica pe canapea");
        assert_eq!(super::normalize("Munți-cu-zăpadă"), "munti cu zapada");
        assert_eq!(super::normalize(""), "");
    }
}
