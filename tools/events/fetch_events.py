"""
Generează web/data/events.json (repere istorice pentru Cronologia din arbore) din Wikidata (CC0).

    python tools/events/fetch_events.py [--out web/data/events.json] [--from 1800] [--world 60] [--ro 12] [--max 160]

Rulează o singură dată, cu internet; aplicația nu contactează Wikidata la rulare. Doar biblioteca standard.
Notorietatea = numărul de articole Wikipedia ale elementului (`wikibase:sitelinks`): `--world` e pragul pentru evenimentele lumii,
`--ro` pragul pentru evenimentele din România. Rezultatul se citește și se curăță cu EXCLUDE / INCLUDE de mai jos, apoi se comite.
"""
import argparse
import json
import sys
import time
import urllib.parse
import urllib.request
from datetime import date

ENDPOINT = "https://query.wikidata.org/sparql"
UA = "photofusionhub-events/1.0 (offline gallery; one-off data extraction)"
# clase de evenimente (instanță directă sau subclasă directă): război, bătălie, revoluție, tratat, pandemie, cutremur, lovitură de stat,
# atac terorist, criză economică, zbor spațial cu echipaj, catastrofă nucleară, eveniment sportiv major (Jocurile Olimpice) etc.
CLASSES = {
    "Q198": "war", "Q178561": "battle", "Q10931": "revolution", "Q131569": "treaty", "Q12184": "pandemic", "Q7944": "earthquake",
    "Q45382": "coup", "Q2223653": "terror", "Q2627975": "crisis", "Q1190554": "other", "Q8065": "disaster", "Q3839081": "disaster",
    "Q1656682": "other", "Q180684": "conflict", "Q350604": "conflict", "Q103495": "world war",
}
# Curățare manuală după citirea listei Wikidata (dublări, date de început greșite, bătălii minore) și repere care lipsesc.
# EXCLUDE: (an, fragment din eticheta en, fără majuscule). INCLUDE: {y, m?, end?, w, ro, en}; un reper deja prezent (an + en) nu se dublează.
EXCLUDE = [
    (1812, "borodino"), (1813, "leipzig"), (1856, "second opium"), (1864, "paraguayan"), (1879, "pacific"), (1886, "berne"),
    (1899, "philippine"), (1899, "boer"), (1911, "italo-turkish"), (1911, "xinhai"), (1916, "verdun"), (1916, "sykes"), (1916, "somme"),
    (1917, "february revolution"), (1917, "october revolution"), (1918, "german revolution"), (1919, "polish"), (1929, "kellogg"),
    (1936, "anti-comintern"), (1941, "eastern front"), (1941, "battle of moscow"), (1943, "kursk"), (1944, "bretton"), (1945, "iwo jima"),
    (1945, "berlin"), (1946, "indochina"), (1947, "kashmir"), (1947, "palestine"), (1959, "hiv"), (1959, "antarctic"), (1965, "indo-pakistani"),
    (1971, "bangladesh"), (1972, "munich massacre"), (1974, "carnation"), (1988, "nagorno"), (1989, "romanian revolution"), (1989, "velvet"),
    (1990, "bridge of flowers"), (1991, "croatian"), (1994, "chechen"), (1998, "rome statute"), (1999, "chechen"), (2001, "war on terror"),
    (2004, "orange"), (2006, "lebanon"), (2008, "gaza"), (2010, "haiti"), (2011, "norway"), (2013, "boston"), (2013, "euromaidan"),
    (2014, "donbas"), (2015, "charlie"), (2015, "nepal"), (2016, "brussels"), (2016, "nice"), (2019, "christchurch"), (2020, "gaza"),
    (2020, "covid-19 pandemic in europe"), (2020, "nagorno"), (2021, "myanmar"), (2021, "european floods"), (2023, "wagner"), (2023, "marrakesh"),
    (2025, "myanmar"), (2025, "twelve-day"),
]
INCLUDE = [
    {"y": 1848, "end": 1849, "w": 3, "ro": "Revoluțiile de la 1848", "en": "Revolutions of 1848"},
    {"y": 1859, "m": 1, "w": 3, "ro": "Unirea Principatelor Române", "en": "Union of the Danubian Principalities"},
    {"y": 1877, "end": 1878, "w": 3, "ro": "Războiul de Independență al României", "en": "Romanian War of Independence"},
    {"y": 1881, "m": 3, "w": 2, "ro": "Proclamarea Regatului României", "en": "Kingdom of Romania proclaimed"},
    {"y": 1907, "m": 3, "w": 2, "ro": "Răscoala țăranilor din 1907", "en": "1907 Romanian Peasants' Revolt"},
    {"y": 1912, "m": 4, "w": 2, "ro": "Scufundarea Titanicului", "en": "Sinking of the Titanic"},
    {"y": 1916, "m": 2, "w": 2, "ro": "Bătălia de la Verdun", "en": "Battle of Verdun"},
    {"y": 1916, "m": 8, "w": 3, "ro": "România intră în Primul Război Mondial", "en": "Romania enters World War I"},
    {"y": 1918, "m": 3, "end": 1920, "w": 3, "ro": "Gripa spaniolă", "en": "Spanish flu pandemic"},
    {"y": 1918, "m": 12, "w": 3, "ro": "Marea Unire", "en": "Great Union of Romania"},
    {"y": 1929, "m": 10, "end": 1939, "w": 3, "ro": "Marea criză economică", "en": "Great Depression"},
    {"y": 1940, "m": 8, "w": 2, "ro": "Dictatul de la Viena", "en": "Second Vienna Award"},
    {"y": 1944, "m": 8, "w": 3, "ro": "România iese din alianța cu Axa (23 august)", "en": "Romania switches sides (23 August)"},
    {"y": 1945, "m": 8, "w": 3, "ro": "Bombardamentele atomice de la Hiroshima și Nagasaki", "en": "Atomic bombings of Hiroshima and Nagasaki"},
    {"y": 1947, "m": 12, "w": 2, "ro": "Abdicarea Regelui Mihai; proclamarea Republicii Populare", "en": "King Michael abdicates; People's Republic proclaimed"},
    {"y": 1949, "m": 4, "w": 2, "ro": "Înființarea NATO", "en": "NATO founded"},
    {"y": 1957, "m": 10, "w": 2, "ro": "Lansarea satelitului Sputnik 1", "en": "Sputnik 1 launched"},
    {"y": 1961, "m": 4, "w": 2, "ro": "Primul om în spațiu: Iuri Gagarin", "en": "First human in space: Yuri Gagarin"},
    {"y": 1961, "m": 8, "w": 3, "ro": "Construirea Zidului Berlinului", "en": "Berlin Wall built"},
    {"y": 1963, "m": 11, "w": 2, "ro": "Asasinarea lui J. F. Kennedy", "en": "Assassination of John F. Kennedy"},
    {"y": 1969, "m": 7, "w": 3, "ro": "Primul pas pe Lună (Apollo 11)", "en": "First steps on the Moon (Apollo 11)"},
    {"y": 1981, "m": 6, "w": 2, "ro": "Primele cazuri de SIDA", "en": "First AIDS cases reported"},
    {"y": 1986, "m": 4, "w": 3, "ro": "Catastrofa de la Cernobîl", "en": "Chernobyl disaster"},
    {"y": 1989, "m": 11, "w": 3, "ro": "Căderea Zidului Berlinului", "en": "Fall of the Berlin Wall"},
    {"y": 1989, "m": 12, "w": 3, "ro": "Revoluția Română", "en": "Romanian Revolution"},
    {"y": 1991, "m": 12, "w": 3, "ro": "Destrămarea Uniunii Sovietice", "en": "Dissolution of the Soviet Union"},
    {"y": 2001, "m": 9, "w": 3, "ro": "Atentatele din 11 septembrie", "en": "September 11 attacks"},
    {"y": 2004, "m": 3, "w": 2, "ro": "România aderă la NATO", "en": "Romania joins NATO"},
    {"y": 2007, "m": 1, "w": 3, "ro": "România aderă la Uniunea Europeană", "en": "Romania joins the European Union"},
    {"y": 2008, "m": 9, "end": 2009, "w": 2, "ro": "Criza financiară globală", "en": "Global financial crisis"},
]
# etichete de corectat după Wikidata (an, en) -> ro
RO_FIX = {(2019, "COVID-19 pandemic"): "Pandemia de COVID-19"}


def sparql(q):
    req = urllib.request.Request(ENDPOINT + "?" + urllib.parse.urlencode({"query": q, "format": "json"}), headers={"User-Agent": UA, "Accept": "application/sparql-results+json"})
    for attempt in range(3):
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                return json.load(r)["results"]["bindings"]
        except Exception as e:  # noqa: BLE001
            print("  eroare Wikidata:", e, file=sys.stderr)
            time.sleep(65)   # Wikidata limitează uneori la 1 cerere/minut
    sys.exit("Wikidata nu răspunde; încearcă mai târziu.")


def query(min_links, y0, country=None):
    vals = " ".join(f"wd:{c}" for c in CLASSES)
    ctry = f"?e wdt:P17 wd:{country} ." if country else ""
    return f"""
SELECT ?e ?start ?end ?sl ?ro ?en WHERE {{
  VALUES ?cls {{ {vals} }}
  ?e wdt:P31 ?cls . {ctry}
  {{ ?e wdt:P580 ?start }} UNION {{ ?e wdt:P585 ?start }}
  OPTIONAL {{ ?e wdt:P582 ?end }}
  ?e wikibase:sitelinks ?sl . FILTER(?sl >= {min_links})
  FILTER(?start >= "{y0}-01-01T00:00:00Z"^^xsd:dateTime && ?start <= "{date.today().year}-12-31T00:00:00Z"^^xsd:dateTime)
  OPTIONAL {{ ?e rdfs:label ?ro FILTER(LANG(?ro) = "ro") }}
  OPTIONAL {{ ?e rdfs:label ?en FILTER(LANG(?en) = "en") }}
}} ORDER BY DESC(?sl) LIMIT 400"""


def rows(bindings, kind):
    out = {}
    for b in bindings:
        en, ro = b.get("en", {}).get("value", ""), b.get("ro", {}).get("value", "")
        if not (en or ro) or en.startswith("Q") and en[1:].isdigit():
            continue
        y, m = int(b["start"]["value"][:4]), int(b["start"]["value"][5:7])
        e = {"y": y, "m": m, "ro": ro or en, "en": en or ro, "sl": int(b["sl"]["value"]), "k": kind}
        if "end" in b and int(b["end"]["value"][:4]) > y:
            e["end"] = int(b["end"]["value"][:4])
        out[b["e"]["value"]] = e
    return out


def write(path, ev):
    out = {"source": "Wikidata (CC0) + completări manuale", "fetched": date.today().isoformat(), "events": ev}
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(out, f, ensure_ascii=False, indent=0, separators=(",", ":"))
        f.write("\n")
    print("scris", path, len(ev), "evenimente")


def curate(ev):
    ev = [e for e in ev if not any(x[0] == e["y"] and x[1] in e["en"].lower() for x in EXCLUDE)]
    for e in ev:
        e["ro"] = RO_FIX.get((e["y"], e["en"]), e["ro"])
    have = {(e["y"], e["en"].lower()) for e in ev}
    return ev + [dict(i) for i in INCLUDE if (i["y"], i["en"].lower()) not in have]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default="web/data/events.json")
    ap.add_argument("--from", dest="y0", type=int, default=1800)
    ap.add_argument("--world", type=int, default=60)
    ap.add_argument("--ro", type=int, default=12)
    ap.add_argument("--max", type=int, default=160)
    ap.add_argument("--base", help="pornește de la un events.json existent (fără cereri la Wikidata) și aplică doar curățarea")
    a = ap.parse_args()
    if a.base:
        base = json.load(open(a.base, encoding="utf-8"))["events"]
        ev = sorted(curate(base), key=lambda e: (e["y"], e.get("m", 0)))
        write(a.out, ev)
        return
    got = rows(sparql(query(a.world, a.y0)), "world")
    print("lume:", len(got))
    time.sleep(65)
    for k, v in rows(sparql(query(a.ro, a.y0, "Q218")), "ro").items():
        got.setdefault(k, v)
    ev = sorted(got.values(), key=lambda e: -e["sl"])[: a.max]
    # importanță 1–3 după notorietate (terțile listei păstrate)
    n = len(ev)
    for i, e in enumerate(ev):
        e["w"] = 3 if i < n // 4 else 2 if i < n // 2 else 1
        del e["sl"], e["k"]
    ev = curate(ev)
    ev.sort(key=lambda e: (e["y"], e.get("m", 0)))
    write(a.out, ev)


if __name__ == "__main__":
    main()
