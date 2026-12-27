//! Moves 170 small registry entries of a made-up app to a quarantine of its own and puts
//! them back, and says how long that takes, once as for the person and once as for
//! everyone (that needs an administrator):
//! `cargo run --release -p residue-winops --example many_items`.

#[cfg(windows)]
fn main() {
    use residue_core::{EvidenceClass, Hive, RegView, Target};
    use residue_quarantine::{Hooks, NoSeal, Picked, Scope, Seal, Store};
    use residue_winops::machine::RegistrySeal;
    use residue_winops::WindowsOps;
    use std::time::Instant;

    const MANY: usize = 170;
    let me = std::process::id();
    let seal = RegistrySeal {
        key: format!(r"SOFTWARE\ResidueTest-{me}\Seals"),
    };
    let sides: [(&str, Hive, Scope, &dyn Seal); 2] = [
        ("HKCU", Hive::CurrentUser, Scope::User, &NoSeal),
        ("HKLM", Hive::LocalMachine, Scope::Machine, &seal),
    ];
    let reg = |args: &[&str]| {
        let done = std::process::Command::new("reg").args(args).output();
        assert!(done.is_ok_and(|o| o.status.success()), "reg {args:?}");
    };
    for (short, hive, scope, seal) in sides {
        let base = format!(r"Software\ResidueTest-{me}");
        let picked: Vec<Picked> = (0..MANY)
            .map(|n| {
                let key = format!(r"{base}\Type{n}");
                let command = format!(r"{short}\{key}\shell\open\command");
                reg(&["add", &command, "/ve", "/d", "harbor.exe", "/f"]);
                Picked {
                    target: Target::RegKey {
                        hive,
                        view: RegView::Native64,
                        key,
                    },
                    app: "Harbor".into(),
                    class: EvidenceClass::Strong,
                    size_bytes: None,
                    contents: None,
                    part_of: None,
                }
            })
            .collect();
        let root = std::env::temp_dir().join(format!("residue-many-{me}-{short}"));
        let store = Store {
            root: root.clone(),
            scope,
            ops: &WindowsOps,
            seal,
            guard: &|_| Ok(()),
        };
        let start = Instant::now();
        let m = store.remove("g", &picked, &Hooks::none()).expect("removed");
        let moved = start.elapsed().as_millis();
        assert_eq!(m.held().count(), MANY);
        let start = Instant::now();
        let (_, bad) = store
            .restore(&m.batch, None, &Hooks::none())
            .expect("restored");
        let back = start.elapsed().as_millis();
        assert!(bad.is_empty(), "{bad:?}");
        println!("{short}: {MANY} entries moved in {moved} ms, restored in {back} ms");
        reg(&["delete", &format!(r"{short}\{base}"), "/f"]);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(not(windows))]
fn main() {}
