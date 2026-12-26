# Known apps

`known-apps.tsv` says which folders belong to which app, so a scan can name the app
that left a folder behind. It is not program code and has its own license.

**License:** [CC BY-SA 4.0](LICENSE.txt). It is adapted from
[Winapp2.ini](https://github.com/MoscaDotTo/Winapp2) by the Winapp2 project and its
contributors, version 261121 (commit `f967330`). The same license holds for changed
copies of `known-apps.tsv`. The rest of Residue stays under the MIT License.

## What was changed

Winapp2.ini has 4,068 entries that say which files can be cleaned, often many for one
app. `make.py` turns them around into about 1,870 apps:

- Entries with the same signs of an installed app are one app.
- Only folders in the places Residue scans are kept: Program Files, ProgramData, AppData
  and Store app data. What an entry cleans is dropped.
- A folder is kept only when it has the app's name, or when Winapp2 itself looks for
  exactly that folder to find the app. A folder inside a maker's folder is kept as
  `Maker\App`.
- Left out: entries for Windows, Microsoft and drivers, folders that two apps have in
  common, and folders that runtimes or many apps share.

## Format

One app per line, three fields with a tab in between:

1. The app's name.
2. Its folders, separated by `;`. The first word is the place: `LOCAL`, `ROAMING`,
   `LOCALLOW`, `PROGRAMS` (AppData\Local\Programs), `PROGRAMDATA` or `PROGRAMFILES` (both
   Program Files folders). `*` stands for any text.
3. What is there while the app is installed: registry keys and program folders. Empty
   when Winapp2 only knows the app by its data folder, which stays after an uninstall.

## Updating

Download `Winapp2.ini` from the project, then:

```
python3 make.py path/to/Winapp2.ini > known-apps.tsv
```

Read the difference before you commit it, and update the version and commit above and in
[THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md). How a scan uses the list is in
[docs/scanning.md](../../docs/scanning.md#known-apps).
