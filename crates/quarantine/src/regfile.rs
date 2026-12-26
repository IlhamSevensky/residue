//! A `.reg` copy of a saved key, so it can be put back by hand with Windows'
//! own Registry Editor even without Residue.

use std::fmt::Write;

use crate::manifest::{KeySnapshot, ValueSnapshot};

/// The text of a `.reg` file that recreates `key` at `full_path`
/// (`HKEY_CURRENT_USER\Software\...`). Write it as UTF-16 with a byte order mark.
pub fn reg_file(full_path: &str, key: &KeySnapshot) -> String {
    let mut out = String::from("Windows Registry Editor Version 5.00\r\n");
    section(&mut out, full_path, key);
    out
}

fn section(out: &mut String, path: &str, key: &KeySnapshot) {
    let _ = write!(out, "\r\n[{path}]\r\n");
    for v in &key.values {
        value(out, v);
    }
    for k in &key.keys {
        section(out, &format!("{path}\\{}", k.name), k);
    }
}

fn value(out: &mut String, v: &ValueSnapshot) {
    if v.name.is_empty() {
        out.push('@');
    } else {
        let name = v.name.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = write!(out, "\"{name}\"");
    }
    // Every type as raw bytes: exact, and Registry Editor reads it back as is.
    let bytes: Vec<String> = v.data.iter().map(|b| format!("{b:02x}")).collect();
    let _ = write!(out, "=hex({:x}):{}\r\n", v.vtype, bytes.join(","));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_every_type_as_bytes() {
        let key = KeySnapshot {
            name: "Tool".into(),
            values: vec![
                ValueSnapshot {
                    name: String::new(),
                    vtype: 1,
                    data: vec![0x41, 0, 0, 0],
                },
                ValueSnapshot {
                    name: r#"a\"b"#.into(),
                    vtype: 0,
                    data: vec![],
                },
            ],
            keys: vec![KeySnapshot {
                name: "Sub".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let t = reg_file(r"HKEY_CURRENT_USER\Software\Tool", &key);
        assert!(t.starts_with("Windows Registry Editor Version 5.00\r\n"));
        assert!(t.contains("[HKEY_CURRENT_USER\\Software\\Tool]\r\n@=hex(1):41,00,00,00\r\n"));
        assert!(t.contains("\"a\\\\\\\"b\"=hex(0):\r\n"), "{t}");
        assert!(t.contains("[HKEY_CURRENT_USER\\Software\\Tool\\Sub]"));
    }
}
