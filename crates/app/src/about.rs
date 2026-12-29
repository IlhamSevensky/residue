//! About, What's new and the remembered folders.

use residue_core::channel::Channel;
use residue_core::release::Version;
use residue_text::{language, show, tr, Language};
use serde::Deserialize;
use slint::{ComponentHandle, SharedString};

use crate::desk::desk;
use crate::own::{self, Role};
use crate::ui::list;
use crate::{win, About, MainWindow, News, NewsPart, Remembered};

const NEWS: &str = include_str!("../../../whats-new.json");
const WINAPP2: &str = "https://github.com/MoscaDotTo/Winapp2";

#[derive(Deserialize)]
struct File {
    releases: Vec<Release>,
}

/// One line of news in every language of the app.
#[derive(Deserialize)]
struct Line {
    en: String,
    #[serde(default)]
    id: String,
}

impl Line {
    fn text(self) -> String {
        match language() {
            Language::Indonesian if !self.id.is_empty() => self.id,
            _ => self.en,
        }
    }
}

#[derive(Deserialize)]
struct Release {
    version: String,
    released: bool,
    date: Option<String>,
    #[serde(default)]
    added: Vec<Line>,
    #[serde(default)]
    changed: Vec<Line>,
    #[serde(default)]
    fixed: Vec<Line>,
    #[serde(default)]
    security: Vec<Line>,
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

fn news(channel: Channel) -> Vec<News> {
    to_show(releases(channel))
}

/// The released versions after `mine` in another version's `whats-new.json`.
pub fn news_after(text: &str, mine: Version) -> Vec<News> {
    let Ok(file) = serde_json::from_str::<File>(text) else {
        return Vec::new();
    };
    let newer = |r: &Release| r.released && Version::parse(&r.version).is_some_and(|v| v > mine);
    to_show(file.releases.into_iter().filter(newer).collect())
}

fn to_show(all: Vec<Release>) -> Vec<News> {
    let first = !all.iter().any(|r| r.released);
    let one = |r: Release| {
        let parts = [
            (tr!("New"), r.added),
            (tr!("Changed"), r.changed),
            (tr!("Fixed"), r.fixed),
            (tr!("Security"), r.security),
        ];
        let parts: Vec<_> = parts.into_iter().filter(|(_, l)| !l.is_empty()).collect();
        // One kind of news needs no heading.
        let alone = parts.len() == 1;
        let parts: Vec<NewsPart> = parts
            .into_iter()
            .map(|(title, lines)| NewsPart {
                title: if alone { String::new() } else { title }.into(),
                lines: crate::ui::lines(lines.into_iter().map(Line::text)),
            })
            .collect();
        News {
            title: if r.released {
                tr!("Version {0}", r.version)
            } else if first {
                tr!("Coming in the first version")
            } else {
                tr!("Coming in the next version")
            }
            .into(),
            date: show(&r.date.unwrap_or_default()).into(),
            upcoming: !r.released,
            parts: list(parts),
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
        let version = residue_core::channel::version();
        let _ = residue_core::keep::replace(&dir.join(SEEN), version.as_bytes());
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
            seen: tr!("Seen {0}", show(&o.last_seen)).into(),
        })
        .collect();
    app.global::<About>().set_remembered(list(rows));
}

/// Writes every text of these dialogs again, in the language of now.
pub fn say_again(app: &MainWindow) {
    let about = app.global::<About>();
    about.set_news(list(news(Channel::current())));
    about.set_kind(match own::role() {
        Role::Installed => tr!("Installed").into(),
        _ => tr!("Portable").into(),
    });
    about.set_check_note(SharedString::new());
}

pub fn connect(app: &MainWindow) {
    let channel = Channel::current();
    let about = app.global::<About>();
    say_again(app);
    let seen = crate::data_dir().and_then(|d| residue_core::keep::bytes(&d.join(SEEN)).ok());
    let seen = seen.map(|b| String::from_utf8_lossy(&b).into_owned());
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
    about.on_open_slint(|| win::open_page("https://slint.dev"));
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
    fn only_newer_released_versions_are_told_about() {
        let r = |v: &str, released: bool| {
            format!(
                r#"{{"version":"{v}","released":{released},"date":null,"added":[{{"en":"x"}}]}}"#
            )
        };
        let text = format!(
            r#"{{"releases":[{},{},{},{}]}}"#,
            r("0.4.0", false),
            r("0.3.0", true),
            r("0.2.0", true),
            r("0.1.0", true)
        );
        let news = news_after(&text, Version([0, 1, 0]));
        let titles: Vec<_> = news.iter().map(|n| n.title.to_string()).collect();
        assert_eq!(titles, ["Version 0.3.0", "Version 0.2.0"]);
        assert!(news_after("no", Version([0, 1, 0])).is_empty());
    }

    #[test]
    fn the_dot_comes_after_an_update_only() {
        assert!(!unread(None, "0.2.0", Channel::Prod));
        assert!(!unread(Some("0.2.0\n"), "0.2.0", Channel::Prod));
        assert!(unread(Some("0.1.0"), "0.2.0", Channel::Prod));
        assert!(!unread(Some("0.1.0"), "0.2.0", Channel::Staging));
    }
}
