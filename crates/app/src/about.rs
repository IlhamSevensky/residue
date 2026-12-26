//! About, What's new and the remembered folders.

use residue_core::channel::Channel;
use serde::Deserialize;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::desk::desk;
use crate::{win, About, MainWindow, News, NewsPart, Remembered};

const NEWS: &str = include_str!("../../../whats-new.json");
const WINAPP2: &str = "https://github.com/MoscaDotTo/Winapp2";

#[derive(Deserialize)]
struct File {
    releases: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    released: bool,
    date: Option<String>,
    #[serde(default)]
    added: Vec<String>,
    #[serde(default)]
    changed: Vec<String>,
    #[serde(default)]
    fixed: Vec<String>,
    #[serde(default)]
    security: Vec<String>,
}

/// What a build of this channel may say: a release only shows releases, a test build
/// also what is coming.
fn releases(channel: Channel) -> Vec<Release> {
    let file: File = serde_json::from_str(NEWS).unwrap_or(File {
        releases: Vec::new(),
    });
    let all = file.releases.into_iter();
    all.filter(|r| r.released || channel == Channel::Staging)
        .collect()
}

fn text(v: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

fn news(channel: Channel) -> Vec<News> {
    let all = releases(channel);
    let first = !all.iter().any(|r| r.released);
    let one = |r: Release| {
        let parts = [
            ("New", r.added),
            ("Changed", r.changed),
            ("Fixed", r.fixed),
            ("Security", r.security),
        ];
        let parts: Vec<_> = parts.into_iter().filter(|(_, l)| !l.is_empty()).collect();
        // One kind of news needs no heading.
        let alone = parts.len() == 1;
        let parts: Vec<NewsPart> = parts
            .into_iter()
            .map(|(title, lines)| NewsPart {
                title: if alone { "" } else { title }.into(),
                lines: text(lines),
            })
            .collect();
        News {
            title: if r.released {
                format!("Version {}", r.version)
            } else {
                let which = if first { "first" } else { "next" };
                format!("Coming in the {which} version")
            }
            .into(),
            date: r.date.unwrap_or_default().into(),
            upcoming: !r.released,
            parts: ModelRc::new(VecModel::from(parts)),
        }
    };
    all.into_iter().map(one).collect()
}

/// Notes that this version's news was seen. A dot on About says there is some.
const SEEN: &str = "news-seen.txt";

/// Whether to point at the news: after an update, not on the first start.
fn unread(seen: Option<&str>, version: &str, channel: Channel) -> bool {
    channel == Channel::Prod && seen.is_some_and(|s| s.trim() != version)
}

fn note_seen() {
    if let Some(dir) = crate::data_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(SEEN), residue_core::channel::version());
    }
}

fn show_remembered(app: &MainWindow) {
    let mut owners = desk().history().owners;
    owners.sort_by_key(|o| (o.app.to_lowercase(), o.path.to_lowercase()));
    let rows: Vec<Remembered> = owners
        .into_iter()
        .map(|o| Remembered {
            app: o.app.into(),
            path: o.path.into(),
            seen: format!("Seen {}", o.last_seen).into(),
        })
        .collect();
    app.global::<About>()
        .set_remembered(ModelRc::new(VecModel::from(rows)));
}

pub fn connect(app: &MainWindow) {
    let channel = Channel::current();
    let about = app.global::<About>();
    about.set_news(ModelRc::new(VecModel::from(news(channel))));
    let seen = crate::data_dir().and_then(|d| std::fs::read_to_string(d.join(SEEN)).ok());
    if seen.is_none() {
        note_seen();
    }
    about.set_unread(unread(
        seen.as_deref(),
        &residue_core::channel::version(),
        channel,
    ));
    let weak = app.as_weak();
    about.on_show_news(move || {
        let Some(app) = weak.upgrade() else { return };
        note_seen();
        app.global::<About>().set_unread(false);
        app.global::<About>().set_open(2);
    });
    let weak = app.as_weak();
    about.on_show_remembered(move || {
        let Some(app) = weak.upgrade() else { return };
        show_remembered(&app);
        app.global::<About>().set_open(3);
    });
    let weak = app.as_weak();
    about.on_forget_remembered(move || {
        let Some(app) = weak.upgrade() else { return };
        desk().clear_history();
        show_remembered(&app);
    });
    about.on_open_known_apps(|| win::open_page(WINAPP2));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_never_shows_what_is_not_released() {
        assert!(releases(Channel::Prod).iter().all(|r| r.released));
        let all = releases(Channel::Staging);
        assert!(!all.is_empty(), "whats-new.json could not be read");
        for r in &all {
            let lines = [&r.added, &r.changed, &r.fixed, &r.security];
            assert!(lines.iter().any(|l| !l.is_empty()), "{}", r.version);
            assert!(!r.released || r.date.is_some(), "{}", r.version);
        }
    }

    #[test]
    fn the_dot_comes_after_an_update_only() {
        assert!(!unread(None, "0.2.0", Channel::Prod));
        assert!(!unread(Some("0.2.0\n"), "0.2.0", Channel::Prod));
        assert!(unread(Some("0.1.0"), "0.2.0", Channel::Prod));
        assert!(!unread(Some("0.1.0"), "0.2.0", Channel::Staging));
    }
}
