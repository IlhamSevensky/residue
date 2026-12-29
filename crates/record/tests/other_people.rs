//! Records hold only what the person may know.
mod common;

use common::*;
use residue_core::trace::*;
use residue_core::*;
use residue_watch::watcher::*;

const ANN: &str = "S-1-5-21-1-2-3-1001";

/// Any program can report what never happened, or call someone else's program part of its
/// setup. An administrator's Residue would then look into folders that are closed to it.
#[test]
fn a_record_names_nothing_of_another_person() {
    let start = 1_798_365_600_000;
    let now = |s: u64| Now {
        wall: start + s * 1000,
        awake: s * 1000,
    };
    let explorer = [(4, 0, r"C:\Windows\explorer.exe".into())];
    let (windows, own) = (r"C:\Windows", r"C:\Program Files\Residue");
    let mut w = Watcher::new(windows, own, &explorer, Boot::default());
    let program = |name: &str, parent| Change::Started {
        parent,
        image: format!(r"C:\Users\Ann\Downloads\{name}.exe"),
    };
    let made = |path: &str, folder| Change::Created {
        path: path.into(),
        folder,
    };
    let key = Key {
        hive: Hive::CurrentUser,
        path: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Aurora".into(),
    };
    let mut setup = Event::new(10, program("x-setup", 4));
    setup.person = Some(ANN.into());
    setup.at = now(0).wall;
    w.take(now(0), setup);
    w.listens(now(0).wall);
    for (pid, change) in [
        (10, made(r"C:\Users\Bob\Downloads", true)),
        // Bob's own program.
        (77, program("y", 10)),
        (77, made(r"C:\Users\Bob\Documents\merger plan.docx", false)),
    ] {
        w.take(now(1), Event::new(pid, change));
    }
    let mut line = Event::new(10, Change::KeyCreated { key: key.clone() });
    line.person = Some(ANN.into());
    w.take(now(1), line);
    for pid in [10, 77] {
        w.take(now(2), Event::new(pid, Change::Ended));
    }
    let note = (3..2000)
        .flat_map(|s| w.tick(now(s)))
        .find_map(|d| match d {
            Do::Write(n) => Some(*n),
            _ => None,
        });
    let note = note.unwrap();
    assert!(note.is_of(ANN, r"C:\Users\Ann"));
    let mut pc = Pc::default();
    pc.app("Aurora", "1", r"C:\Users\Ann\AppData\Local\Aurora");
    pc.uninstall[0].hive = Some(Hive::CurrentUser);
    pc.uninstall[0].key = key.path;
    pc.file(r"C:\Users\Bob\Downloads\tax-tool.exe")
        .file(r"C:\Users\Bob\Downloads\private\letter.exe")
        .file(r"C:\Users\Bob\Documents\merger plan.docx");
    let after = residue_record::baseline::take(&pc);
    let out = residue_record::auto::build(&pc, &note, &after, &[], vec![]);
    assert_eq!(out.records.len(), 1);
    let text = serde_json::to_string(&out.records).unwrap();
    assert!(text.contains("Aurora") && !text.contains("Bob"), "{text}");
}

/// Residue often runs as administrator, and what it notes can be read by any program of the
/// person. Such a program can lead a folder of theirs to another person's.
#[test]
fn the_persons_folders_are_looked_into_with_their_rights() {
    use residue_record::baseline::take_with;
    let mut pc = Pc::default();
    pc.app("Aurora", "1", r"C:\Users\Ann\AppData\Local\Aurora")
        .file(r"C:\Users\Ann\AppData\Local\Programs\Merger plan\a.exe");
    for (name, theirs) in [("Ours", false), ("Bob's report", true)] {
        pc.tasks.push(residue_core::system::TaskEntry {
            path: format!(r"\{name}"),
            programs: vec![r"C:\Tools\a.exe".into()],
            mine: !theirs,
            theirs,
            other_actions: 0,
        });
    }
    let noted = |allowed: bool| {
        let mut looks = 0;
        let out = take_with(&pc, &mut |look| {
            looks += 1;
            if allowed {
                look();
            }
            allowed
        });
        assert_eq!(looks, 1);
        serde_json::to_string(&out).unwrap()
    };
    let all = noted(true);
    assert!(all.contains("Merger plan") && all.contains("Ours") && !all.contains("Bob"));
    let none = noted(false);
    assert!(!none.contains("Merger plan"), "{none}");
}

const BOB: &str = "S-1-5-21-1-2-3-1002";

/// What the record of Ann's setup says, when these reports came while it ran.
fn record_with(reports: &[(Option<&str>, u32, Change)]) -> String {
    let start = 1_798_365_600_000;
    let now = |s: u64| Now {
        wall: start + s * 1000,
        awake: s * 1000,
    };
    let word = r"C:\Program Files\Office\WINWORD.EXE".to_string();
    let programs = [(4, 0, r"C:\Windows\explorer.exe".into()), (300, 2, word)];
    let (windows, own) = (r"C:\Windows", r"C:\Program Files\Residue");
    let mut w = Watcher::new(windows, own, &programs, Boot::default());
    let image = r"C:\Users\Ann\Downloads\x-setup.exe".into();
    let mut setup = Event::new(10, Change::Started { parent: 4, image });
    setup.person = Some(ANN.into());
    setup.at = now(0).wall;
    w.take(now(0), setup);
    w.listens(now(0).wall);
    let key = Key {
        hive: Hive::CurrentUser,
        path: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Aurora".into(),
    };
    let line = (Some(ANN), 10, Change::KeyCreated { key: key.clone() });
    for (person, pid, change) in reports.iter().chain([&line]) {
        let mut e = Event::new(*pid, change.clone());
        e.person = person.map(Into::into);
        w.take(now(1), e);
    }
    w.take(now(2), Event::new(10, Change::Ended));
    let mut all = (3..2000).flat_map(|s| w.tick(now(s)));
    let note = all.find_map(|d| match d {
        Do::Write(n) => Some(*n),
        _ => None,
    });
    let mut pc = Pc::default();
    pc.app("Aurora", "1", r"C:\Users\Ann\AppData\Local\Aurora");
    pc.uninstall[0].hive = Some(Hive::CurrentUser);
    pc.uninstall[0].key = key.path;
    pc.closed = vec![r"D:\Bob".into()];
    pc.file(r"D:\Shared\Merger list.txt");
    let after = residue_record::baseline::take(&pc);
    let out = residue_record::auto::build(&pc, &note.unwrap(), &after, &[], vec![]);
    assert_eq!(out.records.len(), 1);
    serde_json::to_string(&out.records).unwrap()
}

/// Outside their own folder too, and also when only their use of the same tool ties them to
/// the setup.
#[test]
fn what_another_person_does_at_the_same_time_is_not_the_setups_work() {
    let starts = |parent, image: &str| Change::Started {
        parent,
        image: image.into(),
    };
    let made = |path: &str| Change::Created {
        path: path.into(),
        folder: true,
    };
    let (word, tool) = (r"C:\Program Files\Office\WINWORD.EXE", r"C:\Tools\7z.exe");
    // Ann's program says that Bob's Word is a part of her setup.
    let claimed = [
        (Some(ANN), 300, starts(10, r"C:\y.exe")),
        (None, 300, made(r"D:\Bob\Merger plan")),
    ];
    // Her setup says that it has just made the folder of everyone's apps.
    let shelf = [
        (None, 10, made(r"C:\Program Files")),
        (Some(BOB), 301, starts(5, word)),
        (None, 301, made(r"D:\Shared\Merger list.txt")),
    ];
    let same_tool = [
        (Some(ANN), 11, starts(10, tool)),
        (Some(BOB), 301, starts(5, tool)),
        (None, 301, made(r"D:\Shared\Merger list.txt")),
    ];
    for reports in [&claimed[..], &shelf, &same_tool] {
        let text = record_with(reports);
        assert!(!text.contains("Merger"), "{text}");
    }
    // The setup that starts itself again is the same setup. A tool that it used isn't: she can
    // use that one herself.
    let again = r"C:\Users\Ann\Downloads\x-setup.exe";
    for (image, counts) in [(again, true), (tool, false)] {
        let own = [
            (Some(ANN), 11, starts(10, tool)),
            (Some(ANN), 12, starts(5, image)),
            (None, 12, made(r"D:\Shared\Merger list.txt")),
        ];
        assert_eq!(record_with(&own).contains("Merger"), counts, "{image}");
    }
}

/// A line in a list can name any file, and whether it is there shows in what is noted.
#[test]
fn what_a_list_names_is_looked_for_with_their_rights() {
    let mut pc = Pc::default();
    pc.file(r"C:\Users\Bob\Documents\Merger");
    pc.run.push(residue_core::system::RunValue {
        hive: Hive::CurrentUser,
        view: RegView::Native64,
        key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
        name: "p".into(),
        command: r"C:\Users\Bob\Documents\Merger x".into(),
    });
    let out = residue_record::baseline::take_with(&pc, &mut |_| false);
    assert!(out.things.is_empty() && out.apps.is_empty() && out.misses_apps());
    assert!(out.gaps.iter().any(|g| g == "startup apps"));
}
