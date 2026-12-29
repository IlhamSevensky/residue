//! Sounds and firewall rules that name a file which no longer exists.

use residue_core::names::{clean_app_name, name_from_path};
use residue_core::paths::{expand_env, file_name, parent};
use residue_core::protect::{trace, Trace, FIREWALL_RULES};
use residue_core::*;

use crate::{gone, Scan, Whose};

/// Events whose sound file is gone. Windows plays nothing for them.
pub(crate) fn sounds(s: &mut Scan) {
    let read = s.view.sounds();
    s.cover("sounds", read.as_ref());
    let Ok(read) = read else { return };
    for e in read.items {
        let raw = e.file.trim().trim_matches('"');
        let path = expand_env(raw, &|n| s.view.env(n));
        if raw.is_empty() || path.contains('%') || !gone(s.view, Whose::Mine, raw, &path) {
            continue;
        }
        // Windows' own events are kept under names that start with a dot.
        let app = if e.app.starts_with('.') || e.app.eq_ignore_ascii_case("explorer") {
            let folder = parent(&path).unwrap_or_default();
            file_name(&folder).to_string()
        } else {
            clean_app_name(&e.app)
        };
        let f = Finding::new(
            Target::RegValue {
                hive: Hive::CurrentUser,
                view: RegView::Native64,
                key: e.key.clone(),
                name: String::new(),
            },
            app,
            EvidenceClass::Proof,
            90,
            vec![Evidence::new(
                EvidenceKind::TargetMissing,
                format!("Plays {path}, which no longer exists"),
            )],
            format!("Sound for \"{}\" whose file no longer exists.", e.event),
        );
        let extra = s
            .in_windows_dir(&path)
            .then(|| "A sound in the Windows folder; left to Windows".to_string());
        s.add_with(f, extra);
    }
}

/// The parts of a firewall rule that are needed here.
struct Rule<'a> {
    app: &'a str,
    name: &'a str,
    blocks: bool,
}

/// Reads a rule, or `None` for one that Windows or an app package keeps, or that is
/// about anything besides one program.
fn parse(text: &str) -> Option<Rule<'_>> {
    let mut fields = text.split('|');
    if !fields.next()?.starts_with('v') {
        return None;
    }
    let (mut app, mut name, mut blocks) = ("", "", false);
    for f in fields {
        let Some((k, v)) = f.split_once('=') else {
            continue;
        };
        match k {
            "App" => app = v,
            "Name" => name = v,
            "Action" => blocks = v.eq_ignore_ascii_case("block"),
            // Names from a file of Windows or an app package, and rules of a service.
            "EmbedCtxt" if v.starts_with('@') || v.starts_with("ms-resource:") => return None,
            "AppPkgId" | "PFN" | "Svc" => return None,
            _ => {}
        }
    }
    let named_by_windows = name.starts_with('@') || name.starts_with("ms-resource:");
    (!app.is_empty() && !named_by_windows).then_some(Rule { app, name, blocks })
}

/// The program that a rule is only about, as it is written.
pub(crate) fn program_of(rule: &str) -> Option<&str> {
    parse(rule).map(|r| r.app)
}

/// Compatibility settings and sources of the event log whose files are all gone.
pub(crate) fn names_of_programs(s: &mut Scan) {
    let read = s.named_files().clone();
    s.cover("names_of_programs", read.as_ref());
    for n in read.iter().flat_map(|r| &r.items) {
        let what = match trace(&n.target) {
            Some(Trace::Compatibility) => {
                "Compatibility settings for a program that no longer exists."
            }
            Some(Trace::EventSource) => {
                "Lets a program that no longer exists write to the Windows event log."
            }
            // Explorer remembers every program that ever ran, and forgets them itself.
            _ => continue,
        };
        let is_gone = |f: &String| !s.in_windows_dir(f) && gone(s.view, Whose::Everyones, f, f);
        if n.files.is_empty() || !n.files.iter().all(is_gone) {
            continue;
        }
        let first = &n.files[0];
        let why = format!("Is about {first}, which no longer exists");
        let f = Finding::new(
            n.target.clone(),
            name_from_path(first),
            EvidenceClass::Strong,
            60,
            vec![Evidence::new(EvidenceKind::TargetMissing, why)],
            what.into(),
        );
        s.add_with(f, None);
    }
}

/// Lines in the list for default apps whose settings are gone. Windows leaves them out.
pub(crate) fn default_apps(s: &mut Scan) {
    let read = s.view.registered_apps();
    s.cover("default_apps", read.as_ref());
    for r in read.into_iter().flat_map(|r| r.items) {
        // A 32-bit app writes the short path and has its key in the other half.
        let half = |of: &str| {
            let rest = r.points.get("software\\".len()..)?;
            Some(format!(r"SOFTWARE\{of}{rest}"))
        };
        let software = r.points.to_lowercase().starts_with(r"software\");
        let places = [half(""), half(r"WOW6432Node\")];
        let missing = |k: &Option<String>| {
            let k = k.as_deref();
            k.is_some_and(|k| s.view.key_exists(r.hive, k) == Some(false))
        };
        if !software || !places.iter().all(missing) {
            continue;
        }
        let f = Finding::new(
            Target::RegValue {
                hive: r.hive,
                view: r.view,
                key: r.key.clone(),
                name: r.name.clone(),
            },
            clean_app_name(&r.name),
            EvidenceClass::Strong,
            60,
            vec![Evidence::new(
                EvidenceKind::TargetMissing,
                format!("Points to {}, which no longer exists", r.points),
            )],
            "Listed for Default apps, but its settings no longer exist.".into(),
        );
        s.add_with(f, None);
    }
}

/// Rules for a program that is gone. Likely leftovers and not proof: a rule that
/// blocks a program would no longer do so if the program came back.
pub(crate) fn firewall(s: &mut Scan) {
    let read = s.firewall_rules().clone();
    s.cover("firewall_rules", read.as_ref());
    let Ok(read) = read else { return };
    for r in read.items {
        let Some(rule) = parse(&r.text) else {
            continue;
        };
        let path = expand_env(rule.app, &|n| s.view.env(n));
        if path.contains('%')
            || path.to_lowercase().contains(r"\windowsapps\")
            || s.in_windows_dir(&path)
            || !gone(s.view, Whose::Everyones, rule.app, &path)
        {
            continue;
        }
        let app = clean_app_name(rule.name);
        // Many rules are only named after the program's file.
        let app = if app.is_empty() || app.to_lowercase().ends_with(".exe") {
            name_from_path(&path)
        } else {
            app
        };
        let shown = if rule.name.is_empty() {
            file_name(&path)
        } else {
            rule.name
        };
        let (does, after) = if rule.blocks {
            (
                format!("Blocks {path}, which no longer exists"),
                "If you install the app again, this rule won't block it any more.",
            )
        } else {
            (
                format!("Lets {path} through the firewall; it no longer exists"),
                "If you install the app again, Windows may ask about it once more.",
            )
        };
        let f = Finding::new(
            Target::RegValue {
                hive: Hive::LocalMachine,
                view: RegView::Native64,
                key: FIREWALL_RULES.into(),
                name: r.id.clone(),
            },
            app,
            EvidenceClass::Strong,
            70,
            vec![Evidence::new(EvidenceKind::TargetMissing, does)],
            [
                &format!("Firewall rule \"{shown}\" for a program that no longer exists."),
                after,
            ]
            .join(" "),
        );
        s.add_with(f, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_program_rules() {
        let r =
            parse(r"v2.33|Action=Block|Active=TRUE|Dir=In|App=C:\H\h.exe|Name=Harbor|").unwrap();
        assert_eq!((r.app, r.name, r.blocks), (r"C:\H\h.exe", "Harbor", true));
        for no in [
            "",
            "App=C:\\x.exe|Name=x|",
            r"v2.33|Action=Allow|Dir=In|LPort=80|Name=Web|",
            r"v2.33|Action=Allow|App=C:\x.exe|Name=@FirewallAPI.dll,-31301|",
            r"v2.33|Action=Allow|App=C:\x.exe|Name=x|EmbedCtxt=@FirewallAPI.dll,-1|",
            r"v2.33|Action=Allow|App=C:\x.exe|Name=ms-resource:Name|",
            r"v2.33|Action=Allow|App=C:\x.exe|Svc=harbor|Name=x|",
            r"v2.33|Action=Allow|App=C:\x.exe|AppPkgId=S-1-15-2-1|Name=x|",
        ] {
            assert!(parse(no).is_none(), "{no}");
        }
    }
}
