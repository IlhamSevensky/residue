//! Sentences of the other crates, filled in, are shown in the language of the app.

use residue_text::{show, speak, Language};

/// Every text that a report has for people.
fn texts(report: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    for f in report["findings"].as_array().unwrap() {
        let evidence = f["evidence"].as_array().unwrap().iter();
        let all =
            evidence
                .map(|e| &e["detail"])
                .chain([&f["verdict"], &f["protected"], &f["view_only"]]);
        out.extend(all.filter_map(|t| t.as_str()).map(String::from));
    }
    out
}

// One test, because the language is the same on every thread.
#[test]
fn sentences_of_other_crates_are_translated() {
    let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/sample-report.json");
    let sample = std::fs::read_to_string(sample).unwrap();
    let sample = texts(&serde_json::from_str(&sample).unwrap());
    assert!(sample.len() > 20);
    for t in &sample {
        assert_eq!(&show(t), t, "English stays as it is");
    }

    speak(Language::Indonesian);
    for t in &sample {
        let shown = show(t);
        assert_ne!(&shown, t, "not translated");
        for word in ["which", "no longer", " the ", " again", " is ", " and "] {
            assert!(!shown.contains(word), "half translated: {shown}");
        }
    }
    let cases = [
        // Several sentences, and one inside another.
        (
            r#"Firewall rule "Harbor VPN" for a program that no longer exists. If you install the app again, Windows may ask about it once more."#,
            r#"Aturan firewall "Harbor VPN" untuk program yang sudah tidak ada. Kalau aplikasinya diinstal lagi, Windows mungkin menanyakannya sekali lagi."#,
        ),
        (
            "There is the service Zephyr, which has a similar name",
            "Ada layanan Zephyr, dan namanya mirip",
        ),
        (
            "There is also the service Zephyr Sync. It has a similar name, so it may use this as well",
            "Ada juga layanan Zephyr Sync. Namanya mirip, jadi mungkin ikut memakai ini",
        ),
        (
            "Zephyr Reader is installed too. It has a similar name and the same maker, so it may use this as well",
            "Zephyr Reader juga terinstal. Namanya mirip dan pembuatnya sama, jadi mungkin ikut memakai ini",
        ),
        (
            "Protected: Used by Zephyr, which has the same maker.",
            "Dilindungi: Dipakai Zephyr, dari pembuat yang sama.",
        ),
        (
            "Firewall rule for Zephyr. It has no use unless you install the app again.",
            "Aturan firewall untuk Zephyr. Tidak berguna, kecuali aplikasinya diinstal lagi.",
        ),
        (
            r"Names C:\Program Files\Zephyr, where Zephyr was",
            r"Menyebut C:\Program Files\Zephyr, tempat Zephyr dulu berada",
        ),
        (
            "Protected: Points to the folder of Zephyr Reader.",
            "Dilindungi: Menunjuk ke folder Zephyr Reader.",
        ),
        (
            "Used by zephyr.exe, which is running",
            "Dipakai zephyr.exe, yang sedang berjalan",
        ),
        (
            "Zephyr Setup.exe in Downloads. If that is only its setup file, delete it and look again",
            "Zephyr Setup.exe di Downloads. Kalau itu hanya file setup-nya, hapus lalu cek lagi",
        ),
        (
            r"Protected: Inside a protected folder (C:\Windows).",
            r"Dilindungi: Berada di dalam folder yang dilindungi (C:\Windows).",
        ),
        // Dates and sizes.
        (
            "Zephyr used it (last seen installed on 2026-08-14) and is no longer installed",
            "Dipakai Zephyr (terakhir terlihat terinstal 14 Agu 2026), yang sudah tidak terinstal",
        ),
        // A name with a full stop.
        (
            "Settings of Acme Inc. Tools. Keep them if you plan to reinstall the app.",
            "Pengaturan Acme Inc. Tools. Simpan kalau Anda berencana menginstalnya lagi.",
        ),
        // What isn't ours stays: Windows' own messages, and sentences nobody knows.
        ("Service Pack 1 is missing", "Service Pack 1 is missing"),
        ("Recorded by somebody", "Recorded by somebody"),
        (
            "Windows reported: Zugriff verweigert",
            "Pesan Windows: Zugriff verweigert",
        ),
    ];
    for (english, indonesian) in cases {
        assert_eq!(show(english), indonesian);
    }
}
