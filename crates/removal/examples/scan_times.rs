//! Scans this PC once and says how long each part took, slowest first:
//! `cargo run --release -p residue-removal --example scan_times`. Changes nothing.

#[cfg(windows)]
mod timed {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    use residue_core::model::Hive;
    use residue_core::system::*;
    use residue_core::FolderFacts;
    use residue_winsys::WindowsView;

    /// The real machine, with a clock on every question.
    pub struct Timed {
        view: WindowsView,
        spent: RefCell<BTreeMap<&'static str, (u32, Duration)>>,
        slowest: RefCell<Vec<(Duration, String)>>,
    }

    impl Timed {
        pub fn new() -> Self {
            Timed {
                view: WindowsView::for_scan(),
                spent: RefCell::default(),
                slowest: RefCell::default(),
            }
        }

        fn clock<T>(&self, name: &'static str, what: &str, ask: impl FnOnce() -> T) -> T {
            let start = Instant::now();
            let answer = ask();
            let took = start.elapsed();
            let mut spent = self.spent.borrow_mut();
            let sum = spent.entry(name).or_default();
            sum.0 += 1;
            sum.1 += took;
            if !what.is_empty() {
                let line = format!("{name} {what}");
                self.slowest.borrow_mut().push((took, line));
            }
            answer
        }

        pub fn say(&self) {
            let spent = self.spent.borrow();
            let mut all: Vec<_> = spent.iter().collect();
            all.sort_by_key(|(_, (_, took))| std::cmp::Reverse(*took));
            for (name, (count, took)) in all {
                println!("{:>8.1} ms  {count:>6} x  {name}", took.as_secs_f64() * 1e3);
            }
            let mut slowest = self.slowest.borrow_mut();
            slowest.sort_by_key(|(took, _)| std::cmp::Reverse(*took));
            println!("The slowest folders:");
            for (took, what) in slowest.iter().take(12) {
                println!("{:>8.1} ms  {what}", took.as_secs_f64() * 1e3);
            }
        }
    }

    macro_rules! ask {
        ($($name:ident($($arg:ident: $type:ty),*) -> $out:ty;)*) => {
            $(fn $name(&self, $($arg: $type),*) -> $out {
                self.clock(stringify!($name), "", || self.view.$name($($arg),*))
            })*
        };
    }

    type Answer<T> = Result<Read<T>, SourceError>;

    impl SystemView for Timed {
        fn list_dirs(&self, root: &str) -> Result<Vec<DirEntry>, SourceError> {
            self.clock("list_dirs", root, || self.view.list_dirs(root))
        }
        fn folder_facts(&self, path: &str) -> Option<FolderFacts> {
            self.clock("folder_facts", path, || self.view.folder_facts(path))
        }
        ask! {
            path_state(path: &str) -> PathState;
            drive_kind(path: &str) -> DriveKind;
            idle_days(path: &str) -> Option<u32>;
            env(name: &str) -> Option<String>;
            run_values() -> Answer<RunValue>;
            uninstall_entries() -> Answer<UninstallEntry>;
            services() -> Answer<ServiceEntry>;
            shortcuts() -> Answer<ShortcutEntry>;
            tasks() -> Answer<TaskEntry>;
            app_paths() -> Answer<AppPathEntry>;
            shared_dlls() -> Answer<SharedDllEntry>;
            open_with() -> Answer<OpenWithEntry>;
            user_file_types() -> Answer<ProgIdEntry>;
            class_entries() -> Answer<ClassEntry>;
            fonts() -> Answer<FontEntry>;
            sounds() -> Answer<SoundEntry>;
            firewall_rules() -> Answer<FirewallRule>;
            msi_records() -> Result<Vec<MsiRecord>, SourceError>;
            package_refs() -> Result<Vec<String>, SourceError>;
            running_programs() -> Result<Vec<String>, SourceError>;
            remembered_programs() -> Vec<String>;
            store_families() -> Result<Vec<String>, SourceError>;
            store_packages() -> Result<Vec<StorePackage>, SourceError>;
            user_vendor_keys(vendor: &str) -> Vec<String>;
            msi_product_files(code: &str) -> Vec<String>;
            restart_changes() -> Vec<String>;
            user_software_keys() -> Result<Vec<String>, SourceError>;
            list_files(dir: &str) -> Vec<String>;
            env_vars() -> Vec<(String, String)>;
            read_text(path: &str) -> Option<String>;
            key_exists(hive: Hive, key: &str) -> Option<bool>;
            value_exists(hive: Hive, key: &str, name: &str) -> Option<bool>;
            key_texts(hive: Hive, key: &str) -> Option<Vec<String>>;
            only_keys_in(hive: Hive, key: &str) -> Option<Vec<String>>;
            named_files() -> Answer<NamedFiles>;
            extensions() -> Answer<ExtensionEntry>;
            registered_apps() -> Answer<RegisteredApp>;
            program_maker(path: &str) -> Option<String>;
            msi_product_codes() -> Result<Vec<String>, SourceError>;
            os_description() -> String;
            is_elevated() -> bool;
        }
    }
}

#[cfg(windows)]
fn main() {
    use std::cell::RefCell;
    use std::time::Instant;

    let env = |n: &str| std::env::var(n).ok();
    let config = residue_scan::ScanConfig {
        roots: residue_winsys::protected_roots(&env),
        windows_dir: env("SystemRoot"),
        history: Default::default(),
        measure: None,
        recordings: Vec::new(),
        known: Default::default(),
    };
    let start = Instant::now();
    let view = timed::Timed::new();
    let steps = RefCell::new(Vec::new());
    let step = |_: f32, what: &str| steps.borrow_mut().push((what.to_string(), Instant::now()));
    let (report, _) = residue_scan::scan_with_progress(&view, &config, &step);
    let all = start.elapsed().as_secs_f64();
    println!("{all:.1} s, {} findings", report.findings.len());
    println!("What the person sees:");
    let mut steps = steps.into_inner();
    steps.push((String::new(), Instant::now()));
    let mut shown: Vec<(String, f64)> = Vec::new();
    for pair in steps.windows(2) {
        let took = (pair[1].1 - pair[0].1).as_secs_f64() * 1e3;
        match shown.last_mut().filter(|(what, _)| *what == pair[0].0) {
            Some((_, sum)) => *sum += took,
            None => shown.push((pair[0].0.clone(), took)),
        }
    }
    for (what, took) in shown {
        println!("{took:>8.1} ms  {what}");
    }
    println!("What Windows was asked:");
    view.say();
}

#[cfg(not(windows))]
fn main() {
    println!("Residue scans Windows only.");
}
