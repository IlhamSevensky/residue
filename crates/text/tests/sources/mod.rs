//! Finds the texts in the sources, for the test that no translation is missing and for
//! `cargo run -p residue-text --example sync`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The crates that write texts which the app shows. The command line stays English.
const CRATES: [&str; 8] = [
    "app",
    "core",
    "scan",
    "quarantine",
    "removal",
    "record",
    "winops",
    "winsys",
];

/// Made-up apps for the preview, and names of kinds that the app has texts of its own for.
const LEFT_OUT: [&str; 3] = [
    "app/src/apps/fake.rs",
    "app/src/tour.rs",
    "core/src/model.rs",
];

/// Labels of one word, which look like any other word in code.
const LABELS: [&str; 1] = ["scan/src/summary.rs"];

/// Single words that a sentence is put together with.
const WORDS: [&str; 3] = ["services", "shortcuts", "fonts"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub english: String,
    pub many: Option<String>,
    /// The files it is in.
    pub files: Vec<String>,
    /// Marked with `tr!`, `trn!` or `@tr`. Other texts may not be meant for people.
    pub marked: bool,
}

/// `crates` in the repository.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the folder of all crates")
        .to_path_buf()
}

pub fn catalogue_file(code: &str) -> PathBuf {
    let lang = Path::new(env!("CARGO_MANIFEST_DIR")).join("lang");
    lang.join(code).join("LC_MESSAGES/residue-app.po")
}

/// Texts in the code that the app never shows, one a line.
pub fn not_shown() -> Vec<String> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("lang/not-shown.txt");
    let text = fs::read_to_string(file).expect("lang/not-shown.txt");
    let lines = text.lines().filter(|l| !l.is_empty());
    lines
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.replace("\\n", "\n"))
        .collect()
}

/// Every text in the sources, the ones of the screens first.
pub fn all() -> Vec<Text> {
    let root = root();
    let mut files = Vec::new();
    collect(&root.join("app/ui"), "slint", &mut files);
    for c in CRATES {
        collect(&root.join(c).join("src"), "rs", &mut files);
    }
    let mut found: Vec<Text> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    for file in files {
        let name = file.strip_prefix(&root).expect("a file in crates");
        let name = name.to_string_lossy().replace('\\', "/");
        if LEFT_OUT.contains(&name.as_str()) {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a source file");
        for t in texts_of(&source.replace("\r\n", "\n"), &name) {
            match at.get(&t.english) {
                Some(&i) => {
                    let known = &mut found[i];
                    known.marked |= t.marked;
                    if known.many.is_none() {
                        known.many = t.many;
                    }
                    if !known.files.contains(&name) {
                        known.files.push(name.clone());
                    }
                }
                None => {
                    at.insert(t.english.clone(), found.len());
                    found.push(t);
                }
            }
        }
    }
    found
}

fn collect(dir: &Path, ending: &str, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).expect("a folder of sources");
    let mut paths: Vec<PathBuf> = entries.map(|e| e.expect("an entry").path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect(&p, ending, out);
        } else if p.extension().is_some_and(|e| e == ending) {
            out.push(p);
        }
    }
}

/// A text between quotes, and where it starts and ends.
struct Literal {
    text: String,
    from: usize,
    to: usize,
}

pub fn texts_of(source: &str, file: &str) -> Vec<Text> {
    let slint = file.ends_with(".slint");
    let source = without_tests(source);
    let mut all = literals(&source).into_iter().peekable();
    let mut out = Vec::new();
    while let Some(l) = all.next() {
        let before = source[..l.from].trim_end();
        let marked = match before.strip_suffix("tr!(") {
            // `include_str!(` ends like that too.
            Some(head) => !head.ends_with(|c: char| c.is_alphanumeric() || c == '_'),
            None => slint && before.ends_with("@tr("),
        };
        // `trn!(count, "{n} item", "{n} items")` and `@tr("{n} item" | "{n} items" % n)`.
        let counts = !slint && follows_count(before);
        let mut many = None;
        if marked && slint && source[l.to..].trim_start().starts_with('|') || counts {
            many = all.next().map(|m| m.text);
        }
        let marked = marked || counts;
        let english = if marked { l.text } else { numbered(&l.text) };
        if !marked && !for_people(&english, file) {
            continue;
        }
        out.push(Text {
            english,
            many,
            files: vec![file.to_string()],
            marked,
        });
    }
    out
}

/// Whether `before` ends inside `trn!(count, `.
fn follows_count(before: &str) -> bool {
    let Some(head) = before.strip_suffix(',') else {
        return false;
    };
    let Some(at) = head.rfind("trn!(") else {
        return false;
    };
    let count = &head[at + 5..];
    let open = |c: char| count.matches(c).count();
    !count.contains([';', '"']) && open('(') == open(')')
}

/// A guess: several words, or a label. What it gets wrong is in `lang/not-shown.txt`.
fn for_people(text: &str, file: &str) -> bool {
    let words = text.split_whitespace();
    let named = |w: &&str| w.chars().filter(|c| c.is_alphabetic()).count() >= 2;
    let label = || LABELS.contains(&file) && text.len() > 2 && text.starts_with(char::is_uppercase);
    // "Service {0}" is a text too.
    let filled = || text.contains("{0}") && text.starts_with(char::is_uppercase);
    let count = words.filter(named).count();
    let sentence = count >= 2 || (count == 1 && filled());
    !text.contains('\\') && (sentence || label() || WORDS.contains(&text))
}

/// `{app} is in {}` as `{0} is in {1}`, without spaces around it.
fn numbered(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text.trim_matches(' ');
    let mut n = 0;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&format!("{{{n}}}"));
        n += 1;
        rest = &rest[open + close + 1..];
    }
    out + rest
}

/// The source without its `#[cfg(test)]` modules.
fn without_tests(source: &str) -> String {
    let mut out = source.to_string();
    while let Some(at) = out.find("\n#[cfg(test)]\nmod ") {
        let end = out[at..].find("\n}\n").map_or(out.len(), |e| at + e + 3);
        out.replace_range(at..end, "\n");
    }
    while let Some(at) = out.find("\n#[cfg(all(test, not(windows)))]\nmod ") {
        let end = out[at..].find("\n}\n").map_or(out.len(), |e| at + e + 3);
        out.replace_range(at..end, "\n");
    }
    out
}

fn literals(s: &str) -> Vec<Literal> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let word = |i: usize| i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
    while i < b.len() {
        let rest = &s.as_bytes()[i..];
        if rest.starts_with(b"//") {
            i += rest.iter().position(|c| *c == b'\n').unwrap_or(rest.len());
        } else if rest.starts_with(b"/*") {
            i += s[i..].find("*/").map_or(rest.len(), |e| e + 2);
        } else if b[i] == b'\'' {
            // A character; else a lifetime.
            let escaped = rest.get(1) == Some(&b'\\');
            let end = match escaped {
                true => rest.iter().skip(3).position(|c| *c == b'\'').map(|e| e + 4),
                false => (rest.get(2) == Some(&b'\'')).then_some(3),
            };
            i += end.unwrap_or(1);
        } else if b[i] == b'r' && !word(i) && is_raw(rest) {
            let hashes = rest[1..].iter().take_while(|c| **c == b'#').count();
            let start = i + 2 + hashes;
            let end = format!("\"{}", "#".repeat(hashes));
            let len = s[start..].find(&end).unwrap_or(s.len() - start);
            let to = (start + len + end.len()).min(s.len());
            out.push(Literal {
                text: s[start..start + len].to_string(),
                from: i,
                to,
            });
            i = to;
        } else if b[i] == b'"' {
            let mut end = i + 1;
            while end < b.len() && b[end] != b'"' {
                end += if b[end] == b'\\' { 2 } else { 1 };
            }
            out.push(Literal {
                text: unescaped(&s[i + 1..end]),
                from: i,
                to: end + 1,
            });
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out
}

fn is_raw(rest: &[u8]) -> bool {
    let after = rest[1..].iter().find(|c| **c != b'#');
    after == Some(&b'"')
}

fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            // A line that goes on in the next one.
            Some('\n') => while chars.next_if(|c| c.is_whitespace()).is_some() {},
            Some(c @ ('"' | '\'' | '\\')) => out.push(c),
            Some(c) => {
                out.push('\\');
                out.push(c);
            }
            None => {}
        }
    }
    out
}
