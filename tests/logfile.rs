//! `persist_to` e global pe proces, deci are propriul binar de test: mesajele din `log` ajung și în fișier.

#[test]
fn log_messages_are_also_written_to_the_persistent_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("data").join("pfh.log"); // folderul nu există încă: `persist_to` îl creează
    pfh::logbus::persist_to(p.clone());
    pfh::logbus::log("Ilizibil (decodare eșuată), îl sar: D:\\Poze\\IMG_0001.HEIC");
    pfh::logbus::log("al doilea mesaj");
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(text.lines().count() == 2 && text.contains("IMG_0001.HEIC") && text.contains("al doilea mesaj"), "{text}");
}
