//! The texts of one language, from its `.po` file, which is a part of the program.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::Language;

/// One text and what it is in the other language.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The English text, for one when it counts.
    pub english: String,
    /// The English text for more than one.
    pub many: Option<String>,
    pub text: String,
    /// The places whose own words are translated too: `#. translate {0}`.
    pub inner: Vec<usize>,
    /// Written by another crate than the app, so [`crate::show`] meets it filled in.
    pub from_below: bool,
}

#[derive(Debug, Default)]
pub struct Catalogue {
    pub entries: Vec<Entry>,
    by_english: HashMap<String, usize>,
}

impl Catalogue {
    pub fn parse(po: &str) -> Self {
        let mut all = Catalogue::default();
        for e in parse(po).into_iter().filter(|e| !e.text.is_empty()) {
            let at = all.entries.len();
            all.by_english.insert(e.english.clone(), at);
            all.entries.push(e);
        }
        all
    }

    pub fn entry(&self, english: &str) -> Option<&Entry> {
        self.by_english.get(english).map(|i| &self.entries[*i])
    }
}

/// `None` for English, whose texts are in the code.
pub fn of(language: Language) -> Option<&'static Catalogue> {
    static INDONESIAN: OnceLock<Catalogue> = OnceLock::new();
    match language {
        Language::English => None,
        Language::Indonesian => Some(INDONESIAN.get_or_init(|| {
            Catalogue::parse(include_str!("../lang/id/LC_MESSAGES/residue-app.po"))
        })),
    }
}

/// Reads the parts of the format that our files use: `msgid`, `msgid_plural`, `msgstr`,
/// `msgstr[0]`, texts over several lines, and comments.
pub fn parse(po: &str) -> Vec<Entry> {
    enum In {
        Nothing,
        English,
        Many,
        Text,
    }
    let mut all = Vec::new();
    let mut e = Entry::default();
    let mut at = In::Nothing;
    for line in po.lines().map(str::trim).chain([""]) {
        if line.is_empty() {
            let done = std::mem::take(&mut e);
            // The first entry has no English text and says how the file is written.
            if !done.english.is_empty() {
                all.push(done);
            }
            at = In::Nothing;
            continue;
        }
        if let Some(note) = line.strip_prefix("#.") {
            if let Some(places) = note.trim().strip_prefix("translate ") {
                let number = |p: &str| p.trim_matches(['{', '}']).parse().ok();
                e.inner = places.split_whitespace().filter_map(number).collect();
            }
        }
        if let Some(file) = line.strip_prefix("#: ") {
            e.from_below |= !file.starts_with("app/");
        }
        if line.starts_with('#') {
            continue;
        }
        let (word, quoted) = match line.split_once(' ') {
            Some((w, q)) if !line.starts_with('"') => (w, q),
            _ => ("", line),
        };
        match word {
            "msgid" => at = In::English,
            "msgid_plural" => at = In::Many,
            "msgstr" | "msgstr[0]" => at = In::Text,
            "" => {}
            _ => at = In::Nothing,
        }
        let part = unquote(quoted);
        match at {
            In::Nothing => {}
            In::English => e.english.push_str(&part),
            In::Many => e.many.get_or_insert_default().push_str(&part),
            In::Text => e.text.push_str(&part),
        }
    }
    all
}

fn unquote(quoted: &str) -> String {
    let inner = quoted.trim().strip_prefix('"');
    let inner = inner.and_then(|q| q.strip_suffix('"')).unwrap_or_default();
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(c) => out.push(c),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_file() {
        let po = r#"
msgid ""
msgstr "Language: id\n"

#: crates/app/ui/app.slint
msgid "Scan"
msgstr "Pindai"

#. translate {0} {2}
msgid "In "
"two \"parts\"\n"
msgstr "Dalam dua "
"\"bagian\"\n"

msgid "{n} item"
msgid_plural "{n} items"
msgstr[0] "{n} item"

msgid "Not yet"
msgstr ""
"#;
        let all = Catalogue::parse(po);
        assert_eq!(all.entry("Scan").unwrap().text, "Pindai");
        let two = all.entry("In two \"parts\"\n").unwrap();
        assert_eq!(two.text, "Dalam dua \"bagian\"\n");
        assert_eq!(two.inner, [0, 2]);
        let n = all.entry("{n} item").unwrap();
        assert_eq!(n.many.as_deref(), Some("{n} items"));
        assert!(all.entry("Not yet").is_none());
        assert_eq!(all.entries.len(), 3);
    }
}
