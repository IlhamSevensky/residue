//! Shows a sentence that another crate wrote in English, in the language of the app.
//!
//! The catalogue has the sentence as it is in the code, with `{0}` for what was filled in.
//! So the translation is found by comparing the parts between the places. A sentence that
//! isn't known, such as a message of Windows, stays as it is.

use std::sync::OnceLock;

use crate::catalogue::{of, Catalogue, Entry};
use crate::format::again;
use crate::{fill, language, Language};

/// A sentence with places, cut at them.
struct Pattern {
    /// What stands before, between and after the places: always one more than places.
    parts: Vec<String>,
    entry: usize,
}

/// Sentences with the most words of their own come first: the first that fits is the best.
fn patterns(all: &'static Catalogue, language: Language) -> &'static [Pattern] {
    static INDONESIAN: OnceLock<Vec<Pattern>> = OnceLock::new();
    let of_this = match language {
        Language::English => return &[],
        Language::Indonesian => &INDONESIAN,
    };
    of_this.get_or_init(|| {
        let known = all.entries.iter().enumerate();
        let mut out: Vec<Pattern> = known.filter_map(|(i, e)| pattern(e, i)).collect();
        out.sort_by_key(|p| std::cmp::Reverse(p.parts.iter().map(String::len).sum::<usize>()));
        out
    })
}

fn pattern(e: &Entry, entry: usize) -> Option<Pattern> {
    if !e.from_below {
        return None;
    }
    let mut parts = Vec::new();
    let mut rest = e.english.as_str();
    while let Some(open) = rest.find('{') {
        let close = open + rest[open..].find('}')?;
        // Places are numbered in the order in which they stand.
        if rest[open + 1..close].parse() != Ok(parts.len()) {
            return None;
        }
        parts.push(rest[..open].to_string());
        rest = &rest[close + 1..];
    }
    // "{0}: {1}" fits nearly everything, so it says nothing.
    let own = parts.iter().map(String::as_str).chain([rest]);
    let letters = own.flat_map(str::chars).filter(|c| c.is_alphabetic());
    let enough = letters.count() >= 5;
    if parts.is_empty() || !enough {
        return None;
    }
    parts.push(rest.to_string());
    Some(Pattern { parts, entry })
}

impl Pattern {
    /// What stands in the places, when the sentence is this one.
    fn fits<'a>(&self, sentence: &'a str) -> Option<Vec<&'a str>> {
        let (first, more) = self.parts.split_first()?;
        let (last, between) = more.split_last()?;
        let mut rest = sentence.strip_prefix(first.as_str())?;
        rest = rest.strip_suffix(last.as_str())?;
        let mut found = Vec::with_capacity(more.len());
        for part in between {
            // Two places next to each other can't be told apart.
            let at = rest.find(part.as_str()).filter(|_| !part.is_empty())?;
            found.push(&rest[..at]);
            rest = &rest[at + part.len()..];
        }
        found.push(rest);
        found.iter().all(|f| !f.is_empty()).then_some(found)
    }
}

/// A sentence, or several with a space between them, in the language of the app.
pub fn show(english: &str) -> String {
    let language = language();
    let Some(all) = of(language) else {
        return english.to_string();
    };
    let patterns = patterns(all, language);
    sentence(all, patterns, english, false)
        .or_else(|| several(all, patterns, english))
        .or_else(|| sentence(all, patterns, english, true))
        .unwrap_or_else(|| again(english))
}

/// `long`: what was filled in can be more than one sentence itself.
fn sentence(all: &Catalogue, patterns: &[Pattern], english: &str, long: bool) -> Option<String> {
    if let Some(e) = all.entry(english) {
        return Some(e.text.clone());
    }
    patterns.iter().find_map(|p| {
        let found = p.fits(english)?;
        let e = &all.entries[p.entry];
        let inner = |i: usize| e.inner.contains(&i);
        let odd = |(i, f): (usize, &&str)| !inner(i) && f.contains(". ");
        if !long && found.iter().enumerate().any(odd) {
            return None;
        }
        let shown: Vec<String> = found
            .iter()
            .enumerate()
            .map(|(i, f)| if inner(i) { show(f) } else { again(f) })
            .collect();
        let args: Vec<&dyn std::fmt::Display> = shown.iter().map(|s| s as _).collect();
        Some(fill(&e.text, None, &args))
    })
}

/// The longest beginning that is a known sentence, and then the rest.
fn several(all: &Catalogue, patterns: &[Pattern], english: &str) -> Option<String> {
    let ends: Vec<usize> = english.match_indices(". ").map(|(i, _)| i + 1).collect();
    ends.into_iter().rev().find_map(|end| {
        let first = sentence(all, patterns, &english[..end], false)?;
        Some(format!("{first} {}", show(&english[end + 1..])))
    })
}
