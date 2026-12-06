//! Locurile pozelor, cap-coadă: JPEG cu GPS în EXIF -> indexare -> localitate (GeoNames cities1000) -> /api/places, filtre, detalii.

mod common;

use common::{env, get};
use image::{codecs::jpeg::JpegEncoder, Rgb, RgbImage};
use serde_json::json;

/// JPEG de 32x32 cu EXIF minimal: doar GPS (little-endian), lat/lon în grade-minute-secunde.
fn jpeg_with_gps(lat: (u32, u32, u32), lat_ref: u8, lon: (u32, u32, u32), lon_ref: u8) -> Vec<u8> {
    let mut jpg = vec![];
    JpegEncoder::new(&mut jpg).encode_image(&RgbImage::from_pixel(32, 32, Rgb([10, 120, 200]))).unwrap();
    let mut t: Vec<u8> = b"II*\0\x08\0\0\0".to_vec();
    let entry = |t: &mut Vec<u8>, tag: u16, ty: u16, count: u32, val: [u8; 4]| {
        t.extend(tag.to_le_bytes());
        t.extend(ty.to_le_bytes());
        t.extend(count.to_le_bytes());
        t.extend(val);
    };
    t.extend(1u16.to_le_bytes()); // IFD0: un singur câmp, GPSInfo
    entry(&mut t, 0x8825, 4, 1, 26u32.to_le_bytes());
    t.extend(0u32.to_le_bytes());
    assert_eq!(t.len(), 26);
    t.extend(4u16.to_le_bytes()); // IFD GPS
    entry(&mut t, 1, 2, 2, [lat_ref, 0, 0, 0]);
    entry(&mut t, 2, 5, 3, 80u32.to_le_bytes());
    entry(&mut t, 3, 2, 2, [lon_ref, 0, 0, 0]);
    entry(&mut t, 4, 5, 3, 104u32.to_le_bytes());
    t.extend(0u32.to_le_bytes());
    assert_eq!(t.len(), 80);
    for (d, m, s) in [lat, lon] {
        for (n, den) in [(d, 1u32), (m, 1), (s, 100)] {
            t.extend(n.to_le_bytes());
            t.extend(den.to_le_bytes());
        }
    }
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend(t);
    let mut out = jpg[..2].to_vec(); // SOI
    out.extend([0xFF, 0xE1]);
    out.extend(((app1.len() + 2) as u16).to_be_bytes());
    out.extend(app1);
    out.extend(&jpg[2..]);
    out
}

#[tokio::test]
async fn gps_photos_get_city_names_and_can_be_browsed_by_place() {
    let e = env();
    // București 44°25'36.5"N 26°6'9"E (centru), Cluj-Napoca 46°46'0"N 23°36'0"E, Paris 48°51'24"N 2°21'8"E
    for (name, jpg) in [
        ("buc.jpg", jpeg_with_gps((44, 25, 3650), b'N', (26, 6, 900), b'E')),
        ("buc2.jpg", jpeg_with_gps((44, 26, 0), b'N', (26, 5, 0), b'E')),
        ("cluj.jpg", jpeg_with_gps((46, 46, 0), b'N', (23, 36, 0), b'E')),
        ("paris.jpg", jpeg_with_gps((48, 51, 2400), b'N', (2, 21, 800), b'E')),
    ] {
        std::fs::write(e.root.join(name), jpg).unwrap();
    }
    let st = e.state.indexer.run_blocking();
    assert_eq!((st.error.clone(), st.done), (None, 7), "{st:?}");

    let p = get(&e, "/api/places").await.json();
    assert_eq!(p["fara_loc"], 3); // cele 3 PNG-uri fără GPS
    let c = p["countries"].as_array().unwrap();
    assert_eq!((c[0]["cc"].as_str(), c[0]["country"].as_str(), c[0]["n"].as_i64()), (Some("RO"), Some("Romania"), Some(3)));
    assert_eq!(c[0]["cities"], json!([{"city": "Bucharest", "n": 2}, {"city": "Cluj-Napoca", "n": 1}]));
    assert_eq!((c[1]["cc"].as_str(), c[1]["cities"][0]["city"].as_str()), (Some("FR"), Some("Paris")));

    assert_eq!(get(&e, "/api/photos?place=RO%7CBucharest").await.json()["total"], 2);
    assert_eq!(get(&e, "/api/photos?country=RO").await.json()["total"], 3);
    assert_eq!(get(&e, "/api/photos?country=FR&sort=title").await.json()["items"][0]["name"], "paris");
    // filtrul pe loc se combină cu căutarea semantică
    assert_eq!(get(&e, "/api/search?q=poza&k=10&country=FR").await.json()["results"].as_array().unwrap().len(), 1);

    // detalii: numele localității + coordonatele ca metadate
    let id = get(&e, "/api/photos?place=RO%7CCluj-Napoca").await.json()["items"][0]["id"].as_i64().unwrap();
    let d = get(&e, &format!("/api/photo/{id}")).await.json();
    assert_eq!(d["gps"]["loc"]["city"], "Cluj-Napoca");
    assert_eq!(d["gps"]["loc"]["key"], "RO|Cluj-Napoca");
    assert_eq!(d["gps"]["place"], "Cluj-Napoca, Romania");
    assert!((d["gps"]["lat"].as_f64().unwrap() - 46.7667).abs() < 0.01 && (d["gps"]["lon"].as_f64().unwrap() - 23.6).abs() < 0.01);
}
