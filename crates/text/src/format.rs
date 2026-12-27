//! Numbers, sizes and dates as the language writes them.

use crate::{language, Language};

/// `1,204` or `1.204`
pub fn number(n: u64) -> String {
    let digits = n.to_string();
    let mark = match language() {
        Language::English => ',',
        Language::Indonesian => '.',
    };
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(d);
    }
    out
}

/// `1.1 GB` or `1,1 GB`
pub fn bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    let b = n as f64;
    if b >= KB * KB * KB {
        decimal(&format!("{:.1} GB", b / (KB * KB * KB)))
    } else if b >= KB * KB {
        format!("{:.0} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{n} B")
    }
}

/// An English number with a point, with this language's mark.
fn decimal(english: &str) -> String {
    match language() {
        Language::English => english.to_string(),
        Language::Indonesian => english.replace('.', ","),
    }
}

/// `26 Dec 2026` or `26 Des 2026`
pub fn day(y: u16, m: u16, d: u16) -> String {
    const ENGLISH: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const INDONESIAN: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
    ];
    let months = match language() {
        Language::English => ENGLISH,
        Language::Indonesian => INDONESIAN,
    };
    let month = months
        .get(usize::from(m).wrapping_sub(1))
        .copied()
        .unwrap_or("?");
    format!("{d} {month} {y}")
}

/// A size or a day inside an English sentence, as this language writes it. Anything else
/// stays as it is.
pub(crate) fn again(part: &str) -> String {
    if let Some((n, unit)) = part.split_once(' ') {
        let is_number = !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '.');
        if is_number && matches!(unit, "GB" | "MB" | "KB" | "B") {
            return decimal(part);
        }
    }
    let date: Vec<&str> = part.split('-').collect();
    if let [y, m, d] = date[..] {
        let digits = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_digit());
        if digits(y, 4) && digits(m, 2) && digits(d, 2) {
            let n = |s: &str| s.parse().unwrap_or(0);
            return day(n(y), n(m), n(d));
        }
    }
    part.to_string()
}
