# Languages

Residue speaks English and Indonesian. English is the default. A person chooses in setup or
in **Settings**, and the choice is kept in `settings.json` (`language`: `en` or `id`). Residue
doesn't guess it from Windows.

English is the text in the code. Every other language has one file in gettext's format,
`crates/text/lang/<code>/LC_MESSAGES/residue-app.po`, which becomes part of the program.
Slint reads it for the texts in the `.slint` files, and the crate `residue-text` for the
rest. A test fails while a text has no translation, or a translation has no text.

What stays in English in every language: exported reports, records on disk, the command
line, this repository, and the messages that come from Windows itself.

## Writing a text

| Where | How |
|---|---|
| A `.slint` file | `@tr("Can't restore {0}", name)`, and `@tr("{n} app" \| "{n} apps" % count)` when it counts |
| `crates/app`, in Rust | `tr!("Can't restore {0}", name)` and `trn!(count, "{n} item", "{n} items")` |
| Any other crate | A plain English string or `format!`. These crates write reports and records, which stay English. The app shows the sentence with `residue_text::show` |

- Write whole sentences. Never build one from pieces (`"{what} was {done}"`), because the
  words stand in another order in another language. Two sentences may be joined with a space.
- Count with `trn!`, never with an added "s".
- Numbers, sizes and dates go through `residue_text::number`, `bytes` and `day`.
- `show` finds a sentence by what stands around its places, so a sentence needs some words
  of its own. When a place holds words that need translating as well, mark the entry in the
  file with `#. translate {0}`.

Then bring the files up to date and translate what is listed:

```sh
cargo run -p residue-text --example sync
cargo test -p residue-text
```

A string that nobody ever sees, such as a registry path or a name to compare with, goes in
`crates/text/lang/not-shown.txt`.

## Writing Indonesian

Translate what the text is for, not its words. Look at the screen first
(`.claude/skills/take-screenshots` makes a picture of each), then ask what the person wants
to know or do there.

- Short, everyday Indonesian, the way a good app speaks. "Kalau" and "supaya" are fine;
  official words such as "apabila" and "dikarenakan" aren't.
- Buttons are verbs without a prefix: "Pindai", "Hapus", "Kembalikan".
- "Anda" only where it helps. Most sentences are clearer without it.
- Words that people know in English stay: file, folder, setup, cache, restart, drive,
  registry, startup, driver.
- Check the length on the screen. Indonesian is often longer, and buttons don't wrap.

| English | Indonesian |
|---|---|
| Safe to remove | Aman dihapus |
| Likely leftover | Kemungkinan besar sisa |
| Possible leftover | Mungkin sisa |
| View only | Hanya dilihat |
| Protected | Dilindungi |
| Quarantine | Karantina |
| Scan | Pindai, memindai, pemindaian |
| Restore | Kembalikan |
| Undo | Urungkan |
| Install, uninstall | Instal, menginstal; uninstal, menguninstal, di-uninstal |
| Uninstaller | Program uninstal |
| Record, recording | Rekam, rekaman |
| Settings | Pengaturan |
| Shortcut | Pintasan |
| Service, scheduled task | Layanan, tugas terjadwal |
| Administrator permission | Izin administrator |

## What's new

Each line in `whats-new.json` has a text for every language: `{"en": "…", "id": "…"}`.
`CHANGELOG.md` is for developers and stays in English.

## Adding a language

1. Add it to `Language` in `crates/text/src/lib.rs`, with its code and its own name, and to
   `catalogue::of` and `show::patterns`.
2. Copy the header of the Indonesian file and set `Plural-Forms`. `trn!` knows one form for
   all numbers besides English's two, so a language with more needs a change there first.
3. Give `crates/text/src/format.rs` its months and its marks for decimals and thousands.
4. Run `sync`, translate, and add the language to `whats-new.json` and to `Line` in
   `crates/app/src/about.rs`.
5. Take pictures of every screen and read them all.
