//! Brings the languages' files in line with the sources: adds new texts without a
//! translation and takes out the ones that are gone. Then translate what it lists.

use std::fs;

use residue_text::catalogue::{parse, Entry};
use residue_text::Language;

#[path = "../tests/sources/mod.rs"]
mod sources;

fn quoted(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", text.replace('\n', "\\n").replace('\t', "\\t"))
}

fn main() {
    let not_shown = sources::not_shown();
    let shown = |t: &sources::Text| t.marked || !not_shown.contains(&t.english);
    let texts: Vec<_> = sources::all().into_iter().filter(shown).collect();
    for language in Language::ALL {
        if language == Language::English {
            continue;
        }
        let path = sources::catalogue_file(language.code());
        let old = fs::read_to_string(&path).expect("the language's file");
        let known: Vec<Entry> = parse(&old);
        let header = old.split("\n\n").next().unwrap_or_default().trim_end();
        let mut new = format!("{header}\n");
        let mut missing = 0;
        for t in &texts {
            let mine = known.iter().find(|e| e.english == t.english);
            let translated = mine.map_or("", |e| &e.text);
            new.push('\n');
            if let Some(e) = mine.filter(|e| !e.inner.is_empty()) {
                let places: Vec<_> = e.inner.iter().map(|i| format!("{{{i}}}")).collect();
                new.push_str(&format!("#. translate {}\n", places.join(" ")));
            }
            for f in &t.files {
                new.push_str(&format!("#: {f}\n"));
            }
            new.push_str(&format!("msgid {}\n", quoted(&t.english)));
            match &t.many {
                Some(m) => new.push_str(&format!(
                    "msgid_plural {}\nmsgstr[0] {}\n",
                    quoted(m),
                    quoted(translated)
                )),
                None => new.push_str(&format!("msgstr {}\n", quoted(translated))),
            }
            if translated.is_empty() {
                missing += 1;
                println!("{}: {:?}", t.files[0], t.english);
            }
        }
        for e in known {
            if !texts.iter().any(|t| t.english == e.english) {
                println!("taken out: {:?} = {:?}", e.english, e.text);
            }
        }
        fs::write(&path, new).expect("the language's file");
        println!("{}: {missing} to translate", language.name());
    }
}
