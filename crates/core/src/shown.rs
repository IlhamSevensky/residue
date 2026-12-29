//! Names from this PC, made safe to show.
//!
//! Any program can choose a name that looks like something else on the screen: with
//! characters that turn the direction of the text around, that take no room, or that move
//! the cursor of a terminal. Such characters are shown as what they are.

/// Longer names don't help anyone, and take long to lay out.
const MOST: usize = 600;
const END: usize = 200;

/// Whether a character does something else than being seen.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{2800}'
            | '\u{3164}' | '\u{ffa0}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180d}'
            | '\u{180f}' | '\u{fe00}'..='\u{fe0d}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0100}'..='\u{e01ef}')
}

/// JSON as a command prints it: the same text for whoever reads it, with no character that
/// a terminal does something else with.
pub fn printed_json(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c != '\n' && is_hidden(c) {
            true => (c.encode_utf16(&mut [0; 2]).iter()).for_each(|u| {
                out.push_str(&format!("\\u{u:04x}"));
            }),
            false => out.push(c),
        }
    }
    out
}

/// One name, path or sentence, as it can be shown.
pub fn shown(text: &str) -> String {
    let seen = visible(text, is_hidden);
    let length = seen.chars().count();
    if length <= MOST {
        return seen;
    }
    let start: String = seen.chars().take(MOST - END).collect();
    let end: String = seen.chars().skip(length - END).collect();
    format!("{start} … {end}")
}

/// What a command prints, whose own line breaks stay.
pub fn printed(text: &str) -> String {
    visible(text, |c| c != '\n' && is_hidden(c))
}

fn visible(text: &str, hidden: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match hidden(c) {
            true => out.push_str(&format!("[U+{:04X}]", c as u32)),
            false => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_that_hide_something_are_seen() {
        let odd = "Orbit\u{202e}exe.txt\r\u{1b}[2J\n\u{200b}";
        let want = "Orbit[U+202E]exe.txt[U+000D][U+001B][2J";
        assert_eq!(shown(odd), format!("{want}[U+000A][U+200B]"));
        assert_eq!(printed(odd), format!("{want}\n[U+200B]"));
        for plain in ["Zephyr Notes", "ไทย", "مدار", "Órbita 2 – β", "軌道", ""] {
            assert_eq!(shown(plain), plain);
        }
    }

    #[test]
    fn json_stays_the_same_text() {
        let name = "Zephyr\u{9b}2J \u{202e}\u{e0101} é";
        let json = printed_json(&serde_json::to_string_pretty(&[name]).unwrap());
        assert!(!json.chars().any(|c| c != '\n' && is_hidden(c)), "{json}");
        assert_eq!(serde_json::from_str::<Vec<String>>(&json).unwrap(), [name]);
    }

    #[test]
    fn long_names_keep_their_start_and_their_end() {
        let long = format!(r"C:\{}\orbit.exe", "é".repeat(30_000));
        let s = shown(&long);
        assert!(s.starts_with(r"C:\é") && s.ends_with(r"é\orbit.exe"));
        assert!(s.chars().count() <= MOST + 3);
    }
}
