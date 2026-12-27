//! Things that are one decision for the person, shown as one line: the file extensions that
//! only the removed app opened.

use residue_core::paths::file_name;
use residue_core::protect::{trace, Trace};
use residue_core::Target;
use residue_text::{tr, trn};

fn is_extension(t: &Target) -> bool {
    trace(t) == Some(Trace::Extension)
}

/// The lines of a list, each with the places of its things in the list. `same` says whether
/// two extensions may share a line.
pub fn lines<T>(
    all: &[T],
    target: impl Fn(&T) -> &Target,
    same: impl Fn(&T, &T) -> bool,
) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, t) in all.iter().enumerate() {
        let shared = out.iter_mut().find(|line| {
            let first = &all[line[0]];
            is_extension(target(t)) && is_extension(target(first)) && same(first, t)
        });
        match shared {
            Some(line) => line.push(i),
            None => out.push(vec![i]),
        }
    }
    out
}

/// How many lines a list has.
pub fn count<'a>(targets: impl Iterator<Item = &'a Target>) -> usize {
    let all: Vec<&Target> = targets.collect();
    lines(&all, |t| t, |_, _| true).len()
}

/// "67 file extensions" and "abr  avif  bmp", for a line of more than one thing.
pub fn words<'a>(targets: impl Iterator<Item = &'a Target>) -> Option<(String, String)> {
    let mut names: Vec<String> = targets
        .filter_map(|t| match t {
            Target::RegKey { key, .. } if is_extension(t) => {
                Some(file_name(key).trim_start_matches('.').to_lowercase())
            }
            _ => None,
        })
        .collect();
    let count = names.len();
    names.sort();
    // One extension can be kept for everyone and for the user.
    names.dedup();
    (count > 1).then(|| {
        let title = trn!(names.len(), "{n} file extension", "{n} file extensions");
        (title, names.join("  "))
    })
}

/// What the line says under its title.
pub fn only(app: &str) -> String {
    tr!("Only {0} opened these files", app)
}

/// Why they are listed.
pub fn why() -> String {
    tr!("No other app opens these files, and Windows doesn't know them by itself. Your files with these extensions stay where they are.")
}

#[cfg(test)]
mod tests {
    use residue_core::{Hive, RegView};

    use super::*;

    fn key(hive: Hive, name: &str) -> Target {
        Target::RegKey {
            hive,
            view: RegView::Native64,
            key: format!(r"Software\Classes\{name}"),
        }
    }

    #[test]
    fn only_extensions_share_a_line_and_each_is_counted_once() {
        let all = [
            key(Hive::LocalMachine, ".zeph"),
            key(Hive::LocalMachine, "Zephyrnote.Document"),
            key(Hive::CurrentUser, ".zeph"),
            key(Hive::LocalMachine, ".Zar"),
            key(Hive::LocalMachine, "Zephyrnote.Archive"),
        ];
        let folded = lines(&all, |t| t, |_, _| true);
        assert_eq!(folded, [vec![0, 2, 3], vec![1], vec![4]]);
        assert_eq!(count(all.iter()), 3);
        let words_of = |line: &[usize]| words(line.iter().map(|&i| &all[i]));
        let (title, names) = words_of(&folded[0]).expect("more than one");
        assert_eq!(
            (title.as_str(), names.as_str()),
            ("2 file extensions", "zar  zeph")
        );
        assert_eq!(words_of(&folded[1]), None);
        // What may not go together stays apart.
        assert_eq!(lines(&all, |t| t, |_, _| false).len(), 5);
    }
}
