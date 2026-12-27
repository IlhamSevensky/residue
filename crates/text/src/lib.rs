//! What the app says, in each language. English is the text in the code; every other
//! language has a file in `lang`, in gettext's format, that Slint reads for the window's own
//! texts and this crate for everything else.
//!
//! - In `residue-app`, a text is written with [`tr!`] or, when it counts something, [`trn!`].
//! - The other crates write English, because reports, records and the command line stay
//!   English. The app shows their sentences with [`show`], which finds the translation by
//!   the sentence itself.
//!
//! `cargo run -p residue-text --example sync` adds new texts to the files, and a test
//! fails while one has no translation. See `docs/translating.md`.
#![forbid(unsafe_code)]

#[doc(hidden)]
pub mod catalogue;
mod format;
mod show;

use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};

pub use format::{bytes, day, number};
pub use show::show;

/// A language that the app can speak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Language {
    English,
    Indonesian,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::English, Language::Indonesian];

    /// As it is written in the settings, and the name of its folder in `lang`.
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::Indonesian => "id",
        }
    }

    /// Its own name for itself.
    pub fn name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::Indonesian => "Bahasa Indonesia",
        }
    }

    /// English for a code that isn't known.
    pub fn of(code: &str) -> Self {
        let known = Self::ALL.into_iter().find(|l| l.code() == code);
        known.unwrap_or(Language::English)
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

/// The language that texts are in from now on, on every thread.
pub fn speak(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    let now = CURRENT.load(Ordering::Relaxed);
    let known = Language::ALL.into_iter().find(|l| *l as u8 == now);
    known.unwrap_or(Language::English)
}

/// A text in the language of the app: `tr!("Can't restore {0}", name)`. The English text is
/// the key. It names its places `{0}`, `{1}`, so that another language can turn them round.
#[macro_export]
macro_rules! tr {
    ($text:literal $(, $arg:expr)* $(,)?) => {
        $crate::text($text, &[$(&$arg as &dyn ::std::fmt::Display),*])
    };
}

/// A text that counts something, with `{n}` for the number:
/// `trn!(count, "{n} item", "{n} items")`. More arguments go in `{0}`, `{1}`.
#[macro_export]
macro_rules! trn {
    ($n:expr, $one:literal, $many:literal $(, $arg:expr)* $(,)?) => {
        $crate::counted($n as u64, $one, $many, &[$(&$arg as &dyn ::std::fmt::Display),*])
    };
}

/// See [`tr!`].
pub fn text(english: &'static str, args: &[&dyn Display]) -> String {
    let entry = catalogue::of(language()).and_then(|c| c.entry(english));
    fill(entry.map_or(english, |e| &e.text), None, args)
}

/// See [`trn!`].
pub fn counted(n: u64, one: &'static str, many: &'static str, args: &[&dyn Display]) -> String {
    // Indonesian has one form for every number.
    let entry = catalogue::of(language()).and_then(|c| c.entry(one));
    let english = if n == 1 { one } else { many };
    fill(entry.map_or(english, |e| &e.text), Some(n), args)
}

/// Puts the arguments in their places. A place without an argument stays as it is.
fn fill(text: &str, n: Option<u64>, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(close) = rest.find('}') else { break };
        let place = &rest[1..close];
        match (place, n, place.parse::<usize>().ok()) {
            ("n", Some(n), _) => out.push_str(&number(n)),
            (_, _, Some(i)) if i < args.len() => out.push_str(&args[i].to_string()),
            _ => out.push_str(&rest[..=close]),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_can_be_turned_round() {
        assert_eq!(fill("{0} of {1}", None, &[&3, &"seven"]), "3 of seven");
        assert_eq!(fill("{1}: {0}", None, &[&3, &"seven"]), "seven: 3");
        assert_eq!(fill("{n} in {0}", Some(1204), &[&"D:"]), "1,204 in D:");
        // Text that was put in isn't read again, and nothing is lost.
        assert_eq!(fill("{0}{1}", None, &[&"{1}", &"x"]), "{1}x");
        assert_eq!(fill("{2} {", None, &[&"x"]), "{2} {");
    }

    #[test]
    fn languages_have_a_code() {
        for l in Language::ALL {
            assert_eq!(Language::of(l.code()), l);
        }
        assert_eq!(Language::of("xx"), Language::English);
    }
}
