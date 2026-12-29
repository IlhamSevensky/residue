//! Every text of the app is in every language's file, and nothing else is.

use std::collections::BTreeSet;
use std::fs;

use residue_text::catalogue::parse;
use residue_text::Language;

mod sources;

const HOW: &str = "Run `cargo run -p residue-text --example sync` and translate what it lists, \
                   or add what nobody sees to crates/text/lang/not-shown.txt.";

/// `{0}` and the like, in the order of their numbers.
fn places(text: &str) -> BTreeSet<String> {
    let parts = text.split('{').skip(1);
    parts
        .filter_map(|p| p.split_once('}').map(|(name, _)| name.to_string()))
        .collect()
}

fn needed() -> Vec<sources::Text> {
    let not_shown = sources::not_shown();
    let all = sources::all().into_iter();
    all.filter(|t| t.marked || !not_shown.contains(&t.english))
        .collect()
}

#[test]
fn every_text_is_in_every_language() {
    let needed = needed();
    assert!(needed.len() > 500, "the sources weren't read");
    for language in Language::ALL {
        if language == Language::English {
            continue;
        }
        let file = fs::read_to_string(sources::catalogue_file(language.code())).unwrap();
        let known = parse(&file);
        let translated = |t: &sources::Text| {
            let mut same = known.iter().filter(|e| e.english == t.english);
            same.any(|e| e.many == t.many && !e.text.trim().is_empty())
        };
        let missing: Vec<String> = needed
            .iter()
            .filter(|t| !translated(t))
            .map(|t| format!("{}: {:?}", t.files[0], t.english))
            .collect();
        let name = language.name();
        assert!(
            missing.is_empty(),
            "{name} has no text for:\n{}\n{HOW}",
            missing.join("\n")
        );
        let gone: Vec<&str> = known
            .iter()
            .filter(|e| !needed.iter().any(|t| t.english == e.english))
            .map(|e| e.english.as_str())
            .collect();
        assert!(gone.is_empty(), "{name} still has: {gone:#?}\n{HOW}");
    }
}

#[test]
fn a_translation_has_the_same_places() {
    for language in Language::ALL {
        if language == Language::English {
            continue;
        }
        let file = fs::read_to_string(sources::catalogue_file(language.code())).unwrap();
        for e in parse(&file) {
            let mut english = places(&e.english);
            english.extend(e.many.iter().flat_map(|m| places(m)));
            assert_eq!(places(&e.text), english, "{:?}", e.english);
            for i in &e.inner {
                assert!(english.contains(&i.to_string()), "{:?}", e.english);
            }
            // The end of a sentence is one in every language, or texts run together.
            let end = |t: &str| t.chars().last().filter(|c| ".?…:".contains(*c));
            assert_eq!(end(&e.text), end(&e.english), "{:?}", e.english);
        }
    }
}

#[test]
fn what_is_not_shown_is_in_the_code() {
    let all = sources::all();
    for t in sources::not_shown() {
        let there = all.iter().any(|a| a.english == t && !a.marked);
        assert!(
            there,
            "{t:?} is in lang/not-shown.txt, but not in the code any more"
        );
    }
}

#[test]
fn texts_are_found_in_the_sources() {
    let rust = r##"
        // tr!("not this")
        let a = tr!("Can't restore \"{0}\"", name);
        let b = trn!(f(a, b).len(), "{n} item in {0}", "{n} items in {0}", place);
        let c = format!("{app} holds {} of them", n);
        let d = (include_str!("../a b.txt"), 'x', '"', r"C:\Program Files", "one");
        #[cfg(test)]
"##;
    let found = sources::texts_of(rust, "app/src/a.rs");
    let texts: Vec<_> = found
        .iter()
        .map(|t| (t.english.as_str(), t.many.as_deref(), t.marked))
        .collect();
    assert_eq!(
        texts,
        [
            ("Can't restore \"{0}\"", None, true),
            ("{n} item in {0}", Some("{n} items in {0}"), true),
            ("{0} holds {1} of them", None, false),
        ]
    );
    let slint =
        r#"Text { text: @tr("{n} app" | "{n} apps" % n); } Label { text: "No mark here"; }"#;
    let found = sources::texts_of(slint, "app/ui/a.slint");
    assert_eq!(found[0].many.as_deref(), Some("{n} apps"));
    assert!(!found[1].marked);
}

/// Residue often runs as administrator, and what the toolkit opens gets the same rights. So
/// every page is opened by Residue's own code, and the one part of the toolkit that opens
/// one lies under something that takes the clicks.
#[test]
fn the_toolkit_opens_nothing_itself() {
    let mut badges = 0;
    for file in fs::read_dir(sources::root().join("app/ui")).unwrap() {
        let text = fs::read_to_string(file.unwrap().path()).unwrap();
        assert!(!text.contains("open-url"));
        for (at, _) in text.match_indices("AboutSlint {") {
            badges += 1;
            let next = text[at..].lines().nth(1).unwrap();
            assert_eq!(next.trim(), "TouchArea {");
        }
    }
    assert_eq!(badges, 1);
}
