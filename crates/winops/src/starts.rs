//! Who decides what a service, a task or a setting for everyone starts: only
//! administrators, or anyone who can put a program in that place.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use residue_core::acl::{others_can_swap_but, others_can_write, others_can_write_but};
use residue_core::paths::{expand_env, is_drive_absolute, is_judgeable, is_within};
use residue_core::started::{
    can_mean_folder, classes_of_task, has_known_ending, in_folder, names_folder, started_by,
    started_by_task, texts_of_task, whole, ADDED,
};
use residue_core::system::SystemView;
use residue_core::{Hive, RegView};
use residue_quarantine::{Home, KeySnapshot, OpError, Saved, Starts};
use residue_winsys::places::variable_for_all as variable;
use residue_winsys::short::with_long_names;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetFullPathNameW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows::Win32::System::Registry::{REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ};

use crate::own::{
    free_name_on, is_safe_above, is_safe_above_but, others_fill, others_replace, target_of,
};
use crate::regops::Part;
use crate::{fsops, machine, regops, svcops, taskops};

/// What the item names that others could replace, or of which Windows doesn't say it. A
/// program on another PC or on a drive that isn't there says nothing. For an item of one
/// person, `own` is their account's identifier: they decide about it anyway.
pub(crate) fn who_decides(
    saved: &Saved,
    file: Option<&Path>,
    own: Option<&str>,
) -> Vec<(String, Starts)> {
    let Ok(all) = programs(saved, file) else {
        return vec![(String::new(), Starts::Unknown)];
    };
    all.into_iter()
        .map(|p| (at(&with_ending(&p), own), p))
        .filter(|(now, _)| *now != Starts::Safely)
        .map(|(now, p)| (p, now))
        .collect()
}

/// The programs that it starts safely now, though others could have taken a name on the way to
/// them, each with what has that name.
pub(crate) fn homes(
    saved: &Saved,
    file: Option<&Path>,
    own: Option<&str>,
) -> Result<Vec<(String, Home)>, OpError> {
    let mut out = Vec::new();
    for p in programs(saved, file)? {
        let whole = with_ending(&p);
        if at(&whole, own) != Starts::Safely {
            continue;
        }
        let whole = usual(&whole);
        if !is_drive_absolute(&whole) {
            continue;
        }
        for stop in stops(&whole)? {
            let home = home_of(&stop.to_string_lossy(), own)?;
            out.extend(home.map(|h| (p.clone(), h)));
        }
    }
    Ok(out)
}

/// What has the highest name on the way there that others can take.
pub(crate) fn home_of(path: &str, own: Option<&str>) -> Result<Option<Home>, OpError> {
    let path = usual(path);
    if !is_drive_absolute(&path) || !is_judgeable(&path) {
        return Ok(None);
    }
    // One on a drive that isn't there has none now.
    let drive = Path::new(&path).ancestors().last();
    if drive.is_some_and(|d| fs::symlink_metadata(d).is_err()) {
        return Ok(None);
    }
    let Some(there) = free_name_on(Path::new(&path), own)? else {
        return Ok(None);
    };
    match fsops::identity(&there) {
        Ok(id) => Ok(Some(Home {
            path: there.to_string_lossy().to_lowercase(),
            id,
        })),
        Err(OpError::Missing) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Every program that an item names.
fn programs(saved: &Saved, file: Option<&Path>) -> Result<Vec<String>, OpError> {
    let mut all = Vec::new();
    match saved {
        Saved::Path { name } => {
            let is_link = name.to_lowercase().ends_with(".lnk");
            if let Some(file) = file.filter(|_| is_link) {
                all.extend(started_by_link(file)?);
            }
        }
        Saved::RegKey { key } => programs_of(key, &mut all),
        Saved::RegValue { value } => {
            let text = text_of(value.vtype, &value.data);
            all.extend(text.iter().flat_map(|t| started_by(t, &variable)));
        }
        Saved::Task { xml, .. } => all.extend(programs_of_task(xml)?),
        Saved::Service { service } => {
            all.extend(started_by(&service.image_path, &variable));
            programs_of(&service.key, &mut all);
        }
    }
    let mut seen = HashSet::new();
    all.retain(|p| seen.insert(p.to_lowercase()));
    Ok(all)
}

fn started_by_link(file: &Path) -> Result<Vec<String>, OpError> {
    let Some([program, given, dir]) = read_link(file)? else {
        return Ok(Vec::new());
    };
    let texts = whole(&program, &given, &dir);
    let mut all: Vec<_> = texts
        .iter()
        .flat_map(|t| started_by(t, &variable))
        .collect();
    all.extend(in_folder(&expand_env(&dir, &variable)));
    Ok(all)
}

/// What a shortcut starts, or `None` for a file that isn't one. An error says that it can't
/// be told now: any program that may read the file can also keep it closed for a while.
fn read_link(file: &Path) -> Result<Option<[String; 3]>, OpError> {
    const HEAD: [u8; 8] = [0x4c, 0, 0, 0, 1, 0x14, 2, 0];
    if !start_of(file)?.starts_with(&HEAD) {
        return Ok(None);
    }
    let read = target_of(file).map_err(|_| cant_say())?;
    // Windows cuts a longer one off.
    match read[0].encode_utf16().count() + 1 >= windows::Win32::Foundation::MAX_PATH as usize {
        true => Err(cant_say()),
        false => Ok(Some(read)),
    }
}

fn wide_text(bytes: &[u8]) -> String {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b));
    String::from_utf16_lossy(&units.collect::<Vec<_>>())
}

fn programs_of_task(xml: &str) -> Result<Vec<String>, OpError> {
    let mut all = started_by_task(xml, &variable);
    for class in classes_of_task(xml) {
        if class.contains('\\') {
            continue;
        }
        for view in [RegView::Native64, RegView::Wow32] {
            let key = format!(r"SOFTWARE\Classes\CLSID\{class}");
            match regops::snapshot(Hive::LocalMachine, view, &key) {
                Ok(key) => programs_of(&key, &mut all),
                Err(OpError::Missing) => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(all)
}

/// Whether an item names this folder, which isn't there now, or something in it.
pub(crate) fn names(saved: &Saved, file: Option<&Path>, folder: &str) -> Result<bool, OpError> {
    fn texts_of(key: &KeySnapshot, out: &mut Vec<String>) {
        out.extend(key.values.iter().filter_map(|v| text_of(v.vtype, &v.data)));
        // Some lists have the file in the value's name.
        out.extend(key.values.iter().map(|v| v.name.clone()));
        key.keys.iter().for_each(|k| texts_of(k, out));
    }
    const SCRIPTS: [&str; 8] = ["bat", "cmd", "js", "ps1", "url", "vbe", "vbs", "wsf"];
    let mut texts = Vec::new();
    match saved {
        Saved::Path { name } => {
            let end = name.rsplit('.').next().unwrap_or_default().to_lowercase();
            match file {
                Some(file) if end == "lnk" => {
                    let [program, given, dir] = read_link(file)?.unwrap_or_default();
                    texts.extend(whole(&program, &given, &dir));
                }
                Some(file) if SCRIPTS.contains(&end.as_str()) => {
                    let bytes = start_of(file)?;
                    let plain = String::from_utf8_lossy(&bytes).into_owned();
                    texts.extend([plain, wide_text(&bytes)]);
                }
                _ => {}
            }
        }
        Saved::RegKey { key } => texts_of(key, &mut texts),
        Saved::RegValue { value } => {
            texts.extend(text_of(value.vtype, &value.data));
            texts.push(value.name.clone());
        }
        Saved::Task { xml, .. } => {
            texts = texts_of_task(xml);
            // A program can be named from the folder that the task works in.
            texts.push(texts.join("\n"));
            texts.extend(programs_of_task(xml)?);
        }
        Saved::Service { service } => {
            texts.push(service.image_path.clone());
            texts_of(&service.key, &mut texts);
        }
    }
    let real = |path: &str| {
        let path = usual(path);
        fsops::leads_to(Path::new(&path)).unwrap_or(path)
    };
    let is_there = |path: &str| fs::symlink_metadata(path).is_ok();
    Ok(texts.iter().any(|text| {
        names_folder(text, folder, &variable, &real)
            || can_mean_folder(text, folder, &variable, &real, &is_there)
    }))
}

/// Why a folder for everyone has to stay. Once it is gone, its name is free. Where others
/// can make a folder with that name, what still starts a program in it for everyone would
/// start theirs.
pub(crate) fn still_needed(folder: &str) -> Result<(), OpError> {
    // As if it were gone: whoever may make something next to it can take its name.
    let up = residue_core::paths::parent(folder).ok_or(OpError::Missing)?;
    let next = fsops::sddl_of_real(Path::new(&up), true)?;
    if next.is_some_and(|s| !others_can_write(&s)) && is_safe_above(&up)? {
        return Ok(());
    }
    // Most of what is in Windows' own folder is no link, and there is much of it.
    let system = variable("SystemRoot").ok_or_else(cant_say)?;
    let known = std::cell::RefCell::new(HashMap::new());
    let links = std::cell::RefCell::new(HashMap::new());
    let real = |path: &str| -> String {
        let path = usual(path);
        if is_within(&path, &system) && !has_link(&path, &system, &mut links.borrow_mut()) {
            return path;
        }
        if let Some(there) = known.borrow().get(&path) {
            return String::clone(there);
        }
        let there = fsops::leads_to(Path::new(&path)).unwrap_or_else(|| path.clone());
        known.borrow_mut().insert(path, there.clone());
        there
    };
    let within = |programs: &[String]| programs.iter().any(|p| is_within(&real(p), folder));
    let is_there = |path: &str| fs::symlink_metadata(path).is_ok();
    let names = |text: &str| {
        names_folder(text, folder, &variable, &real)
            || can_mean_folder(text, folder, &variable, &real, &is_there)
    };
    let stays = |what: String| {
        Err(OpError::Refused(format!(
            "{what} still uses this folder, and any app could make a folder with this name. Remove that first."
        )))
    };
    let view = residue_winsys::WindowsView::new();
    let lost = |e: residue_core::system::SourceError| OpError::Io(e.reason);
    // Windows deletes or moves these files itself, whatever is there by then.
    for value in [
        "PendingFileRenameOperations",
        "PendingFileRenameOperations2",
    ] {
        match regops::read_all_text(SESSIONS, value) {
            Ok(all) if all.split('\0').any(names) => {
                return Err(OpError::Refused(
                    "Windows still deletes or moves files in this folder at the next restart. Restart the PC first.".into(),
                ))
            }
            Ok(_) | Err(OpError::Missing) => {}
            Err(e) => return Err(e),
        }
    }
    for name in LISTS {
        let key = format!(r"{SERVICES}\{name}");
        let parts = [
            (key.clone(), "ImagePath"),
            (format!(r"{key}\Parameters"), "ServiceDll"),
        ];
        let mut parts = parts.iter();
        if parts.any(|(k, v)| regops::read_text(k, v).is_ok_and(|t| names(&t))) {
            return stays(name.to_string());
        }
    }
    let all = registry()?;
    let mut using: Vec<&str> = Vec::new();
    for (key, text) in all.iter() {
        if key.starts_with(PRODUCT) {
            if !is_within(text, folder) {
                continue;
            }
            return Err(OpError::Refused(
                "An installed app still has files in this folder, and any app could make a folder with this name. Uninstall that app first.".into(),
            ));
        }
        if using.last() != Some(&key.as_str()) && names(text) {
            using.push(key);
        }
    }
    for key in using {
        let service = key
            .strip_prefix(SERVICES)
            .and_then(|k| k.strip_prefix('\\'))
            .and_then(|k| k.split('\\').next());
        // Not every key there is a service: some are lists of parts that programs load.
        match service {
            Some(s) if svcops::is_going(s) => {}
            Some(s) => return stays(s.to_string()),
            None if key.starts_with("S-") || key.starts_with('.') => {
                return stays(format!(r"HKEY_USERS\{key}"))
            }
            None => return stays(key.to_string()),
        }
    }
    let tasks = view.tasks().map_err(lost)?;
    // Windows couldn't read some of them.
    if !tasks.errors.is_empty() {
        if let Some(file) = file_of_task(&names)? {
            return stays(file);
        }
    }
    for t in tasks.items {
        let uses = match taskops::xml_of(&t.path) {
            Ok(xml) => {
                let texts = texts_of_task(&xml);
                // A program can be named from the folder that the task works in.
                texts.iter().any(|x| names(x))
                    || names(&texts.join("\n"))
                    || within(&programs_of_task(&xml)?)
            }
            Err(OpError::Missing) => continue,
            Err(_) => within(&t.programs),
        };
        if uses {
            return stays(t.path);
        }
    }
    for (file, texts) in files()?.iter() {
        if texts.iter().any(|t| names(t)) {
            return stays(file.clone());
        }
    }
    Ok(())
}

/// What everything in the Startup folders and every shortcut in a Start menu or on a desktop
/// says, of everyone and of each person who is signed in. A shortcut waits for a click, and
/// then starts what is there with the rights of whoever clicks. Read here and not by the scan,
/// which leaves out what it can't read.
fn files() -> Result<Arc<InFiles>, OpError> {
    /// Nobody has as many.
    const MOST: usize = 20_000;
    let mut last = FILES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, all)) = &*last {
        if at.elapsed() < FRESH {
            return Ok(all.clone());
        }
    }
    let shared = |name: &str| residue_winsys::places::folder(name).ok_or_else(cant_say);
    let mut startup = vec![PathBuf::from(shared("COMMONSTARTUP")?)];
    let mut menus = vec![PathBuf::from(shared("COMMONPROGRAMS")?)];
    let mut desktops = vec![PathBuf::from(shared("PUBLICDESKTOP")?)];
    startup.extend(folders_of_people("Startup")?);
    menus.extend(folders_of_people("Programs")?);
    desktops.extend(folders_of_people("Desktop")?);
    let mut found = Vec::new();
    for dir in startup {
        found.extend(files_in(&dir)?);
    }
    let is_one = |p: &PathBuf| {
        let end = p.extension().unwrap_or_default();
        ["lnk", "url"].iter().any(|e| end.eq_ignore_ascii_case(e))
    };
    for dir in desktops {
        found.extend(files_in(&dir)?.into_iter().filter(is_one));
    }
    while let Some(dir) = menus.pop() {
        found.extend(files_in(&dir)?.into_iter().filter(is_one));
        menus.extend(folders_in(&dir)?);
        if menus.len() + found.len() > MOST {
            return Err(cant_say());
        }
    }
    let mut seen = HashSet::new();
    found.retain(|p| seen.insert(p.to_string_lossy().to_lowercase()));
    let mut out = Vec::new();
    for path in found {
        let name = path.display().to_string();
        let bytes = start_of(&path).map_err(|_| {
            OpError::Refused(format!(
                "{name} can't be read now, and it may start something in this folder."
            ))
        })?;
        // A script or an address, and the texts in a shortcut, which can begin at any place.
        let mut texts = vec![
            String::from_utf8_lossy(&bytes).into_owned(),
            wide_text(&bytes),
            wide_text(bytes.get(1..).unwrap_or_default()),
        ];
        if let Ok(Some([program, given, dir])) = read_link(&path) {
            texts.extend(whole(&program, &given, &dir));
        }
        out.push((name, texts));
    }
    let out = Arc::new(out);
    *last = Some((Instant::now(), out.clone()));
    Ok(out)
}

/// The texts in each file.
type InFiles = Vec<(String, Vec<String>)>;

/// What [`files`] read last.
static FILES: Mutex<Option<(Instant, Arc<InFiles>)>> = Mutex::new(None);

/// Whether there is a link on the way from this folder to something in it. The links of each
/// folder are looked up once, and kept in `known`.
fn has_link(path: &str, from: &str, known: &mut HashMap<String, HashSet<String>>) -> bool {
    let mut at = path.to_lowercase();
    while at.len() > from.len() {
        let Some((up, name)) = at.rsplit_once('\\') else {
            return false;
        };
        let links = known.entry(up.to_string()).or_insert_with(|| {
            let all = fs::read_dir(up).into_iter().flatten().flatten();
            let links = all.filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()));
            let names = links.map(|e| e.file_name().to_string_lossy().to_lowercase());
            names.collect()
        });
        if links.contains(name) {
            return true;
        }
        at.truncate(up.len());
    }
    false
}

/// The folder that Windows calls `name` for each person who is signed in: `Startup`, `Programs`
/// or `Desktop`.
fn folders_of_people(name: &str) -> Result<Vec<PathBuf>, OpError> {
    const SET: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";
    const MENU: &str = r"%USERPROFILE%\AppData\Roaming\Microsoft\Windows\Start Menu\Programs";
    let usual = match name {
        "Startup" => format!(r"{MENU}\Startup"),
        "Programs" => MENU.to_string(),
        _ => r"%USERPROFILE%\Desktop".to_string(),
    };
    let mut out = Vec::new();
    for account in regops::accounts()? {
        // Windows' own accounts have no desktop.
        let Ok(home) = crate::account::profile_of(&account) else {
            continue;
        };
        let env = |n: &str| match n.eq_ignore_ascii_case("USERPROFILE") {
            true => Some(home.clone()),
            false => variable(n),
        };
        let set = match regops::text_of_account(&format!(r"{account}\{SET}"), name) {
            Err(OpError::Missing) => usual.clone(),
            set => set?,
        };
        // A registry string keeps its ending NUL, which no real path has.
        let folder = expand_env(set.trim_end_matches(['\0', ' ']), &env);
        if is_drive_absolute(&folder) && !folder.contains('\0') {
            out.push(folder.into());
        }
    }
    Ok(out)
}

/// The folders directly in a folder, without links.
fn folders_in(folder: &Path) -> Result<Vec<PathBuf>, OpError> {
    let mut out = Vec::new();
    for e in fs::read_dir(folder).into_iter().flatten() {
        let e = e.map_err(fsops::io)?;
        if e.file_type().map_err(fsops::io)?.is_dir() {
            out.push(e.path());
        }
    }
    Ok(out)
}

/// The files directly in a folder. None when it isn't there.
fn files_in(folder: &Path) -> Result<Vec<PathBuf>, OpError> {
    let all = match fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        all => all.map_err(fsops::io)?,
    };
    let mut out = Vec::new();
    for e in all {
        let e = e.map_err(fsops::io)?;
        if !e.file_type().map_err(fsops::io)?.is_dir() {
            out.push(e.path());
        }
    }
    Ok(out)
}

/// What a script or an address says. Nobody writes one that is longer.
fn start_of(file: &Path) -> Result<Vec<u8>, OpError> {
    use std::io::Read;
    let mut out = Vec::new();
    let file = fs::File::open(file).map_err(fsops::io)?;
    file.take(4 << 20)
        .read_to_end(&mut out)
        .map_err(fsops::io)?;
    Ok(out)
}

/// Every text in [`EVERYONE`], [`PERSON`] and the services that can hold a path, with its key.
type Texts = Vec<(String, String)>;

/// What [`registry`] read last. It takes seconds, and a removal can have many folders.
static READ: Mutex<Option<(Instant, Arc<Texts>)>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(60);

/// Lets go of what was read: something there has changed, or nobody asks any more.
pub(crate) fn read_again() {
    *READ.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *FILES.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// In place of a key, for what [`of_products`] gives.
const PRODUCT: char = '{';

/// The folders with files of what Windows Installer has. It repairs, changes and deletes those
/// itself, and starts them with Windows' own rights when the app's setup says so.
fn of_products() -> Result<Texts, OpError> {
    /// Someone who moves an app to another drive leaves a link in the place of its folder or of
    /// one above it. There can be tens of thousands of folders, so not every one is asked for.
    const DEPTH: usize = 5;
    let known = residue_winsys::WindowsView::new().msi_product_codes();
    let known: HashSet<String> = known
        .map_err(|e| OpError::Io(e.reason))?
        .into_iter()
        .collect();
    let mut out = HashSet::new();
    let mut links = HashMap::new();
    for (code, file) in residue_winsys::msi_files_where(&|_| true) {
        let Some(up) = residue_core::paths::parent(&file).filter(|_| known.contains(&code)) else {
            continue;
        };
        let up = usual(&up);
        let top = up.match_indices('\\').nth(DEPTH - 1);
        let (top, rest) = up.split_at(top.map_or(up.len(), |(i, _)| i));
        let real = links.entry(top.to_lowercase()).or_insert_with(|| {
            let real = fsops::leads_to(Path::new(top));
            real.filter(|r| !r.eq_ignore_ascii_case(top))
        });
        if let Some(real) = real {
            out.insert((code.clone(), format!("{real}{rest}")));
        }
        out.insert((code, up));
    }
    Ok(out.into_iter().collect())
}

fn registry() -> Result<Arc<Texts>, OpError> {
    let mut last = READ.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, texts)) = &*last {
        if at.elapsed() < FRESH {
            return Ok(texts.clone());
        }
    }
    // One key deep, so that the branches can be shared out.
    let mut places: Vec<(Part, String, bool)> = Vec::new();
    for place in EVERYONE.iter().chain([&SERVICES]) {
        places.push((Part::Everyone, place.to_string(), false));
        for below in regops::keys_in(place)? {
            let is_list = *place == SERVICES && LISTS.contains(&&*below.to_lowercase());
            if !is_list {
                places.push((Part::Everyone, format!(r"{place}\{below}"), true));
            }
        }
    }
    for account in regops::accounts()? {
        match account.to_lowercase().ends_with("_classes") {
            true => places.push((Part::Accounts, account, true)),
            false => places.extend(
                PERSON
                    .iter()
                    .map(|p| (Part::Accounts, format!(r"{account}\{p}"), true)),
            ),
        }
    }
    let next = AtomicUsize::new(0);
    let work = || -> Result<Texts, OpError> {
        let mut out = Texts::new();
        while let Some((part, path, below)) = places.get(next.fetch_add(1, Ordering::Relaxed)) {
            let mut keep = |key: &str, text: &str| out.push((key.to_string(), text.to_string()));
            regops::texts_in(*part, path, *below, SKIPPED, &mut keep)?;
        }
        Ok(out)
    };
    let parts: Vec<Result<Texts, OpError>> = std::thread::scope(|s| {
        let all: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
        let broken = || Err(OpError::Io("Reading the registry stopped.".into()));
        all.into_iter()
            .map(|t| t.join().unwrap_or_else(|_| broken()))
            .collect()
    });
    let mut texts = Texts::new();
    for p in parts {
        texts.extend(p?);
    }
    texts.extend(of_products()?);
    let texts = Arc::new(texts);
    *last = Some((Instant::now(), texts.clone()));
    Ok(texts)
}

const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
const SESSIONS: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager";

/// Where Windows, or a program that everyone uses, keeps what it starts or loads. Whole
/// branches, so that a place that nobody thought of keeps a folder there too.
const EVERYONE: &[&str] = &[
    r"SOFTWARE\Microsoft",
    r"SOFTWARE\Classes",
    r"SOFTWARE\Policies",
    r"SOFTWARE\Clients",
    r"SOFTWARE\Chromium",
    r"SOFTWARE\Google\Chrome",
    r"SOFTWARE\Khronos",
    r"SOFTWARE\Mozilla",
    r"SOFTWARE\ODBC",
    r"SOFTWARE\OpenSSH",
    r"SOFTWARE\WOW6432Node\Microsoft",
    // Where the programs of a package are that isn't in Windows' own folder for them.
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\AppModel\StateRepository\Cache\Package\Data",
    r"SOFTWARE\WOW6432Node\Chromium",
    r"SOFTWARE\WOW6432Node\Google\Chrome",
    r"SOFTWARE\WOW6432Node\Khronos",
    r"SOFTWARE\WOW6432Node\Mozilla",
    r"SOFTWARE\WOW6432Node\ODBC",
    r"SYSTEM\CurrentControlSet\Control",
    r"SYSTEM\Setup",
];

/// The same for one person. What else is there is mostly what they opened last.
const PERSON: &[&str] = &[
    "Environment",
    r"Control Panel\Desktop",
    r"Software\Chromium",
    r"Software\Google\Chrome\NativeMessagingHosts",
    r"Software\Khronos",
    r"Software\Microsoft\Command Processor",
    r"Software\Microsoft\CTF",
    r"Software\Microsoft\Edge\NativeMessagingHosts",
    r"Software\Microsoft\Office",
    r"Software\Microsoft\Office test",
    r"Software\Microsoft\Terminal Server Client",
    r"Software\Microsoft\Windows\Windows Error Reporting",
    r"Software\Microsoft\Windows NT\CurrentVersion\Windows",
    r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon",
    r"Software\Microsoft\Windows\CurrentVersion\App Paths",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
    r"Software\Microsoft\Windows\CurrentVersion\Policies",
    r"Software\Microsoft\Windows\CurrentVersion\Run",
    r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
    r"Software\Microsoft\Windows\CurrentVersion\RunOnceEx",
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
    r"Software\Mozilla\NativeMessagingHosts",
    r"Software\ODBC",
    r"Software\Policies",
];

/// Branches of [`EVERYONE`] that only say what is or was there, and names of such keys
/// anywhere. Many of them are also so large that reading them takes long.
const SKIPPED: &[&str] = &[
    r"software\classes\interface",
    r"software\microsoft\systemcertificates",
    r"software\microsoft\tracing",
    r"software\microsoft\windows defender",
    r"software\microsoft\windows search",
    r"software\microsoft\windowsruntime",
    r"software\microsoft\windows\currentversion\appmodel",
    r"software\microsoft\windows\currentversion\component based servicing",
    // Asked for one by one, see `of_products`.
    r"software\microsoft\windows\currentversion\installer",
    r"software\microsoft\windows\currentversion\shareddlls",
    r"software\microsoft\windows\currentversion\sidebyside",
    r"software\microsoft\windows\currentversion\winevt",
    r"software\microsoft\windows nt\currentversion\appcompatflags\compatibility assistant",
    r"software\microsoft\windows nt\currentversion\appcompatflags\layers",
    r"software\microsoft\windows nt\currentversion\perflib",
    r"software\microsoft\windows nt\currentversion\profilelist",
    // Tasks are asked for one by one.
    r"software\microsoft\windows nt\currentversion\schedule",
    r"system\currentcontrolset\control\backuprestore",
    r"system\currentcontrolset\control\devicecontainers",
    r"system\currentcontrolset\control\deviceclasses",
    r"system\currentcontrolset\control\nls",
    "activatableclasses",
    "file mru",
    "local settings",
    "place mru",
    "recent files",
    "user mru",
];

/// Services of Windows whose keys list files of apps that they don't start: where messages
/// come from, and the rules of the firewall.
const LISTS: [&str; 2] = ["eventlog", "sharedaccess"];

fn cant_say() -> OpError {
    OpError::Io("Windows doesn't say now what starts with it.".into())
}

/// The first of Windows' files of scheduled tasks that names something.
fn file_of_task(names: &dyn Fn(&str) -> bool) -> Result<Option<String>, OpError> {
    let system = residue_winsys::places::folder("SystemRoot").ok_or_else(cant_say)?;
    let mut folders = vec![Path::new(&system).join(r"System32\Tasks")];
    while let Some(folder) = folders.pop() {
        for e in fs::read_dir(&folder).map_err(fsops::io)? {
            let e = e.map_err(fsops::io)?;
            let kind = e.file_type().map_err(fsops::io)?;
            if kind.is_dir() {
                folders.push(e.path());
                continue;
            }
            let bytes = fs::read(e.path()).map_err(fsops::io)?;
            if texts_of_task(&wide_text(&bytes)).iter().any(|t| names(t)) {
                return Ok(Some(e.path().display().to_string()));
            }
        }
    }
    Ok(None)
}

/// The path as Windows reads it: without `..`, doubled backslashes and short names.
fn usual(path: &str) -> String {
    let w = crate::wide(path);
    let mut buf = vec![0u16; 2048];
    // SAFETY: a zero-terminated text, and Windows writes at most `buf.len()` characters.
    let len = unsafe { GetFullPathNameW(PCWSTR(w.as_ptr()), Some(&mut buf), None) } as usize;
    match buf.get(..len) {
        Some(whole) if len > 0 => with_long_names(String::from_utf16_lossy(whole)),
        _ => path.to_string(),
    }
}

/// A program can be named without its ending.
fn with_ending(program: &str) -> String {
    if has_known_ending(program) || Path::new(program).is_file() {
        return program.into();
    }
    let whole = ADDED.iter().map(|e| format!("{program}{e}"));
    let there = whole.into_iter().find(|p| Path::new(p).is_file());
    there.unwrap_or_else(|| program.into())
}

/// The links on the way to a file or folder, from the first one on, each written with the
/// folders that it is really in, and at last the place that the way ends at. An error when
/// Windows doesn't say, or when a link goes to something that has no drive letter.
fn stops(path: &str) -> Result<Vec<PathBuf>, OpError> {
    // Windows follows no more in one path either.
    const MOST: usize = 63;
    let mut at = PathBuf::from(path);
    let mut out = Vec::new();
    for _ in 0..MOST {
        let mut found = None;
        let mut way: Vec<&Path> = at.ancestors().collect();
        way.reverse();
        for part in way {
            match fs::symlink_metadata(part) {
                Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 => {}
                // Files in the cloud and such are marked in the same way.
                Ok(_) => {
                    if let Ok(to) = fs::read_link(part) {
                        found = Some((part.to_path_buf(), to));
                        break;
                    }
                }
                // As it is written from here on, and on a drive that isn't there.
                Err(_) => break,
            }
        }
        let Some((link, to)) = found else {
            out.push(at);
            return Ok(out);
        };
        let rest = at.strip_prefix(&link).map_err(|_| OpError::Missing)?;
        let to = link.parent().unwrap_or(&link).join(to);
        let to = to.to_string_lossy();
        let to = to.strip_prefix(r"\\?\").unwrap_or(&to);
        let on = match rest.as_os_str().is_empty() {
            true => PathBuf::from(to),
            false => Path::new(to).join(rest),
        };
        let on = usual(&on.to_string_lossy());
        // On another PC nothing more can be asked.
        let is_far = on.starts_with(r"\\") && !on.starts_with(r"\\?") && !on.starts_with(r"\\.");
        if !is_far && !is_judgeable(&on) {
            return Err(OpError::Missing);
        }
        out.push(link);
        at = on.into();
        if is_far {
            out.push(at);
            return Ok(out);
        }
    }
    Err(OpError::Missing)
}

/// For a folder it counts who can put another one in its place, not who can add to it. Behind
/// a link it is the same, and who can change the link counts too.
pub(crate) fn at(program: &str, own: Option<&str>) -> Starts {
    let program = usual(program);
    if !is_drive_absolute(&program) {
        return Starts::Safely;
    }
    if !is_judgeable(&program) {
        return Starts::Unknown;
    }
    let Ok(mut links) = stops(&program) else {
        return Starts::Unknown;
    };
    let end = links.pop().unwrap_or_default();
    for link in links {
        match others_lead(&link, own) {
            Ok(false) => {}
            Ok(true) => return Starts::SomethingOpen,
            Err(_) => return Starts::Unknown,
        }
    }
    at_place(&end.to_string_lossy(), own)
}

/// Whether anyone but administrators, and but `own`, can change where this link leads to.
fn others_lead(link: &Path, own: Option<&str>) -> Result<bool, OpError> {
    let sddl = machine::path_sddl(link)?;
    Ok(others_can_write_but(&sddl, own) || !is_safe_above_but(&link.to_string_lossy(), own)?)
}

/// The same as [`at`] for a place without a link on the way.
fn at_place(program: &str, own: Option<&str>) -> Starts {
    let path = Path::new(program);
    let drive = path.ancestors().last();
    let mut missing = false;
    for there in path.ancestors() {
        match fs::symlink_metadata(there) {
            Ok(it) if !missing => {
                let open = match it.is_dir() {
                    true => others_swap(path, own),
                    false => others_replace(path, own),
                };
                return match open {
                    Ok(false) => Starts::Safely,
                    Ok(true) => Starts::SomethingOpen,
                    Err(_) => Starts::Unknown,
                };
            }
            // Whoever may make something in the lowest folder that is there can make the rest.
            Ok(_) => {
                return match others_fill(there, own) {
                    Ok(false) => Starts::Safely,
                    Ok(true) => Starts::NothingYet,
                    Err(_) => Starts::Unknown,
                };
            }
            // Nothing can have a name that Windows doesn't take.
            Err(e) if [ErrorKind::NotFound, ErrorKind::InvalidFilename].contains(&e.kind()) => {
                missing = true;
            }
            // The drive isn't there, or is another PC's.
            Err(_) if drive.is_some_and(|d| fs::symlink_metadata(d).is_err()) => {
                return Starts::Safely
            }
            Err(_) => return Starts::Unknown,
        }
    }
    Starts::Safely
}

/// Whether anyone but administrators, and but `own`, can put another folder in the place of
/// this one.
fn others_swap(folder: &Path, own: Option<&str>) -> Result<bool, OpError> {
    let sddl = fsops::sddl_of_real(folder, true)?;
    Ok(sddl.is_none_or(|s| others_can_swap_but(&s, false, own))
        || !is_safe_above_but(&folder.to_string_lossy(), own)?)
}

/// Every file and folder that a key names counts: a program that runs others as a service
/// keeps the folder it works in there, and an app the place of its parts.
fn programs_of(key: &KeySnapshot, out: &mut Vec<String>) {
    for v in &key.values {
        let data = text_of(v.vtype, &v.data);
        for text in data.iter().chain([&v.name]) {
            out.extend(started_by(text, &variable));
        }
    }
    for k in &key.keys {
        programs_of(k, out);
    }
}

pub(crate) fn text_of(vtype: u32, data: &[u8]) -> Option<String> {
    let is_text = [REG_SZ.0, REG_EXPAND_SZ.0, REG_MULTI_SZ.0].contains(&vtype);
    is_text.then(|| wide_text(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_folder_keeps_no_ending_nul() {
        // A `REG_SZ` value keeps its ending NUL. Read as a path for the shortcut sweep, that NUL
        // made Windows refuse the whole folder, so `still_needed` wrongly failed. It is trimmed.
        let mut data: Vec<u8> = r"C:\Users\Ann\Programs"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        data.extend_from_slice(&[0, 0]);
        let text = text_of(REG_SZ.0, &data).expect("a text value");
        assert!(text.ends_with('\0'), "the raw value keeps its NUL");
        let cleaned = text.trim_end_matches(['\0', ' ']);
        assert!(
            !cleaned.contains('\0') && is_drive_absolute(cleaned),
            "{cleaned:?}"
        );
    }

    #[test]
    fn places_that_others_can_fill() {
        let place = |variable: &str, more: &str| {
            let base = residue_winsys::places::folder(variable).unwrap();
            at(&format!(r"{base}\{more}"), None)
        };
        assert_eq!(place("SystemRoot", r"System32\cmd.exe"), Starts::Safely);
        assert_eq!(
            place("ProgramFiles", r"ResidueGone\bin\orbit.exe"),
            Starts::Safely
        );
        // Everyone may make folders there.
        assert_eq!(
            place("ProgramData", r"ResidueGone\bin\orbit.exe"),
            Starts::NothingYet
        );
        let mine = residue_winsys::places::folder("LOCALAPPDATA").unwrap();
        let mine = Path::new(&mine).join(format!("residue-starts-{}.exe", std::process::id()));
        fs::write(&mine, b"x").unwrap();
        let said = at(&mine.to_string_lossy(), None);
        // The person may change it anyway.
        let me = crate::account::own_sid().unwrap();
        assert_eq!(at(&mine.to_string_lossy(), Some(&me)), Starts::Safely);
        fs::remove_file(&mine).unwrap();
        assert_eq!(said, Starts::SomethingOpen);
        assert_eq!(at(r"\\pc\share\orbit.exe", None), Starts::Safely);
    }

    #[test]
    fn links_on_the_way_are_seen() {
        let room = std::env::temp_dir().join(format!("residue-links-{}", std::process::id()));
        fs::create_dir_all(room.join("real")).unwrap();
        let link = room.join("Led");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &room.join("real")])
            .status();
        assert!(made.unwrap().success());
        let from = room.to_string_lossy().into_owned();
        let mut known = HashMap::new();
        let mut has = |path: &str| has_link(&format!(r"{from}\{path}"), &from, &mut known);
        assert!(has(r"led\deep\a.exe") && has("Led"));
        assert!(!has(r"real\a.exe") && !has(r"gone\a.exe"));
        fs::remove_dir(&link).unwrap();
        fs::remove_dir_all(&room).unwrap();
    }

    #[test]
    fn an_item_that_names_a_folder_in_any_way() {
        let base = residue_winsys::places::folder("ProgramData").unwrap();
        let folder = format!(r"{base}\ResidueGone");
        let rest = &folder[2..];
        let says = |text: &str| {
            let data = crate::wide(text).into_iter().flat_map(u16::to_le_bytes);
            let value = residue_quarantine::ValueSnapshot {
                name: "Run".into(),
                vtype: REG_SZ.0,
                data: data.collect(),
            };
            names(&Saved::RegValue { value }, None, &folder).unwrap()
        };
        assert!(says(&format!(r"{folder}\a.exe")) && says(&format!(r"{rest}\a.exe")));
        assert!(says(&format!(r"\Device\HarddiskVolume3{rest}\a.sys")));
        assert!(says(
            "powershell Join-Path $env:ProgramData 'ResidueGone\\run.ps1'"
        ));
        assert!(!says(&format!(r"{base}\Orbit\a.exe")));
    }

    #[test]
    fn programs_named_without_their_ending() {
        let system = residue_winsys::places::folder("SystemRoot").unwrap() + r"\System32";
        assert_eq!(
            at(&with_ending(&format!(r"{system}\cmd")), None),
            Starts::Safely
        );
        let mine = residue_winsys::places::folder("LOCALAPPDATA").unwrap();
        let mine = format!(r"{mine}\residue-bare-{}", std::process::id());
        let file = format!("{mine}.exe");
        fs::write(&file, b"x").unwrap();
        let said = at(&with_ending(&mine), None);
        fs::remove_file(&file).unwrap();
        assert_eq!(said, Starts::SomethingOpen);
        let said = |command: &str| {
            let xml = format!("<Exec><Command>{command}</Command></Exec>");
            let all = who_decides(&Saved::Task { xml, sddl: None }, None, None);
            all.into_iter().map(|(_, s)| s).collect::<Vec<_>>()
        };
        assert_eq!(said(r"%ProgramData%\ResidueGone\svc"), [Starts::NothingYet]);
        assert_eq!(said(r"%SystemRoot%\System32\cmd"), []);
    }
}
