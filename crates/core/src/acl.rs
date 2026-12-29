//! Reads the permissions of a folder in Windows' text form, to tell whether someone
//! who isn't an administrator could swap a folder inside it.

/// Who may change anything anyway: administrators, Windows itself, and its installer.
const TRUSTED: &[&str] = &[
    "BA",
    "SY",
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];

const DELETE: u32 = 0x1_0000;
const DELETE_CHILD: u32 = 0x40;
const WRITE_DAC: u32 = 0x4_0000;
const WRITE_OWNER: u32 = 0x8_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
/// Writing in a file, or making one in a folder.
const WRITE_DATA: u32 = 0x2;
/// Adding to a file, or making a folder in a folder.
const APPEND_DATA: u32 = 0x4;

/// Whether someone other than an administrator could rename or replace a folder
/// directly inside the folder with these permissions, or that folder itself.
/// `is_drive` for the top folder of a drive, which can't be renamed. Anything that
/// can't be read counts as yes.
pub fn others_can_swap(sddl: &str, is_drive: bool) -> bool {
    others_can_swap_but(sddl, is_drive, None)
}

/// The same, where one account (`own`, its identifier) counts as little as an administrator.
pub fn others_can_swap_but(sddl: &str, is_drive: bool, own: Option<&str>) -> bool {
    let mut bad = WRITE_DAC | WRITE_OWNER | DELETE_CHILD | GENERIC_ALL;
    if !is_drive {
        bad |= DELETE;
    }
    others_may(sddl, bad, own)
}

/// Whether someone other than an administrator could change the file with these
/// permissions, or put something in the folder. Anything that can't be read counts as yes.
pub fn others_can_write(sddl: &str) -> bool {
    others_can_write_but(sddl, None)
}

/// The same, where one account (`own`, its identifier) counts as little as an administrator.
pub fn others_can_write_but(sddl: &str, own: Option<&str>) -> bool {
    let write = WRITE_DATA | APPEND_DATA | GENERIC_WRITE | GENERIC_ALL;
    others_may(
        sddl,
        write | WRITE_DAC | WRITE_OWNER | DELETE_CHILD | DELETE,
        own,
    )
}

/// Whether someone other than an administrator owns it or has one of these rights.
fn others_may(sddl: &str, bad: u32, own: Option<&str>) -> bool {
    let is_trusted = |who: &str| is_trusted(who) || own.is_some_and(|own| is_account(who, own));
    let Some((head, dacl)) = sddl.split_once("D:") else {
        return true;
    };
    let owner = head
        .strip_prefix("O:")
        .map(|o| o.split("G:").next().unwrap_or(o));
    // An owner may always change the permissions.
    if !owner.is_some_and(is_trusted) || dacl.contains("NO_ACCESS_CONTROL") {
        return true;
    }
    // An empty list lets nobody in but the owner; otherwise, whether any entry lets someone
    // other than an administrator in.
    aces(dacl).any(|e| {
        let parts: Vec<&str> = e.split(';').collect();
        let [kind, flags, rights, _, _, who, ..] = parts.as_slice() else {
            return true;
        };
        let only_below = pairs(flags).any(|f| f == "IO");
        if *kind == "D" || only_below || is_trusted(who) {
            return false;
        }
        mask(rights).is_none_or(|m| m & bad != 0)
    })
}

/// The body of each top-level entry in a list: the text between one `(` and its matching `)`.
/// A quoted literal in a conditional entry is opaque, so parentheses, semicolons, or even an
/// `S:(` inside it neither split an entry nor cut the list short. Reading these as plain text,
/// by splitting on `(` and `)`, let a crafted condition hide a later entry that lets everyone
/// in. Audit entries of a trailing `S:` list are yielded too; they grant nobody access, so an
/// allow list rejects them and a change check only ever reads them as "someone else might".
fn aces(dacl: &str) -> impl Iterator<Item = &str> {
    let b = dacl.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() && b[i] != b'(' {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        let start = i + 1;
        let mut depth = 0u32;
        let mut quoted = false;
        while i < b.len() {
            match b[i] {
                b'"' => quoted = !quoted,
                b'(' if !quoted => depth += 1,
                b')' if !quoted => {
                    depth -= 1;
                    if depth == 0 {
                        let body = &dacl[start..i];
                        i += 1;
                        return Some(body);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    })
}

/// Windows writes its first administrator, whose identifier ends with 500, as `LA`.
fn is_account(who: &str, own: &str) -> bool {
    who.eq_ignore_ascii_case(own)
        || who == "LA" && own.starts_with("S-1-5-21-") && own.ends_with("-500")
}

fn is_trusted(who: &str) -> bool {
    TRUSTED.iter().any(|t| who.eq_ignore_ascii_case(t))
}

fn pairs(text: &str) -> impl Iterator<Item = &str> {
    (0..text.len())
        .step_by(2)
        .filter_map(|i| text.get(i..i + 2))
}

/// Who is let in, and with which rights. `None` for a list that says anything more than
/// that, such as a refusal.
pub fn allow_list(sddl: &str) -> Option<Vec<(String, u32)>> {
    let (_, dacl) = sddl.split_once("D:")?;
    dacl.find('(')?;
    aces(dacl)
        .map(|e| {
            let parts: Vec<&str> = e.split(';').collect();
            match parts.as_slice() {
                ["A", "", rights, "", "", who] => Some((who.to_string(), mask(rights)?)),
                _ => None,
            }
        })
        .collect()
}

/// The rights as bits, from a number or from two-letter names.
fn mask(rights: &str) -> Option<u32> {
    if let Some(hex) = rights.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).ok();
    }
    if !rights.len().is_multiple_of(2) {
        return None;
    }
    let mut out = 0;
    for name in pairs(rights) {
        out |= match name {
            "GA" => GENERIC_ALL,
            "GR" => 0x8000_0000,
            "GW" => 0x4000_0000,
            "GX" => 0x2000_0000,
            "FA" => 0x1F_01FF,
            "FR" => 0x12_0089,
            "FW" => 0x12_0116,
            "FX" => 0x12_00A0,
            "KA" => 0xF_003F,
            "KR" | "KX" => 0x2_0019,
            "KW" => 0x2_0006,
            "SD" => DELETE,
            "RC" => 0x2_0000,
            "WD" => WRITE_DAC,
            "WO" => WRITE_OWNER,
            "CC" => 0x1,
            "DC" => 0x2,
            "LC" => 0x4,
            "SW" => 0x8,
            "RP" => 0x10,
            "WP" => 0x20,
            "DT" => DELETE_CHILD,
            "LO" => 0x80,
            "CR" => 0x100,
            _ => return None,
        };
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_let_in() {
        let list = |s| allow_list(s);
        let all = [("SY".to_string(), 0x12_0fff), ("S-1-5-80-1".into(), 0x80)];
        let text = "D:(A;;0x120fff;;;SY)(A;;0x80;;;S-1-5-80-1)";
        assert_eq!(list(text), Some(all.to_vec()));
        let letters = list("O:SYG:SYD:P(A;;CCLO;;;BA)");
        assert_eq!(letters, Some(vec![("BA".into(), 0x81)]));
        for odd in [
            "",
            "D:",
            "D:NO_ACCESS_CONTROL",
            "D:(D;;0x80;;;BU)",
            "D:(A;OICI;0x80;;;BU)",
            "D:(A;;XX;;;BU)",
            "D:(A;;0x80;;;BU)S:(AU;SA;0x80;;;WD)",
        ] {
            assert_eq!(list(odd), None, "{odd}");
        }
    }

    #[test]
    fn who_can_change_a_file() {
        // A registry key.
        let key = "O:BAG:SYD:AI(A;CIID;KA;;;BA)(A;CIID;KR;;;BU)";
        assert!(!others_can_write(key));
        assert!(others_can_write(&key.replace("KR", "KW")));
        let ti = TRUSTED[4];
        let locked = format!("O:{ti}G:{ti}D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)");
        assert!(!others_can_write(&locked));
        for more in [
            "(A;;FA;;;AU)",
            "(A;;0x1301bf;;;BU)",
            "(A;;DC;;;BU)",
            "(A;;LC;;;BU)",
        ] {
            assert!(others_can_write(&format!("{locked}{more}")), "{more}");
        }
        // What applies only to things inside says nothing about this one.
        assert!(!others_can_write(&format!("{locked}(A;OICIIO;GA;;;CO)")));
        assert!(others_can_write(
            &locked.replace(&format!("O:{ti}"), "O:S-1-5-21-1-2-3-1001")
        ));
        assert!(others_can_write(""));
    }

    /// A conditional entry's quoted text can hold parentheses, semicolons and an `S:(` of its
    /// own. Reading the list as plain text let such text hide a later entry that lets everyone
    /// write. Each entry must be read between balanced parentheses, with the quoted text left
    /// whole, so the real `Everyone` grant is still seen.
    #[test]
    fn a_conditional_entry_cannot_hide_a_later_one() {
        let ti = TRUSTED[4];
        let hidden = format!(
            r#"O:{ti}G:{ti}D:(A;;FA;;;SY)(XA;;FR;;;WD;(@User.x=="A;;FA;;;SYS:("))(A;;FA;;;BU)"#
        );
        assert!(others_can_write(&hidden), "{hidden}");
        assert!(others_can_swap(&hidden, false), "{hidden}");
        // The condition alone, granting only read to everyone, still lets nobody write.
        let read_only = format!(r#"O:{ti}G:{ti}D:(A;;FA;;;SY)(XA;;FR;;;WD;(@User.x=="y);("))"#);
        assert!(!others_can_write(&read_only), "{read_only}");
        // A list is not cut short by an `S:(` inside a condition; the trailing grant is read.
        let after = format!(r#"O:{ti}G:{ti}D:(XA;;FA;;;WD;(@x=="S:("))"#);
        assert!(others_can_write(&after), "{after}");
    }

    /// What the person can change is no matter for what only they start.
    #[test]
    fn who_else_can_change_it() {
        let ann = "S-1-5-21-1-2-3-1001";
        let hers = format!("O:{ann}G:{ann}D:(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;FA;;;{ann})");
        assert!(others_can_write(&hers) && others_can_swap(&hers, false));
        assert!(!others_can_write_but(&hers, Some(ann)));
        assert!(!others_can_swap_but(&hers, false, Some(ann)));
        assert!(others_can_write_but(&hers, Some("S-1-5-21-1-2-3-1002")));
        assert!(others_can_write_but(
            &format!("{hers}(A;;FA;;;BU)"),
            Some(ann)
        ));
        let first = "O:LAG:LAD:(A;;FA;;;LA)";
        assert!(!others_can_write_but(first, Some("S-1-5-21-1-2-3-500")));
        assert!(others_can_write_but(first, Some(ann)));
    }

    #[test]
    fn who_can_swap_a_folder() {
        // Program Files, the top of C:, and the top of a freshly formatted drive.
        let ti = TRUSTED[4];
        let program_files = format!(
            "O:{ti}G:{ti}D:PAI(A;;FA;;;{ti})(A;CIIO;GA;;;{ti})(A;;0x1301bf;;;SY)(A;OICIIO;GA;;;SY)(A;;0x1301bf;;;BA)(A;OICIIO;GA;;;BA)(A;;0x1200a9;;;BU)(A;OICIIO;GXGR;;;BU)(A;OICIIO;GA;;;CO)(A;;0x1200a9;;;AC)(A;OICIIO;GXGR;;;AC)"
        );
        assert!(!others_can_swap(&program_files, false));
        let c = format!("O:{ti}G:{ti}D:PAI(A;;LC;;;AU)(A;OICIIO;SDGXGWGR;;;AU)(A;;FA;;;SY)(A;OICIIO;GA;;;SY)(A;OICIIO;GA;;;BA)(A;;FA;;;BA)(A;OICI;0x1200a9;;;BU)");
        assert!(!others_can_swap(&c, true));
        let d = "O:BAG:SYD:AI(A;;FA;;;BA)(A;OICIIO;GA;;;BA)(A;;0x1301bf;;;AU)(A;OICIIO;SDGXGWGR;;;AU)(A;;0x1200a9;;;BU)";
        assert!(!others_can_swap(d, true));
        // A folder that someone made there: anyone may rename it.
        assert!(others_can_swap(d, false));
        let made =
            "O:S-1-5-21-1-2-3-1001G:S-1-5-21-1-2-3-513D:AI(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)";
        assert!(others_can_swap(made, false));
        assert!(others_can_swap("O:BAG:BAD:AI(A;ID;0x1301bf;;;AU)", false));
        assert!(others_can_swap("O:BAG:BAD:AI(A;OICI;FA;;;WD)", true));
        assert!(others_can_swap("O:BAG:BAD:AI(A;;DT;;;BU)", true));
        assert!(others_can_swap("O:BAG:BAD:AI(A;;WDWO;;;BU)", true));
        // A refusal and what only counts further down don't matter.
        let ok = "O:BAG:BAD:AI(D;;FA;;;BU)(A;OICIIO;GA;;;WD)(A;;FRFX;;;WD)";
        assert!(!others_can_swap(ok, false));
        for odd in [
            "",
            "O:BAG:BA",
            "O:BAG:BAD:NO_ACCESS_CONTROL",
            "O:BAG:BAD:(A;;??;;;WD)",
        ] {
            assert!(others_can_swap(odd, false), "{odd}");
        }
    }
}
